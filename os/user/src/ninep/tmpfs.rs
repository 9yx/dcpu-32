//! Writable export of the same inode store used by the local POSIX tmpfs.

use crate::tmpfs::TmpPins;
use super::{
    wire::{ACCESS_MODE, OPEN_LARGEFILE, OPEN_READ_ONLY, OPEN_READ_WRITE, OPEN_WRITE_ONLY},
    Create, DirectoryEntry, Qid, SetAttributes, StatFs, Tree,
};
use crate::{
    credentials::{AccessSubject, FileAccess, EXECUTE, READ, WRITE},
    dirent::{DT_DIR, DT_LNK, DT_REG},
    stat::{Stat, TimeUpdate, Timespec, S_IFBLK, S_IFCHR, S_IFDIR, S_IFIFO, S_IFLNK, S_IFMT, S_IFREG, S_IFSOCK, S_ISGID},
    tmpfs::{TmpFs, TmpNode},
    EACCES, EBADF, EEXIST, EINVAL, EISDIR, ELOOP, ENOENT, ENOTDIR, ENXIO, EOVERFLOW, EPERM,
    O_APPEND, O_CLOEXEC, O_CREAT, O_DIRECTORY, O_EXCL, O_NOFOLLOW, O_NONBLOCK, O_TRUNC,
};

/// The endpoint owner supplies the authenticated identity before any attach.
/// A wire request cannot acquire the rights of another user.
pub struct TmpExport<'a> {
    fs: TmpFs<'a>,
    subject: AccessSubject<'a>,
    uid: u32,
    gid: u32,
    references: [u16; crate::tmpfs::NODES],
}

#[derive(Clone, Copy)]
pub struct ExportNode(TmpNode);

impl<'a> TmpExport<'a> {
    pub const fn new(ram: &'a mut [u8], uid: u32, gid: u32, groups: &'a [u32]) -> Self {
        Self {
            fs: TmpFs::new(ram),
            subject: AccessSubject::new(uid, gid, groups),
            uid,
            gid,
            references: [0; crate::tmpfs::NODES],
        }
    }

    pub(super) const fn set_clock(&mut self, clock: fn() -> Result<Timespec, u32>) {
        self.fs.set_clock(clock);
    }

    pub const fn with_clock(mut self, clock: fn() -> Result<Timespec, u32>) -> Self {
        self.fs.set_clock(clock);
        self
    }

    pub(super) fn install_shared_ram(&mut self, ram: crate::SharedTmpRam) -> Result<(), u32> {
        self.fs.install_shared_ram(ram)
    }

    fn directory(&self, node: TmpNode) -> Result<FileAccess, u32> {
        if !node.is_directory() {
            return Err(ENOTDIR);
        }
        let access = self.fs.access(node);
        self.subject.permits(access, EXECUTE)?;
        Ok(access)
    }

    fn creation_access(
        &self, parent: FileAccess, mode: u32, directory: bool, gid: u32,
    ) -> Result<FileAccess, u32> {
        let gid = if gid == u32::MAX { self.gid } else { gid };
        if !self.subject.privileged() && !self.subject.in_group(gid) {
            return Err(EPERM);
        }
        let inherit_group = parent.mode & S_ISGID != 0;
        let mut access = FileAccess {
            mode: mode & if directory { 0o1777 } else { 0o777 },
            uid: self.uid,
            gid: if inherit_group { parent.gid } else { gid },
        };
        let may_set_group = self.subject.privileged() || self.subject.in_group(access.gid);
        if directory && (inherit_group || (mode & S_ISGID != 0 && may_set_group)) {
            access.mode |= S_ISGID;
        }
        Ok(access)
    }

    fn create_special(
        &mut self, parent: TmpNode, name: &[u8], mode: u32, gid: u32, kind: u32, device: u32,
    ) -> Result<ExportNode, u32> {
        let parent_access = self.directory(parent)?;
        self.subject.permits_entry_change(parent_access, None)?;
        let access = self.creation_access(parent_access, mode, false, gid)?;
        self.fs.create_special_at(parent, name, access, kind, device, || Self::live(&self.references))
            .map(ExportNode)
    }

