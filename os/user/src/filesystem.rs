//! Namespace and file operations shared by the POSIX requests.
use crate::{
    archive::{Archive, BlockDevice, File, MEMBER_PATH_MAX},
    credentials::{AccessSubject, Credentials, FileAccess, EXECUTE, READ, WRITE},
    record_locks::LockFile,
    dirent::{DirEntry, DIRENT_BYTES, DT_DIR},
    pathname::Resolved,
    pipe::{End, FifoId},
    stat::{Stat, S_IFDIR, S_IFIFO, S_IFLNK, S_IFMT, S_IFREG, S_IFSOCK},
    tmpfs::{TmpFs, TmpNode},
    EADDRINUSE, EBADF, EBUSY, ECONNREFUSED, EEXIST, EINVAL, EISDIR, ELOOP, ENOENT, ENOTDIR, ENXIO, EPERM, EROFS, EXDEV,
    O_ACCMODE, O_APPEND, O_CREAT, O_DIRECTORY, O_DSYNC, O_EXCL, O_EXEC, O_RDONLY, O_RDWR, O_SEARCH,
    O_SYNC, O_TRUNC, O_WRONLY,
};

#[derive(Clone, Copy, Debug)]
pub(crate) enum Node {
    Archive(File),
    Remote(Stat, Option<RemoteHandle>),
    Tmp(TmpNode),
}

pub(crate) enum OpenTarget {
    File(Node),
    Fifo(Node, FifoId, End),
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
    fn sync(&mut self, _handle: RemoteHandle, _data_only: bool) -> Result<(), u32> {
        Err(crate::ENOTSUP)
    }
    fn read(&mut self, handle: RemoteHandle, offset: u64, output: &mut [u8]) -> Result<usize, u32>;
    /// Returns bytes written, the continuation cookie, and whether EOF was observed.
    fn read_dir(
        &mut self, handle: RemoteHandle, offset: u64, output: &mut [u8], hide: Option<&[u8]>,
    ) -> Result<(usize, u64, bool), u32>;
    fn directory<'b>(&self, handle: RemoteHandle, output: &'b mut [u8; crate::protocol::ABSOLUTE_MEMBER_MAX]) -> Result<&'b [u8], u32>;
    fn close(&mut self, handle: RemoteHandle);
    fn temporary(&mut self) -> Option<&mut dyn TemporaryPort> {
        None
    }

}

/// The POSIX namespace owns permissions and open offsets. This port owns
/// inode identity, directory mutations, and file bytes.
pub trait TemporaryPort {
    fn begin_request(&mut self) {}
    fn find(&mut self, path: &[u8]) -> Result<TmpNode, u32>;
    fn create(
        &mut self, path: &[u8], access: FileAccess, directory: bool, live: &dyn Fn() -> u32,
    ) -> Result<TmpNode, u32>;
    fn create_socket(
        &mut self, path: &[u8], access: FileAccess, live: &dyn Fn() -> u32,
    ) -> Result<u64, u32>;
    fn create_fifo(
        &mut self, path: &[u8], access: FileAccess, live: &dyn Fn() -> u32,
    ) -> Result<(), u32>;
    fn symlink(
        &mut self, path: &[u8], target: &[u8], access: FileAccess, live: &dyn Fn() -> u32,
    ) -> Result<(), u32>;
    fn unlink(&mut self, path: &[u8], directory: bool) -> Result<(), u32>;
    fn link(&mut self, target: TmpNode, path: &[u8]) -> Result<(), u32>;
    fn rename(&mut self, old: &[u8], new: &[u8], max_path: usize) -> Result<(), u32>;
    fn stat(&mut self, node: TmpNode) -> Result<Stat, u32>;
    fn is_symlink(&mut self, node: TmpNode) -> bool;
    fn read_link(&mut self, node: TmpNode, output: &mut [u8]) -> Result<usize, u32>;
    fn chmod(&mut self, node: TmpNode, mode: u32) -> Result<(), u32>;
    fn set_times(&mut self, node: TmpNode, times: [crate::stat::TimeUpdate; 2]) -> Result<(), u32>;
    fn chown(&mut self, node: TmpNode, uid: u32, gid: u32) -> Result<(), u32>;
    fn resize(&mut self, node: TmpNode, length: u64) -> Result<(), u32>;
    fn sync(&mut self, node: TmpNode, data_only: bool) -> Result<(), u32>;
    fn read(&mut self, node: TmpNode, offset: u64, output: &mut [u8]) -> Result<usize, u32>;
    fn write(&mut self, node: TmpNode, offset: u64, input: &[u8], append: bool) -> Result<(usize, u64), u32>;
    fn directory_path<'b>(
        &mut self, node: TmpNode, mount: &[u8], output: &'b mut [u8],
    ) -> Result<&'b [u8], u32>;
    fn read_dir(&mut self, node: TmpNode, cursor: u64, output: &mut [u8], parent: u64) -> Result<(usize, u64), u32>;
}

