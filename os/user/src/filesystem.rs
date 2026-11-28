//! Namespace and file operations shared by the POSIX requests.
use crate::{
    archive::{Archive, BlockDevice, File, MEMBER_PATH_MAX},
    credentials::{AccessSubject, Credentials, FileAccess, EXECUTE, READ, WRITE},
    dirent::{DirEntry, DIRENT_BYTES, DT_DIR},
    pathname::Resolved,
    stat::{Stat, S_IFDIR, S_IFLNK, S_IFMT},
    tmpfs::{TmpFs, TmpNode},
    EBADF, EBUSY, EEXIST, EINVAL, EISDIR, ELOOP, ENOENT, ENOTDIR, EPERM, EROFS, EXDEV,
    O_ACCMODE, O_APPEND, O_CREAT, O_DIRECTORY, O_EXCL, O_EXEC, O_RDONLY, O_RDWR, O_SEARCH,
    O_TRUNC, O_WRONLY,
};

#[derive(Clone, Copy, Debug)]
pub(crate) enum Node {
    Archive(File),
    Remote(Stat, Option<RemoteHandle>),
    Tmp(TmpNode),
}

#[derive(Clone, Copy, Debug)]
pub struct RemoteHandle(u8);

impl RemoteHandle {
    /// Allocate an index in the port's bounded table of open archive files.
    pub const fn new(index: usize) -> Self {
        assert!(index < u32::BITS as usize);
        Self(index as u8)
    }

    pub const fn index(self) -> usize {
        self.0 as usize
    }
}

/// Operations the POSIX service requires from an immutable archive mount.
pub trait ArchivePort {
    fn stat(&mut self, path: &[u8]) -> Result<Stat, u32>;
    fn read_link(&mut self, path: &[u8], output: &mut [u8]) -> Result<usize, u32>;
    fn open(&mut self, path: &[u8], stat: Stat, directory: bool) -> Result<RemoteHandle, u32>;
    fn read(&mut self, handle: RemoteHandle, offset: u64, output: &mut [u8]) -> Result<usize, u32>;
    /// Returns bytes written, the continuation cookie, and whether EOF was observed.
    fn read_dir(
        &mut self, handle: RemoteHandle, offset: u64, output: &mut [u8], hide: Option<&[u8]>,
    ) -> Result<(usize, u64, bool), u32>;
    fn directory<'b>(&self, handle: RemoteHandle, output: &'b mut [u8; MEMBER_PATH_MAX]) -> Result<&'b [u8], u32>;
    fn close(&mut self, handle: RemoteHandle);
}

impl Node {
    pub(crate) fn is_directory(self) -> bool {
        match self {
            Self::Archive(file) => file.is_directory(),
            Self::Remote(stat, _) => stat.st_mode & S_IFMT == S_IFDIR,
            Self::Tmp(node) => node.is_directory(),
        }
    }

    pub(crate) fn tmp_pin(self) -> u32 {
        match self {
            Self::Tmp(node) => node.pin(),
            _ => 0,
        }
    }

    pub(crate) fn remote_handle(self) -> Option<RemoteHandle> {
        match self {
            Self::Remote(_, handle) => handle,
            _ => None,
        }
    }
}

pub(crate) struct FileSystem<'a, D: BlockDevice> {
    archive: Archive<D>,
    remote: Option<&'a mut dyn ArchivePort>,
    tmp: TmpFs<'a>,
}

const TMP_MOUNT: &[u8] = b"tmp";
const TMP_PREFIX: &[u8] = b"tmp/";
const ROOT_END: u64 = 1 << 33;

impl<'a, D: BlockDevice> FileSystem<'a, D> {
    pub(crate) const fn new(device: D) -> Self {
        Self { archive: Archive::new(device), remote: None, tmp: TmpFs::new(&mut []) }
    }

    pub(crate) const fn set_tmpfs(&mut self, ram: &'a mut [u8]) {
        self.tmp = TmpFs::new(ram);
    }

    pub(crate) const fn set_archive(&mut self, remote: &'a mut dyn ArchivePort) {
        self.remote = Some(remote);
    }

    pub(crate) fn close_released(&mut self, mut released: u32) {
        if let Some(port) = self.remote.as_deref_mut() {
            while released != 0 {
                let index = released.trailing_zeros();
                released &= !(1 << index);
                port.close(RemoteHandle::new(index as usize));
            }
        }
    }

