//! Mount the mutable export through the POSIX inode-storage port.
use crate::tmpfs::TmpPins;
use super::{client::DirectoryProgress, wire::EPROTO, ArchiveMount, Fid, Opened, Qid, SetAttributes};
use crate::{
    credentials::FileAccess,
    dirent::DIRENT_BYTES,
    filesystem::TemporaryPort,
    pathname::AbsolutePath,
    stat::Stat,
    tmpfs::{TmpNode, NODES, ROOTS},
    AT_REMOVEDIR, EBADF, EINVAL, EIO, ENAMETOOLONG, ENOENT, ENOSPC,
    O_DIRECTORY, O_EXCL, O_RDONLY, O_RDWR, O_TRUNC, O_WRONLY,
};

const DEVICE: u32 = 4;
const QTDIR: u8 = 0x80;
const QTSYMLINK: u8 = 0x02;
const TMP_QID: u64 = 1 << 63;

#[derive(Clone, Copy)]
struct InodeFids {
    anchor: Fid,
    qid: Qid,
    io: Option<Opened>,
}

#[derive(Clone, Copy)]
struct Name {
    path: AbsolutePath,
    node: TmpNode,
}

// Resetting the length discards the cache without clearing each large entry.
struct Cache<T, const N: usize> {
    entries: [Option<T>; N],
    len: usize,
    next: usize,
}

impl<T: Copy, const N: usize> Cache<T, N> {
    const fn new() -> Self {
        Self { entries: [None; N], len: 0, next: 0 }
    }

    fn entries(&self) -> impl Iterator<Item = &T> {
        self.entries[..self.len].iter().flatten()
    }

    fn put(&mut self, value: T) {
        self.entries[self.next] = Some(value);
        self.len = self.len.max(self.next + 1);
        self.next = (self.next + 1) % N;
    }

    fn clear(&mut self) {
        self.len = 0;
        self.next = 0;
    }
}

pub(super) struct TmpMount {
    roots: [Option<InodeFids>; ROOTS],
    inodes: [Option<InodeFids>; NODES],
    names: Cache<Name, 8>,
    attributes: Cache<(TmpNode, Stat), 4>,
}

impl TmpMount {
    pub(super) const fn new() -> Self {
        Self {
            roots: [None; ROOTS], inodes: [None; NODES],
            names: Cache::new(),
            attributes: Cache::new(),
        }
    }

    fn remember(&mut self, path: &[u8], node: TmpNode) {
        if !self.names.entries().any(|name| name.path.member() == path) {
            self.names.put(Name { path: AbsolutePath::from_member(path), node });
        }
    }

    fn forget_namespace(&mut self) {
        self.names.clear();
        self.attributes.clear();
    }

    fn entry(&mut self, node: TmpNode) -> &mut Option<InodeFids> {
        if node.is_root() { &mut self.roots[node.0 - NODES] } else { &mut self.inodes[node.0] }
    }
}

impl ArchiveMount<'_> {
    fn tmp_root(&mut self, node: TmpNode) -> Result<InodeFids, u32> {
        if let Some(root) = *self.tmp.as_mut().ok_or(EIO)?.entry(node) {
            return Ok(root);
        }
        // The archive and mutable tree share one negotiation and fid space.
        self.root()?;
        let export = node.export().ok_or(EINVAL)?;
        let (anchor, qid) = self.client.attach(0, b"root", export)?;
        if qid.kind & QTDIR == 0 || qid.path & TMP_QID == 0 {
            let _ = self.client.clunk(anchor);
            return Err(EPROTO);
        }
        let root = InodeFids { anchor, qid, io: None };
        *self.tmp.as_mut().ok_or(EIO)?.entry(node) = Some(root);
        Ok(root)
    }

    fn fids(&mut self, node: TmpNode) -> Result<InodeFids, u32> {
        if node.is_root() {
            self.tmp_root(node)
        } else {
            self.tmp.as_mut().ok_or(EIO)?.entry(node).ok_or(EBADF)
        }
    }

    fn walk_tmp(&mut self, parent: Fid, path: &[u8]) -> Result<TmpNode, u32> {
        let (fid, qid) = self.walk_from(parent, path)?;
        let _ = self.client.clunk(fid);
        let qid = qid.filter(|qid| qid.path & TMP_QID != 0).ok_or(EPROTO)?;
        let tmp = self.tmp.as_ref().ok_or(EIO)?;
        if let Some(root) = tmp.roots.iter().position(|root| root.is_some_and(|root| root.qid.path == qid.path)) {
            return Ok(TmpNode(NODES + root));
        }
        tmp.inodes.iter()
            .position(|entry| entry.is_some_and(|entry| entry.qid.path == qid.path))
            .map(TmpNode).ok_or(EPROTO)
    }

    fn io(&mut self, node: TmpNode) -> Result<Opened, u32> {
        let entry = self.fids(node)?;
        if let Some(io) = entry.io {
            return Ok(io);
        }
        let io = self.open_clone(entry.anchor, node.is_directory())?;
        self.tmp.as_mut().ok_or(EIO)?.entry(node).as_mut().ok_or(EBADF)?.io = Some(io);
        Ok(io)
    }

    fn open_clone(&mut self, anchor: Fid, directory: bool) -> Result<Opened, u32> {
        let (fid, _) = self.walk_from(anchor, b"")?;
        let flags = if directory { O_RDONLY | O_DIRECTORY } else { O_RDWR };
        let result = self.client.open(fid, flags);
        if result.is_err() {
            let _ = self.client.clunk(fid);
        }
        result
    }

    fn free_tmp_slot(&mut self, parent: TmpNode, directory: bool) -> Option<TmpNode> {
        let fids = &self.tmp.as_ref()?.inodes;
        parent.child_slots(directory).find(|&index| fids[index].is_none()).map(TmpNode)
    }

    fn reserve_tmp(&mut self, parent: TmpNode, directory: bool, live: &dyn Fn() -> TmpPins) -> Result<TmpNode, u32> {
        if let Some(slot) = self.free_tmp_slot(parent, directory) {
            return Ok(slot);
        }
        let pinned = live();
        for slot in parent.child_slots(directory).map(TmpNode).filter(|slot| !pinned.contains(*slot)) {
            if self.release_unlinked_tmp(slot)? {
                return Ok(slot);
            }
        }
        Err(ENOSPC)
    }

    fn release_unlinked_tmp(&mut self, slot: TmpNode) -> Result<bool, u32> {
        let Some(entry) = *self.tmp.as_mut().ok_or(EIO)?.entry(slot) else {
            return Ok(false);
        };
        if self.client.getattr(entry.anchor, DEVICE)?.1.st_nlink != 0 {
            return Ok(false);
        }
        if let Some(io) = entry.io {
            self.client.clunk(io.fid)?;
            self.tmp.as_mut().ok_or(EIO)?.entry(slot).as_mut().ok_or(EBADF)?.io = None;
        }
        self.client.clunk(entry.anchor)?;
        *self.tmp.as_mut().ok_or(EIO)?.entry(slot) = None;
        Ok(true)
    }

    fn publish(
        &mut self, slot: TmpNode, parent: Fid, name: &[u8], access: FileAccess, io: Option<Opened>,
    ) -> Result<TmpNode, u32> {
        let result = self.walk_from(parent, name).and_then(|(anchor, qid)| {
            let result = (|| {
                let qid = qid.filter(|qid| qid.path & TMP_QID != 0).ok_or(EPROTO)?;
                let attrs = SetAttributes {
                    mode: slot.is_directory().then_some(access.mode),
                    uid: Some(access.uid),
                    gid: Some(access.gid),
                    ..SetAttributes::default()
                };
                self.client.setattr(anchor, attrs)?;
                *self.tmp.as_mut().ok_or(EIO)?.entry(slot) = Some(InodeFids { anchor, qid, io });
                Ok(slot)
            })();
            if result.is_err() {
                let _ = self.client.clunk(anchor);
            }
            result
        });
        if result.is_err() {
            if let Some(io) = io {
                let _ = self.client.clunk(io.fid);
            }
            let flags = if slot.is_directory() { AT_REMOVEDIR } else { 0 };
            let _ = self.client.unlink(parent, name, flags);
        }
        result
    }

    pub(super) fn child_name(&mut self, parent: Opened, child: Qid, output: &mut [u8]) -> Result<usize, u32> {
        let mut cursor = 0;
        let mut progress = DirectoryProgress::new(cursor);
        loop {
            let mut page = self.client.read_directory(parent, cursor, usize::MAX)?;
            let mut empty = true;
            while let Some(entry) = page.next_entry()? {
                empty = false;
                if entry.next == 0 || entry.next == cursor {
                    return Err(EPROTO);
                }
                cursor = entry.next;
                if entry.qid.path == child.path && !matches!(entry.name, b"." | b"..") {
                    if entry.name.is_empty() || entry.name.contains(&b'/') || entry.name.contains(&0) {
                        return Err(EPROTO);
                    }
                    output.get_mut(..entry.name.len()).ok_or(ENAMETOOLONG)?.copy_from_slice(entry.name);
                    return Ok(entry.name.len());
                }
            }
            if empty {
                return Err(ENOENT);
            }
            progress.advance(cursor)?;
        }
    }
}