    fn rights(flags: u32) -> Result<u32, u32> {
        const SUPPORTED: u32 = ACCESS_MODE | OPEN_LARGEFILE | O_APPEND | O_CLOEXEC | O_DIRECTORY
            | O_NOFOLLOW | O_NONBLOCK | O_TRUNC;
        if flags & !SUPPORTED != 0 {
            return Err(EINVAL);
        }
        match flags & ACCESS_MODE {
            OPEN_READ_ONLY if flags & O_TRUNC == 0 => Ok(READ),
            OPEN_WRITE_ONLY => Ok(WRITE),
            OPEN_READ_WRITE => Ok(READ | WRITE),
            _ => Err(EINVAL),
        }
    }

    fn store(&mut self, node: TmpNode, offset: u64, input: &[u8], append: bool) -> Result<usize, u32> {
        if node.is_directory() {
            return Err(EISDIR);
        }
        self.fs.write(node, offset, input, append).map(|(count, _)| count)
    }

    fn live(references: &[u16]) -> TmpPins {
        let mut pins = TmpPins::EMPTY;
        for (index, &count) in references.iter().enumerate() {
            if count != 0 {
                pins.insert(TmpNode(index));
            }
        }
        pins
    }
}

impl Tree for TmpExport<'_> {
    type Node = ExportNode;

    fn attach(&mut self, _user: &[u8], uid: u32, export: &[u8]) -> Result<ExportNode, u32> {
        if uid != self.uid {
            return Err(EACCES);
        }
        if export.is_empty() {
            return Ok(ExportNode(TmpNode::ROOT));
        }
        TmpNode::for_export(export).map(ExportNode).ok_or(ENOENT)
    }

    fn walk(&mut self, ExportNode(parent): ExportNode, name: &[u8]) -> Result<ExportNode, u32> {
        self.directory(parent)?;
        self.fs.walk(parent, name).map(ExportNode)
    }

    fn qid(&self, ExportNode(node): ExportNode) -> Qid {
        let info = self.fs.stat(node);
        let kind = match info.st_mode & S_IFMT {
            S_IFDIR => DT_DIR,
            S_IFLNK => DT_LNK,
            _ => DT_REG,
        };
        Qid::from_dirent(kind, info.st_ino)
    }

    fn sync(&mut self, _node: ExportNode, _data_only: bool) -> Result<(), u32> {
        Ok(())
    }

    fn allocate(&mut self, ExportNode(node): ExportNode, range: core::ops::Range<u64>) -> Result<(), u32> {
        self.fs.allocate(node, range.end)
    }

    fn supports_allocation(&self, _: ExportNode) -> bool {
        true
    }

    fn birth_time(&self, ExportNode(node): ExportNode) -> Option<Timespec> {
        self.fs.birth_time(node)
    }

    fn stat(&self, ExportNode(node): ExportNode) -> Stat {
        self.fs.stat(node)
    }

    fn stat_fs(&mut self, _: ExportNode) -> Result<StatFs, u32> {
        const TMPFS_MAGIC: u32 = 0x0102_1994;
        let stats = self.fs.statvfs(Self::live(&self.references));
        Ok(StatFs::from_posix(TMPFS_MAGIC, stats))
    }

    fn shared_extent(&mut self, ExportNode(node): ExportNode, _: bool, _: bool) -> Result<crate::SharedExtent, u32> {
        self.fs.shared_extent(node)
    }

    fn read_link(&mut self, ExportNode(node): ExportNode, output: &mut [u8]) -> Result<usize, u32> {
        if self.fs.is_symlink(node) && self.fs.stat(node).st_size as u64 > output.len() as u64 {
            return Err(EOVERFLOW);
        }
        self.fs.read_link(node, output)
    }

    fn open(&mut self, ExportNode(node): ExportNode, flags: u32) -> Result<(), u32> {
        let rights = Self::rights(flags)?;
        if self.fs.is_symlink(node) {
            return Err(ELOOP);
        }
        if node.is_directory() && rights & WRITE != 0 {
            return Err(EISDIR);
        }
        if !node.is_directory() && flags & O_DIRECTORY != 0 {
            return Err(ENOTDIR);
        }
        self.subject.permits(self.fs.access(node), rights)?;
        if matches!(self.fs.access(node).mode & S_IFMT, S_IFSOCK | S_IFIFO | S_IFCHR | S_IFBLK) {
            return Err(ENXIO);
        }
        if flags & O_TRUNC != 0 {
            self.fs.truncate_on_open(node)?;
        }
        Ok(())
    }

    fn create(&mut self, ExportNode(parent): ExportNode, request: Create<'_>) -> Result<ExportNode, u32> {
        let directory = request.flags.is_none();
        let parent_access = self.directory(parent)?;
        let expected_type = if directory { S_IFDIR } else { S_IFREG };
        let file_type = request.mode & S_IFMT;
        if file_type != 0 && file_type != expected_type {
            return Err(EINVAL);
        }
        let access = self.creation_access(parent_access, request.mode, directory, request.gid)?;
        let flags = request.flags.unwrap_or(0);
        if !directory {
            Self::rights(flags & !(O_CREAT | O_EXCL))?;
            if flags & O_DIRECTORY != 0 {
                return Err(EINVAL);
            }
        }
        match self.fs.walk(parent, request.name) {
            Ok(_) if directory || flags & O_EXCL != 0 => return Err(EEXIST),
            Ok(node) if node.is_directory() => return Err(EISDIR),
            Ok(node) => {
                self.open(ExportNode(node), flags & !(O_CREAT | O_EXCL))?;
                return Ok(ExportNode(node));
            }
            Err(ENOENT) => (),
            Err(errno) => return Err(errno),
        }
        self.subject.permits_entry_change(parent_access, None)?;
        self.fs.create_at(parent, request.name, access, directory, || Self::live(&self.references))
            .map(ExportNode)
    }

    fn mknod_socket(
        &mut self, ExportNode(parent): ExportNode, name: &[u8], mode: u32, gid: u32,
    ) -> Result<ExportNode, u32> {
        self.create_special(parent, name, mode, gid, S_IFSOCK, 0)
    }

    fn mknod_device(
        &mut self, ExportNode(parent): ExportNode, name: &[u8], mode: u32, gid: u32, device: u32,
    ) -> Result<ExportNode, u32> {
        if !self.subject.privileged() {
            return Err(EPERM);
        }
        let kind = mode & S_IFMT;
        if !matches!(kind, S_IFBLK | S_IFCHR) {
            return Err(EINVAL);
        }
        self.create_special(parent, name, mode, gid, kind, device)
    }

    fn mknod_fifo(
        &mut self, ExportNode(parent): ExportNode, name: &[u8], mode: u32, gid: u32,
    ) -> Result<ExportNode, u32> {
        self.create_special(parent, name, mode, gid, S_IFIFO, 0)
    }

    fn symlink(
        &mut self, ExportNode(parent): ExportNode, name: &[u8], target: &[u8], gid: u32,
    ) -> Result<ExportNode, u32> {
        let access = self.directory(parent)?;
        self.subject.permits_entry_change(access, None)?;
        let link_access = self.creation_access(access, 0o777, false, gid)?;
        self.fs.symlink_at(parent, name, target, link_access, || Self::live(&self.references))
            .map(ExportNode)
    }

    fn link(&mut self, ExportNode(parent): ExportNode, ExportNode(node): ExportNode, name: &[u8]) -> Result<(), u32> {
        let access = self.directory(parent)?;
        self.subject.permits_entry_change(access, None)?;
        self.fs.link_at(node, parent, name)
    }

    fn rename(
        &mut self, (ExportNode(old), old_name): (ExportNode, &[u8]), (ExportNode(new), new_name): (ExportNode, &[u8]),
    ) -> Result<(), u32> {
        let old_access = self.directory(old)?;
        let new_access = self.directory(new)?;
        let source = self.fs.walk(old, old_name)?;
        let target = match self.fs.walk(new, new_name) {
            Ok(node) => Some(self.fs.access(node)),
            Err(ENOENT) => None,
            Err(errno) => return Err(errno),
        };
        self.subject.permits_entry_change(old_access, Some(self.fs.access(source)))?;
        self.subject.permits_entry_change(new_access, target)?;
        self.fs.rename_at((old, old_name), (new, new_name))
    }

    fn setattr(
        &mut self, ExportNode(node): ExportNode, request: SetAttributes, writable: Option<bool>,
    ) -> Result<(), u32> {
        let access = self.fs.access(node);
        let owners = if request.uid.is_some() || request.gid.is_some() {
            Some(self.subject.ownership(
                access, request.uid.unwrap_or(u32::MAX), request.gid.unwrap_or(u32::MAX),
            )?)
        } else {
            None
        };
        let mode = if let Some(mode) = request.mode {
            let access = FileAccess { gid: owners.map_or(access.gid, |(_, gid)| gid), ..access };
            Some(self.subject.change_mode(access, mode)?)
        } else {
            None
        };
        let set_times = request.times != [TimeUpdate::Omit; 2];
        if set_times {
            self.subject.change_times(access, request.times)?;
        } else if request.ctime && owners.is_none() && mode.is_none() && request.size.is_none()
            && !self.subject.owns(access)
        {
            return Err(EPERM);
        }
        if request.size.is_some() {
            if access.mode & S_IFMT != S_IFREG {
                return Err(EINVAL);
            }
            match writable {
                Some(true) => (),
                Some(false) => return Err(EBADF),
                None => self.subject.permits(access, WRITE)?,
            }
        }
        if !set_times && !request.ctime && owners.is_none() && mode.is_none() && request.size.is_none() {
            return Ok(());
        }
        if access.mode & S_IFMT == crate::stat::S_IFIFO && request == SetAttributes::access_now() {
            return self.fs.mark_accessed(node);
        }
        let now = self.fs.now()?;
        if let Some(mode) = mode { self.fs.check_chmod(node, mode)?; }
        if let Some(size) = request.size {
            // A size failure must precede ownership or permission changes.
            self.fs.resize(node, size, now)?;
        }
        if let Some((uid, gid)) = owners {
            self.fs.chown(node, uid, gid, now);
        }
        if let Some(mode) = mode {
            self.fs.chmod(node, mode, now);
        }
        if set_times || request.ctime {
            self.fs.apply_times(node, request.times, now);
        }
        Ok(())
    }

    fn file_seals(&mut self, ExportNode(node): ExportNode, op: u32, arg: u32) -> Result<u32, u32> {
        if !self.subject.privileged() { return Err(EPERM); }
        self.fs.file_seals(node, op, arg)
    }

    fn create_unnamed(&mut self, ExportNode(parent): ExportNode, mode: u32, uid: u32, gid: u32) -> Result<ExportNode, u32> {
        if parent != TmpNode::ROOT {
            return Err(crate::EOPNOTSUPP);
        }
        if !self.subject.privileged() {
            return Err(EPERM);
        }
        if mode & !0o600 != 0 {
            return Err(EINVAL);
        }
        self.fs.create_unnamed(FileAccess { mode, uid, gid }, || Self::live(&self.references))
            .map(ExportNode)
    }

    fn unlink(&mut self, ExportNode(parent): ExportNode, name: &[u8], remove_dir: bool) -> Result<(), u32> {
        let access = self.directory(parent)?;
        let entry = self.fs.walk(parent, name)?;
        self.subject.permits_entry_change(access, Some(self.fs.access(entry)))?;
        self.fs.unlink_at(parent, name, remove_dir)
    }

    fn read(&mut self, ExportNode(node): ExportNode, offset: u64, output: &mut [u8]) -> Result<usize, u32> {
        if node.is_directory() {
            return Err(EISDIR);
        }
        self.fs.read(node, offset, output)
    }

    fn write(&mut self, ExportNode(node): ExportNode, offset: u64, input: &[u8]) -> Result<usize, u32> {
        self.store(node, offset, input, false)
    }

    fn append(&mut self, ExportNode(node): ExportNode, input: &[u8]) -> Result<usize, u32> {
        self.store(node, 0, input, true)
    }

    fn visit_directory(
        &mut self,
        ExportNode(node): ExportNode,
        offset: u64,
        mut visit: impl FnMut(DirectoryEntry<'_>) -> bool,
    ) -> Result<(), u32> {
        let root = self.fs.stat(TmpNode::ROOT).st_ino;
        self.fs.visit_dir(node, offset, root, |inode, next, kind, name| {
            visit(DirectoryEntry { qid: Qid::from_dirent(kind, inode), next, kind, name })
        }).map(|_| ())
    }

    fn retain(&mut self, ExportNode(node): ExportNode) {
        if !node.is_root() {
            self.references[node.0] += 1;
        }
    }

    fn release(&mut self, ExportNode(node): ExportNode) {
        if !node.is_root() {
            let references = &mut self.references[node.0];
            *references -= 1;
            if *references == 0 {
                self.fs.release_memfd(node);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use core::cell::Cell;
    use super::*;
    use crate::{ninep::{Client, Fid, Session, Walk}, EBADF, ENOSPC};

    fn walk(client: &mut Client<'_, impl FnMut(&mut [u8], usize) -> Result<usize, u32>>, root: Fid, names: &[&[u8]]) -> Fid {
        let Walk::Complete { fid, .. } = client.walk(root, names).unwrap() else { panic!("partial walk"); };
        fid
    }

    #[test]
    fn malformed_write_and_deleted_fids_preserve_data_and_allocation() {
        // A one-file store makes premature reuse and pin leaks observable.
        let mut ram = [0; 64 * 1024];
        let mut session = Session::new(TmpExport::new(&mut ram, 1000, 100, &[]), 512);
        let mut frame = [0; 512];
        let mut reply = [0; 512];
        let corrupt = Cell::new(false);
        let mut client = Client::new(&mut frame, |buffer: &mut [u8], size| {
            if buffer[4] == 118 && corrupt.get() {
                // Data starts at byte 23. Make the advertised count larger
                // while leaving the frame length and actual bytes intact.
                assert_eq!(size, 27);
                assert_eq!(&buffer[11..23], &[0, 0, 0, 0, 0, 0, 0, 0, 4, 0, 0, 0]);
                assert_eq!(&buffer[23..27], b"stop");
                buffer[19] = 5;
            }
            let count = session.handle(&buffer[..size], &mut reply).unwrap();
            buffer[..count].copy_from_slice(&reply[..count]);
            Ok(count)
        });
        assert_eq!(client.negotiate(), Ok(512));
        let (root, _) = client.attach(1000, b"guest", b"").unwrap();
        let new = walk(&mut client, root, &[]);
        let file = client.create(new, b"item", OPEN_READ_WRITE | O_EXCL, 0o600, 100).unwrap();
        assert_eq!(client.write(file, 0, b"live"), Ok(4));
        corrupt.set(true);
        assert_eq!(client.write(file, 0, b"stop"), Err(EINVAL));
        corrupt.set(false);
        let unopened = walk(&mut client, root, &[b"item"]);
        let spare = walk(&mut client, root, &[]);
        client.unlink(root, b"item", 0).unwrap();
        assert_eq!(client.create(spare, b"item", OPEN_READ_WRITE | O_EXCL, 0o600, 100), Err(ENOSPC));
        let mut contents = [0; 4];
        assert_eq!(client.read(file, 0, &mut contents), Ok(4));
        assert_eq!(&contents, b"live");
        client.clunk(file.fid).unwrap();
        assert_eq!(client.create(spare, b"item", OPEN_READ_WRITE | O_EXCL, 0o600, 100), Err(ENOSPC));
        assert_eq!(client.getattr(unopened, 4).unwrap().0, file.qid);

        client.negotiate().unwrap();
        assert_eq!(client.getattr(unopened, 4), Err(EBADF));
        let (root, _) = client.attach(1000, b"guest", b"").unwrap();
        let new = walk(&mut client, root, &[]);
        let fresh = client.create(new, b"item", OPEN_READ_WRITE | O_EXCL, 0o600, 100).unwrap();
        assert_ne!(file.qid.path, fresh.qid.path);
        assert_eq!(client.read(fresh, 0, &mut contents), Ok(0));
    }
}