    pub(crate) fn entry(&mut self, path: &[u8]) -> Result<Node, u32> {
        if path.is_empty() {
            Ok(Node::Archive(File::ROOT))
        } else if path == TMP_MOUNT {
            Ok(Node::Tmp(TmpNode::ROOT))
        } else if let Some(name) = path.strip_prefix(TMP_PREFIX) {
            self.tmp.find(name).map(Node::Tmp)
        } else if let Some(port) = self.remote.as_deref_mut() {
            port.stat(path).map(|stat| Node::Remote(stat, None))
        } else {
            self.archive.entry(path).map(Node::Archive)
        }
    }

    pub(crate) fn open(
        &mut self, found: Resolved, credentials: &Credentials, flags: u32, mode: u32,
        live: impl FnOnce() -> u32,
    ) -> Result<Node, u32> {
        let create = flags & O_CREAT != 0;
        let access = flags & O_ACCMODE;
        let directory = found.directory || flags & O_DIRECTORY != 0 || access == O_SEARCH;
        let rights = match access {
            O_RDONLY => READ,
            O_WRONLY => WRITE,
            O_RDWR => READ | WRITE,
            O_SEARCH | O_EXEC => EXECUTE,
            _ => return Err(EINVAL),
        };
        let writable = rights & WRITE != 0;
        let truncate = flags & O_TRUNC != 0;
        if (create && (flags & O_DIRECTORY != 0 || access == O_SEARCH))
            || (truncate && !writable)
        {
            return Err(EINVAL);
        }
        let node = match found.node {
            Some(_) if create && flags & O_EXCL != 0 => return Err(EEXIST),
            Some(node) => node,
            None if create && !directory => {
                let name = found.path.member().strip_prefix(TMP_PREFIX).ok_or(EROFS)?;
                self.change_entry(credentials, found.parent, None)?;
                let access = credentials.creation_access(mode, false, self.access(found.parent));
                return self.tmp.create(name, access, false, live).map(Node::Tmp);
            }
            None => return Err(ENOENT),
        };
        if self.is_symlink(node) {
            return Err(ELOOP);
        }
        if directory && !node.is_directory() {
            return Err(ENOTDIR);
        }
        if (writable || access == O_EXEC) && node.is_directory() {
            return Err(EISDIR);
        }
        self.require_access(credentials.effective(), node, rights)?;
        match node {
            Node::Archive(_) | Node::Remote(..) if writable => return Err(EROFS),
            Node::Remote(..) | Node::Archive(_) if self.remote.is_some() => {
                return self.open_archive(node, found.path.member());
            }
            Node::Tmp(node) if truncate => self.tmp.resize(node, 0)?,
            _ => (),
        }
        Ok(node)
    }

    fn open_archive(&mut self, node: Node, path: &[u8]) -> Result<Node, u32> {
        let stat = self.stat(node);
        let handle = self.remote.as_deref_mut().ok_or(EBADF)?.open(path, stat, node.is_directory())?;
        Ok(Node::Remote(stat, Some(handle)))
    }

    pub(crate) fn mkdir(
        &mut self, found: Resolved, credentials: &Credentials, mode: u32, live: impl FnOnce() -> u32,
    ) -> Result<(), u32> {
        if found.node.is_some() {
            return Err(EEXIST);
        }
        let name = found.path.member().strip_prefix(TMP_PREFIX).ok_or(EROFS)?;
        self.change_entry(credentials, found.parent, None)?;
        let access = credentials.creation_access(mode, true, self.access(found.parent));
        self.tmp.create(name, access, true, live).map(|_| ())
    }

    pub(crate) fn symlink(
        &mut self, found: Resolved, credentials: &Credentials, target: &[u8], live: impl FnOnce() -> u32,
    ) -> Result<(), u32> {
        if found.node.is_some() {
            return Err(EEXIST);
        }
        let name = found.path.member().strip_prefix(TMP_PREFIX).ok_or(EROFS)?;
        self.change_entry(credentials, found.parent, None)?;
        let access = credentials.creation_access(0o777, false, self.access(found.parent));
        self.tmp.symlink(name, target, access, live)
    }

    pub(crate) fn is_symlink(&self, node: Node) -> bool {
        match node {
            Node::Archive(file) => file.is_symlink(),
            Node::Remote(stat, _) => stat.st_mode & S_IFMT == S_IFLNK,
            Node::Tmp(node) => self.tmp.is_symlink(node),
        }
    }

    pub(crate) fn read_link(&mut self, node: Node, path: &[u8], output: &mut [u8]) -> Result<usize, u32> {
        match node {
            Node::Archive(file) => self.archive.read_link(file, output),
            Node::Remote(..) => self.remote.as_deref_mut().ok_or(EBADF)?.read_link(path, output),
            Node::Tmp(node) if self.tmp.is_symlink(node) => Ok(self.tmp.read(node, 0, output)),
            Node::Tmp(_) => Err(EINVAL),
        }
    }