impl TemporaryPort for ArchiveMount<'_> {
    fn release_memfd(&mut self, node: TmpNode) -> Result<bool, u32> {
        self.release_unlinked_tmp(node)
    }
    fn file_seals(&mut self, node: TmpNode, op: u32, arg: u32) -> Result<u32, u32> {
        let fid = self.fids(node)?.anchor;
        self.client.file_seals(fid, op, arg)
    }
    fn shared_extent(&mut self, node: TmpNode) -> Result<crate::SharedExtent, u32> {
        let file = self.io(node)?;
        let result = self.client.shared_extent(file, None);
        let extent = match result {
            Err(38) => return Err(crate::ENOTSUP),
            other => other?,
        };
        use dcpu32_os_abi::vm::{END, PAGE_SIZE, START};
        if extent.address % PAGE_SIZE != 0 || ((extent.address != 0 || extent.bytes != 0)
            && (extent.address < START || extent.address >= END || extent.bytes > END - extent.address))
        {
            return Err(EPROTO);
        }
        self.tmp.as_mut().ok_or(EIO)?.attributes.clear();
        Ok(extent)
    }

    fn begin_request(&mut self) {
        if let Some(tmp) = self.tmp.as_mut() {
            tmp.attributes.clear();
        }
    }

    fn find(&mut self, path: &[u8]) -> Result<TmpNode, u32> {
        let tmp = self.tmp.as_ref().ok_or(EIO)?;
        let cached = tmp.names.entries().find(|name| name.path.member() == path).map(|name| name.node);
        if let Some(node) = cached {
            // The POSIX endpoint is the only mutator. A cached name still
            // requires a reply from the server in this request.
            if TemporaryPort::stat(self, node)?.st_nlink != 0 {
                return Ok(node);
            }
            self.tmp.as_mut().ok_or(EIO)?.forget_namespace();
        }
        let root = self.tmp_root(TmpNode::ROOT)?.anchor;
        let node = self.walk_tmp(root, path)?;
        self.tmp.as_mut().ok_or(EIO)?.remember(path, node);
        Ok(node)
    }

    fn walk_child(&mut self, parent: TmpNode, name: &[u8]) -> Result<TmpNode, u32> {
        let anchor = self.fids(parent)?.anchor;
        self.walk_tmp(anchor, name)
    }

    fn create_at(
        &mut self, parent: TmpNode, name: &[u8], access: FileAccess, directory: bool, live: &dyn Fn() -> TmpPins,
    ) -> Result<TmpNode, u32> {
        self.tmp.as_mut().ok_or(EIO)?.forget_namespace();
        let slot = self.reserve_tmp(parent, directory, live)?;
        let parent = self.fids(parent)?.anchor;
        let io = if directory {
            self.client.mkdir(parent, name, access.mode, access.gid)?;
            None
        } else {
            let (fid, _) = self.walk_from(parent, b"")?;
            match self.client.create(fid, name, O_RDWR | O_EXCL, access.mode, access.gid) {
                Ok(file) => Some(file),
                Err(errno) => {
                    let _ = self.client.clunk(fid);
                    return Err(errno);
                }
            }
        };
        self.publish(slot, parent, name, access, io)
    }

    fn create_unnamed(&mut self, access: FileAccess, live: &dyn Fn() -> TmpPins) -> Result<TmpNode, u32> {
        let parent = self.tmp_root(TmpNode::ROOT)?.anchor;
        let slot = self.reserve_tmp(TmpNode::ROOT, false, live)?;
        let (anchor, _) = self.walk_from(parent, b"")?;
        let result = self.client.create_unnamed(anchor, access.mode, access.uid, access.gid)
            .and_then(|qid| {
                if qid.kind != 0 || qid.path & TMP_QID == 0 {
                    return Err(EPROTO);
                }
                *self.tmp.as_mut().ok_or(EIO)?.entry(slot) = Some(InodeFids { anchor, qid, io: None });
                Ok(slot)
            });
        if result.is_err() {
            let _ = self.client.clunk(anchor);
        }
        result
    }

    fn create_socket_at(
        &mut self, parent: TmpNode, name: &[u8], access: FileAccess, live: &dyn Fn() -> TmpPins,
    ) -> Result<u64, u32> {
        self.tmp.as_mut().ok_or(EIO)?.forget_namespace();
        let slot = self.reserve_tmp(parent, false, live)?;
        let parent = self.fids(parent)?.anchor;
        let qid = self.client.mknod_socket(parent, name, access.mode, access.gid)?;
        self.publish(slot, parent, name, access, None)?;
        Ok(qid.path & !TMP_QID)
    }

    fn create_fifo_at(
        &mut self, parent: TmpNode, name: &[u8], access: FileAccess, live: &dyn Fn() -> TmpPins,
    ) -> Result<(), u32> {
        self.tmp.as_mut().ok_or(EIO)?.forget_namespace();
        let slot = self.reserve_tmp(parent, false, live)?;
        let parent = self.fids(parent)?.anchor;
        self.client.mknod_fifo(parent, name, access.mode, access.gid)?;
        self.publish(slot, parent, name, access, None).map(|_| ())
    }

    fn create_device_at(
        &mut self, parent: TmpNode, name: &[u8], access: FileAccess, device: u32, live: &dyn Fn() -> TmpPins,
    ) -> Result<(), u32> {
        self.tmp.as_mut().ok_or(EIO)?.forget_namespace();
        let slot = self.reserve_tmp(parent, false, live)?;
        let parent = self.fids(parent)?.anchor;
        self.client.mknod_device(parent, name, access.mode, access.gid, device)?;
        self.publish(slot, parent, name, access, None).map(|_| ())
    }

    fn symlink_at(
        &mut self, parent: TmpNode, name: &[u8], target: &[u8], access: FileAccess, live: &dyn Fn() -> TmpPins,
    ) -> Result<(), u32> {
        self.tmp.as_mut().ok_or(EIO)?.forget_namespace();
        let slot = self.reserve_tmp(parent, false, live)?;
        let parent = self.fids(parent)?.anchor;
        self.client.symlink(parent, name, target, access.gid)?;
        self.publish(slot, parent, name, access, None).map(|_| ())
    }

    fn unlink_at(&mut self, parent: TmpNode, name: &[u8], directory: bool) -> Result<(), u32> {
        self.tmp.as_mut().ok_or(EIO)?.forget_namespace();
        let parent = self.fids(parent)?.anchor;
        self.client.unlink(parent, name, if directory { AT_REMOVEDIR } else { 0 })
    }

    fn link_at(&mut self, target: TmpNode, parent: TmpNode, name: &[u8]) -> Result<(), u32> {
        self.tmp.as_mut().ok_or(EIO)?.forget_namespace();
        let target = self.fids(target)?.anchor;
        let parent = self.fids(parent)?.anchor;
        self.client.link(parent, target, name)
    }

    fn rename_at(&mut self, (old, from): (TmpNode, &[u8]), (new, to): (TmpNode, &[u8])) -> Result<(), u32> {
        self.tmp.as_mut().ok_or(EIO)?.forget_namespace();
        let old = self.fids(old)?.anchor;
        let new = self.fids(new)?.anchor;
        self.client.rename_at(old, from, new, to)
    }

    fn identity(&mut self,node:TmpNode)->Result<(u32,u64),u32>{
        Ok((DEVICE,self.fids(node)?.qid.path & !TMP_QID))
    }

    fn stat_birth(&mut self, node: TmpNode) -> Result<(Stat, Option<crate::stat::Timespec>), u32> {
        let fid = self.fids(node)?.anchor;
        let (_, mut stat, birth) = self.client.getattr_birth(fid, DEVICE)?;
        stat.st_ino &= !TMP_QID;
        Ok((stat, birth))
    }

    fn stat(&mut self, node: TmpNode) -> Result<Stat, u32> {
        let tmp = self.tmp.as_ref().ok_or(EIO)?;
        if let Some((_, stat)) = tmp.attributes.entries().find(|(cached, _)| *cached == node) {
            return Ok(*stat);
        }
        let anchor = self.fids(node)?.anchor;
        let (_, mut stat) = self.client.getattr(anchor, DEVICE)?;
        stat.st_ino &= !TMP_QID;
        self.tmp.as_mut().ok_or(EIO)?.attributes.put((node, stat));
        Ok(stat)
    }

    fn statvfs(&mut self, node: TmpNode, live: TmpPins) -> Result<crate::statvfs::StatVfs, u32> {
        let anchor = self.fids(node)?.anchor;
        let live = live | node.pin();
        // Drop idle local fids for unlinked files so the server can reuse their slots.
        for slot in (0..NODES).map(TmpNode).filter(|slot| !live.contains(*slot)) {
            self.release_unlinked_tmp(slot)?;
        }
        self.client.stat_fs(anchor)?.posix(0)
    }

    fn stat_child(&mut self, directory: TmpNode, name: &[u8]) -> Result<Stat, u32> {
        let anchor = self.fids(directory)?.anchor;
        let (qid, mut stat) = self.stat_at_fid(anchor, name, DEVICE)?;
        if qid.path & TMP_QID == 0 {
            return Err(EPROTO);
        }
        stat.st_ino &= !TMP_QID;
        Ok(stat)
    }

    fn is_symlink(&mut self, node: TmpNode) -> bool {
        self.fids(node).is_ok_and(|fids| fids.qid.kind & QTSYMLINK != 0)
    }

    fn read_link(&mut self, node: TmpNode, output: &mut [u8]) -> Result<usize, u32> {
        let anchor = self.fids(node)?.anchor;
        Self::copy_link(&mut self.client, anchor, output)
    }

    fn chmod(&mut self, node: TmpNode, mode: u32) -> Result<(), u32> {
        self.tmp.as_mut().ok_or(EIO)?.attributes.clear();
        let anchor = self.fids(node)?.anchor;
        self.client.setattr(anchor, SetAttributes { mode: Some(mode), ..SetAttributes::default() })
    }

    fn chown(&mut self, node: TmpNode, uid: u32, gid: u32) -> Result<(), u32> {
        self.tmp.as_mut().ok_or(EIO)?.attributes.clear();
        let anchor = self.fids(node)?.anchor;
        self.client.setattr(anchor, SetAttributes { uid: Some(uid), gid: Some(gid), ..SetAttributes::default() })
    }

    fn mark_accessed(&mut self, node: TmpNode) -> Result<(), u32> {
        self.tmp.as_mut().ok_or(EIO)?.attributes.clear();
        let anchor = self.fids(node)?.anchor;
        self.client.setattr(anchor, SetAttributes::access_now())
    }

    fn set_times(&mut self, node: TmpNode, times: [crate::stat::TimeUpdate; 2]) -> Result<(), u32> {
        self.tmp.as_mut().ok_or(EIO)?.attributes.clear();
        let anchor = self.fids(node)?.anchor;
        self.client.setattr(anchor, SetAttributes { times, ctime: true, ..SetAttributes::default() })
    }

    fn resize(&mut self, node: TmpNode, length: u64) -> Result<(), u32> {
        self.tmp.as_mut().ok_or(EIO)?.attributes.clear();
        let anchor = self.fids(node)?.anchor;
        self.client.setattr(anchor, SetAttributes { size: Some(length), ..SetAttributes::default() })
    }

    fn truncate_on_open(&mut self, node: TmpNode) -> Result<(), u32> {
        self.tmp.as_mut().ok_or(EIO)?.attributes.clear();
        let anchor = self.fids(node)?.anchor;
        let (fid, _) = self.walk_from(anchor, b"")?;
        let result = self.client.open(fid, O_WRONLY | O_TRUNC);
        let _ = self.client.clunk(fid);
        result.map(|_| ())
    }

    fn allocate(&mut self, node: TmpNode, range: core::ops::Range<u64>) -> Result<(), u32> {
        let file = self.io(node)?;
        self.tmp.as_mut().ok_or(EIO)?.attributes.clear();
        self.client.reserve_space(file, range)
    }

    fn supports_allocation(&mut self, node: TmpNode) -> Result<bool, u32> {
        let anchor = self.fids(node)?.anchor;
        self.client.supports_allocation(anchor)
    }

    fn sync(&mut self, node: TmpNode, data_only: bool) -> Result<(), u32> {
        let file = self.io(node)?;
        self.client.sync(file, data_only)
    }

    fn read(&mut self, node: TmpNode, offset: u64, output: &mut [u8]) -> Result<usize, u32> {
        let file = self.io(node)?;
        self.read_open(file, offset, output)
    }

    fn write(&mut self, node: TmpNode, offset: u64, input: &[u8], append: bool) -> Result<(usize, u64), u32> {
        if input.is_empty() {
            return Ok((0, offset));
        }
        let file = self.io(node)?;
        // Only this POSIX service can mutate the export, and its request
        // runs to completion. F_SETFL can change O_APPEND per description.
        let start = if append { TemporaryPort::stat(self, node)?.st_size as u64 } else { offset };
        self.tmp.as_mut().ok_or(EIO)?.attributes.clear();
        let written = self.client.write_file(file, start, input)?;
        Ok((written, start + written as u64))
    }

    fn directory_path<'b>(
        &mut self, node: TmpNode, mount: &[u8], output: &'b mut [u8],
    ) -> Result<&'b [u8], u32> {
        let cache = &self.tmp.as_ref().ok_or(EIO)?.names;
        let known = cache.entries().find(|name| name.node == node).map(|name| name.path);
        if let Some(cached) = known {
            if TemporaryPort::stat(self, node)?.st_nlink != 0 {
                let path = cached.c_string();
                let length = mount.len() + path.len() - 1;
                let dest = output.get_mut(..length).ok_or(ENAMETOOLONG)?;
                dest[..mount.len()].copy_from_slice(mount);
                dest[mount.len()..].copy_from_slice(&path[..path.len() - 1]);
                return Ok(dest);
            }
            self.tmp.as_mut().ok_or(EIO)?.forget_namespace();
        }
        let root = self.tmp_root(TmpNode::ROOT)?.qid;
        let entry = self.fids(node)?;
        let mut anchor = entry.anchor;
        let mut child = entry.qid;
        let mut start = output.len();
        let result = (|| {
            for _ in 0..=NODES {
                if child.path == root.path {
                    let length = start.checked_sub(mount.len()).ok_or(ENAMETOOLONG)?;
                    output[length..start].copy_from_slice(mount);
                    return Ok(length);
                }
                let (parent, qid) = self.walk_from(anchor, b"..")?;
                if anchor != entry.anchor {
                    let _ = self.client.clunk(anchor);
                }
                anchor = parent;
                let parent_qid = qid.ok_or(EPROTO)?;
                let directory = self.open_clone(parent, true)?;
                let mut name = [0; 255];
                let length = self.child_name(directory, child, &mut name);
                let _ = self.client.clunk(directory.fid);
                let length = length?;
                let slash = start.checked_sub(length + 1).ok_or(ENAMETOOLONG)?;
                output[slash] = b'/';
                output[slash + 1..start].copy_from_slice(&name[..length]);
                start = slash;
                child = parent_qid;
            }
            Err(EINVAL)
        })();
        if anchor != entry.anchor {
            let _ = self.client.clunk(anchor);
        }
        let path = &output[result?..];
        if let Some(member) = path.get(mount.len() + 1..) {
            self.tmp.as_mut().ok_or(EIO)?.remember(member, node);
        }
        Ok(path)
    }

    fn read_dir(&mut self, node: TmpNode, cursor: u64, output: &mut [u8], parent: u64) -> Result<(usize, u64), u32> {
        let file = self.io(node)?;
        let (count, next, _) = self.list_open(file, cursor, output, &[])?;
        for entry in output[..count].chunks_exact_mut(DIRENT_BYTES) {
            let inode = u64::from_le_bytes(entry[..8].try_into().unwrap()) & !TMP_QID;
            let inode = if node == TmpNode::ROOT && entry[16..].starts_with(b"..\0") { parent } else { inode };
            entry[..8].copy_from_slice(&inode.to_le_bytes());
        }
        Ok((count, next))
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use crate::{archive::NoDisk, ninep::{BootExports, Session}, EOVERFLOW, ESRCH, PATH_MAX};
    use core::cell::{Cell, RefCell};
    use super::super::wire::{TLOPEN, TREAD};

    std::thread_local! {
        static SERVER: RefCell<Session<BootExports<'static, NoDisk>>> = const {
            RefCell::new(Session::with_capacity(BootExports::new(NoDisk, &mut []), 512, 96))
        };
        static DEAD: Cell<bool> = const { Cell::new(false) };
        static FAIL_SYNC: Cell<bool> = const { Cell::new(false) };
        static TRACE_SYNC_READ: Cell<bool> = const { Cell::new(false) };
        static FAIL_AFTER_READ: Cell<bool> = const { Cell::new(false) };
        static FAIL_TIMES: Cell<bool> = const { Cell::new(false) };
        static PENDING_TIMES: Cell<u64> = const { Cell::new(0) };
        static RETRY_CLOCK: Cell<u64> = const { Cell::new(0) };
        static MOCK_PAGES: Cell<bool> = const { Cell::new(false) };
        static INVALID_FIXED_MAPPING: Cell<bool> = const { Cell::new(false) };
        static NEXT_IOUNIT: Cell<Option<u32>> = const { Cell::new(None) };
        static READ_EVENTS: RefCell<std::vec::Vec<(u64, u32)>> = const {
            RefCell::new(std::vec::Vec::new())
        };
        static WRITE_EVENTS: RefCell<std::vec::Vec<(u8, u32)>> = const {
            RefCell::new(std::vec::Vec::new())
        };
    }

    fn exchange(frame: &mut [u8], size: usize) -> Result<usize, u32> {
        if DEAD.get() {
            return Err(ESRCH);
        }
        let kind = frame[4];
        if kind == super::super::wire::TGETPAGES && MOCK_PAGES.get() {
            assert!(!INVALID_FIXED_MAPPING.get());
            use super::super::wire::{header, HEADER, TGETPAGES};
            let tag = u16::from_le_bytes(frame[5..7].try_into().unwrap());
            frame[HEADER..HEADER + 4].copy_from_slice(&dcpu32_os_abi::vm::START.to_le_bytes());
            frame[HEADER + 4..HEADER + 8].copy_from_slice(&1u32.to_le_bytes());
            return Ok(header(frame, TGETPAGES + 1, tag, 8));
        }
        if kind == TREAD {
            let offset = u64::from_le_bytes(frame[11..19].try_into().unwrap());
            let count = u32::from_le_bytes(frame[19..23].try_into().unwrap());
            READ_EVENTS.with_borrow_mut(|events| events.push((offset, count)));
            if TRACE_SYNC_READ.get() {
                WRITE_EVENTS.with_borrow_mut(|events| events.push((kind, 0)));
            }
        } else if kind == super::super::wire::TWRITE {
            WRITE_EVENTS.with_borrow_mut(|events| events.push((kind, 0)));
        } else if kind == super::super::wire::TFSYNC {
            let datasync = u32::from_le_bytes(frame[11..15].try_into().unwrap());
            WRITE_EVENTS.with_borrow_mut(|events| events.push((kind, datasync)));
            if FAIL_SYNC.get() || (FAIL_AFTER_READ.get()
                && WRITE_EVENTS.with_borrow(|events| events.contains(&(TREAD, 0))))
            {
                return Err(EIO);
            }
        } else if kind == super::super::wire::TSETATTR && MOCK_PAGES.get() {
            WRITE_EVENTS.with_borrow_mut(|events| events.push((kind, 0)));
            if FAIL_TIMES.get() {
                return Err(EIO);
            }
        }
        let mut reply = [0; 512];
        let count = SERVER.with_borrow_mut(|server| {
            server.handle(&frame[..size], &mut reply).unwrap()
        });
        if kind == TLOPEN {
            if let Some(iounit) = NEXT_IOUNIT.take() {
                assert_eq!(reply[4], TLOPEN + 1);
                reply[20..24].copy_from_slice(&iounit.to_le_bytes());
            }
        }
        frame[..count].copy_from_slice(&reply[..count]);
        Ok(count)
    }

    #[test]
    fn message_queue_export_is_a_separate_namespace() {
        let storage = std::boxed::Box::leak(std::vec![0; crate::TMPFS_BYTES].into_boxed_slice());
        SERVER.replace(Session::with_capacity(BootExports::new(NoDisk, storage), 512, 16));
        let mut frame = [0; 512];
        let mut mount = ArchiveMount::new(&mut frame, exchange).with_tmpfs();
        let queues = TmpNode::for_export(b"mqueue").unwrap();
        let access = FileAccess { uid: 1000, gid: 200, mode: 0o640 };
        let queue_root = mount.stat(queues).unwrap();
        assert_eq!((queue_root.st_uid, queue_root.st_mode & 0o7777), (0, 0o1777));
        assert_eq!(mount.walk_child(queues, b".."), Ok(queues));
        let other_roots = [TmpNode::ROOT, TmpNode::SHM_ROOT, TmpNode::SEM_ROOT];
        for root in other_roots {
            assert_ne!(mount.stat(root).unwrap().st_ino, queue_root.st_ino);
        }
        let name = b"jobs";
        assert_eq!(mount.walk_child(queues, name), Err(ENOENT));
        let old = mount.create_at(queues, name, access, false, &|| TmpPins::EMPTY).unwrap();
        let inode = mount.stat(old).unwrap();
        assert_eq!((inode.st_uid, inode.st_gid, inode.st_mode & 0o777), (1000, 200, 0o640));
        for root in other_roots {
            assert_eq!(mount.walk_child(root, name), Err(ENOENT));
        }
        let ordinary = mount.create_at(TmpNode::ROOT, name, access, false, &|| TmpPins::EMPTY).unwrap();
        assert_ne!(mount.stat(ordinary).unwrap().st_ino, inode.st_ino);
        assert_eq!(mount.link_at(ordinary, queues, b"alias"), Err(crate::EXDEV));
        assert_eq!(mount.link_at(old, TmpNode::ROOT, b"alias"), Err(crate::EXDEV));
        assert_eq!(mount.rename_at((queues, name), (TmpNode::ROOT, b"alias")), Err(crate::EXDEV));
        assert_eq!(mount.rename_at((TmpNode::ROOT, name), (queues, b"alias")), Err(crate::EXDEV));
        assert_eq!(mount.walk_child(queues, name), Ok(old));
        mount.unlink_at(queues, name, false).unwrap();
        assert_eq!(mount.walk_child(queues, name), Err(ENOENT));
        assert_eq!(mount.stat(old).unwrap().st_nlink, 0);
        let fresh = mount.create_at(queues, name, access, false, &|| old.pin()).unwrap();
        assert_ne!(fresh, old);
        assert_ne!(mount.stat(fresh).unwrap().st_ino, inode.st_ino);
        assert_eq!(mount.walk_child(TmpNode::ROOT, name), Ok(ordinary));
    }

    #[test]
    fn small_msize_splits_walks_at_request_and_reply_boundaries() {
        let storage = std::boxed::Box::leak(std::vec![0; crate::TMPFS_BYTES].into_boxed_slice());
        SERVER.replace(Session::with_capacity(BootExports::new(NoDisk, storage), 512, 3));
        let mut frame = [0; 64];
        let mut mount = ArchiveMount::new(&mut frame, exchange);
        assert_eq!(mount.client.negotiate(), Ok(64));
        let (root, _) = mount.client.attach(0, b"root", b"tmp").unwrap();
        let path = b"a/b/c/d/e/abcdefghijklmnopqrstuvwx/ABCDEFGHIJKLMNOPQRSTUVWX";
        let mut parent = root;
        let mut expected = None;
        for name in path.split(|&b| b == b'/') {
            expected = Some(mount.client.mkdir(parent, name, 0o755, 0).unwrap());
            let (next, _) = mount.walk_from(parent, name).unwrap();
            if parent != root { mount.client.clunk(parent).unwrap(); }
            parent = next;
        }
        mount.client.clunk(parent).unwrap();
        // A single oversized name cannot be split. Release the intermediate fid.
        let oversized = b"a/b/c/d/abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";
        for _ in 0..4 {
            assert_eq!(mount.walk_from(root, oversized), Err(EOVERFLOW));
        }
        let (leaf, qid) = mount.walk_from(root, path).unwrap();
        assert_eq!(qid, expected);
        mount.client.clunk(leaf).unwrap();
    }

    #[test]
    fn anchored_readlink_copies_only_the_requested_prefix() {
        use crate::{filesystem::LookupHandle, server::ArchivePort};
        let storage = std::boxed::Box::leak(std::vec![0; crate::TMPFS_BYTES].into_boxed_slice());
        SERVER.replace(Session::with_capacity(BootExports::new(NoDisk, storage), 512, 96));
        let mut frame = [0; 512];
        let mut mount = ArchiveMount::new(&mut frame, exchange);
        mount.client.negotiate().unwrap();
        let (root, _) = mount.client.attach(0, b"root", b"tmp").unwrap();
        mount.client.symlink(root, b"link", b"target", 0).unwrap();
        let (fid, _) = mount.walk_from(root, b"link").unwrap();
        let mut output = [0xff; 4];
        assert_eq!(mount.client.read_link(fid, &mut output), Err(crate::ERANGE));
        assert_eq!(mount.read_lookup_link(LookupHandle(fid.0, 0), &mut output[..3]), Ok(3));
        assert_eq!(&output, b"tar\xff");
    }

    #[test]
    fn unnamed_creation_reply_loss_leaves_no_name_or_pinned_fid() {
        use super::super::wire::TTMPFILE;
        std::thread_local! {
            static DROP_REPLY: Cell<bool> = const { Cell::new(true) };
        }
        fn exchange_with_reply_loss(frame: &mut [u8], size: usize) -> Result<usize, u32> {
            let creation = frame[4] == TTMPFILE;
            let count = exchange(frame, size)?;
            if creation && DROP_REPLY.get() {
                assert_eq!(frame[4], TTMPFILE + 1);
                return Err(EIO);
            }
            Ok(count)
        }
        let storage = std::boxed::Box::leak(std::vec![0; crate::TMPFS_BYTES].into_boxed_slice());
        SERVER.replace(Session::with_capacity(BootExports::new(NoDisk, storage), 512, 96).with_local_page_grants());
        let mut frame = [0; 512];
        let mut mount = ArchiveMount::new(&mut frame, exchange_with_reply_loss).with_tmpfs();
        let root = TmpNode::ROOT;
        let access = FileAccess { mode: 0o600, uid: 123, gid: 456 };
        let mut before = [0; 4 * DIRENT_BYTES];
        let initial = mount.read_dir(root, 0, &mut before, 1).unwrap();
        for _ in 0..2 * NODES {
            assert_eq!(mount.create_unnamed(access, &|| TmpPins::EMPTY), Err(EIO));
        }
        let mut after = [0; 4 * DIRENT_BYTES];
        assert_eq!(mount.read_dir(root, 0, &mut after, 1), Ok(initial));
        assert_eq!(before, after);

        DROP_REPLY.set(false);
        let node = mount.create_unnamed(access, &|| TmpPins::EMPTY).unwrap();
        let stat = mount.stat(node).unwrap();
        assert_eq!((stat.st_nlink, stat.st_uid, stat.st_gid, stat.st_mode & 0o777), (0, 123, 456, 0o600));
        assert_eq!(mount.write(node, 0, b"private data", false), Ok((12, 12)));
        let mut data = [0; 12];
        assert_eq!(mount.read(node, 0, &mut data), Ok(12));
        assert_eq!(&data, b"private data");
    }

    #[test]
    fn short_write_returns_server_count_and_advances_offset_once() {
        use super::super::wire::{TWRITE, WRITE_HEADER};
        let storage = std::boxed::Box::leak(std::vec![0; crate::TMPFS_BYTES].into_boxed_slice());
        SERVER.replace(Session::with_capacity(BootExports::new(NoDisk, storage), 512, 96));
        let mut frame = [0; 512];
        fn short_exchange(frame: &mut [u8], size: usize) -> Result<usize, u32> {
            if frame[4] == TWRITE && size > WRITE_HEADER + 2 {
                let size = WRITE_HEADER + 2;
                frame[..4].copy_from_slice(&(size as u32).to_le_bytes());
                frame[19..23].copy_from_slice(&2u32.to_le_bytes());
                return exchange(frame, size);
            }
            exchange(frame, size)
        }
        let mut mount = ArchiveMount::new(&mut frame, short_exchange).with_tmpfs();
        let node = mount.create_at(TmpNode::ROOT, b"file", FileAccess::root(0o600), false, &|| TmpPins::EMPTY).unwrap();
        assert_eq!(mount.write(node, 0, b"hello", false), Ok((2, 2)));
        assert_eq!(WRITE_EVENTS.take(), [(TWRITE, 0)]);
        let mut bytes = [0; 5];
        assert_eq!(mount.read(node, 0, &mut bytes), Ok(2));
        assert_eq!(&bytes[..2], b"he");
    }

    #[test]
    fn split_reads_align_intermediate_requests_and_preserve_short_results() {
        let storage = std::boxed::Box::leak(std::vec![0; crate::TMPFS_BYTES].into_boxed_slice());
        SERVER.replace(Session::with_capacity(BootExports::new(NoDisk, storage), 512, 96));
        let mut frame = [0; 512];
        let mut mount = ArchiveMount::new(&mut frame, exchange).with_tmpfs();
        let node = mount.create_at(TmpNode::ROOT, b"file", FileAccess::root(0o600), false, &|| TmpPins::EMPTY).unwrap();
        let data: [u8; 1003] = core::array::from_fn(|index| index as u8);
        assert_eq!(mount.write(node, 0, &data, false), Ok((data.len(), data.len() as u64)));

        let mut output = [0; 1006];
        assert_eq!(mount.read(node, 0, &mut output), Ok(data.len()));
        assert_eq!(output[..data.len()], data);
        assert_eq!(output[data.len()..], [0; 3]);
        assert_eq!(READ_EVENTS.take(), [(0, 500), (500, 500), (1000, 6)]);

        let anchor = mount.fids(node).unwrap().anchor;
        NEXT_IOUNIT.set(Some(3));
        let file = mount.open_clone(anchor, false).unwrap();
        assert_eq!(mount.read_open(file, 1, &mut output[..8]), Ok(8));
        assert_eq!(output[..8], data[1..9]);
        assert_eq!(READ_EVENTS.take(), [(1, 3), (4, 3), (7, 2)]);
    }

    #[test]
    fn write_completion_syncs_once_and_reports_storage_failure() {
        use crate::{
            protocol::{FCNTL, FSYNC, LSEEK, OPEN_BEGIN, OPEN_CHUNK, PWRITE_VECTOR, WRITE, WRITE_VECTOR},
            server::Server, F_SETFL, O_CREAT, O_DSYNC, O_SYNC, SEEK_CUR,
        };
        use dcpu32_os_abi::IO_BUFFER_MAX;
        use super::super::wire::{TFSYNC, TWRITE};

        let storage = std::boxed::Box::leak(std::vec![0; 2 * 64 * 1024].into_boxed_slice());
        SERVER.replace(Session::with_capacity(BootExports::new(NoDisk, storage), 512, 96));
        let mut frame = [0; 512];
        let mut scratch = [0; IO_BUFFER_MAX];
        let mut mount = ArchiveMount::new(&mut frame, exchange).with_tmpfs();
        let mut server = Server::with_process_ops(NoDisk, |_, _| unreachable!(), |_, _, _| unreachable!(), &mut scratch)
            .with_archive(&mut mount)
            .with_input_copy(|_, bytes| {
                bytes.fill(b'x');
                Ok(())
            })
            .with_vector_offset(|_, writing_to_client| {
                assert!(!writing_to_client);
                Ok(10)
            });
        let mut call = |request| server.dispatch(1, request, |_| unreachable!(), |_| unreachable!());
        let mut open_file = |name: u8, flags: u32| {
            assert_eq!(call([OPEN_BEGIN | 6 << 16, O_RDWR | O_CREAT | flags, 0o600, 0]), [0; 4]);
            let word = u32::from_le_bytes([b'/', name, 0, 0]);
            let reply = call([OPEN_CHUNK | 6 << 16, 0, u32::from_le_bytes(*b"/tmp"), word]);
            assert_eq!(reply[0], 0);
            reply[1]
        };
        let data = open_file(b'd', O_DSYNC);
        let full = open_file(b'f', O_DSYNC | O_SYNC);
        assert_eq!(call([WRITE, data, 0, 0]), [0; 4]);
        assert!(WRITE_EVENTS.with_borrow(|events| events.is_empty()));
        assert_eq!(call([WRITE | 2 << 16, data, 0, 0]), [0, 2, 0, 0]);
        assert_eq!(WRITE_EVENTS.take(), [(TWRITE, 0), (TFSYNC, 1)]);

        let length = 4300;
        assert_eq!(call([WRITE_VECTOR, full, 0, length]), [0, length, 0, 0]);
        let events = WRITE_EVENTS.take();
        let (last, writes) = events.split_last().unwrap();
        assert_eq!(*last, (TFSYNC, 0));
        assert!(writes.len() > 2 && writes.iter().all(|&(kind, _)| kind == TWRITE));

        assert_eq!(call([PWRITE_VECTOR, full, 0, length]), [0, length, 0, 0]);
        let events = WRITE_EVENTS.take();
        let (last, writes) = events.split_last().unwrap();
        assert_eq!(*last, (TFSYNC, 0));
        assert!(writes.len() > 2 && writes.iter().all(|&(kind, _)| kind == TWRITE));
        assert_eq!(call([LSEEK | SEEK_CUR << 16, full, 0, 0]), [0, length, 0, 0]);

        FAIL_SYNC.set(true);
        assert_eq!(call([WRITE_VECTOR, full, 0, 20]), [EIO, 0, 0, 0]);
        assert_eq!(call([LSEEK | SEEK_CUR << 16, full, 0, 0]), [0, length, 0, 0]);
        assert_eq!(WRITE_EVENTS.take(), [(TWRITE, 0), (TFSYNC, 0)]);
        FAIL_SYNC.set(false);
        assert_eq!(call([FSYNC, full, 1, 0]), [0; 4]);
        assert_eq!(WRITE_EVENTS.take(), [(TFSYNC, 1)]);
        assert_eq!(call([FCNTL, full, F_SETFL, O_DSYNC]), [0; 4]);
        assert_eq!(call([WRITE | 2 << 16, full, 0, 0]), [0, 2, 0, 0]);
        assert_eq!(WRITE_EVENTS.take(), [(TWRITE, 0), (TFSYNC, 1)]);
        assert_eq!(call([FCNTL, full, F_SETFL, 0]), [0; 4]);
        assert_eq!(call([WRITE | 2 << 16, full, 0, 0]), [0, 2, 0, 0]);
        assert_eq!(WRITE_EVENTS.take(), [(TWRITE, 0)]);
    }

    #[test]
    fn directory_sync_pins_the_9p_handle_after_close() {
        use crate::{
            protocol::{CLOSE, IO_PIN, IO_PIN_FOR_SYNC, IO_PIN_SYNC, IO_UNPIN, OPEN_BEGIN, OPEN_CHUNK},
            server::Server, EBADF, ESPIPE, O_DIRECTORY, O_RDONLY,
        };
        use super::super::wire::TFSYNC;

        let storage = std::boxed::Box::leak(std::vec![0; 2 * 64 * 1024].into_boxed_slice());
        SERVER.replace(Session::with_capacity(BootExports::new(NoDisk, storage), 512, 96));
        let mut frame = [0; 512];
        let mut scratch = [0; 16];
        let mut mount = ArchiveMount::new(&mut frame, exchange).with_tmpfs();
        let mut server = Server::with_process_ops(NoDisk, |_, _| unreachable!(), |_, _, _| unreachable!(), &mut scratch)
            .with_archive(&mut mount);
        let mut call = |request| server.dispatch(1, request, |_| unreachable!(), |_| unreachable!());

        assert_eq!(call([OPEN_BEGIN | 4 << 16, O_RDONLY | O_DIRECTORY, 0, 0]), [0; 4]);
        let [0, fd, 0, 0] = call([OPEN_CHUNK | 4 << 16, 0, u32::from_le_bytes(*b"/tmp"), 0]) else {
            panic!("unable to open /tmp");
        };
        assert_eq!(call([IO_PIN, fd, 0, 0]), [ESPIPE, 0, 0, 0]);
        let [0, pin, _, 0] = call([IO_PIN, fd, IO_PIN_FOR_SYNC, 0]) else {
            panic!("unable to pin directory for synchronization");
        };
        assert_eq!(call([CLOSE, fd, 0, 0]), [0; 4]);
        assert_eq!(call([IO_PIN, fd, IO_PIN_FOR_SYNC, 0]), [EBADF, 0, 0, 0]);
        for data_only in [0, 1] {
            assert_eq!(call([IO_PIN_SYNC, pin, data_only, 0]), [0; 4]);
            assert_eq!(WRITE_EVENTS.take(), [(TFSYNC, data_only)]);
        }
        assert_eq!(call([IO_UNPIN, pin, 0, 0]), [0; 4]);
        assert_eq!(call([IO_PIN_SYNC, pin, 0, 0]), [EBADF, 0, 0, 0]);
    }

    #[test]
    fn sync_without_descriptors_flushes_the_boot_export() {
        use crate::{protocol::SYNC, server::Server};
        use super::super::wire::TFSYNC;

        let mut frame = [0; 512];
        let mut scratch = [0; 16];
        let mut mount = ArchiveMount::new(&mut frame, exchange);
        let mut server = Server::with_process_ops(NoDisk, |_, _| unreachable!(), |_, _, _| unreachable!(), &mut scratch)
            .with_archive(&mut mount)
            .with_active_write_times(|_| Ok(0));
        let mut call = || server.dispatch(1, [SYNC, 0, 0, 0], |_| unreachable!(), |_| unreachable!());
        assert_eq!(call(), [0; 4]);
        assert_eq!(WRITE_EVENTS.take(), [(TFSYNC, 0)]);
        FAIL_SYNC.set(true);
        assert_eq!(call(), [EIO, 0, 0, 0]);
        assert_eq!(WRITE_EVENTS.take(), [(TFSYNC, 0)]);
        FAIL_SYNC.set(false);
    }

    #[test]
    fn synchronized_reads_order_9p_requests_and_preserve_offset_on_error() {
        use crate::{
            protocol::{FCNTL, LSEEK, OPEN_BEGIN, OPEN_CHUNK, READ, READ_REGULAR, WRITE},
            server::Server, F_SETFL, O_CREAT, O_DSYNC, O_RSYNC, O_SYNC, SEEK_CUR, SEEK_SET,
        };
        use super::super::wire::TFSYNC;
        use dcpu32_os_abi::IO_BUFFER_MAX;

        let storage = std::boxed::Box::leak(std::vec![0; 2 * 64 * 1024].into_boxed_slice());
        SERVER.replace(Session::with_capacity(BootExports::new(NoDisk, storage), 512, 96));
        let mut frame = [0; 512];
        let mut scratch = [0; IO_BUFFER_MAX];
        let mut mount = ArchiveMount::new(&mut frame, exchange).with_tmpfs();
        let mut server = Server::with_process_ops(NoDisk, |_, _| unreachable!(), |_, _, _| unreachable!(), &mut scratch)
            .with_archive(&mut mount);
        let mut call = |request| server.dispatch(1, request, |_| unreachable!(), |_| unreachable!());
        let mut open_file = |name: u8, flags: u32| {
            assert_eq!(call([OPEN_BEGIN | 6 << 16, O_RDWR | O_CREAT | flags, 0o600, 0]), [0; 4]);
            let word = u32::from_le_bytes([b'/', name, 0, 0]);
            let reply = call([OPEN_CHUNK | 6 << 16, 0, u32::from_le_bytes(*b"/tmp"), word]);
            assert_eq!(reply[0], 0);
            assert_eq!(call([WRITE | 2 << 16, reply[1], 0x6261, 0]), [0, 2, 0, 0]);
            assert_eq!(call([LSEEK | SEEK_SET << 16, reply[1], 0, 0]), [0; 4]);
            reply[1]
        };
        let data = open_file(b'd', 0);
        let full = open_file(b'f', O_RSYNC | O_SYNC);
        WRITE_EVENTS.take();
        assert_eq!(call([FCNTL, data, F_SETFL, O_RSYNC | O_DSYNC]), [0; 4]);
        TRACE_SYNC_READ.set(true);

        assert_eq!(call([READ | 2 << 16, data, 0, 0]), [0, READ_REGULAR | 2, 0x6261, 0]);
        assert_eq!(WRITE_EVENTS.take(), [(TFSYNC, 1), (TREAD, 0)]);
        assert_eq!(call([READ | 2 << 16, full, 0, 0]), [0, READ_REGULAR | 2, 0x6261, 0]);
        assert_eq!(WRITE_EVENTS.take(), [(TFSYNC, 0), (TREAD, 0), (TFSYNC, 0)]);

        assert_eq!(call([LSEEK | SEEK_SET << 16, full, 0, 0]), [0; 4]);
        FAIL_SYNC.set(true);
        assert_eq!(call([READ | 2 << 16, full, 0, 0]), [EIO, 0, 0, 0]);
        assert_eq!(WRITE_EVENTS.take(), [(TFSYNC, 0)]);
        FAIL_SYNC.set(false);
        FAIL_AFTER_READ.set(true);
        assert_eq!(call([READ | 2 << 16, full, 0, 0]), [EIO, 0, 0, 0]);
        assert_eq!(WRITE_EVENTS.take(), [(TFSYNC, 0), (TREAD, 0), (TFSYNC, 0)]);
        assert_eq!(call([LSEEK | SEEK_CUR << 16, full, 0, 0]), [0; 4]);
        FAIL_AFTER_READ.set(false);
        TRACE_SYNC_READ.set(false);
    }

    #[test]
    fn msync_checks_the_range_and_propagates_sync_failure_after_close() {
        use crate::{
            protocol::{CLOSE, MAP_SHARED_FILE, MSYNC, OPEN_BEGIN, OPEN_CHUNK, WRITE},
            server::Server, ENOMEM, O_CREAT,
        };
        use dcpu32_os_abi::vm::{
            SharedMapRequest, MAP_FIXED, MS_ASYNC, MS_INVALIDATE, MS_SYNC, PAGE_SIZE, PROT_READ, START,
        };
        use super::super::wire::{TFSYNC, TSETATTR, TWRITE};

        let storage = std::boxed::Box::leak(std::vec![0; 64 * 1024].into_boxed_slice());
        SERVER.replace(Session::with_capacity(BootExports::new(NoDisk, storage), 512, 96));
        MOCK_PAGES.set(true);
        let mut frame = [0; 512];
        let mut scratch = [0; 32];
        let mut mount = ArchiveMount::new(&mut frame, exchange).with_tmpfs();
        let mut server = Server::with_process_ops(NoDisk, |_, _| unreachable!(), |_, _, _| unreachable!(), &mut scratch)
            .with_archive(&mut mount)
            .with_input_copy(|_, bytes| {
                let (address, flags) = if INVALID_FIXED_MAPPING.get() {
                    (START - PAGE_SIZE, MAP_FIXED)
                } else {
                    (0, 0)
                };
                bytes.copy_from_slice(&SharedMapRequest {
                    address, length: PAGE_SIZE, protection: PROT_READ, flags, offset: 0,
                }.to_bytes());
                Ok(())
            })
            .with_borrow_shared(|caller, owner, mapping, writable| {
                assert_eq!((caller, owner, mapping.lease, mapping.bytes), (1, dcpu32_os_abi::ARCHIVE_PID, 1, 1));
                assert!(writable);
                Ok(START)
            })
            .with_shared_leases(|caller, address, length, _| {
                assert_eq!((caller, address), (1, START));
                if length == PAGE_SIZE { Ok((1, PENDING_TIMES.get())) } else { Err(ENOMEM) }
            })
            .with_write_times_ack(|bits| {
                assert_eq!(bits, 1);
                PENDING_TIMES.set(PENDING_TIMES.get() & !bits);
                Ok(())
            })
            .with_released_write_times(|bits| Ok(PENDING_TIMES.get() & bits))
            .with_active_write_times(|_| Ok(PENDING_TIMES.get()))
            .with_poll_clock(|| Ok(RETRY_CLOCK.get()));
        let mut call = |request| server.dispatch(1, request, |_| unreachable!(), |_| unreachable!());
        assert_eq!(call([OPEN_BEGIN | 6 << 16, O_RDWR | O_CREAT, 0o600, 0]), [0; 4]);
        let [status, fd, _, _] = call([OPEN_CHUNK | 6 << 16, 0, u32::from_le_bytes(*b"/tmp"),
            u32::from_le_bytes(*b"/m\0\0")]);
        assert_eq!(status, 0);
        assert_eq!(WRITE_EVENTS.take(), [(TSETATTR, 0)]);
        assert_eq!(call([WRITE | 1 << 16, fd, 7, 0]), [0, 1, 0, 0]);
        assert_eq!(WRITE_EVENTS.take(), [(TWRITE, 0)]);
        INVALID_FIXED_MAPPING.set(true);
        assert_eq!(call([MAP_SHARED_FILE, fd, 0, SharedMapRequest::BYTES as u32]), [crate::EINVAL, 0, 0, 0]);
        INVALID_FIXED_MAPPING.set(false);
        assert_eq!(call([MAP_SHARED_FILE, fd, 0, SharedMapRequest::BYTES as u32]), [0, START, 0, 0]);
        assert_eq!(call([CLOSE, fd, 0, 0]), [0; 4]);

        FAIL_SYNC.set(true);
        assert_eq!(call([MSYNC, START, PAGE_SIZE + 1, MS_SYNC]), [ENOMEM, 0, 0, 0]);
        assert_eq!(call([MSYNC, START, PAGE_SIZE, MS_ASYNC | MS_INVALIDATE]), [0; 4]);
        assert!(WRITE_EVENTS.with_borrow(|events| events.is_empty()));
        assert_eq!(call([MSYNC, START, PAGE_SIZE, MS_SYNC]), [EIO, 0, 0, 0]);
        assert_eq!(WRITE_EVENTS.take(), [(TFSYNC, 1)]);
        FAIL_SYNC.set(false);
        assert_eq!(call([MSYNC, START, PAGE_SIZE, MS_SYNC]), [0; 4]);
        assert_eq!(WRITE_EVENTS.take(), [(TFSYNC, 1)]);

        PENDING_TIMES.set(1);
        FAIL_TIMES.set(true);
        assert_eq!(call([MSYNC, START, PAGE_SIZE, MS_ASYNC]), [EIO, 0, 0, 0]);
        assert_eq!(PENDING_TIMES.get(), 1);
        assert_eq!(WRITE_EVENTS.take(), [(TSETATTR, 0)]);
        FAIL_TIMES.set(false);
        FAIL_SYNC.set(true);
        assert_eq!(call([MSYNC, START, PAGE_SIZE, MS_SYNC]), [EIO, 0, 0, 0]);
        assert_eq!(PENDING_TIMES.get(), 0);
        assert_eq!(WRITE_EVENTS.take(), [(TSETATTR, 0), (TFSYNC, 1)]);

        PENDING_TIMES.set(1);
        FAIL_TIMES.set(true);
        server.release_file_mappings(1);
        assert_eq!(WRITE_EVENTS.take(), [(TSETATTR, 0)]);
        assert_eq!(server.io_deadline(), Some(10_000));
        assert_eq!(PENDING_TIMES.get(), 1);
        server.retry_file_mapping_releases();
        assert!(WRITE_EVENTS.with_borrow(|events| events.is_empty()));
        RETRY_CLOCK.set(10_000);
        FAIL_TIMES.set(false);
        server.retry_file_mapping_releases();
        assert_eq!(WRITE_EVENTS.take(), [(TSETATTR, 0)]);
        assert_eq!(server.io_deadline(), None);
        assert_eq!(PENDING_TIMES.get(), 0);

        let map_again = |server: &mut Server<'_, NoDisk>| {
            let mut call = |request| server.dispatch(1, request, |_| unreachable!(), |_| unreachable!());
            assert_eq!(call([OPEN_BEGIN | 6 << 16, O_RDWR, 0, 0]), [0; 4]);
            let [status, fd, _, _] = call([OPEN_CHUNK | 6 << 16, 0, u32::from_le_bytes(*b"/tmp"),
                u32::from_le_bytes(*b"/m\0\0")]);
            assert_eq!(status, 0);
            assert_eq!(call([MAP_SHARED_FILE, fd, 0, SharedMapRequest::BYTES as u32]), [0, START, 0, 0]);
            assert_eq!(call([CLOSE, fd, 0, 0]), [0; 4]);
        };
        map_again(&mut server);
        PENDING_TIMES.set(1);
        FAIL_TIMES.set(true);
        server.release_file_mappings(1);
        assert_eq!(server.io_deadline(), Some(20_000));
        assert_eq!(WRITE_EVENTS.take(), [(TSETATTR, 0)]);
        map_again(&mut server);
        assert_eq!(server.io_deadline(), Some(110_000));
        assert!(server.is_mapping_write_deadline(server.io_deadline()));
        RETRY_CLOCK.set(20_000);
        server.retry_file_mapping_releases();
        server.schedule_mapping_write_batch();
        assert_eq!(server.io_deadline(), Some(110_000));
        assert!(WRITE_EVENTS.with_borrow(|events| events.is_empty()));
        RETRY_CLOCK.set(110_000);
        server.flush_active_mapping_writes();
        assert_eq!(PENDING_TIMES.get(), 1);
        assert_eq!(WRITE_EVENTS.take(), [(TSETATTR, 0)]);
        assert_eq!(server.io_deadline(), Some(210_000));
        RETRY_CLOCK.set(210_000);
        FAIL_TIMES.set(false);
        server.flush_active_mapping_writes();
        assert_eq!(WRITE_EVENTS.take(), [(TSETATTR, 0)]);
        assert_eq!(PENDING_TIMES.get(), 0);
        assert_eq!(server.io_deadline(), None);
        server.release_file_mappings(1);
        assert!(WRITE_EVENTS.with_borrow(|events| events.is_empty()));
    }

    #[test]
    fn readdir_returns_completed_entries_before_a_later_page_error() {
        let mut frame = [0; 512];
        let mut mount = ArchiveMount::new(&mut frame, exchange).with_tmpfs();
        let name = b"directory";
        mount.create_at(TmpNode::ROOT, name, FileAccess::root(0o755), true, &|| TmpPins::EMPTY).unwrap();
        let anchor = mount.fids(TmpNode::ROOT).unwrap().anchor;
        // Both dot entries fit separately, but the child's name needs a larger page.
        NEXT_IOUNIT.set(Some(26));
        let file = mount.open_clone(anchor, true).unwrap();
        let mut out = [0; 3 * DIRENT_BYTES];
        let (bytes, cookie, end) = mount.list_open(file, 0, &mut out, &[]).unwrap();
        assert_eq!((bytes, end), (2 * DIRENT_BYTES, false));
        assert!(out[16..].starts_with(b".\0"));
        assert!(out[DIRENT_BYTES + 16..].starts_with(b"..\0"));
        assert_eq!(mount.list_open(file, cookie, &mut out, &[]), Err(EOVERFLOW));
        mount.client.clunk(file.fid).unwrap();
        let file = mount.open_clone(anchor, true).unwrap();
        let (bytes, _, end) = mount.list_open(file, cookie, &mut out, &[]).unwrap();
        assert_eq!((bytes, end), (DIRENT_BYTES, true));
        assert!(out[16..].starts_with(b"directory\0"));
    }

    #[test]
    fn walks_and_directory_paths_survive_qid_version_changes() {
        let mut frame = [0; 512];
        let mut mount = ArchiveMount::new(&mut frame, exchange).with_tmpfs();
        let root = TmpNode::ROOT;
        let dir = mount.create_at(root, b"child", FileAccess::root(0o755), true, &|| TmpPins::EMPTY).unwrap();
        // Keep the original fids but make their saved revisions differ from
        // the current revisions returned by walk and readdir.
        let tmp = mount.tmp.as_mut().unwrap();
        for node in [root, dir] {
            tmp.entry(node).as_mut().unwrap().qid.version = 42;
        }
        assert_eq!(mount.walk_child(root, b"child"), Ok(dir));
        assert_eq!(mount.walk_child(dir, b".."), Ok(root));
        let mut path = [0; PATH_MAX];
        assert_eq!(mount.directory_path(dir, b"tmp", &mut path).unwrap(), b"tmp/child");
    }

    #[test]
    fn directory_path_resumes_with_opaque_cookies() {
        use super::super::wire::{HEADER, TREADDIR};
        std::thread_local! {
            static LOOP_REQUESTS: Cell<Option<u8>> = const { Cell::new(None) };
        }
        fn descending(frame: &mut [u8], size: usize) -> Result<usize, u32> {
            if frame[4] != TREADDIR {
                return exchange(frame, size);
            }
            // Translate the server's ordinal cookies in both directions. Zero
            // still starts the scan. Each reply fits exactly one whole entry.
            let offset = HEADER + 4;
            let cookie = u64::from_le_bytes(frame[offset..offset + 8].try_into().unwrap());
            let mut ordinal = cookie.wrapping_neg();
            if let Some(requests) = LOOP_REQUESTS.get() {
                assert!(requests < 8, "directory scan failed to detect a cookie cycle");
                LOOP_REQUESTS.set(Some(requests + 1));
                // Repeat the first two pages, so the child is never reached.
                ordinal %= 2;
            }
            frame[offset..offset + 8].copy_from_slice(&ordinal.to_le_bytes());
            frame[offset + 8..size].copy_from_slice(&32u32.to_le_bytes());
            let count = exchange(frame, size)?;
            if frame[4] == TREADDIR + 1 && count > HEADER + 4 {
                let position = HEADER + 4 + Qid::SIZE;
                let next = u64::from_le_bytes(frame[position..position + 8].try_into().unwrap());
                frame[position..position + 8].copy_from_slice(&next.wrapping_neg().to_le_bytes());
            }
            Ok(count)
        }
        let mut frame = [0; 512];
        let mut mount = ArchiveMount::new(&mut frame, descending).with_tmpfs();
        let dir = mount.create_at(TmpNode::ROOT, b"child", FileAccess::root(0o755), true, &|| TmpPins::EMPTY).unwrap();
        let mut path = [0; PATH_MAX];
        assert_eq!(mount.directory_path(dir, b"tmp", &mut path).unwrap(), b"tmp/child");
        mount.tmp.as_mut().unwrap().forget_namespace();
        LOOP_REQUESTS.set(Some(0));
        assert_eq!(mount.directory_path(dir, b"tmp", &mut path), Err(EPROTO));

        let anchor = mount.fids(TmpNode::ROOT).unwrap().anchor;
        let file = mount.open_clone(anchor, true).unwrap();
        let hidden = [b".".as_slice(), b"..".as_slice()];
        let mut output = [0; 2 * DIRENT_BYTES];
        LOOP_REQUESTS.set(Some(0));
        assert_eq!(mount.list_open(file, 0, &mut output, &hidden), Err(EPROTO));
        LOOP_REQUESTS.set(None);
        let (bytes, _, end) = mount.list_open(file, 0, &mut output, &hidden).unwrap();
        assert_eq!((bytes, end), (DIRENT_BYTES, true));
        assert!(output[16..].starts_with(b"child\0"));
    }

    #[test]
    fn names_follow_rename_and_require_live_attributes_on_each_request() {
        let mut frame = [0; 512];
        let mut mount = ArchiveMount::new(&mut frame, exchange).with_tmpfs();
        let dir = mount.create_at(TmpNode::ROOT, b"old", FileAccess::root(0o755), true, &|| TmpPins::EMPTY).unwrap();
        mount.begin_request();
        assert_eq!(mount.find(b"old"), Ok(dir));
        assert_eq!(mount.stat(dir).unwrap().st_mode & 0o777, 0o755);
        mount.chmod(dir, 0o700).unwrap();
        assert_eq!(mount.stat(dir).unwrap().st_mode & 0o777, 0o700);
        mount.begin_request();
        mount.rename_at((TmpNode::ROOT, b"old"), (TmpNode::ROOT, b"new")).unwrap();
        assert_eq!(mount.find(b"old"), Err(ENOENT));
        assert_eq!(mount.find(b"new"), Ok(dir));
        let mut path = [0; PATH_MAX];
        assert_eq!(mount.directory_path(dir, b"tmp", &mut path).unwrap(), b"tmp/new");

        mount.begin_request();
        DEAD.set(true);
        assert_eq!(mount.find(b"new"), Err(ESRCH));
        assert_eq!(mount.directory_path(dir, b"tmp", &mut path), Err(ESRCH));
    }
}
