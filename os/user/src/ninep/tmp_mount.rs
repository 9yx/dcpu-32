//! Mount the mutable export through the POSIX inode-storage port.
use super::{wire::EPROTO, ArchiveMount, Fid, Opened, Qid, SetAttributes};
use crate::{
    credentials::FileAccess,
    dirent::DIRENT_BYTES,
    filesystem::TemporaryPort,
    stat::Stat,
    tmpfs::{TmpNode, FILES, NODES},
    AT_REMOVEDIR, EBADF, EINVAL, EIO, ENAMETOOLONG, ENOENT, ENOSPC, EOVERFLOW,
    O_DIRECTORY, O_EXCL, O_RDONLY, O_RDWR, PATH_MAX,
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

pub(super) struct TmpMount {
    root: Option<InodeFids>,
    inodes: [Option<InodeFids>; NODES],
}

impl TmpMount {
    pub(super) const fn new() -> Self {
        Self { root: None, inodes: [None; NODES] }
    }

    fn entry(&mut self, node: TmpNode) -> &mut Option<InodeFids> {
        if node == TmpNode::ROOT { &mut self.root } else { &mut self.inodes[node.0] }
    }

    fn range(directory: bool) -> core::ops::Range<usize> {
        if directory { FILES..NODES } else { 0..FILES }
    }
}

impl ArchiveMount<'_> {
    fn tmp_root(&mut self) -> Result<InodeFids, u32> {
        if let Some(root) = self.tmp.as_ref().ok_or(EIO)?.root {
            return Ok(root);
        }
        // The archive and mutable tree share one negotiation and fid space.
        self.root()?;
        let (anchor, qid) = self.client.attach(0, b"root", b"tmp")?;
        if qid.kind & QTDIR == 0 || qid.path & TMP_QID == 0 {
            let _ = self.client.clunk(anchor);
            return Err(EPROTO);
        }
        let root = InodeFids { anchor, qid, io: None };
        self.tmp.as_mut().ok_or(EIO)?.root = Some(root);
        Ok(root)
    }

    fn fids(&mut self, node: TmpNode) -> Result<InodeFids, u32> {
        if node == TmpNode::ROOT {
            self.tmp_root()
        } else {
            self.tmp.as_mut().ok_or(EIO)?.entry(node).ok_or(EBADF)
        }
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

    fn resolve_parent<T>(
        &mut self, path: &[u8], use_fid: impl FnOnce(&mut Self, Fid, &[u8]) -> Result<T, u32>,
    ) -> Result<T, u32> {
        let root = self.tmp_root()?.anchor;
        let Some(split) = path.iter().rposition(|&byte| byte == b'/') else {
            return use_fid(self, root, path);
        };
        let (parent, _) = self.walk_from(root, &path[..split])?;
        let result = use_fid(self, parent, &path[split + 1..]);
        let _ = self.client.clunk(parent);
        result
    }

    fn free_tmp_slot(&mut self, directory: bool) -> Option<TmpNode> {
        let fids = &self.tmp.as_ref()?.inodes;
        TmpMount::range(directory).find(|&index| fids[index].is_none()).map(TmpNode)
    }

    fn reserve_tmp(&mut self, directory: bool, live: &dyn Fn() -> u32) -> Result<TmpNode, u32> {
        if let Some(slot) = self.free_tmp_slot(directory) {
            return Ok(slot);
        }
        let pinned = live();
        for slot in TmpMount::range(directory).map(TmpNode).filter(|slot| slot.pin() & pinned == 0) {
            let entry = self.fids(slot)?;
            if self.client.getattr(entry.anchor, DEVICE)?.1.st_nlink == 0 {
                if let Some(io) = entry.io {
                    self.client.clunk(io.fid)?;
                }
                self.client.clunk(entry.anchor)?;
                *self.tmp.as_mut().ok_or(EIO)?.entry(slot) = None;
                return Ok(slot);
            }
        }
        Err(ENOSPC)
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
                    size: None,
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

    fn child_name(&mut self, parent: Opened, child: Qid, output: &mut [u8]) -> Result<usize, u32> {
        let mut cursor = 0;
        loop {
            let mut page = self.client.read_directory(parent, cursor, usize::MAX)?;
            let before = cursor;
            while let Some(entry) = page.next_entry()? {
                if entry.next <= cursor {
                    return Err(EPROTO);
                }
                cursor = entry.next;
                if entry.qid == child && !matches!(entry.name, b"." | b"..") {
                    if entry.name.is_empty() || entry.name.contains(&b'/') || entry.name.contains(&0) {
                        return Err(EPROTO);
                    }
                    output.get_mut(..entry.name.len()).ok_or(ENAMETOOLONG)?.copy_from_slice(entry.name);
                    return Ok(entry.name.len());
                }
            }
            if before == cursor {
                return Err(ENOENT);
            }
        }
    }
}

impl TemporaryPort for ArchiveMount<'_> {
    fn find(&mut self, path: &[u8]) -> Result<TmpNode, u32> {
        let root = self.tmp_root()?.anchor;
        let (anchor, qid) = self.walk_from(root, path)?;
        let result = (|| {
            let qid = qid.filter(|qid| qid.path & TMP_QID != 0).ok_or(EPROTO)?;
            self.tmp.as_ref().ok_or(EIO)?.inodes.iter()
                .position(|entry| entry.is_some_and(|entry| entry.qid == qid))
                .map(TmpNode).ok_or(EPROTO)
        })();
        let _ = self.client.clunk(anchor);
        result
    }

    fn create(
        &mut self, path: &[u8], access: FileAccess, directory: bool, live: &dyn Fn() -> u32,
    ) -> Result<TmpNode, u32> {
        let slot = self.reserve_tmp(directory, live)?;
        self.resolve_parent(path, |mount, parent, name| {
            let io = if directory {
                mount.client.mkdir(parent, name, access.mode, access.gid)?;
                None
            } else {
                let (fid, _) = mount.walk_from(parent, b"")?;
                match mount.client.create(fid, name, O_RDWR | O_EXCL, access.mode, access.gid) {
                    Ok(file) => Some(file),
                    Err(errno) => {
                        let _ = mount.client.clunk(fid);
                        return Err(errno);
                    }
                }
            };
            mount.publish(slot, parent, name, access, io)
        })
    }

    fn symlink(
        &mut self, path: &[u8], target: &[u8], access: FileAccess, live: &dyn Fn() -> u32,
    ) -> Result<(), u32> {
        let slot = self.reserve_tmp(false, live)?;
        self.resolve_parent(path, |mount, parent, name| {
            mount.client.symlink(parent, name, target, access.gid)?;
            mount.publish(slot, parent, name, access, None).map(|_| ())
        })
    }

    fn unlink(&mut self, path: &[u8], directory: bool) -> Result<(), u32> {
        self.resolve_parent(path, |mount, parent, name| {
            mount.client.unlink(parent, name, if directory { AT_REMOVEDIR } else { 0 })
        })
    }

    fn link(&mut self, target: TmpNode, path: &[u8]) -> Result<(), u32> {
        let target = self.fids(target)?.anchor;
        self.resolve_parent(path, |mount, parent, name| mount.client.link(parent, target, name))
    }

    fn rename(&mut self, old: &[u8], new: &[u8], _max_path: usize) -> Result<(), u32> {
        self.resolve_parent(old, |mount, old, from| {
            mount.resolve_parent(new, |mount, new, to| mount.client.rename_at(old, from, new, to))
        })
    }

    fn stat(&mut self, node: TmpNode) -> Result<Stat, u32> {
        let anchor = self.fids(node)?.anchor;
        let (_, mut stat) = self.client.getattr(anchor, DEVICE)?;
        stat.st_ino &= !TMP_QID;
        Ok(stat)
    }

    fn is_symlink(&mut self, node: TmpNode) -> bool {
        self.fids(node).is_ok_and(|fids| fids.qid.kind & QTSYMLINK != 0)
    }

    fn read_link(&mut self, node: TmpNode, output: &mut [u8]) -> Result<usize, u32> {
        let mut target = [0; PATH_MAX - 1];
        let anchor = self.fids(node)?.anchor;
        let count = self.client.read_link(anchor, &mut target)?.min(output.len());
        output[..count].copy_from_slice(&target[..count]);
        Ok(count)
    }

    fn chmod(&mut self, node: TmpNode, mode: u32) -> Result<(), u32> {
        let anchor = self.fids(node)?.anchor;
        self.client.setattr(anchor, SetAttributes { mode: Some(mode), ..SetAttributes::default() })
    }

    fn chown(&mut self, node: TmpNode, uid: u32, gid: u32) -> Result<(), u32> {
        let anchor = self.fids(node)?.anchor;
        self.client.setattr(anchor, SetAttributes { uid: Some(uid), gid: Some(gid), ..SetAttributes::default() })
    }

    fn resize(&mut self, node: TmpNode, length: u64) -> Result<(), u32> {
        let anchor = self.fids(node)?.anchor;
        self.client.setattr(anchor, SetAttributes { size: Some(length), ..SetAttributes::default() })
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
        let mut written = 0;
        while written < input.len() {
            let position = start.checked_add(written as u64).ok_or(EOVERFLOW)?;
            match self.client.write(file, position, &input[written..]) {
                Ok(0) => break,
                Ok(count) => written += count,
                Err(_) if written != 0 => break,
                Err(errno) => return Err(errno),
            }
        }
        Ok((written, start + written as u64))
    }

    fn directory_path<'b>(
        &mut self, node: TmpNode, mount: &[u8], output: &'b mut [u8],
    ) -> Result<&'b [u8], u32> {
        let root = self.tmp_root()?.qid;
        let entry = self.fids(node)?;
        let mut anchor = entry.anchor;
        let mut child = entry.qid;
        let mut start = output.len();
        let result = (|| {
            for _ in 0..=NODES {
                if child == root {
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
        result.map(|start| &output[start..])
    }

    fn read_dir(&mut self, node: TmpNode, cursor: u64, output: &mut [u8], parent: u64) -> Result<(usize, u64), u32> {
        let file = self.io(node)?;
        let (count, next, _) = self.list_open(file, cursor, output, None)?;
        for entry in output[..count].chunks_exact_mut(DIRENT_BYTES) {
            let inode = u64::from_le_bytes(entry[..8].try_into().unwrap()) & !TMP_QID;
            let inode = if node == TmpNode::ROOT && entry[16..].starts_with(b"..\0") { parent } else { inode };
            entry[..8].copy_from_slice(&inode.to_le_bytes());
        }
        Ok((count, next))
    }
}