    pub(crate) fn remove(&mut self, found: Resolved, credentials: &Credentials, directory: bool) -> Result<(), u32> {
        let node = found.existing()?;
        if directory && !node.is_directory() {
            return Err(ENOTDIR);
        }
        match node {
            Node::Tmp(TmpNode::ROOT) => Err(EBUSY),
            Node::Archive(file) if directory && file.is_root() => Err(EBUSY),
            _ if !directory && node.is_directory() => Err(EPERM),
            Node::Tmp(_) => {
                self.change_entry(credentials, found.parent, Some(node))?;
                self.tmp.unlink(found.path.member().strip_prefix(TMP_PREFIX).ok_or(ENOENT)?, directory)
            }
            Node::Archive(_) | Node::Remote(..) => Err(EROFS),
        }
    }

    pub(crate) fn link(&mut self, source: Node, target: Resolved, credentials: &Credentials) -> Result<(), u32> {
        if target.node.is_some() {
            return Err(EEXIST);
        }
        if source.is_directory() {
            return Err(EPERM);
        }
        match (source, target.path.member().strip_prefix(TMP_PREFIX)) {
            (Node::Tmp(node), Some(name)) => {
                self.change_entry(credentials, target.parent, None)?;
                self.tmp.link(node, name)
            }
            (Node::Archive(_) | Node::Remote(..), None) => Err(EROFS),
            _ => Err(EXDEV),
        }
    }

    pub(crate) fn rename(
        &mut self, source: Resolved, target: Resolved, credentials: &Credentials,
    ) -> Result<(), u32> {
        let src = source.existing()?;
        if let Some(dst) = target.node {
            match (src.is_directory(), dst.is_directory()) {
                (false, true) => return Err(EISDIR),
                (true, false) => return Err(ENOTDIR),
                _ => (),
            }
        }
        if matches!(src, Node::Tmp(TmpNode::ROOT)) || matches!(target.node, Some(Node::Tmp(TmpNode::ROOT))) {
            return Err(EBUSY);
        }
        let old_path = source.path.member();
        let new_path = target.path.member();
        match (src, new_path.strip_prefix(TMP_PREFIX)) {
            (Node::Tmp(_), Some(name)) => {
                self.change_entry(credentials, source.parent, Some(src))?;
                self.change_entry(credentials, target.parent, target.node)?;
                let old = old_path.strip_prefix(TMP_PREFIX).ok_or(ENOENT)?;
                self.tmp.rename(old, name, MEMBER_PATH_MAX - TMP_PREFIX.len())
            }
            (Node::Archive(_) | Node::Remote(..), None) if old_path == new_path => Ok(()),
            (Node::Archive(_) | Node::Remote(..), None) => Err(EROFS),
            _ => Err(EXDEV),
        }
    }

    fn access(&self, node: Node) -> FileAccess {
        match node {
            Node::Archive(file) => file.access,
            Node::Remote(stat, _) => FileAccess { mode: stat.st_mode, uid: stat.st_uid, gid: stat.st_gid },
            Node::Tmp(node) => self.tmp.access(node),
        }
    }

    pub(crate) fn require_access(&self, subject: AccessSubject<'_>, node: Node, rights: u32) -> Result<(), u32> {
        subject.permits(self.access(node), rights)
    }

    pub(crate) fn probe_access(&self, subject: AccessSubject<'_>, node: Node, rights: u32) -> Result<(), u32> {
        if rights & WRITE != 0 && matches!(node, Node::Archive(_) | Node::Remote(..)) {
            return Err(EROFS);
        }
        self.require_access(subject, node, rights)
    }

    fn change_entry(&self, credentials: &Credentials, parent: Node, entry: Option<Node>) -> Result<(), u32> {
        if credentials.privileged() {
            return Ok(());
        }
        credentials.permits_entry_change(self.access(parent), entry.map(|node| self.access(node)))
    }

    pub(crate) fn chmod(&mut self, node: Node, credentials: &Credentials, mode: u32) -> Result<(), u32> {
        let Node::Tmp(node) = node else { return Err(EROFS); };
        let mode = credentials.change_mode(self.tmp.access(node), mode)?;
        self.tmp.chmod(node, mode);
        Ok(())
    }

    pub(crate) fn chown(
        &mut self, node: Node, credentials: &Credentials, uid: u32, gid: u32,
    ) -> Result<(), u32> {
        let Node::Tmp(node) = node else { return Err(EROFS); };
        let (uid, gid) = credentials.ownership(self.tmp.access(node), uid, gid)?;
        self.tmp.chown(node, uid, gid);
        Ok(())
    }