impl TemporaryPort for TmpFs<'_> {
    fn find(&mut self, path: &[u8]) -> Result<TmpNode, u32> { TmpFs::find(self, path) }

    fn create(
        &mut self, path: &[u8], access: FileAccess, directory: bool, live: &dyn Fn() -> u32,
    ) -> Result<TmpNode, u32> {
        TmpFs::create(self, path, access, directory, live)
    }

    fn create_socket(
        &mut self, path: &[u8], access: FileAccess, live: &dyn Fn() -> u32,
    ) -> Result<u64, u32> {
        let node = self.create_special(path, access, S_IFSOCK, live)?;
        Ok(TmpFs::stat(self, node).st_ino)
    }

    fn create_fifo(
        &mut self, path: &[u8], access: FileAccess, live: &dyn Fn() -> u32,
    ) -> Result<(), u32> {
        self.create_special(path, access, S_IFIFO, live).map(|_| ())
    }

    fn symlink(
        &mut self, path: &[u8], target: &[u8], access: FileAccess, live: &dyn Fn() -> u32,
    ) -> Result<(), u32> {
        TmpFs::symlink(self, path, target, access, &live)
    }

    fn unlink(&mut self, path: &[u8], directory: bool) -> Result<(), u32> { TmpFs::unlink(self, path, directory) }
    fn link(&mut self, target: TmpNode, path: &[u8]) -> Result<(), u32> { TmpFs::link(self, target, path) }
    fn rename(&mut self, old: &[u8], new: &[u8], max_path: usize) -> Result<(), u32> { TmpFs::rename(self, old, new, max_path) }
    fn stat(&mut self, node: TmpNode) -> Result<Stat, u32> { Ok(TmpFs::stat(self, node)) }
    fn is_symlink(&mut self, node: TmpNode) -> bool { TmpFs::is_symlink(self, node) }

    fn read_link(&mut self, node: TmpNode, output: &mut [u8]) -> Result<usize, u32> {
        if TmpFs::is_symlink(self, node) { TmpFs::read(self, node, 0, output) } else { Err(EINVAL) }
    }

    fn chmod(&mut self, node: TmpNode, mode: u32) -> Result<(), u32> {
        let now = self.now()?;
        TmpFs::chmod(self, node, mode, now);
        Ok(())
    }

    fn chown(&mut self, node: TmpNode, uid: u32, gid: u32) -> Result<(), u32> {
        let now = self.now()?;
        TmpFs::chown(self, node, uid, gid, now);
        Ok(())
    }

    fn set_times(&mut self, node: TmpNode, times: [crate::stat::TimeUpdate; 2]) -> Result<(), u32> {
        let now = self.now()?;
        self.apply_times(node, times, now);
        Ok(())
    }

    fn resize(&mut self, node: TmpNode, length: u64) -> Result<(), u32> {
        let now = self.now()?;
        TmpFs::resize(self, node, length, now)
    }

    fn sync(&mut self, _node: TmpNode, _data_only: bool) -> Result<(), u32> { Ok(()) }

    fn read(&mut self, node: TmpNode, offset: u64, output: &mut [u8]) -> Result<usize, u32> {
        TmpFs::read(self, node, offset, output)
    }

    fn write(&mut self, node: TmpNode, offset: u64, input: &[u8], append: bool) -> Result<(usize, u64), u32> {
        TmpFs::write(self, node, offset, input, append)
    }

    fn directory_path<'b>(
        &mut self, node: TmpNode, mount: &[u8], output: &'b mut [u8],
    ) -> Result<&'b [u8], u32> {
        TmpFs::directory_path(self, node, mount, output)
    }

    fn read_dir(&mut self, node: TmpNode, cursor: u64, output: &mut [u8], parent: u64) -> Result<(usize, u64), u32> {
        TmpFs::read_dir(self, node, cursor, output, parent)
    }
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

    /// Identity is stable while any open description of this file is live.
    pub(crate) fn locking_file(self) -> Option<LockFile> {
        match self {
            Self::Archive(file) if file.access.mode & S_IFMT == S_IFREG => {
                Some(LockFile { namespace: 0, inode: file.inode() })
            }
            Self::Tmp(node) if !node.is_directory() => {
                Some(LockFile { namespace: 1, inode: node.0 as u64 })
            }
            Self::Remote(stat, _) if stat.st_mode & S_IFMT == S_IFREG => {
                Some(LockFile { namespace: 2 + u64::from(stat.st_dev), inode: stat.st_ino })
            }
            _ => None,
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
pub(crate) const TMP_RELATIVE_MAX: usize = crate::protocol::ABSOLUTE_MEMBER_MAX - TMP_PREFIX.len();
const ROOT_END: u64 = 1 << 33;

impl<'a, D: BlockDevice> FileSystem<'a, D> {
    pub(crate) const fn new(device: D) -> Self {
        Self { archive: Archive::new(device), remote: None, tmp: TmpFs::new(&mut []) }
    }

    pub(crate) const fn set_tmpfs(&mut self, ram: &'a mut [u8]) {
        self.tmp = TmpFs::new(ram);
    }

    pub(crate) const fn set_clock(&mut self, clock: fn() -> Result<crate::stat::Timespec, u32>) {
        self.tmp.set_clock(clock);
    }

    pub(crate) const fn set_archive(&mut self, remote: &'a mut dyn ArchivePort) {
        self.remote = Some(remote);
    }

    fn temp(&mut self) -> &mut dyn TemporaryPort {
        if let Some(tmp) = self.remote.as_deref_mut().and_then(ArchivePort::temporary) {
            tmp
        } else {
            &mut self.tmp
        }
    }

    pub(crate) fn begin_request(&mut self) {
        if let Some(tmp) = self.remote.as_deref_mut().and_then(ArchivePort::temporary) {
            tmp.begin_request();
        }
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
            // A partial 9P walk cannot report the failing component's errno.
            TmpFs::check_name(name.rsplit(|&byte| byte == b'/').next().unwrap())?;
            self.temp().find(name).map(Node::Tmp)
        } else if let Some(port) = self.remote.as_deref_mut() {
            port.stat(path).map(|stat| Node::Remote(stat, None))
        } else {
            self.archive.entry(path).map(Node::Archive)
        }
    }

    pub(crate) fn open(
        &mut self, found: Resolved, credentials: &Credentials, flags: u32, mode: u32,
        live: impl Fn() -> u32,
    ) -> Result<OpenTarget, u32> {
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
            || (truncate && !writable && found.node.is_none())
        {
            return Err(EINVAL);
        }
        let node = match found.node {
            Some(_) if create && flags & O_EXCL != 0 => return Err(EEXIST),
            Some(node) => node,
            None if create && !directory => {
                let name = found.path.member().strip_prefix(TMP_PREFIX).ok_or(EROFS)?;
                self.change_entry(credentials, found.parent, None)?;
                let access = credentials.creation_access(mode, false, self.access(found.parent)?);
                return self.temp().create(name, access, false, &live)
                    .map(|node| OpenTarget::File(Node::Tmp(node)));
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
        let metadata = self.access(node)?;
        credentials.effective().permits(metadata, rights)?;
        match metadata.mode & S_IFMT {
            S_IFSOCK => return Err(ENXIO),
            S_IFIFO => {
                if !matches!(node, Node::Tmp(_)) {
                    return Err(ENXIO);
                }
                let end = match access {
                    O_RDONLY => End::Read,
                    O_WRONLY => End::Write,
                    _ => return Err(EINVAL),
                };
                let stat = self.stat(node)?;
                return Ok(OpenTarget::Fifo(node, (stat.st_dev, stat.st_ino), end));
            }
            _ if truncate && !writable => return Err(EINVAL),
            _ => (),
        }
        match node {
            Node::Archive(_) | Node::Remote(..) if writable => return Err(EROFS),
            Node::Remote(..) | Node::Archive(_) if self.remote.is_some() => {
                return self.open_archive(node, found.path.member()).map(OpenTarget::File);
            }
            Node::Tmp(node) if truncate => self.temp().resize(node, 0)?,
            _ => (),
        }
        Ok(OpenTarget::File(node))
    }

    fn open_archive(&mut self, node: Node, path: &[u8]) -> Result<Node, u32> {
        let stat = self.stat(node)?;
        let handle = self.remote.as_deref_mut().ok_or(EBADF)?.open(path, stat, node.is_directory())?;
        Ok(Node::Remote(stat, Some(handle)))
    }

    pub(crate) fn bind_socket(
        &mut self, found: Resolved, credentials: &Credentials, live: impl Fn() -> u32,
    ) -> Result<u64, u32> {
        if found.node.is_some() {
            return Err(EADDRINUSE);
        }
        if found.directory {
            return Err(ENOENT);
        }
        let name = found.path.member().strip_prefix(TMP_PREFIX).ok_or(EROFS)?;
        self.change_entry(credentials, found.parent, None)?;
        let access = credentials.creation_access(0o777, false, self.access(found.parent)?);
        self.temp().create_socket(name, access, &live).map_err(|errno| {
            if errno == EEXIST { EADDRINUSE } else { errno }
        })
    }

    pub(crate) fn connect_socket(
        &mut self, found: Resolved, credentials: &Credentials,
    ) -> Result<u64, u32> {
        let Node::Tmp(node) = found.existing()? else {
            return Err(ECONNREFUSED);
        };
        let stat = self.temp().stat(node)?;
        if stat.st_mode & S_IFMT != S_IFSOCK {
            return Err(ECONNREFUSED);
        }
        let access = FileAccess { mode: stat.st_mode, uid: stat.st_uid, gid: stat.st_gid };
        credentials.effective().permits(access, WRITE)?;
        Ok(stat.st_ino)
    }

    pub(crate) fn mkdir(
        &mut self, found: Resolved, credentials: &Credentials, mode: u32, live: impl Fn() -> u32,
    ) -> Result<(), u32> {
        if found.node.is_some() {
            return Err(EEXIST);
        }
        let name = found.path.member().strip_prefix(TMP_PREFIX).ok_or(EROFS)?;
        self.change_entry(credentials, found.parent, None)?;
        let access = credentials.creation_access(mode, true, self.access(found.parent)?);
        self.temp().create(name, access, true, &live).map(|_| ())
    }

    pub(crate) fn mkfifo(
        &mut self, found: Resolved, credentials: &Credentials, mode: u32, live: impl Fn() -> u32,
    ) -> Result<(), u32> {
        if found.node.is_some() {
            return Err(EEXIST);
        }
        if found.directory {
            return Err(ENOENT);
        }
        let name = found.path.member().strip_prefix(TMP_PREFIX).ok_or(EROFS)?;
        self.change_entry(credentials, found.parent, None)?;
        let access = credentials.creation_access(mode, false, self.access(found.parent)?);
        self.temp().create_fifo(name, access, &live)
    }

    pub(crate) fn symlink(
        &mut self, found: Resolved, credentials: &Credentials, target: &[u8], live: impl Fn() -> u32,
    ) -> Result<(), u32> {
        if found.node.is_some() {
            return Err(EEXIST);
        }
        let name = found.path.member().strip_prefix(TMP_PREFIX).ok_or(EROFS)?;
        self.change_entry(credentials, found.parent, None)?;
        let access = credentials.creation_access(0o777, false, self.access(found.parent)?);
        self.temp().symlink(name, target, access, &live)
    }

    pub(crate) fn is_symlink(&mut self, node: Node) -> bool {
        match node {
            Node::Archive(file) => file.is_symlink(),
            Node::Remote(stat, _) => stat.st_mode & S_IFMT == S_IFLNK,
            Node::Tmp(node) => self.temp().is_symlink(node),
        }
    }

    pub(crate) fn read_link(&mut self, node: Node, path: &[u8], output: &mut [u8]) -> Result<usize, u32> {
        match node {
            Node::Archive(file) => self.archive.read_link(file, output),
            Node::Remote(..) => self.remote.as_deref_mut().ok_or(EBADF)?.read_link(path, output),
            Node::Tmp(node) => self.temp().read_link(node, output),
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
                self.temp().unlink(found.path.member().strip_prefix(TMP_PREFIX).ok_or(ENOENT)?, directory)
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
                self.temp().link(node, name)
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
                self.temp().rename(old, name, TMP_RELATIVE_MAX)
            }
            (Node::Archive(_) | Node::Remote(..), None) if old_path == new_path => Ok(()),
            (Node::Archive(_) | Node::Remote(..), None) => Err(EROFS),
            _ => Err(EXDEV),
        }
    }

    fn access(&mut self, node: Node) -> Result<FileAccess, u32> {
        Ok(match node {
            Node::Archive(file) => file.access,
            Node::Remote(stat, _) => FileAccess { mode: stat.st_mode, uid: stat.st_uid, gid: stat.st_gid },
            Node::Tmp(node) => {
                let stat = self.temp().stat(node)?;
                FileAccess { mode: stat.st_mode, uid: stat.st_uid, gid: stat.st_gid }
            }
        })
    }

    pub(crate) fn require_access(&mut self, subject: AccessSubject<'_>, node: Node, rights: u32) -> Result<(), u32> {
        subject.permits(self.access(node)?, rights)
    }

    pub(crate) fn probe_access(&mut self, subject: AccessSubject<'_>, node: Node, rights: u32) -> Result<(), u32> {
        if rights & WRITE != 0 && matches!(node, Node::Archive(_) | Node::Remote(..)) {
            return Err(EROFS);
        }
        self.require_access(subject, node, rights)
    }

    fn change_entry(&mut self, credentials: &Credentials, parent: Node, entry: Option<Node>) -> Result<(), u32> {
        if credentials.privileged() {
            return Ok(());
        }
        let file = entry.map(|node| self.access(node)).transpose()?;
        credentials.permits_entry_change(self.access(parent)?, file)
    }

    pub(crate) fn chmod(&mut self, node: Node, credentials: &Credentials, mode: u32) -> Result<(), u32> {
        let Node::Tmp(tmp) = node else { return Err(EROFS); };
        let mode = credentials.change_mode(self.access(node)?, mode)?;
        self.temp().chmod(tmp, mode)
    }

    pub(crate) fn chown(
        &mut self, node: Node, credentials: &Credentials, uid: u32, gid: u32,
    ) -> Result<(), u32> {
        let Node::Tmp(tmp) = node else { return Err(EROFS); };
        let (uid, gid) = credentials.ownership(self.access(node)?, uid, gid)?;
        self.temp().chown(tmp, uid, gid)
    }

    pub(crate) fn set_times(
        &mut self, node: Node, credentials: &Credentials, times: [crate::stat::TimeUpdate; 2],
    ) -> Result<(), u32> {
        if times == [crate::stat::TimeUpdate::Omit; 2] {
            return Ok(());
        }
        let Node::Tmp(tmp) = node else { return Err(EROFS); };
        let subject = credentials.effective();
        if !subject.privileged() {
            subject.change_times(self.access(node)?, times)?;
        }
        self.temp().set_times(tmp, times)
    }

    pub(crate) fn resize(&mut self, node: Node, length: u64) -> Result<(), u32> {
        match node {
            Node::Tmp(node) if !node.is_directory() => self.temp().resize(node, length),
            Node::Archive(_) | Node::Remote(..) => Err(EROFS),
            Node::Tmp(_) => Err(EINVAL),
        }
    }

    pub(crate) fn sync(&mut self, node: Node, data_only: bool) -> Result<(), u32> {
        match node {
            Node::Remote(_, Some(handle)) => self.remote.as_deref_mut().ok_or(EBADF)?.sync(handle, data_only),
            Node::Remote(..) => Err(EINVAL),
            Node::Archive(_) => Ok(()),
            Node::Tmp(node) => self.temp().sync(node, data_only),
        }
    }

    pub(crate) fn finish_write(&mut self, node: Node, flags: u32, count: usize) -> Result<(), u32> {
        if count != 0 && flags & (O_DSYNC | O_SYNC) != 0 {
            self.sync(node, flags & O_SYNC == 0)?;
        }
        Ok(())
    }

    pub(crate) fn stat(&mut self, node: Node) -> Result<Stat, u32> {
        match node {
            Node::Archive(file) => Ok(file.stat()),
            Node::Remote(stat, _) => Ok(stat),
            Node::Tmp(node) => self.temp().stat(node),
        }
    }

    pub(crate) fn read(&mut self, node: Node, offset: u64, output: &mut [u8]) -> Result<usize, u32> {
        match node {
            Node::Archive(file) => self.archive.read(file, offset, output),
            Node::Remote(_, Some(handle)) => self.remote.as_deref_mut().ok_or(EBADF)?.read(handle, offset, output),
            Node::Remote(_, None) => Err(EBADF),
            Node::Tmp(node) if node.is_directory() => Err(EISDIR),
            Node::Tmp(node) => self.temp().read(node, offset, output),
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
        self.temp().write(node, offset, input, flags & O_APPEND != 0)
    }

    pub(crate) fn directory_path<'b>(
        &mut self, node: Node, output: &'b mut [u8; crate::protocol::ABSOLUTE_MEMBER_MAX],
    ) -> Result<&'b [u8], u32> {
        match node {
            Node::Archive(file) => self.archive.directory_path(
                file, output.first_chunk_mut::<MEMBER_PATH_MAX>().unwrap(),
            ),
            Node::Remote(_, Some(handle)) => self.remote.as_deref().ok_or(EBADF)?.directory(handle, output),
            Node::Remote(_, None) => Err(EBADF),
            Node::Tmp(node) if node.is_directory() => self.temp().directory_path(node, TMP_MOUNT, output),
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
                return self.temp().read_dir(node, cursor, output, File::ROOT.inode());
            }
            Node::Tmp(_) => return Err(ENOTDIR),
        };
        if root && at_end && output.len() - count >= DIRENT_BYTES {
            let inode = self.temp().stat(TmpNode::ROOT)?.st_ino;
            DirEntry::encode(&mut output[count..count + DIRENT_BYTES], inode, DT_DIR, TMP_MOUNT);
            Ok((count + DIRENT_BYTES, ROOT_END))
        } else {
            Ok((count, next))
        }
    }
}