    pub(crate) fn resize(&mut self, node: Node, length: u64) -> Result<(), u32> {
        match node {
            Node::Tmp(node) if !node.is_directory() => self.tmp.resize(node, length),
            Node::Archive(_) | Node::Remote(..) => Err(EROFS),
            Node::Tmp(_) => Err(EINVAL),
        }
    }

    pub(crate) fn stat(&self, node: Node) -> Stat {
        match node {
            Node::Archive(file) => file.stat(),
            Node::Remote(stat, _) => stat,
            Node::Tmp(node) => self.tmp.stat(node),
        }
    }

    pub(crate) fn read(&mut self, node: Node, offset: u64, output: &mut [u8]) -> Result<usize, u32> {
        match node {
            Node::Archive(file) => self.archive.read(file, offset, output),
            Node::Remote(_, Some(handle)) => self.remote.as_deref_mut().ok_or(EBADF)?.read(handle, offset, output),
            Node::Remote(_, None) => Err(EBADF),
            Node::Tmp(node) if node.is_directory() => Err(EISDIR),
            Node::Tmp(node) => Ok(self.tmp.read(node, offset, output)),
        }
    }

    pub(crate) fn read_image(&mut self, mut node: Node, path: Option<&[u8]>, output: &mut [u8]) -> Result<(), u32> {
        if !matches!(node, Node::Remote(..)) {
            return if self.read(node, 0, output)? == output.len() { Ok(()) } else { Err(crate::EIO) };
        }
        let temporary = matches!(node, Node::Remote(_, None));
        if temporary {
            node = self.open_archive(node, path.ok_or(EINVAL)?)?;
        }
        let result = (|| {
            let mut used = 0;
            while used < output.len() {
                let count = self.read(node, used as u64, &mut output[used..])?;
                if count == 0 {
                    return Err(crate::EIO);
                }
                used += count;
            }
            Ok(())
        })();
        if temporary {
            self.close_released(1 << node.remote_handle().ok_or(EBADF)?.index());
        }
        result
    }

    pub(crate) fn write(
        &mut self, node: Node, offset: u64, flags: u32, input: &[u8],
    ) -> Result<(usize, u64), u32> {
        let Node::Tmp(node) = node else {
            return Err(EROFS);
        };
        if node.is_directory() {
            return Err(EISDIR);
        }
        self.tmp.write(node, offset, input, flags & O_APPEND != 0)
    }

    pub(crate) fn directory_path<'b>(
        &mut self, node: Node, output: &'b mut [u8; MEMBER_PATH_MAX],
    ) -> Result<&'b [u8], u32> {
        match node {
            Node::Archive(file) => self.archive.directory_path(file, output),
            Node::Remote(_, Some(handle)) => self.remote.as_deref().ok_or(EBADF)?.directory(handle, output),
            Node::Remote(_, None) => Err(EBADF),
            Node::Tmp(node) if node.is_directory() => self.tmp.directory_path(node, TMP_MOUNT, output),
            Node::Tmp(_) => Err(ENOTDIR),
        }
    }

    pub(crate) fn read_dir(
        &mut self, node: Node, cursor: u64, output: &mut [u8],
    ) -> Result<(usize, u64), u32> {
        let root = match node {
            Node::Archive(file) => file.is_root(),
            Node::Remote(stat, _) => stat.st_ino == File::ROOT.inode(),
            Node::Tmp(_) => false,
        };
        if root && cursor == ROOT_END {
            return Ok((0, ROOT_END));
        }
        let (count, next, at_end) = match node {
            Node::Archive(file) => {
                let (count, next) = self.archive.read_dir(file, cursor, output, |name| !root || name != TMP_MOUNT)?;
                (count, next, next == self.archive.directory_end())
            }
            Node::Remote(_, Some(handle)) => self.remote.as_deref_mut().ok_or(EBADF)?
                .read_dir(handle, cursor, output, root.then_some(TMP_MOUNT))?,
            Node::Remote(_, None) => return Err(EBADF),
            Node::Tmp(node) if node.is_directory() => {
                return self.tmp.read_dir(node, cursor, output, File::ROOT.inode());
            }
            Node::Tmp(_) => return Err(ENOTDIR),
        };
        if root && at_end && output.len() - count >= DIRENT_BYTES {
            let inode = self.tmp.stat(TmpNode::ROOT).st_ino;
            DirEntry::encode(&mut output[count..count + DIRENT_BYTES], inode, DT_DIR, TMP_MOUNT);
            Ok((count + DIRENT_BYTES, ROOT_END))
        } else {
            Ok((count, next))
        }
    }
}
