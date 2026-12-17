//! Namespace and file operations shared by the POSIX requests.
use crate::tmpfs::TmpPins;
use crate::{
    config::VolumeLimit,
    archive::{Archive, BlockDevice, File, MEMBER_PATH_MAX},
    credentials::{AccessSubject, Credentials, FileAccess, EXECUTE, READ, WRITE},
    record_locks::LockFile,
    resource::FileSizeLimit,
    dirent::{DirEntry, DIRENT_BYTES, DT_DIR},
    pathname::{EntryName, ResolvedEntry, WorkingDirectory},
    pipe::{End, FifoId},
    stat::{Stat, TimeUpdate, S_IFBLK, S_IFCHR, S_IFDIR, S_IFIFO, S_IFLNK, S_IFMT, S_IFREG, S_IFSOCK},
    terminal::{TTY_RDEV, TerminalDevice},
    tmpfs::{SharedExtent, TmpFs, TmpNode},
    EACCES, EADDRINUSE, EBADF, EBUSY, ECONNREFUSED, EEXIST, EINVAL, EISDIR, ELOOP, ENOENT,
    ENOTDIR, ENXIO, EOVERFLOW, EPERM, EROFS, EXDEV,
    O_ACCMODE, O_APPEND, O_CREAT, O_DIRECTORY, O_DSYNC, O_EXCL, O_EXEC, O_RDONLY, O_RDWR, O_SEARCH,
    O_RSYNC, O_SYNC, O_TRUNC, O_WRONLY,
};

#[derive(Clone, Copy, Debug)]
pub(crate) enum Node {
    Archive(File),
    Remote(Stat, Option<RemoteHandle>),
    /// An opened temporary inode carries its POSIX file-description slot for directory events.
    Tmp(TmpNode, Option<u16>),
    TmpDevice(TmpNode, DeviceConnection),
    /// The first handle pins the filesystem inode.
    RemoteDevice(Stat, RemoteHandle, DeviceConnection),
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct DeviceConnection {
    handle: RemoteHandle,
    rdev: u32,
}

/// Which metadata the pathname consumer needs from a remote mount.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LookupMetadata {
    Full,
    Identity,
}

/// Locate data or a hole when a file has one initialized prefix.
pub(crate) fn seek_prefix(size: u64, data_end: u64, offset: u64, whence: u32) -> Result<u64, u32> {
    if offset >= size {
        return Err(ENXIO);
    }
    match whence {
        crate::SEEK_DATA if offset < data_end => Ok(offset),
        crate::SEEK_DATA => Err(ENXIO),
        crate::SEEK_HOLE => Ok(offset.max(data_end)),
        _ => Err(EINVAL),
    }
}

pub(crate) fn seek_dense(stat: Stat, offset: u64, whence: u32) -> Result<u64, u32> {
    match stat.st_mode & S_IFMT {
        S_IFREG => {
            let size = u64::try_from(stat.st_size).map_err(|_| EOVERFLOW)?;
            seek_prefix(size, size, offset, whence)
        }
        S_IFIFO | S_IFSOCK => Err(crate::ESPIPE),
        _ => Err(EINVAL),
    }
}

pub(crate) enum OpenTarget {
    File(Node),
    Fifo(Node, FifoId, End),
    Pipe(Node,usize,End),
}

#[derive(Clone, Copy, Debug)]
pub struct RemoteHandle(u16);

impl RemoteHandle {
    pub(crate) const PER_MOUNT: usize = crate::descriptors::OPEN_MAX + 2;
    pub(crate) const TOTAL: usize = REMOTE_MOUNTS * Self::PER_MOUNT;

    /// Allocate a local index in the mount's bounded table of open files.
    pub const fn new(index: usize) -> Self {
        assert!(index < Self::PER_MOUNT);
        Self(index as u16)
    }

    pub const fn index(self) -> usize {
        self.slot() % Self::PER_MOUNT
    }

    pub(crate) const fn slot(self) -> usize {
        self.0 as usize
    }

    fn in_mount(self, mount: usize) -> Self {
        Self((mount * Self::PER_MOUNT + self.index()) as u16)
    }

    fn devices(self) -> Self {
        self.in_mount(1)
    }

    pub(crate) fn mount(self) -> usize {
        self.slot() / Self::PER_MOUNT
    }
}

pub enum RemoteObject<'a> {
    Open(RemoteHandle),
    Lookup(LookupHandle),
    Path(&'a [u8]),
}

pub enum RemoteEntry<'a> {
    Path(&'a [u8]),
    Anchored(LookupHandle, &'a [u8]),
}

pub enum LinkSource<'a> {
    Path(&'a [u8]),
    Held(LookupHandle),
}

/// An unopened object held by a filesystem adapter during pathname lookup.
#[derive(Clone, Copy)]
pub struct LookupHandle(pub(crate) u32, pub(crate) usize);

pub(crate) enum LookupNode {
    Temporary(TmpNode),
    Remote(LookupHandle, Stat, bool),
    Root,
}

impl LookupNode {
    pub(crate) fn node(&self) -> Node {
        match *self {
            Self::Temporary(node) => Node::temporary(node),
            Self::Remote(_, stat, _) => Node::Remote(stat, None),
            Self::Root => Node::Archive(File::ROOT),
        }
    }

    pub(crate) fn handle(&self) -> Option<LookupHandle> {
        if let Self::Remote(handle, ..) = *self { Some(handle) } else { None }
    }

    pub(crate) fn is_root(&self) -> bool {
        matches!(self, Self::Root | Self::Remote(LookupHandle(_, 0), _, true))
    }
}

#[derive(Default)]
pub struct MetadataChange {
    pub mode: Option<u32>,
    pub ownership: Option<(u32, u32)>,
    pub times: [TimeUpdate; 2],
}

#[derive(Clone, Copy)]
pub(crate) enum SpecialFile {
    Fifo,
    Socket,
}

#[derive(Clone, Copy)]
pub struct MapFileIdentity {
    pub device: u32,
    pub inode: u64,
    pub address: u32,
    pub offset: u64,
}

/// Operations the POSIX service requires from a 9P mount.
pub trait ArchivePort {
    fn has_open_files(&self) -> bool { false }
    fn reset_connection(&mut self) {}

    fn reopen(&mut self,_handle:RemoteHandle,_stat:Stat,_flags:u32)->Result<RemoteHandle,u32>{Err(crate::EOPNOTSUPP)}
    fn proc_mapping(&mut self, _lease: u32, _file: crate::filesystem::MapFileIdentity, _name: &[u8]) -> Result<(), u32> { Err(crate::EOPNOTSUPP) }
    fn proc_fds(&mut self, _pid:u32, _mask:u32, _exe:bool)->Result<(),u32>{Ok(())}
    fn read_entropy(&mut self, _output: &mut [u8]) -> Result<(), u32> {
        Err(crate::ENOSYS)
    }

    /// Copy the absolute storage mount path and report whether proc is mounted.
    fn cgroup_mount(&mut self) -> bool {false}
    fn boot_mount(&mut self, _output: &mut [u8]) -> Result<(usize, bool), u32> {
        Err(crate::ENOTSUP)
    }

    fn statvfs(&mut self, _object: RemoteObject<'_>) -> Result<crate::statvfs::StatVfs, u32> {
        Err(crate::ENOTSUP)
    }
    fn path_limit(&mut self, object: RemoteObject<'_>, limit: VolumeLimit) -> Result<u32, u32> {
        match limit {
            VolumeLimit::NameBytes => Ok(self.statvfs(object)?.f_namemax),
            _ => Err(EINVAL),
        }
    }
    fn nosuid(&mut self, _object: RemoteObject<'_>) -> Result<bool, u32> {
        Ok(false)
    }
    fn stat(&mut self, path: &[u8]) -> Result<Stat, u32>;
    fn lookup_stat(&mut self, path: &[u8], _metadata: LookupMetadata) -> Result<Stat, u32> {
        self.stat(path)
    }
    fn stat_child(&mut self, _directory: RemoteHandle, _name: &[u8]) -> Result<Option<Stat>, u32> {
        Ok(None)
    }
    fn symlink(&mut self, _entry: RemoteEntry<'_>, _target: &[u8], _access: FileAccess) -> Result<(), u32> {
        Err(EROFS)
    }
    fn read_link(&mut self, path: &[u8], output: &mut [u8]) -> Result<usize, u32>;
    fn open(&mut self, path: &[u8], stat: Stat, directory: bool) -> Result<RemoteHandle, u32>;
    fn open_flags(&mut self, path: &[u8], stat: Stat, flags: u32) -> Result<RemoteHandle, u32> {
        if flags & (O_WRONLY | O_RDWR | O_TRUNC) != 0 {
            return Err(EROFS);
        }
        self.open(path, stat, stat.st_mode & S_IFMT == S_IFDIR)
    }
    fn open_child(&mut self, _parent: RemoteHandle, _name: &[u8], _stat: Stat, _flags: u32) -> Result<RemoteHandle, u32> {
        Err(crate::ENOTSUP)
    }
    fn start_lookup(&mut self, _directory: RemoteHandle, _metadata: LookupMetadata) -> Result<Option<(LookupHandle, Stat, bool)>, u32> {
        Ok(None)
    }
    fn walk_lookup(&mut self, _parent: LookupHandle, _name: &[u8], _metadata: LookupMetadata) -> Result<(LookupHandle, Stat, bool), u32> {
        Err(crate::ENOTSUP)
    }
    fn read_lookup_link(&mut self, _link: LookupHandle, _output: &mut [u8]) -> Result<usize, u32> {
        Err(crate::ENOTSUP)
    }
    fn open_lookup(&mut self, _target: LookupHandle, _stat: Stat, _flags: u32) -> Result<RemoteHandle, u32> {
        Err(crate::ENOTSUP)
    }
    fn close_lookup(&mut self, _target: LookupHandle) {}
    fn create_file(
        &mut self, _path: &[u8], _access: FileAccess, _flags: u32,
    ) -> Result<(Stat, RemoteHandle), u32> {
        Err(EROFS)
    }
    fn create_lookup(
        &mut self, _parent: LookupHandle, _name: &[u8], _access: FileAccess, _flags: u32,
    ) -> Result<(Stat, RemoteHandle), u32> {
        Err(EROFS)
    }
    fn create_directory(&mut self, _entry: RemoteEntry<'_>, _access: FileAccess) -> Result<(), u32> {
        Err(EROFS)
    }
    fn create_fifo(&mut self, _entry: RemoteEntry<'_>, _access: FileAccess) -> Result<(), u32> {
        Err(EROFS)
    }
    fn create_device(&mut self, _entry: RemoteEntry<'_>, _access: FileAccess, _device: u32) -> Result<(), u32> {
        Err(EROFS)
    }
    fn create_socket(&mut self, _entry: RemoteEntry<'_>, _access: FileAccess) -> Result<(u32, u64), u32> {
        Err(EROFS)
    }
    fn unlink(&mut self, _path: &[u8], _directory: bool) -> Result<(), u32> {
        Err(EROFS)
    }
    fn unlink_lookup(&mut self, _parent: LookupHandle, _name: &[u8], _directory: bool) -> Result<(), u32> {
        Err(EROFS)
    }
    fn link(&mut self, _source: LinkSource<'_>, _target: RemoteEntry<'_>) -> Result<(), u32> {
        Err(EROFS)
    }
    fn rename(&mut self, _old: &[u8], _new: &[u8]) -> Result<(), u32> {
        Err(EROFS)
    }
    fn rename_entries(&mut self, _old: RemoteEntry<'_>, _new: RemoteEntry<'_>) -> Result<(), u32> {
        Err(EROFS)
    }
    fn writable_at(&mut self, _object: RemoteObject<'_>) -> Result<bool, u32> {
        Ok(self.writable())
    }
    fn writable(&self) -> bool {
        false
    }
    /// True only when this open object's storage has a stable byte image.
    fn immutable_file(&mut self, _handle: RemoteHandle) -> Result<bool, u32> {
        Ok(false)
    }
    fn shared_extent(&mut self, _handle: RemoteHandle, _writer: Option<RemoteHandle>) -> Result<Option<SharedExtent>, u32> {
        Ok(None)
    }
    fn release_extent(&mut self, _handle: RemoteHandle) -> Result<(), u32> { Ok(()) }
    fn write_extent(&mut self, _handle: RemoteHandle, _range: core::ops::Range<u32>) -> Result<(), u32> {
        Err(crate::ENOTSUP)
    }
    fn has_directory_anchor(&self, _handle: RemoteHandle) -> bool {
        false
    }
    /// Query the storage server without changing the open description's offset.
    fn seek_region(&mut self, _handle: RemoteHandle, _offset: u64, _whence: u32) -> Result<Option<u64>, u32> {
        Ok(None)
    }

    fn stat_open(&mut self, _handle: RemoteHandle) -> Result<Option<Stat>, u32> {
        Ok(None)
    }
    fn mark_accessed(&mut self, _handle: RemoteHandle) -> Result<(), u32> {
        Err(crate::ENOTSUP)
    }

    fn set_metadata(&mut self, _object: RemoteObject<'_>, _change: MetadataChange) -> Result<(), u32> {
        Err(EROFS)
    }
    fn resize(&mut self, _handle: RemoteHandle, _length: u64) -> Result<(), u32> {
        Err(EROFS)
    }
    fn allocate(&mut self, _handle: RemoteHandle, _range: core::ops::Range<u64>) -> Result<(), u32> {
        Err(crate::EOPNOTSUPP)
    }
    fn host_watch(
        &mut self,
        _object: Option<(RemoteObject<'_>, u64)>,
        _watch: crate::linux_inotify::HostWatch,
        _output: &mut [u8],
    ) -> Result<usize, u32> {
        Err(crate::EOPNOTSUPP)
    }

    fn supports_allocation(&mut self, _object: RemoteObject<'_>) -> Result<bool, u32> {
        Ok(false)
    }
    fn sync(&mut self, _handle: RemoteHandle, _data_only: bool) -> Result<(), u32> {
        Err(crate::ENOTSUP)
    }
    fn sync_storage(&mut self) -> Result<(), u32> {
        Ok(())
    }
    fn pty_read_state(&mut self, _handle: RemoteHandle) -> Result<Option<crate::pty::PtyReadState>, u32> {
        Err(crate::ENOTTY)
    }
    fn pty_attrs(
        &mut self, _handle: RemoteHandle, _change: Option<(u32, crate::termios::Termios)>,
    ) -> Result<crate::termios::Termios, u32> {
        Err(crate::ENOTTY)
    }

    fn read_pty(
        &mut self, _handle: RemoteHandle, _count: usize,
        _deliver: &mut dyn FnMut(&[u8]) -> Result<(), u32>,
    ) -> Result<usize, u32> {
        Err(EINVAL)
    }

    fn pty_control(&mut self, _handle: RemoteHandle, _control: crate::pty::PtyControl) -> Result<u32, u32> {
        Err(EINVAL)
    }
    fn write_pty_input(&mut self, handle: RemoteHandle, input: &[u8]) -> Result<(Result<usize, u32>, u32), u32> {
        let result = self.write(handle, 0, input);
        Ok((result, self.pty_control(handle, crate::pty::PtyControl::TakeEvents).unwrap_or(0)))
    }
    fn read(&mut self, handle: RemoteHandle, offset: u64, output: &mut [u8]) -> Result<usize, u32>;
    fn write(&mut self, _handle: RemoteHandle, _offset: u64, _input: &[u8]) -> Result<usize, u32> {
        Err(EROFS)
    }
    /// Returns bytes written, the continuation cookie, and whether EOF was observed.
    fn read_dir(
        &mut self, handle: RemoteHandle, offset: u64, output: &mut [u8], hide: &[&[u8]],
    ) -> Result<(usize, u64, bool), u32>;
    fn directory<'b>(&mut self, handle: RemoteHandle, output: &'b mut [u8; crate::protocol::ABSOLUTE_MEMBER_MAX]) -> Result<&'b [u8], u32>;
    /// Open the console already assigned by the boot environment.
    fn boot_console(&mut self) -> Result<[RemoteHandle; 2], u32> {
        Err(ENXIO)
    }
    fn read_terminal(
        &mut self, _handle: RemoteHandle, _count: usize, _ready: &[u8],
        _deliver: &mut dyn FnMut(&[u8]) -> Result<(), u32>,
    ) -> Result<usize, u32> {
        Err(ENXIO)
    }
    fn write_terminal(
        &mut self, _handle: RemoteHandle, _input: &[u8], _emit: &mut dyn FnMut(&[u8]),
    ) -> Result<usize, u32> {
        Err(ENXIO)
    }
    fn retain(&mut self, _handle: RemoteHandle) {}
    fn close(&mut self, handle: RemoteHandle);
    fn temporary(&mut self) -> Option<&mut dyn TemporaryPort> {
        None
    }

}

/// The POSIX namespace owns permissions and open offsets. This port owns
/// inode identity, directory mutations, and file bytes.
pub trait TemporaryPort {
    fn stat_birth(&mut self, node: TmpNode) -> Result<(Stat, Option<crate::stat::Timespec>), u32>;

    fn release_memfd(&mut self, node: TmpNode) -> Result<bool, u32>;
    fn shared_extent(&mut self, _node: TmpNode) -> Result<SharedExtent, u32> {
        Err(crate::ENOTSUP)
    }

    fn begin_request(&mut self) {}
    fn find(&mut self, path: &[u8]) -> Result<TmpNode, u32>;
    fn walk_child(&mut self, parent: TmpNode, name: &[u8]) -> Result<TmpNode, u32>;
    fn create_at(
        &mut self, parent: TmpNode, name: &[u8], access: FileAccess, directory: bool, live: &dyn Fn() -> TmpPins,
    ) -> Result<TmpNode, u32>;
    fn create_unnamed(&mut self, access: FileAccess, live: &dyn Fn() -> TmpPins) -> Result<TmpNode, u32>;
    fn file_seals(&mut self, node: TmpNode, op: u32, arg: u32) -> Result<u32, u32>;
    fn create_socket_at(
        &mut self, parent: TmpNode, name: &[u8], access: FileAccess, live: &dyn Fn() -> TmpPins,
    ) -> Result<u64, u32>;
    fn create_fifo_at(
        &mut self, parent: TmpNode, name: &[u8], access: FileAccess, live: &dyn Fn() -> TmpPins,
    ) -> Result<(), u32>;
    fn create_device_at(
        &mut self, parent: TmpNode, name: &[u8], access: FileAccess, device: u32, live: &dyn Fn() -> TmpPins,
    ) -> Result<(), u32>;
    fn symlink_at(
        &mut self, parent: TmpNode, name: &[u8], target: &[u8], access: FileAccess, live: &dyn Fn() -> TmpPins,
    ) -> Result<(), u32>;
    fn unlink_at(&mut self, parent: TmpNode, name: &[u8], directory: bool) -> Result<(), u32>;
    fn link_at(&mut self, node: TmpNode, parent: TmpNode, name: &[u8]) -> Result<(), u32>;
    fn rename_at(&mut self, old: (TmpNode, &[u8]), new: (TmpNode, &[u8])) -> Result<(), u32>;
    fn stat(&mut self, node: TmpNode) -> Result<Stat, u32>;
    fn identity(&mut self,node:TmpNode)->Result<(u32,u64),u32>{
        self.stat(node).map(|s|(s.st_dev,s.st_ino))
    }
    fn statvfs(&mut self, node: TmpNode, live: TmpPins) -> Result<crate::statvfs::StatVfs, u32>;
    fn stat_child(&mut self, directory: TmpNode, name: &[u8]) -> Result<Stat, u32>;
    fn is_symlink(&mut self, node: TmpNode) -> bool;
    fn read_link(&mut self, node: TmpNode, output: &mut [u8]) -> Result<usize, u32>;
    fn chmod(&mut self, node: TmpNode, mode: u32) -> Result<(), u32>;
    fn mark_accessed(&mut self, node: TmpNode) -> Result<(), u32>;
    fn set_times(&mut self, node: TmpNode, times: [crate::stat::TimeUpdate; 2]) -> Result<(), u32>;
    fn chown(&mut self, node: TmpNode, uid: u32, gid: u32) -> Result<(), u32>;
    fn resize(&mut self, node: TmpNode, length: u64) -> Result<(), u32>;
    fn truncate_on_open(&mut self, node: TmpNode) -> Result<(), u32>;
    fn allocate(&mut self, node: TmpNode, range: core::ops::Range<u64>) -> Result<(), u32>;
    fn supports_allocation(&mut self, _node: TmpNode) -> Result<bool, u32> {
        Ok(true)
    }
    fn sync(&mut self, node: TmpNode, data_only: bool) -> Result<(), u32>;
    fn read(&mut self, node: TmpNode, offset: u64, output: &mut [u8]) -> Result<usize, u32>;
    fn write(&mut self, node: TmpNode, offset: u64, input: &[u8], append: bool) -> Result<(usize, u64), u32>;
    fn directory_path<'b>(
        &mut self, node: TmpNode, mount: &[u8], output: &'b mut [u8],
    ) -> Result<&'b [u8], u32>;
    fn read_dir(&mut self, node: TmpNode, cursor: u64, output: &mut [u8], parent: u64) -> Result<(usize, u64), u32>;
}

impl TemporaryPort for TmpFs<'_> {
    fn release_memfd(&mut self, node: TmpNode) -> Result<bool, u32> {
        Ok(TmpFs::release_memfd(self, node))
    }
    fn stat_birth(&mut self, node: TmpNode) -> Result<(Stat, Option<crate::stat::Timespec>), u32> {
        Ok((TmpFs::stat(self, node), self.birth_time(node)))
    }
    fn file_seals(&mut self, node: TmpNode, op: u32, arg: u32) -> Result<u32, u32> {
        TmpFs::file_seals(self, node, op, arg)
    }
    fn create_unnamed(&mut self, access: FileAccess, live: &dyn Fn() -> TmpPins) -> Result<TmpNode, u32> {
        TmpFs::create_unnamed(self, access, live)
    }

    fn shared_extent(&mut self, node: TmpNode) -> Result<SharedExtent, u32> {
        TmpFs::shared_extent(self, node)
    }

    fn find(&mut self, path: &[u8]) -> Result<TmpNode, u32> { TmpFs::find(self, path) }

    fn walk_child(&mut self, parent: TmpNode, name: &[u8]) -> Result<TmpNode, u32> {
        self.walk(parent, name)
    }

    fn create_at(
        &mut self, parent: TmpNode, name: &[u8], access: FileAccess, directory: bool, live: &dyn Fn() -> TmpPins,
    ) -> Result<TmpNode, u32> {
        TmpFs::create_at(self, parent, name, access, directory, live)
    }

    fn create_socket_at(
        &mut self, parent: TmpNode, name: &[u8], access: FileAccess, live: &dyn Fn() -> TmpPins,
    ) -> Result<u64, u32> {
        let node = self.create_special_at(parent, name, access, S_IFSOCK, 0, live)?;
        Ok(TmpFs::stat(self, node).st_ino)
    }

    fn create_fifo_at(
        &mut self, parent: TmpNode, name: &[u8], access: FileAccess, live: &dyn Fn() -> TmpPins,
    ) -> Result<(), u32> {
        self.create_special_at(parent, name, access, S_IFIFO, 0, live).map(|_| ())
    }

    fn create_device_at(
        &mut self, parent: TmpNode, name: &[u8], access: FileAccess, device: u32, live: &dyn Fn() -> TmpPins,
    ) -> Result<(), u32> {
        self.create_special_at(parent, name, access, access.mode & S_IFMT, device, live).map(|_| ())
    }

    fn symlink_at(
        &mut self, parent: TmpNode, name: &[u8], target: &[u8], access: FileAccess, live: &dyn Fn() -> TmpPins,
    ) -> Result<(), u32> {
        TmpFs::symlink_at(self, parent, name, target, access, live).map(|_| ())
    }

    fn unlink_at(&mut self, parent: TmpNode, name: &[u8], directory: bool) -> Result<(), u32> {
        TmpFs::unlink_at(self, parent, name, directory)
    }
    fn link_at(&mut self, node: TmpNode, parent: TmpNode, name: &[u8]) -> Result<(), u32> {
        TmpFs::link_at(self, node, parent, name)
    }
    fn rename_at(&mut self, old: (TmpNode, &[u8]), new: (TmpNode, &[u8])) -> Result<(), u32> {
        TmpFs::rename_at(self, old, new)
    }
    fn stat(&mut self, node: TmpNode) -> Result<Stat, u32> { Ok(TmpFs::stat(self, node)) }

    fn statvfs(&mut self, _: TmpNode, live: TmpPins) -> Result<crate::statvfs::StatVfs, u32> {
        Ok(TmpFs::statvfs(self, live))
    }
    fn stat_child(&mut self, directory: TmpNode, name: &[u8]) -> Result<Stat, u32> {
        Ok(TmpFs::stat(self, self.walk(directory, name)?))
    }
    fn is_symlink(&mut self, node: TmpNode) -> bool { TmpFs::is_symlink(self, node) }

    fn read_link(&mut self, node: TmpNode, output: &mut [u8]) -> Result<usize, u32> {
        TmpFs::read_link(self, node, output)
    }

    fn chmod(&mut self, node: TmpNode, mode: u32) -> Result<(), u32> {
        let now = self.now()?;
        self.check_chmod(node, mode)?;
        TmpFs::chmod(self, node, mode, now);
        Ok(())
    }

    fn chown(&mut self, node: TmpNode, uid: u32, gid: u32) -> Result<(), u32> {
        let now = self.now()?;
        TmpFs::chown(self, node, uid, gid, now);
        Ok(())
    }

    fn mark_accessed(&mut self, node: TmpNode) -> Result<(), u32> {
        TmpFs::mark_accessed(self, node)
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

    fn truncate_on_open(&mut self, node: TmpNode) -> Result<(), u32> {
        TmpFs::truncate_on_open(self, node)
    }

    fn allocate(&mut self, node: TmpNode, range: core::ops::Range<u64>) -> Result<(), u32> {
        TmpFs::allocate(self, node, range.end)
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
    pub(crate) fn temporary(inode: TmpNode) -> Self { Self::Tmp(inode, None) }

    /// Identify a backing object independently of its pathname or open handle.
    pub(crate) fn identity(self) -> (u32, u64) {
        match self {
            Self::Archive(file) => (u32::MAX - 1, file.inode()),
            Self::Tmp(node, _) | Self::TmpDevice(node, _) => (u32::MAX, node.0 as u64 + 1),
            Self::Remote(stat, _) | Self::RemoteDevice(stat, ..) => (stat.st_dev, stat.st_ino),
        }
    }

    pub(crate) fn is_directory(self) -> bool {
        match self {
            Self::Archive(file) => file.is_directory(),
            Self::Remote(stat, _) => stat.st_mode & S_IFMT == S_IFDIR,
            Self::Tmp(node, _) => node.is_directory(),
            Self::TmpDevice(..) | Self::RemoteDevice(..) => false,
        }
    }

    pub(crate) fn tmp_pin(self) -> TmpPins {
        match self {
            Self::Tmp(node, _) | Self::TmpDevice(node, _) => node.pin(),
            _ => TmpPins::EMPTY,
        }
    }

    /// Identity is stable while any open description of this file is live.
    pub(crate) fn locking_file(self) -> Option<LockFile> {
        match self {
            Self::Archive(file) if file.access.mode & S_IFMT == S_IFREG => {
                Some(LockFile { namespace: 0, inode: file.inode() })
            }
            Self::Tmp(node, _) if !node.is_directory() => {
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
            Self::TmpDevice(_, device) | Self::RemoteDevice(_, _, device) => Some(device.handle),
            _ => None,
        }
    }

    pub(crate) fn is_pty(self) -> bool {
        self.connected_device().is_some_and(crate::pty::PtyId::is_pty_device)
    }

    pub(crate) fn pty_slave(self) -> Option<crate::pty::PtyId> {
        self.connected_device().and_then(crate::pty::PtyId::from_slave_device)
    }

    pub(crate) fn connected_device(self) -> Option<u32> {
        match self {
            Self::Remote(stat, _) if stat.st_dev == DEV_MOUNT_ID && stat.st_mode & S_IFMT == S_IFCHR => {
                Some(stat.st_rdev)
            }
            Self::TmpDevice(_, device) | Self::RemoteDevice(_, _, device) => Some(device.rdev),
            _ => None,
        }
    }

    fn backing_mount(self) -> usize {
        match self {
            Self::Remote(s, _) => network_mount(s.st_dev).unwrap_or(usize::from(s.st_dev == DEV_MOUNT_ID)),
            _ => 0,
        }
    }

    pub(crate) fn is_device_mount(self) -> bool {
        matches!(self, Self::Remote(stat, _) if stat.st_dev == DEV_MOUNT_ID)
    }

    pub(crate) fn is_device_stream(self) -> bool {
        matches!(self, Self::TmpDevice(..) | Self::RemoteDevice(..))
            || (self.is_device_mount() && !self.is_directory())
    }

    pub(crate) fn supports_synchronized_io(self, mode: u32) -> bool {
        mode & S_IFMT == S_IFREG && !self.is_device_mount()
    }

    pub(crate) fn supports_file_sync(self) -> bool {
        match self {
            Self::Archive(_) | Self::Tmp(..) => true,
            Self::Remote(stat, Some(_)) => !self.is_device_mount() || stat.st_mode & S_IFMT == S_IFREG,
            _ => false,
        }
    }

    pub(crate) fn supports_async_io(self, mode: u32) -> bool {
        mode & S_IFMT == S_IFREG && !self.is_device_stream()
    }

    pub(crate) fn terminal_device(self) -> Option<TerminalDevice> {
        self.connected_device().and_then(TerminalDevice::from_rdev)
    }

    pub(crate) fn is_terminal_alias(self, device: u32) -> bool {
        matches!(self, Self::Tmp(..) | Self::Remote(..))
            && self.backing_mount() == 0
            && device == TTY_RDEV
    }
}

mod notifications;
pub(crate) mod proc_links;

pub(crate) struct FileSystem<'a, D: BlockDevice> {
    pub(crate) proc_links:proc_links::ProcLinks,
    pub(crate) mounts:crate::pathname::mounts::MountNamespaces,
    sealable_inodes:[u64;crate::tmpfs::NODES],
    pub(crate) notices:crate::linux_inotify::Hub,
    locations: notifications::Locations,
    archive: Archive<D>,
    remote: Option<&'a mut dyn ArchivePort>,
    devices: Option<&'a mut dyn ArchivePort>,
    pub(crate) networks: [Option<&'a mut dyn ArchivePort>; dcpu32_os_abi::NETWORK_NAMESPACES],
    pub(crate) network_group: usize,
    pub(crate) closed_network_file: bool,
    device_page_owner: u32,
    pty_events: Option<fn(u32, u32)>,
    pub(crate) console_atime: crate::stat::Timespec,
    tmp: TmpFs<'a>,
}

pub(crate) const REMOTE_MOUNTS: usize = 2 + dcpu32_os_abi::NETWORK_NAMESPACES;
pub(crate) type ReleasedRemote = [u64; REMOTE_MOUNTS];
pub(crate) const NETWORK_DEVICE: u32 = 0x4e45_5400;

pub(crate) fn network_mount(device: u32) -> Option<usize> {
    let group = device.checked_sub(NETWORK_DEVICE)? as usize;
    (group < dcpu32_os_abi::NETWORK_NAMESPACES).then_some(2 + group)
}

const TMP_MOUNT: &[u8] = b"tmp";
const TMP_PREFIX: &[u8] = b"tmp/";
pub(crate) const DEV_MOUNT_ID: u32 = 5;
pub(crate) const DEV_MOUNT: &[u8] = b"dev";
pub(crate) const DEV_PREFIX: &[u8] = b"dev/";
pub(crate) const NULL_RDEV: u32 = 0;
pub(crate) const SYSNAME_RDEV:u32=0x0001_0002;
pub(crate) const ENTROPY_RDEV: u32 = 0x0001_0001;
const ROOT_END: u64 = 1 << 33;
const ROOT_AFTER_TMP: u64 = ROOT_END + 1;
const ROOT_AFTER_DEV: u64 = ROOT_END + 2;

impl<'a, D: BlockDevice> FileSystem<'a, D> {
    pub(crate) fn path_limit(
        &mut self, node: Node, resolved: Option<RemoteObject<'_>>, limit: VolumeLimit,
    ) -> Result<u32, u32> {
        if node.is_device_mount() && matches!(limit, VolumeLimit::CreateSymlinks) {
            return Ok(0);
        }
        if let Node::Tmp(slot, _) = node {
            if self.sealable_inodes.get(slot.0).copied().unwrap_or(0) != 0
                && matches!(limit, VolumeLimit::FileSizeBits | VolumeLimit::AllocationBytes)
                && self.temp().identity(slot)?.1 == self.sealable_inodes[slot.0]
            {
                return Ok(match limit {
                    VolumeLimit::FileSizeBits => crate::config::signed_file_size_bits(u64::from(
                        dcpu32_os_abi::vm::END - dcpu32_os_abi::vm::START,
                    )),
                    _ => dcpu32_os_abi::vm::PAGE_SIZE,
                });
            }
        }
        let value = match node {
            Node::Tmp(node, _) | Node::TmpDevice(node, _) => node.path_limit(limit),
            Node::Archive(file) if !file.is_root() || self.remote.is_none() => {
                crate::archive::path_limit(limit, self.archive.statvfs().f_blocks)
            }
            _ => self.mount_at(node.backing_mount())?
                .path_limit(Self::remote_stat_object(node, resolved)?, limit)?,
        };
        match (limit, value) {
            (VolumeLimit::CreateSymlinks, supported) => Ok(supported),
            (_, 0) => Err(EINVAL),
            (VolumeLimit::NameBytes, bytes) => Ok(bytes.min(crate::dirent::NAME_MAX as u32)),
            _ => Ok(value),
        }
    }

    pub(crate) fn statvfs(
        &mut self, node: Node, resolved: Option<RemoteObject<'_>>, live: TmpPins,
    ) -> Result<crate::statvfs::StatVfs, u32> {
        if let Node::Tmp(node, _) | Node::TmpDevice(node, _) = node {
            return self.temp().statvfs(node, live);
        }
        if matches!(node, Node::Archive(file) if !file.is_root() || self.remote.is_none()) {
            return Ok(self.archive.statvfs());
        }
        if node.is_device_mount() {
            return self.device_statvfs();
        }
        let object = Self::remote_stat_object(node, resolved)?;
        self.mount_at(node.backing_mount())?.statvfs(object)
    }

    pub(crate) fn device_statvfs(&mut self) -> Result<crate::statvfs::StatVfs, u32> {
        self.mount(true)?.statvfs(RemoteObject::Path(DEV_MOUNT))
    }

    pub(crate) fn mount_points(&mut self, output: &mut [u8; crate::statvfs::MOUNT_POINTS_MAX]) -> Result<usize, u32> {
        let mut names = b"/\0/tmp\0".as_slice();
        if self.devices.is_some() {
            names = b"/\0/tmp\0/dev\0";
        }
        output[..names.len()].copy_from_slice(names);
        let mut end = names.len();
        if self.networks[self.network_group].is_some() {
            output[end..end + 5].copy_from_slice(b"/net\0");
            end += 5;
        }
        if let Some(port) = self.remote.as_deref_mut() {
            let (len, proc) = match port.boot_mount(&mut output[end..end + dcpu32_os_abi::BOOT_MOUNT_PATH_BYTES]) {
                Err(crate::ESRCH) => return Ok(end),
                result => result?,
            };
            if !(1..dcpu32_os_abi::BOOT_MOUNT_PATH_BYTES).contains(&len) {
                return Err(crate::EIO);
            }
            if len > 1 {
                end += len;
                output[end] = 0;
                end += 1;
            }
            if proc {
                let entry = b"/proc\0";
                output[end..end + entry.len()].copy_from_slice(entry);
                end += entry.len();
            }
            if port.cgroup_mount() {
                let entry=b"/sys/fs/cgroup\0";
                output[end..end+entry.len()].copy_from_slice(entry);
                end+=entry.len();
            }
        }
        Ok(end)
    }

    pub(crate) fn add_notice(
        &mut self,
        instance: usize,
        node: Node,
        resolved: Option<RemoteObject<'_>>,
        stat: Stat,
        mask: u32,
    ) -> Result<i32, u32> {
        use crate::linux_inotify::{HostWatch, Id};
        let id = Id(stat.st_dev, stat.st_ino);
        if !crate::ninep::host_export_inode(stat.st_dev, stat.st_ino) {
            return self
                .notices
                .get_mut(instance)
                .add(id, node.is_directory(), mask);
        }
        let mount = self.remote.as_deref_mut().ok_or(crate::ENODEV)?;
        let object = Self::remote_stat_object(node, resolved)?;
        let queue = self.notices.get_mut(instance);
        let wd = queue.install(id, node.is_directory(), mask, |_, candidate| {
            let mut selected = [0; 4];
            let n = mount.host_watch(
                Some((object, stat.st_ino)),
                HostWatch::new(HostWatch::ADD, instance, candidate, mask),
                &mut selected,
            )?;
            if n != selected.len() {
                return Err(crate::EIO);
            }
            Ok((i32::from_le_bytes(selected), mask))
        })?;
        queue.has_host = true;
        Ok(wd)
    }

    pub(crate) fn remove_notice(&mut self, instance: usize, wd: i32) -> Result<(), u32> {
        use crate::linux_inotify::HostWatch;
        if self.notices.get(instance).host_wd(wd) {
            self.mount(false)?.host_watch(
                None,
                HostWatch::new(HostWatch::REMOVE, instance, wd, 0),
                &mut [],
            )?;
            self.notices.get_mut(instance).forget(wd)
        } else {
            self.notices.get_mut(instance).remove(wd)
        }
    }

    pub(crate) fn close_notice_instance(&mut self, instance: usize) {
        use crate::linux_inotify::HostWatch;
        if self.notices.get(instance).has_host {
            let _ = self.mount(false).and_then(|mount| {
                mount.host_watch(
                    None,
                    HostWatch::new(HostWatch::CLOSE, instance, 0, 0),
                    &mut [],
                )
            });
        }
        self.notices.close(instance);
    }

    pub(crate) fn collect_notices(&mut self, instance: usize) -> Result<(), u32> {
        use crate::linux_inotify::HostWatch;
        if !self.notices.get(instance).has_host {
            return Ok(());
        }
        let mut bytes = [0; 1024];
        let n = self.mount(false)?.host_watch(
            None,
            HostWatch::new(HostWatch::READ, instance, 0, 0),
            &mut bytes,
        )?;
        self.notices.get_mut(instance).ingest(&bytes[..n])
    }

    fn remote_stat_object(node: Node, resolved: Option<RemoteObject<'_>>) -> Result<RemoteObject<'_>, u32> {
        match node {
            Node::Remote(_, Some(handle)) if !node.is_device_mount() => Ok(RemoteObject::Open(handle)),
            Node::RemoteDevice(_, inode, _) => Ok(RemoteObject::Open(inode)),
            Node::Remote(..) if !node.is_device_mount() => resolved.ok_or(EBADF),
            Node::Archive(file) if file.is_root() => Ok(RemoteObject::Path(b"")),
            _ => Err(crate::ENOTSUP),
        }
    }

    pub(crate) const fn new(device: D) -> Self {
        Self { mounts: crate::pathname::mounts::MountNamespaces::new(), sealable_inodes:[0;crate::tmpfs::NODES],proc_links:proc_links::ProcLinks::new(), notices:crate::linux_inotify::Hub::new(), locations: notifications::Locations::new(), archive: Archive::new(device), remote: None, devices: None, networks: [const { None }; dcpu32_os_abi::NETWORK_NAMESPACES], network_group: 0, closed_network_file: false, device_page_owner: dcpu32_os_abi::SERVER_PID, pty_events: None,
            console_atime: crate::stat::Timespec::new(0, 0), tmp: TmpFs::new(&mut []) }
    }

    pub(crate) const fn set_pty_events(&mut self, deliver: fn(u32, u32)) {
        self.pty_events = Some(deliver);
    }

    pub(crate) fn set_tmpfs(&mut self, ram: &'a mut [u8]) {
        self.tmp = TmpFs::new(ram);
    }

    pub(crate) fn install_shared_tmpfs(&mut self, ram: crate::SharedTmpRam) -> Result<(), u32> {
        self.tmp.install_shared_ram(ram)
    }

    pub(crate) fn shared_tmp_extent(&mut self, node: Node) -> Result<Option<(u32, SharedExtent)>, u32> {
        let Node::Tmp(node, _) = node else { return Ok(None); };
        if let Some(remote) = self.remote.as_deref_mut().and_then(ArchivePort::temporary) {
            return Ok(Some((dcpu32_os_abi::ARCHIVE_PID, remote.shared_extent(node)?)));
        }
        Ok(Some((dcpu32_os_abi::SERVER_PID, self.tmp.shared_extent(node)?)))
    }

    pub(crate) fn shared_remote_extent(
        &mut self, node: Node, writer: Option<RemoteHandle>,
    ) -> Result<Option<(u32, SharedExtent)>, u32> {
        let Node::Remote(_, Some(handle)) = node else { return Ok(None); };
        if handle.mount() >= 2 { return Ok(None); }
        let devices = node.is_device_mount();
        let owner = if devices { self.device_page_owner } else { dcpu32_os_abi::ARCHIVE_PID };
        Ok(self.mount(devices)?.shared_extent(handle, writer)?.map(|extent| (owner, extent)))
    }

    pub(crate) fn release_remote_extent(&mut self, node: Node) -> Result<(), u32> {
        match node {
            Node::Remote(_, Some(handle)) => self.mount_at(node.backing_mount())?.release_extent(handle),
            _ => Ok(()),
        }
    }

    pub(crate) fn realtime(&self) -> Result<crate::stat::Timespec, u32> {
        self.tmp.now()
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
        self.proc_links.current=false;
        if let Some(tmp) = self.remote.as_deref_mut().and_then(ArchivePort::temporary) {
            tmp.begin_request();
        }
    }

    pub(crate) fn set_devices(
        &mut self, devices: &'a mut dyn ArchivePort, page_owner: u32,
    ) -> Result<[RemoteHandle; 2], u32> {
        if self.devices.is_some() {
            return Err(EBUSY);
        }
        let console = devices.boot_console()?.map(RemoteHandle::devices);
        self.device_page_owner = page_owner;
        self.devices = Some(devices);
        Ok(console)
    }

    pub(crate) fn pty_poll(&mut self, node: Node) -> Option<i16> {
        use crate::{poll::POLLERR, pty::PtyControl};
        if !node.is_pty() {
            return None;
        }
        Some(self.pty_control(node, PtyControl::Events).ok()
            .and_then(|events| i16::try_from(events).ok()).unwrap_or(POLLERR))
    }

    pub(crate) fn user_message_poll(&mut self, node: Node, readable: bool, writable: bool) -> Option<i16> {
        use crate::poll::{POLLERR, POLLHUP, POLLOUT, READ_EVENTS};
        use crate::ninep::{PM_QUEUE_RDEV, USER_CAPTURE_RDEV, USER_CARET_BLINK_RDEV, USER_EVENT_RDEV, USER_KEYBOARD_RDEV, USER_SEND_RDEV};

        let Node::Remote(stat, Some(handle)) = node else { return None; };
        if stat.st_dev != DEV_MOUNT_ID || stat.st_mode & S_IFMT != crate::stat::S_IFCHR
            || (stat.st_rdev == USER_CAPTURE_RDEV && writable)
            || !matches!(stat.st_rdev, PM_QUEUE_RDEV | USER_CAPTURE_RDEV | USER_EVENT_RDEV | USER_SEND_RDEV | USER_KEYBOARD_RDEV | USER_CARET_BLINK_RDEV)
        {
            return None;
        }
        Some(if !readable {
            POLLOUT
        } else {
            match self.mount(true).and_then(|mount| mount.stat_open(handle)) {
                Ok(Some(stat)) => if stat.st_size != 0 { READ_EVENTS } else { 0 },
                Err(EBADF) => POLLHUP,
                Ok(None) | Err(_) => POLLERR,
            }
        })
    }

    fn mount(&mut self, devices: bool) -> Result<&mut (dyn ArchivePort + 'a), u32> {
        self.mount_at(usize::from(devices))
    }

    fn mount_at(&mut self, index: usize) -> Result<&mut (dyn ArchivePort + 'a), u32> {
        let mount = match index {
            0 => &mut self.remote,
            1 => &mut self.devices,
            n => self.networks.get_mut(n - 2).ok_or(EBADF)?,
        };
        mount.as_deref_mut().ok_or(EBADF)
    }

    pub(crate) fn read_entropy(&mut self, output: &mut [u8]) -> Result<(), u32> {
        self.devices.as_deref_mut().ok_or(crate::ENOSYS)?.read_entropy(output)
    }

    pub(crate) fn close_released(&mut self, released: ReleasedRemote) {
        self.close_notices(released);
        for (mount, mut closed) in released.into_iter().enumerate() {
            if closed == 0 { continue; }
            let Ok(port) = self.mount_at(mount) else { continue; };
            while closed != 0 {
                let index = closed.trailing_zeros();
                closed &= !(1 << index);
                let handle = RemoteHandle::new(index as usize);
                port.close(handle);
            }
        }
    }

    pub(crate) fn close_pty_masters(&mut self, mut masters: u32, mut hangup: impl FnMut(u32)) {
        let Ok(port) = self.mount(true) else { return; };
        while masters != 0 {
            let handle = RemoteHandle::new(masters.trailing_zeros() as usize);
            masters &= masters - 1;
            let id = port.pty_control(handle, crate::pty::PtyControl::Name);
            port.close(handle);
            if let Ok(id) = id {
                hangup(id);
            }
        }
    }

    pub(crate) fn live_directory(&self, node: Node) -> bool {
        if node.backing_mount() >= 2 { return node.is_directory(); }
        matches!(node, Node::Remote(..)) && !node.is_device_mount()
            && self.remote.as_ref().is_some_and(|port| {
                port.writable() || node.remote_handle().is_some_and(|handle| port.has_directory_anchor(handle))
            })
    }

    pub(crate) fn working_directory(
        &mut self, found: ResolvedEntry<'_>, credentials: &Credentials,
    ) -> Result<WorkingDirectory, u32> {
        let mount = match &found {
            ResolvedEntry::Path(path) => path.mount,
            ResolvedEntry::Anchored { mount, .. } | ResolvedEntry::Walked { mount, .. } => *mount,
            ResolvedEntry::Child { .. } => 0,
        };
        let node = found.existing()?;
        if !node.is_directory() {
            return Err(ENOTDIR);
        }
        if self.live_directory(node) || matches!(found.remote_object(), Some(RemoteObject::Lookup(_))) {
            let OpenTarget::File(directory) = self.open(None, found, credentials, O_SEARCH, 0, || TmpPins::EMPTY, || Err(ENXIO))? else {
                return Err(ENOTDIR);
            };
            return Ok(WorkingDirectory::held(directory).in_mount(mount));
        }
        self.require_access(credentials.effective(), node, EXECUTE)?;
        match (node, found) {
            (Node::Tmp(node, _), _) => Ok(WorkingDirectory::held(Node::temporary(node)).in_mount(mount)),
            (_, ResolvedEntry::Path(found)) => Ok(WorkingDirectory::at(node, found.path).in_mount(mount)),
            _ => Err(EBADF),
        }
    }

    pub(crate) fn retain_cwd(&mut self, handle: RemoteHandle) {
        if let Ok(port) = self.mount_at(handle.mount()) {
            port.retain(handle);
        }
    }

    pub(crate) fn release_remote(&mut self, handle: RemoteHandle) {
        self.closed_network_file |= handle.mount() > 2;
        if let Ok(port) = self.mount_at(handle.mount()) {
            port.close(handle);
        }
    }

    pub(crate) fn entry(&mut self, path: &[u8]) -> Result<Node, u32> {
        self.lookup_entry(path, LookupMetadata::Full)
    }

    pub(crate) fn lookup_entry(&mut self, path: &[u8], metadata: LookupMetadata) -> Result<Node, u32> {
        self.proc_path(path)?;
        if path.is_empty() {
            Ok(Node::Archive(File::ROOT))
        } else if path == TMP_MOUNT {
            Ok(Node::temporary(TmpNode::ROOT))
        } else if let Some(name) = path.strip_prefix(TMP_PREFIX) {
            // A partial 9P walk cannot report the failing component's errno.
            TmpFs::check_name(name.rsplit(|&byte| byte == b'/').next().unwrap())?;
            self.temp().find(name).map(Node::temporary)
        } else if let Some(port) = self.networks[self.network_group].as_deref_mut()
            .filter(|_| path == b"net" || path.starts_with(b"net/")) {
            port.lookup_stat(path, metadata).map(|stat| Node::Remote(stat, None))
        } else if let Some(port) = self.devices.as_deref_mut()
            .filter(|_| path == DEV_MOUNT || path.starts_with(DEV_PREFIX))
        {
            port.lookup_stat(path, metadata).map(|stat| Node::Remote(stat, None))
        } else if let Some(port) = self.remote.as_deref_mut() {
            port.lookup_stat(path, metadata).map(|stat| Node::Remote(stat, None))
        } else {
            self.archive.entry(path).map(Node::Archive)
        }
    }

    pub(crate) fn named_object_entry<'b>(&mut self, parent: TmpNode, name: &'b [u8]) -> Result<ResolvedEntry<'b>, u32> {
        let node = match self.temp().walk_child(parent, name) {
            Ok(node) => Some(Node::temporary(node)),
            Err(ENOENT) => None,
            Err(error) => return Err(error),
        };
        Ok(ResolvedEntry::Child { parent: Node::temporary(parent), name, node })
    }

    pub(crate) fn release_memfds(&mut self, mut unused: u64) {
        while unused != 0 {
            let index = unused.trailing_zeros() as usize;
            unused &= unused - 1;
            if self.sealable_inodes[index] != 0 && self.temp().release_memfd(TmpNode(index)) == Ok(true) {
                self.sealable_inodes[index] = 0;
            }
        }
    }

    pub(crate) fn is_memfd(&self,node:Node,ino:u64)->bool{
        matches!(node,Node::Tmp(t, _) if ino!=0 && self.sealable_inodes.get(t.0)==Some(&ino))
    }

    pub(crate) fn file_seals(&mut self, node: Node, op: u32, arg: u32) -> Result<u32, u32> {
        let Node::Tmp(node, _) = node else { return Err(EINVAL); };
        self.temp().file_seals(node, op, arg)
    }

    pub(crate) fn open_memfd(&mut self, credentials: &Credentials, flags: u32, live: &dyn Fn() -> TmpPins) -> Result<OpenTarget, u32> {
        let access = FileAccess { mode: 0o600, uid: credentials.user.effective, gid: credentials.group.effective };
        let node = self.temp().create_unnamed(access, live)?;
        self.temp().file_seals(node, crate::memfd::INIT, flags)?;
        self.sealable_inodes[node.0]=self.temp().identity(node)?.1;
        Ok(OpenTarget::File(Node::temporary(node)))
    }

    pub(crate) fn open_unnamed(&mut self, credentials: &Credentials, live: &dyn Fn() -> TmpPins) -> Result<OpenTarget, u32> {
        let root = Node::temporary(TmpNode::ROOT);
        self.change_entry(credentials, root, None)?;
        let access = credentials.creation_access(0o600, false, self.access(root)?);
        self.temp().create_unnamed(access, live).map(|node| OpenTarget::File(Node::temporary(node)))
    }

    pub(crate) fn initialize_semaphore(&mut self, node: Node, value: u32) -> Result<(), u32> {
        let Node::Tmp(node, _) = node else { return Err(EINVAL); };
        match self.temp().write(node, 0, &value.to_le_bytes(), false)? {
            (4, 4) => Ok(()),
            _ => Err(crate::EIO),
        }
    }

    fn open_inner(
        &mut self, found: &ResolvedEntry<'_>, credentials: &Credentials, flags: u32, mode: u32,
        live: impl Fn() -> TmpPins, open_terminal: impl FnOnce() -> Result<Option<crate::pty::PtyId>, u32>,
    ) -> Result<OpenTarget, u32> {
        let (node, parent, requires_directory, name) = found.parts();
        let create = flags & O_CREAT != 0;
        let access = flags & O_ACCMODE;
        let directory = requires_directory || flags & O_DIRECTORY != 0 || access == O_SEARCH;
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
            || (truncate && !writable && node.is_none())
        {
            return Err(EINVAL);
        }
        let node = match node {
            Some(_) if create && flags & O_EXCL != 0 => return Err(EEXIST),
            Some(node) => node,
            None if create && !directory => {
                self.change_entry(credentials, parent, None)?;
                let access = credentials.creation_access(mode, false, self.access(parent)?);
                if let Node::Tmp(directory, _) = parent {
                    return self.temp().create_at(directory, name.basename()?, access, false, &live)
                        .map(|node| OpenTarget::File(Node::temporary(node)));
                }
                if parent.is_device_mount() {
                    return Err(EROFS);
                }
                let mount = self.remote.as_deref_mut().ok_or(EROFS)?;
                let (stat, handle) = match name {
                    EntryName::AnchoredChild { parent, name, .. } => mount.create_lookup(parent, name, access, flags)?,
                    _ => mount.create_file(name.member()?, access, flags)?,
                };
                return Ok(OpenTarget::File(Node::Remote(stat, Some(handle))));
            }
            None => return Err(ENOENT),
        };
        if self.is_symlink(node) {
            return Err(ELOOP);
        }
        if directory && !node.is_directory() {
            return Err(ENOTDIR);
        }
        if node.is_directory() && (create || writable || access == O_EXEC) {
            return Err(EISDIR);
        }
        let metadata = self.access(node)?;
        credentials.effective().permits(metadata, rights)?;
        if flags & O_RSYNC != 0 && !node.supports_synchronized_io(metadata.mode) {
            return Err(EINVAL);
        }
        if let ResolvedEntry::Path(p)=found {
            if let Some(proc_links::Target::Pipe(queue))=p.magic{
                let end=match access{O_RDONLY=>End::Read,O_WRONLY=>End::Write,_=>return Err(crate::EOPNOTSUPP)};
                return Ok(OpenTarget::Pipe(node,queue,end))
            }
        }
        match metadata.mode & S_IFMT {
            S_IFSOCK => return Err(ENXIO),
            S_IFCHR if node.backing_mount() == 0 => {
                return self.open_character_device(node, parent, name, access, open_terminal);
            }
            S_IFBLK if !node.is_device_mount() => return Err(ENXIO),
            S_IFIFO => {
                let end = match access {
                    O_RDONLY => End::Read,
                    O_WRONLY => End::Write,
                    _ => return Err(EINVAL),
                };
                let stat = self.stat(node)?;
                let node = match node {
                    Node::Tmp(..) => node,
                    Node::Remote(_, _) if !node.is_device_mount() => {
                        Node::Remote(stat, Some(self.open_remote_handle(stat, parent, name, O_RDONLY)?))
                    }
                    _ => return Err(ENXIO),
                };
                return Ok(OpenTarget::Fifo(node, (stat.st_dev, stat.st_ino), end));
            }
            _ if truncate && !writable => return Err(EINVAL),
            _ => (),
        }
        match node {
            Node::Remote(stat, Some(handle)) if !node.is_device_mount() => {
                let mount = handle.mount();
                let handle=self.mount_at(mount)?.reopen(handle,stat,flags&(O_WRONLY|O_RDWR|O_TRUNC|O_DIRECTORY))?.in_mount(mount);
                return Ok(OpenTarget::File(Node::Remote(stat,Some(handle))));
            }
            Node::Remote(stat, _) if node.is_device_mount() => {
                let path = if matches!(found, ResolvedEntry::Path(p) if matches!(p.magic,Some(proc_links::Target::Console))) {b"dev/console"} else {name.member()?};
                let flags = match access {
                    O_RDONLY | O_SEARCH => O_RDONLY,
                    O_WRONLY | O_RDWR => access,
                    _ => return Err(EACCES),
                };
                if node.terminal_device() == Some(TerminalDevice::Controlling) {
                    if let Some(slave) = open_terminal()? {
                        let (stat, handle) = self.open_controlling_pty(slave, flags)?;
                        return Ok(OpenTarget::File(Node::Remote(stat, Some(handle))));
                    }
                }
                let handle = self.mount(true)?.open_flags(path, stat, flags)?;
                return Ok(OpenTarget::File(Node::Remote(stat, Some(handle.devices()))));
            }
            Node::Archive(_) if writable => return Err(EROFS),
            Node::Archive(_) if self.remote.is_some() => {
                return self.open_archive(node, name.member()?).map(OpenTarget::File);
            }
            Node::Remote(stat, _) => {
                let flags = flags & (O_WRONLY | O_RDWR | O_TRUNC | O_DIRECTORY);
                let handle = self.open_remote_handle(stat, parent, name, flags)?;
                return Ok(OpenTarget::File(Node::Remote(stat, Some(handle))));
            }
            Node::Tmp(node, _) if truncate => self.temp().truncate_on_open(node)?,
            _ => (),
        }
        Ok(OpenTarget::File(node))
    }

    fn open_character_device(
        &mut self, node: Node, parent: Node, name: EntryName<'_>, access: u32,
        open_terminal: impl FnOnce() -> Result<Option<crate::pty::PtyId>, u32>,
    ) -> Result<OpenTarget, u32> {
        if !matches!(access, O_RDONLY | O_WRONLY | O_RDWR) {
            return Err(EACCES);
        }
        let node = match node {
            Node::Tmp(inode, _) => {
                let stat = self.temp().stat(inode)?;
                Node::TmpDevice(inode, self.open_device_driver(stat.st_rdev, access, open_terminal)?)
            }
            Node::Remote(stat, _) => {
                let driver = self.open_device_driver(stat.st_rdev, access, open_terminal)?;
                let inode = self.open_remote_handle(stat, parent, name, O_RDONLY)
                    .inspect_err(|_| self.release_remote(driver.handle))?;
                Node::RemoteDevice(stat, inode, driver)
            }
            _ => return Err(ENXIO),
        };
        Ok(OpenTarget::File(node))
    }

    fn open_controlling_pty(&mut self, slave: crate::pty::PtyId, access: u32) -> Result<(Stat, RemoteHandle), u32> {
        let mut buffer = [0; crate::TTY_NAME_MAX];
        let path = &slave.slave_path(&mut buffer)?.to_bytes()[1..];
        let port = self.mount(true)?;
        let stat = port.stat(path).map_err(|error| if error == ENOENT { ENXIO } else { error })?;
        if Node::Remote(stat, None).pty_slave() != Some(slave) {
            return Err(ENXIO);
        }
        let handle = port.open_flags(path, stat, access)?.devices();
        Ok((stat, handle))
    }

    fn open_device_driver(
        &mut self, number: u32, access: u32,
        open_terminal: impl FnOnce() -> Result<Option<crate::pty::PtyId>, u32>,
    ) -> Result<DeviceConnection, u32> {
        let path: &[u8] = match number {
            NULL_RDEV => b"dev/null",
            ENTROPY_RDEV => b"dev/urandom",
            SYSNAME_RDEV => b"dev/sysname",
            TTY_RDEV => {
                if let Some(slave) = open_terminal()? {
                    let (stat, handle) = self.open_controlling_pty(slave, access)?;
                    return Ok(DeviceConnection { handle, rdev: stat.st_rdev });
                }
                b"dev/tty"
            }
            _ => return Err(ENXIO),
        };
        let port = self.devices.as_deref_mut().ok_or(ENXIO)?;
        let stat = port.stat(path).map_err(|error| if error == ENOENT { ENXIO } else { error })?;
        if stat.st_mode & S_IFMT != S_IFCHR || stat.st_rdev != number {
            return Err(ENXIO);
        }
        let handle = port.open_flags(path, stat, access)?.devices();
        Ok(DeviceConnection { handle, rdev: number })
    }

    fn open_remote_handle(
        &mut self, stat: Stat, parent: Node, name: EntryName<'_>, flags: u32,
    ) -> Result<RemoteHandle, u32> {
        let id = network_mount(stat.st_dev).unwrap_or(0);
        let mount = self.mount_at(id)?;
        let handle = match name {
            EntryName::Member(path) => mount.open_flags(path, stat, flags)?,
            EntryName::Child(name) => mount.open_child(parent.remote_handle().ok_or(EBADF)?, name, stat, flags)?,
            EntryName::Walked(handle) => mount.open_lookup(handle.ok_or(EBADF)?, stat, flags)?,
            EntryName::AnchoredChild { node, .. } => mount.open_lookup(node.ok_or(EBADF)?, stat, flags)?,
        };
        Ok(handle.in_mount(id))
    }

    fn open_archive(&mut self, node: Node, path: &[u8]) -> Result<Node, u32> {
        let stat = self.stat(node)?;
        let handle = self.remote.as_deref_mut().ok_or(EBADF)?.open(path, stat, node.is_directory())?;
        Ok(Node::Remote(stat, Some(handle)))
    }

    fn bind_socket_inner(
        &mut self, found: &ResolvedEntry<'_>, credentials: &Credentials, live: impl Fn() -> TmpPins,
    ) -> Result<(u32, u64), u32> {
        let (node, parent, directory, name) = found.parts();
        if node.is_some() {
            return Err(EADDRINUSE);
        }
        if directory {
            return Err(ENOENT);
        }
        self.change_entry(credentials, parent, None)?;
        let access = credentials.creation_access(0o777, false, self.access(parent)?);
        self.create_socket(parent, name, access, &live).map_err(|errno| {
            if errno == EEXIST { EADDRINUSE } else { errno }
        })
    }

    pub(crate) fn connect_socket(
        &mut self, found: ResolvedEntry<'_>, credentials: &Credentials,
    ) -> Result<(u32, u64), u32> {
        let stat = self.stat(found.existing()?)?;
        if stat.st_mode & S_IFMT != S_IFSOCK {
            return Err(ECONNREFUSED);
        }
        let access = FileAccess { mode: stat.st_mode, uid: stat.st_uid, gid: stat.st_gid };
        credentials.effective().permits(access, WRITE)?;
        Ok((stat.st_dev, stat.st_ino))
    }

    fn create_socket(
        &mut self, parent: Node, name: EntryName<'_>, access: FileAccess, live: &dyn Fn() -> TmpPins,
    ) -> Result<(u32, u64), u32> {
        if let Node::Tmp(directory, _) = parent {
            let device = self.temp().stat(directory)?.st_dev;
            let inode = self.temp().create_socket_at(directory, name.basename()?, access, live)?;
            Ok((device, inode))
        } else if parent.is_device_mount() {
            Err(EROFS)
        } else {
            self.mount(false)?.create_socket(name.remote_entry()?, access)
        }
    }

    fn mkdir_inner(
        &mut self, found: &ResolvedEntry<'_>, credentials: &Credentials, mode: u32, live: impl Fn() -> TmpPins,
    ) -> Result<(), u32> {
        let (node, parent, _, name) = found.parts();
        if node.is_some() {
            return Err(EEXIST);
        }
        self.change_entry(credentials, parent, None)?;
        let access = credentials.creation_access(mode, true, self.access(parent)?);
        if let Node::Tmp(directory, _) = parent {
            self.temp().create_at(directory, name.basename()?, access, true, &live).map(|_| ())
        } else if parent.is_device_mount() {
            Err(EROFS)
        } else {
            self.remote.as_deref_mut().ok_or(EROFS)?.create_directory(name.remote_entry()?, access)
        }
    }

    fn make_special_inner(
        &mut self, found: &ResolvedEntry<'_>, credentials: &Credentials, mode: u32,
        kind: SpecialFile, live: impl Fn() -> TmpPins,
    ) -> Result<(), u32> {
        let (node, parent, directory, name) = found.parts();
        if node.is_some() {
            return Err(EEXIST);
        }
        if directory {
            return Err(ENOENT);
        }
        self.change_entry(credentials, parent, None)?;
        let access = credentials.creation_access(mode, false, self.access(parent)?);
        if matches!(kind, SpecialFile::Socket) {
            return self.create_socket(parent, name, access, &live).map(|_| ());
        }
        if let Node::Tmp(directory, _) = parent {
            self.temp().create_fifo_at(directory, name.basename()?, access, &live)
        } else if parent.is_device_mount() {
            Err(EROFS)
        } else {
            self.mount(false)?.create_fifo(name.remote_entry()?, access)
        }
    }

    fn make_device_inner(
        &mut self, found: &ResolvedEntry<'_>, credentials: &Credentials, mode: u32,
        device: u32, authorized: bool, live: impl Fn() -> TmpPins,
    ) -> Result<(), u32> {
        let kind = mode & S_IFMT;
        if !matches!(kind, S_IFBLK | S_IFCHR) || mode & !(S_IFMT | 0o7777) != 0 {
            return Err(EINVAL);
        }
        if !authorized {
            return Err(EPERM);
        }
        let (node, parent, directory, name) = found.parts();
        if node.is_some() {
            return Err(EEXIST);
        }
        if directory {
            return Err(ENOENT);
        }
        self.change_entry(credentials, parent, None)?;
        let mut access = credentials.creation_access(mode, false, self.access(parent)?);
        access.mode |= kind;
        if let Node::Tmp(directory, _) = parent {
            self.temp().create_device_at(directory, name.basename()?, access, device, &live)
        } else if parent.is_device_mount() {
            Err(EROFS)
        } else {
            self.mount(false).map_err(|_| EROFS)?.create_device(name.remote_entry()?, access, device)
        }
    }

    fn symlink_inner(
        &mut self, found: &ResolvedEntry<'_>, credentials: &Credentials, target: &[u8], live: impl Fn() -> TmpPins,
    ) -> Result<(), u32> {
        let (node, parent, directory, name) = found.parts();
        if directory && !node.ok_or(ENOENT)?.is_directory() {
            return Err(ENOTDIR);
        }
        if node.is_some() {
            return Err(EEXIST);
        }
        self.change_entry(credentials, parent, None)?;
        let access = credentials.creation_access(0o777, false, self.access(parent)?);
        if let Node::Tmp(parent, _) = parent {
            self.temp().symlink_at(parent, name.basename()?, target, access, &live)
        } else if parent.is_device_mount() {
            Err(EROFS)
        } else {
            self.mount(false).map_err(|_| EROFS)?.symlink(name.remote_entry()?, target, access)
        }
    }

    pub(crate) fn is_symlink(&mut self, node: Node) -> bool {
        match node {
            Node::Archive(file) => file.is_symlink(),
            Node::Remote(stat, _) => stat.st_mode & S_IFMT == S_IFLNK,
            Node::Tmp(node, _) => self.temp().is_symlink(node),
            Node::TmpDevice(..) | Node::RemoteDevice(..) => false,
        }
    }

    pub(crate) fn read_link(&mut self, node: Node, path: &[u8], output: &mut [u8]) -> Result<usize, u32> {
        match node {
            Node::Archive(file) => self.archive.read_link(file, output),
            Node::Remote(..) => self.mount_at(node.backing_mount())?.read_link(path, output),
            Node::Tmp(node, _) => self.temp().read_link(node, output),
            Node::TmpDevice(..) | Node::RemoteDevice(..) => Err(EINVAL),
        }
    }

    pub(crate) fn read_entry_link(&mut self, found: ResolvedEntry<'_>, output: &mut [u8]) -> Result<usize, u32> {
        let node = found.existing()?;
        if let Some(target)=self.proc_target(node)?{return self.proc_readlink(target,output)}
        let (_, _, _, name) = found.parts();
        match (node, name) {
            (Node::Tmp(node, _), _) => self.temp().read_link(node, output),
            (Node::Remote(..), EntryName::AnchoredChild { node: Some(link), .. }) => {
                self.mount_at(link.1)?.read_lookup_link(link, output)
            }
            (_, EntryName::Member(path)) => self.read_link(node, path, output),
            _ => Err(EINVAL),
        }
    }

    fn remove_inner(
        &mut self, found: &ResolvedEntry<'_>, credentials: &Credentials, directory: bool,
    ) -> Result<(), u32> {
        let (node, parent, requires_directory, name) = found.parts();
        let node = node.ok_or(ENOENT)?;
        if (directory || requires_directory) && !node.is_directory() {
            return Err(ENOTDIR);
        }
        match node {
            Node::Tmp(TmpNode::ROOT, _) => Err(EBUSY),
            Node::Remote(..) if node.backing_mount() != 0 && node.is_directory() => Err(EBUSY),
            Node::Archive(file) if directory && file.is_root() => Err(EBUSY),
            _ if !directory && node.is_directory() => Err(EPERM),
            Node::Tmp(..) | Node::TmpDevice(..) => {
                self.change_entry(credentials, parent, Some(node))?;
                let Node::Tmp(parent, _) = parent else { return Err(ENOENT) };
                self.temp().unlink_at(parent, name.basename()?, directory)
            }
            Node::Remote(..) if !node.is_device_mount() => {
                self.change_entry(credentials, parent, Some(node))?;
                let mount = self.mount(false)?;
                match name {
                    EntryName::AnchoredChild { parent, name, .. } => mount.unlink_lookup(parent, name, directory),
                    _ => mount.unlink(name.member()?, directory),
                }
            }
            Node::Archive(_) | Node::Remote(..) | Node::RemoteDevice(..) => Err(EROFS),
        }
    }

    fn link_inner(
        &mut self, source: &ResolvedEntry<'_>, target: &ResolvedEntry<'_>, credentials: &Credentials,
    ) -> Result<(), u32> {
        let source_node = source.existing()?;
        let (_, _, _, old_name) = source.parts();
        let (target_node, parent, directory, name) = target.parts();
        if directory {
            target.existing()?;
        }
        if target_node.is_some() {
            return Err(EEXIST);
        }
        if source_node.is_directory() {
            return Err(EPERM);
        }
        match (source_node, parent) {
            (Node::Tmp(node, _), Node::Tmp(directory, _)) => {
                self.change_entry(credentials, parent, None)?;
                self.temp().link_at(node, directory, name.basename()?)
            }
            (Node::Tmp(..), _) | (_, Node::Tmp(..)) => Err(EXDEV),
            (Node::Remote(..), _) if source_node.backing_mount() != parent.backing_mount() => Err(EXDEV),
            (Node::Remote(..), _) if !source_node.is_device_mount()
                && self.remote.as_ref().is_some_and(|port| port.writable()) => {
                self.change_entry(credentials, parent, None)?;
                self.mount(false)?.link(old_name.link_source()?, name.remote_entry()?)
            }
            _ => Err(EROFS),
        }
    }

    fn rename_inner(
        &mut self, source: &ResolvedEntry<'_>, target: &ResolvedEntry<'_>, credentials: &Credentials,
    ) -> Result<(), u32> {
        let src = source.existing()?;
        let (_, source_parent, _, old_name) = source.parts();
        let (target_node, target_parent, target_directory, new_name) = target.parts();
        if target_directory {
            match target_node {
                Some(node) if node.is_directory() => (),
                None if src.is_directory() => (),
                _ => return Err(ENOTDIR),
            }
        }
        if let Some(dst) = target_node {
            match (src.is_directory(), dst.is_directory()) {
                (false, true) => return Err(EISDIR),
                (true, false) => return Err(ENOTDIR),
                _ => (),
            }
        }
        let mount_root = |node: Node| matches!(node, Node::Tmp(TmpNode::ROOT, _))
            || matches!(node, Node::Archive(file) if file.is_root())
            || (node.backing_mount() != 0 && node.is_directory());
        if mount_root(src) || target_node.is_some_and(mount_root) {
            return Err(EBUSY);
        }
        if target_node.is_some_and(|node| src.identity() == node.identity()) {
            return Ok(());
        }
        match (src, target_parent) {
            (Node::Tmp(..), Node::Tmp(to, _)) => {
                self.change_entry(credentials, source_parent, Some(src))?;
                self.change_entry(credentials, target_parent, target_node)?;
                let Node::Tmp(from, _) = source_parent else { return Err(ENOENT) };
                self.temp().rename_at((from, old_name.basename()?), (to, new_name.basename()?))
            }
            (Node::Tmp(..), _) | (_, Node::Tmp(..)) => Err(EXDEV),
            (Node::Remote(..), _) if src.backing_mount() != target_parent.backing_mount() => Err(EXDEV),
            (Node::Remote(..), _) if !src.is_device_mount() => {
                self.change_entry(credentials, source_parent, Some(src))?;
                self.change_entry(credentials, target_parent, target_node)?;
                let mount = self.mount(false)?;
                match (old_name.remote_entry()?, new_name.remote_entry()?) {
                    (RemoteEntry::Path(old), RemoteEntry::Path(new)) => mount.rename(old, new),
                    (old, new) => mount.rename_entries(old, new),
                }
            }
            _ => Err(EROFS),
        }
    }

    fn access(&mut self, node: Node) -> Result<FileAccess, u32> {
        Ok(match node {
            Node::Archive(file) => file.access,
            Node::Remote(..) | Node::RemoteDevice(..) => {
                let stat = self.stat(node)?;
                FileAccess { mode: stat.st_mode, uid: stat.st_uid, gid: stat.st_gid }
            }
            Node::Tmp(node, _) | Node::TmpDevice(node, _) => {
                let stat = self.temp().stat(node)?;
                FileAccess { mode: stat.st_mode, uid: stat.st_uid, gid: stat.st_gid }
            }
        })
    }

    pub(crate) fn require_access(&mut self, subject: AccessSubject<'_>, node: Node, rights: u32) -> Result<(), u32> {
        subject.permits(self.access(node)?, rights)
    }

    pub(crate) fn probe_access(
        &mut self, subject: AccessSubject<'_>, found: ResolvedEntry<'_>, rights: u32,
    ) -> Result<(), u32> {
        let node = found.existing()?;
        if rights & WRITE != 0 {
            if matches!(node, Node::Archive(file) if file.is_root()) {
                let port = self.mount(false).map_err(|_| EROFS)?;
                if !port.writable_at(RemoteObject::Path(b""))? {
                    return Err(EROFS);
                }
                let stat = port.stat(b"")?;
                return self.require_access(subject, Node::Remote(stat, None), rights);
            }
            if matches!(node, Node::Archive(_)) || (matches!(node, Node::Remote(..)) && node.backing_mount() == 0
                && !self.mount(false)?.writable_at(found.remote_object().ok_or(EBADF)?)?)
            {
                return Err(EROFS);
            }
        }
        self.require_access(subject, node, rights)
    }

    fn change_entry(&mut self, credentials: &Credentials, parent: Node, entry: Option<Node>) -> Result<(), u32> {
        if parent.backing_mount() >= 2 { return Err(EROFS); }
        if credentials.effective().privileged() {
            return Ok(());
        }
        let file = entry.map(|node| self.access(node)).transpose()?;
        credentials.permits_entry_change(self.access(parent)?, file)
    }

    pub(crate) fn console_node(&mut self) -> Result<Option<Node>, u32> {
        self.devices.as_deref_mut().map(|devices| devices.stat(b"dev/console")
            .map(|stat| Node::Remote(stat, None))).transpose()
    }

    fn chmod_inner(
        &mut self, node: Node, resolved: Option<RemoteObject<'_>>, credentials: &Credentials, mode: u32,
    ) -> Result<(), u32> {
        match node {
            Node::Tmp(tmp, _) | Node::TmpDevice(tmp, _) => {
                let mode = credentials.change_mode(self.access(node)?, mode)?;
                self.temp().chmod(tmp, mode)
            }
            _ => {
                let (node, object) = if node.is_device_mount() {
                    if node.pty_slave().is_some() {
                        let object = node.remote_handle().map(RemoteObject::Open).or(resolved).ok_or(EBADF)?;
                        (node, object)
                    } else if node.terminal_device() == Some(TerminalDevice::SystemConsole)
                        || (node.terminal_device() == Some(TerminalDevice::Controlling) && node.remote_handle().is_some())
                    {
                        let console = self.console_node()?.ok_or(EROFS)?;
                        (console, RemoteObject::Path(b"dev/console"))
                    } else {
                        return Err(EROFS);
                    }
                } else {
                    (node, self.metadata_object(node, resolved)?)
                };
                let mode = credentials.change_mode(self.access(node)?, mode)?;
                let change = MetadataChange { mode: Some(mode), ..MetadataChange::default() };
                self.mount_at(node.backing_mount())?.set_metadata(object, change)
            }
        }
    }

    fn chown_inner(
        &mut self, node: Node, resolved: Option<RemoteObject<'_>>, credentials: &Credentials, uid: u32, gid: u32,
    ) -> Result<(), u32> {
        match node {
            Node::Tmp(tmp, _) | Node::TmpDevice(tmp, _) => {
                let (uid, gid) = credentials.ownership(self.access(node)?, uid, gid)?;
                self.temp().chown(tmp, uid, gid)
            }
            _ => {
                let object = self.metadata_object(node, resolved)?;
                let ownership = credentials.ownership(self.access(node)?, uid, gid)?;
                let change = MetadataChange { ownership: Some(ownership), ..MetadataChange::default() };
                self.mount(false)?.set_metadata(object, change)
            }
        }
    }

    fn set_times_inner(
        &mut self, node: Node, resolved: Option<RemoteObject<'_>>, credentials: &Credentials, times: [TimeUpdate; 2],
    ) -> Result<(), u32> {
        if times == [TimeUpdate::Omit; 2] {
            return Ok(());
        }
        let remote = if matches!(node, Node::Tmp(..) | Node::TmpDevice(..)) {
            None
        } else {
            Some(self.metadata_object(node, resolved)?)
        };
        let subject = credentials.effective();
        if !subject.privileged() {
            subject.change_times(self.access(node)?, times)?;
        }
        if let Node::Tmp(tmp, _) | Node::TmpDevice(tmp, _) = node {
            return self.temp().set_times(tmp, times);
        }
        let change = MetadataChange { times, ..MetadataChange::default() };
        self.mount(false)?.set_metadata(remote.ok_or(EROFS)?, change)
    }

    pub(crate) fn record_fifo_io(&mut self, node: Node, end: End) {
        let times = [TimeUpdate::Omit, TimeUpdate::Now];
        // The data transfer has already committed, even if the timestamp update fails.
        let _ = match (node, end) {
            (Node::Tmp(node, _), End::Read) => self.temp().mark_accessed(node),
            (Node::Tmp(node, _), End::Write) => self.temp().set_times(node, times),
            (Node::Remote(_, Some(handle)), End::Read) => self.mount(false)
                .and_then(|mount| mount.mark_accessed(handle)),
            (Node::Remote(_, Some(handle)), End::Write) => self.mount(false).and_then(|mount| {
                mount.set_metadata(RemoteObject::Open(handle), MetadataChange { times, ..Default::default() })
            }),
            _ => Ok(()),
        };
    }

    fn metadata_object<'b>(&self, node: Node, resolved: Option<RemoteObject<'b>>) -> Result<RemoteObject<'b>, u32> {
        if self.remote.is_none() || node.backing_mount() != 0 {
            return Err(EROFS);
        }
        match node {
            Node::Remote(_, Some(inode)) | Node::RemoteDevice(_, inode, _) => Ok(RemoteObject::Open(inode)),
            Node::Remote(_, None) => resolved.ok_or(EBADF),
            _ => Err(EROFS),
        }
    }

    fn resize_inner(&mut self, node: Node, length: u64, limit: &mut FileSizeLimit) -> Result<(), u32> {
        match node {
            Node::Tmp(node, _) if !node.is_directory() => {
                limit.check_length(length)?;
                self.temp().resize(node, length)
            }
            Node::Remote(stat, Some(handle)) if node.backing_mount() == 0 => {
                if stat.st_mode & S_IFMT == S_IFREG {
                    limit.check_length(length)?;
                }
                self.mount(false)?.resize(handle, length)
            }
            Node::Archive(_) | Node::Remote(..) => Err(EROFS),
            Node::Tmp(..) | Node::TmpDevice(..) | Node::RemoteDevice(..) => Err(EINVAL),
        }
    }

    pub(crate) fn supports_allocation(
        &mut self, node: Node, resolved: Option<RemoteObject<'_>>,
    ) -> Result<bool, u32> {
        match node {
            Node::Tmp(node, _) => {
                let tmp = self.temp();
                if tmp.stat(node)?.st_mode & S_IFMT == S_IFREG {
                    tmp.supports_allocation(node)
                } else {
                    Ok(false)
                }
            }
            Node::Remote(..) if node.backing_mount() == 0 => {
                self.mount(false)?.supports_allocation(Self::remote_stat_object(node, resolved)?)
            }
            _ => Ok(false),
        }
    }

    fn allocate_inner(
        &mut self, node: Node, range: core::ops::Range<u64>, limit: &mut FileSizeLimit,
    ) -> Result<(), u32> {
        match self.stat(node)?.st_mode & S_IFMT {
            crate::stat::S_IFIFO => return Err(crate::ESPIPE),
            S_IFREG => (),
            _ => return Err(crate::ENODEV),
        }
        limit.check_length(range.end)?;
        match node {
            Node::Tmp(node, _) => self.temp().allocate(node, range),
            Node::Remote(_, Some(handle)) if node.backing_mount() == 0 => {
                self.mount(false)?.allocate(handle, range)
            }
            _ => Err(crate::EOPNOTSUPP),
        }
    }

    pub(crate) fn truncate_path(
        &mut self, found: ResolvedEntry<'_>, credentials: &Credentials, length: u64, limit: &mut FileSizeLimit,
    ) -> Result<(), u32> {
        let node = found.existing()?;
        if node.is_directory() {
            return Err(EISDIR);
        }
        if node.backing_mount() != 0 || self.access(node)?.mode & S_IFMT != S_IFREG {
            return Err(EINVAL);
        }
        let OpenTarget::File(opened) = self.open_inner(&found, credentials, O_WRONLY, 0, || TmpPins::EMPTY, || Err(ENXIO))? else {
            return Err(EINVAL);
        };
        let result = self.resize(opened, length, limit);
        if let Some(handle) = opened.remote_handle() {
            let mut closed = [0; REMOTE_MOUNTS];
            closed[handle.mount()] = 1 << handle.index();
            self.close_released(closed);
        }
        result
    }

    pub(crate) fn sync_storage(&mut self) -> Result<(), u32> {
        self.remote.as_deref_mut().map_or(Ok(()), ArchivePort::sync_storage)
    }

    pub(crate) fn sync(&mut self, node: Node, data_only: bool) -> Result<(), u32> {
        match node {
            Node::Remote(_, Some(handle)) if node.supports_file_sync() => {
                self.mount_at(node.backing_mount())?.sync(handle, data_only)
            }
            Node::Remote(..) | Node::TmpDevice(..) | Node::RemoteDevice(..) => Err(EINVAL),
            Node::Archive(_) => Ok(()),
            Node::Tmp(node, _) => self.temp().sync(node, data_only),
        }
    }

    /// Return whether the operation already synchronized the backing file.
    pub(crate) fn finish_mapped_write(&mut self, node: Node, range: Option<core::ops::Range<u32>>) -> Result<bool, u32> {
        match node {
            Node::Tmp(node, _) => {
                // The write permission was checked when the alias was created.
                self.temp().set_times(node, [TimeUpdate::Omit, TimeUpdate::Now])?;
                Ok(false)
            }
            Node::Remote(_, Some(handle)) => {
                self.mount_at(node.backing_mount())?.write_extent(handle, range.ok_or(crate::EIO)?)?;
                Ok(true)
            }
            _ => Err(EINVAL),
        }
    }

    pub(crate) fn finish_write(&mut self, node: Node, flags: u32, count: usize) -> Result<(), u32> {
        if count != 0 && flags & (O_DSYNC | O_SYNC) != 0 {
            self.sync(node, flags & O_SYNC == 0)?;
        }
        Ok(())
    }

    pub(crate) fn pin_executable(&mut self, node: Node, object: Option<RemoteObject<'_>>) -> Result<Node, u32> {
        let Node::Remote(stat, held) = node else { return Ok(node) };
        if let Some(h)=held { self.retain_cwd(h); return Ok(node); }
        if node.backing_mount() != 0 {
            return Err(EACCES);
        }
        let mount = self.mount(false)?;
        // The authorized POSIX service reads the ELF after checking execute permission.
        let handle = match object {
            Some(RemoteObject::Lookup(fid)) => mount.open_lookup(fid, stat, O_RDONLY)?,
            Some(RemoteObject::Path(path)) => mount.open(path, stat, false)?,
            _ => return Err(EBADF),
        };
        Ok(Node::Remote(stat, Some(handle)))
    }

    pub(crate) fn exec_mode(&mut self, node: Node, mode: u32) -> Result<u32, u32> {
        if mode & crate::stat::SET_ID != 0 && matches!(node, Node::Remote(..)) {
            let object = RemoteObject::Open(node.remote_handle().ok_or(EBADF)?);
            if self.mount_at(node.backing_mount())?.nosuid(object)? {
                return Ok(mode & !crate::stat::SET_ID);
            }
        }
        Ok(mode)
    }

    pub(crate) fn stat_birth(&mut self, node: Node, requested: bool) -> Result<(Stat, Option<crate::stat::Timespec>), u32> {
        if requested {
            if let Node::Tmp(tmp, _) | Node::TmpDevice(tmp, _) = node {
                return self.temp().stat_birth(tmp);
            }
        }
        Ok((self.stat(node)?, None))
    }

    pub(crate) fn stat(&mut self, node: Node) -> Result<Stat, u32> {
        match node {
            Node::Archive(file) if file.is_root() && self.remote.is_some() => {
                self.mount(false)?.stat(b"")
            }
            Node::Archive(file) => {
                let mut stat = file.stat();
                stat.st_nlink = self.archive.link_count(file)?;
                Ok(stat)
            }
            Node::Remote(stat, Some(handle)) | Node::RemoteDevice(stat, handle, _) if !node.is_device_mount() => {
                Ok(self.mount_at(handle.mount())?.stat_open(handle)?.unwrap_or(stat))
            }
            Node::Remote(stat, Some(handle)) if node.pty_slave().is_some() => {
                Ok(self.mount(true)?.stat_open(handle)?.unwrap_or(stat))
            }
            Node::Remote(mut stat, handle) if node.terminal_device().is_some() => {
                if handle.is_some() {
                    if let Some(Node::Remote(console, _)) = self.console_node()? {
                        stat.st_mode = console.st_mode;
                        stat.st_ctim = console.st_ctim;
                    }
                }
                stat.st_atim = self.console_atime;
                Ok(stat)
            }
            Node::Remote(stat, _) | Node::RemoteDevice(stat, ..) => Ok(stat),
            Node::Tmp(node, _) | Node::TmpDevice(node, _) => self.temp().stat(node),
        }
    }

    pub(crate) fn resolved_metadata(&mut self, node: Node, metadata: LookupMetadata) -> Result<Stat, u32> {
        match (metadata, node) {
            (LookupMetadata::Identity, Node::Archive(file)) if file.is_root() && self.remote.is_some() => {
                self.mount(false)?.lookup_stat(b"", metadata)
            }
            (LookupMetadata::Identity, Node::Remote(stat, _)) => Ok(stat),
            _ => self.stat(node),
        }
    }

    pub(crate) fn seek_region(&mut self, node: Node, offset: u64, whence: u32) -> Result<u64, u32> {
        if let Node::Remote(_, Some(handle)) = node {
            if let Some(position) = self.mount_at(handle.mount())?.seek_region(handle, offset, whence)? {
                return Ok(position);
            }
        }
        seek_dense(self.stat(node)?, offset, whence)
    }

    pub(crate) fn immutable_file(&mut self, node: Node) -> Result<bool, u32> {
        match node {
            Node::Archive(_) => Ok(true),
            Node::Remote(_, Some(handle)) if !node.is_device_mount() => {
                self.mount(false)?.immutable_file(handle)
            }
            _ => Ok(false),
        }
    }

    pub(crate) fn stat_child(&mut self, parent: Node, name: &[u8]) -> Result<Option<Stat>, u32> {
        self.proc_child(parent,name)?;
        match parent {
            Node::Tmp(directory, _) => {
                TmpFs::check_name(name)?;
                self.temp().stat_child(directory, name).map(Some)
            }
            // The global root supplies namespace overlays such as /dev and /tmp.
            Node::Remote(stat, Some(handle)) if !parent.is_device_mount()
                && stat.st_ino != File::ROOT.inode() => self.mount_at(handle.mount())?.stat_child(handle, name),
            _ => Ok(None),
        }
    }

    pub(crate) fn tmp_child(&mut self, parent: TmpNode, name: &[u8]) -> Result<TmpNode, u32> {
        TmpFs::check_name(name)?;
        self.temp().walk_child(parent, name)
    }

    pub(crate) fn start_lookup(&mut self, node: Node, metadata: LookupMetadata) -> Result<Option<LookupNode>, u32> {
        match node {
            Node::Tmp(node, _) => Ok(Some(LookupNode::Temporary(node))),
            Node::Remote(_, Some(handle)) if !node.is_device_mount() => {
                let id = handle.mount();
                self.mount_at(id)?.start_lookup(handle, metadata)
                    .map(|found| found.map(|(h, stat, root)| LookupNode::Remote(LookupHandle(h.0, id), stat, root)))
            }
            _ => Ok(None),
        }
    }

    pub(crate) fn walk_lookup(&mut self, parent: &LookupNode, name: &[u8], metadata: LookupMetadata) -> Result<LookupNode, u32> {
        self.proc_child(parent.node(),name)?;
        match *parent {
            LookupNode::Remote(h, _, true) if h.1 >= 2 && name == b".." => Ok(LookupNode::Root),
            LookupNode::Temporary(TmpNode::ROOT) if name == b".." => Ok(LookupNode::Root),
            LookupNode::Temporary(node) => self.tmp_child(node, name).map(LookupNode::Temporary),
            LookupNode::Remote(handle, ..) => self.mount_at(handle.1)?.walk_lookup(handle, name, metadata)
                .map(|(h, stat, root)| LookupNode::Remote(LookupHandle(h.0, handle.1), stat, root)),
            LookupNode::Root => Err(EINVAL),
        }
    }

    pub(crate) fn read_lookup_link(&mut self, link: &LookupNode, output: &mut [u8]) -> Result<usize, u32> {
        match *link {
            LookupNode::Temporary(node) => self.temp().read_link(node, output),
            LookupNode::Remote(handle, ..) => self.mount_at(handle.1)?.read_lookup_link(handle, output),
            LookupNode::Root => Err(EINVAL),
        }
    }

    pub(crate) fn close_lookup(&mut self, node: LookupNode) {
        if let LookupNode::Remote(handle, ..) = node {
            if let Ok(mount) = self.mount_at(handle.1) {
                mount.close_lookup(handle);
            }
        }
    }

    pub(crate) fn pty_stat(&mut self, node: Node) -> Result<Stat, u32> {
        if node.is_device_mount() {
            return self.stat(node);
        }
        let handle = node.remote_handle().ok_or(crate::ENOTTY)?;
        self.mount(true)?.stat_open(handle)?.ok_or(crate::ENODEV)
    }

    pub(crate) fn pty_read_state(&mut self, node: Node) -> Result<Option<crate::pty::PtyReadState>, u32> {
        let handle = node.remote_handle().ok_or(crate::ENOTTY)?;
        if node.pty_slave().is_none() {
            return Ok(None);
        }
        self.mount(true)?.pty_read_state(handle)
    }

    pub(crate) fn pty_attrs(
        &mut self, node: Node, change: Option<(u32, crate::termios::Termios)>,
    ) -> Result<crate::termios::Termios, u32> {
        let handle = node.remote_handle().ok_or(crate::ENOTTY)?;
        let result = self.mount(true)?.pty_attrs(handle, change);
        if change.is_some() && result.is_ok() {
            self.take_pty_events(handle);
        }
        result
    }

    pub(crate) fn write_pty(&mut self, node: Node, input: &[u8]) -> Result<usize, u32> {
        let handle = node.remote_handle().ok_or(EINVAL)?;
        if node.pty_slave().is_none() {
            let (result, events) = self.mount(true)?.write_pty_input(handle, input)?;
            self.deliver_pty_events(events);
            return result;
        }
        self.mount(true)?.write(handle, 0, input)
    }

    pub(crate) fn read_pty(
        &mut self, node: Node, count: usize,
        mut deliver: impl FnMut(&[u8]) -> Result<(), u32>,
    ) -> Result<usize, u32> {
        let handle = node.remote_handle().ok_or(EINVAL)?;
        let result = self.mount(true)?.read_pty(handle, count, &mut deliver);
        if result.is_ok() {
            self.take_pty_events(handle);
        }
        result
    }

    pub(crate) fn pty_control(&mut self, node: Node, control: crate::pty::PtyControl) -> Result<u32, u32> {
        let handle = node.remote_handle().ok_or(EINVAL)?;
        if !node.is_pty() {
            return Err(EINVAL);
        }
        let result = self.mount(true)?.pty_control(handle, control);
        use crate::pty::PtyControl::{Flow, FlowReady, Flush, SetWindowSize, WriteReady};
        if matches!(control, Flow { .. } | Flush { .. } | SetWindowSize(_))
            || (node.pty_slave().is_none() && matches!(control, WriteReady { .. } | FlowReady { .. }))
        {
            self.take_pty_events(handle);
        }
        result
    }

    fn take_pty_events(&mut self, handle: RemoteHandle) {
        if self.pty_events.is_some() {
            if let Ok(events) = self.mount(true).and_then(|port| port.pty_control(handle, crate::pty::PtyControl::TakeEvents)) {
                self.deliver_pty_events(events);
            }
        }
    }

    fn deliver_pty_events(&self, events: u32) {
        if let (Some(deliver), Some((id, mask))) = (self.pty_events, crate::pty::PtyId::decode_events(events)) {
            deliver(id.number(), mask);
        }
    }

    fn read_inner(&mut self, node: Node, offset: u64, output: &mut [u8]) -> Result<usize, u32> {
        match node {
            Node::Archive(file) => self.archive.read(file, offset, output),
            Node::Remote(_, Some(_)) | Node::TmpDevice(..) | Node::RemoteDevice(..) => {
                let handle = node.remote_handle().ok_or(EBADF)?;
                let result = self.mount_at(handle.mount())?.read(handle, offset, output);
                if node.is_pty() && result.is_ok() {
                    self.take_pty_events(handle);
                }
                result
            }
            Node::Remote(_, None) => Err(EBADF),
            Node::Tmp(node, _) if node.is_directory() => Err(EISDIR),
            Node::Tmp(node, _) => self.temp().read(node, offset, output),
        }
    }

    pub(crate) fn read_terminal(
        &mut self, handle: RemoteHandle, count: usize, ready: &[u8],
        deliver: &mut dyn FnMut(&[u8]) -> Result<(), u32>,
    ) -> Result<usize, u32> {
        self.mount_at(handle.mount())?.read_terminal(handle, count, ready, deliver)
    }

    pub(crate) fn write_terminal(
        &mut self, handle: RemoteHandle, input: &[u8], emit: &mut dyn FnMut(&[u8]),
    ) -> Result<usize, u32> {
        self.mount_at(handle.mount())?.write_terminal(handle, input, emit)
    }

    pub(crate) fn read_image(&mut self, node: Node, offset: u64, output: &mut [u8]) -> Result<(), u32> {
        if !matches!(node, Node::Remote(..)) {
            return if self.read(node, offset, output)? == output.len() { Ok(()) } else { Err(crate::EIO) };
        }
        let mut used = 0;
        while used < output.len() {
            let count = self.read(node, offset + used as u64, &mut output[used..])?;
            if count == 0 {
                return Err(crate::EIO);
            }
            used += count;
        }
        Ok(())
    }

    fn write_inner(
        &mut self, node: Node, offset: u64, flags: u32, input: &[u8], limit: &mut FileSizeLimit,
    ) -> Result<(usize, u64), u32> {
        if let Some(handle) = node.remote_handle() {
            if input.is_empty() {
                return Ok((0, offset));
            }
            let devices = handle.mount() != 0;
            let port = self.mount_at(handle.mount())?;
            // Only the POSIX service can mutate the root. Its requests run
            // serially, and F_SETFL changes append per open description.
            let start = if !devices && flags & O_APPEND != 0 {
                port.stat_open(handle)?.ok_or(EROFS)?.st_size as u64
            } else {
                offset
            };
            let input = if !devices && matches!(node, Node::Remote(stat, _) if stat.st_mode & S_IFMT == S_IFREG) {
                limit.clip(start, input)?
            } else {
                input
            };
            start.checked_add(input.len() as u64).ok_or(EOVERFLOW)?;
            let count = port.write(handle, start, input)?;
            return Ok((count, start + count as u64));
        }
        let Node::Tmp(node, _) = node else {
            return Err(EROFS);
        };
        if node.is_directory() {
            return Err(EISDIR);
        }
        let append = flags & O_APPEND != 0;
        let tmp = self.temp();
        if !limit.active() || input.is_empty() {
            return tmp.write(node, offset, input, append);
        }
        let start = if append { tmp.stat(node)?.st_size as u64 } else { offset };
        tmp.write(node, start, limit.clip(start, input)?, false)
    }

    pub(crate) fn directory_path<'b>(
        &mut self, node: Node, output: &'b mut [u8; crate::protocol::ABSOLUTE_MEMBER_MAX],
    ) -> Result<&'b [u8], u32> {
        match node {
            Node::Archive(file) => self.archive.directory_path(
                file, output.first_chunk_mut::<MEMBER_PATH_MAX>().unwrap(),
            ),
            Node::Remote(_, Some(handle)) => self.mount_at(node.backing_mount())?.directory(handle, output),
            Node::Remote(_, None) => Err(EBADF),
            Node::Tmp(node, _) if node.is_directory() => self.temp().directory_path(node, TMP_MOUNT, output),
            Node::Tmp(..) | Node::TmpDevice(..) | Node::RemoteDevice(..) => Err(ENOTDIR),
        }
    }

    pub(crate) fn read_dir(
        &mut self, node: Node, cursor: u64, output: &mut [u8],
    ) -> Result<(usize, u64), u32> {
        if let Node::Remote(s,_) = node {
            if let Some(pid)=crate::ninep::proc_fd_dir(s){ self.publish_proc(pid,true)?; }
            else if let Some(pid)=crate::ninep::proc_directory_pid(s){ self.publish_proc(pid,false)?; }
        }

        let root = match node {
            Node::Archive(file) => file.is_root(),
            Node::Remote(stat, _) => !node.is_device_mount() && stat.st_ino == File::ROOT.inode(),
            Node::Tmp(..) | Node::TmpDevice(..) | Node::RemoteDevice(..) => false,
        };
        if root && cursor == ROOT_END {
            return Ok((0, ROOT_END));
        }
        if root && cursor == ROOT_AFTER_DEV { return self.list_net(output); }
        if root && cursor == ROOT_AFTER_TMP {
            return self.list_dev(output);
        }
        let have_devices = self.devices.is_some();
        let hide: &[&[u8]] = match (root, have_devices, self.networks[self.network_group].is_some()) {
            (true, true, true) => &[TMP_MOUNT, DEV_MOUNT, b"net"],
            (true, false, true) => &[TMP_MOUNT, b"net"],
            (true, true, false) => &[TMP_MOUNT, DEV_MOUNT],
            (true, false, false) => &[TMP_MOUNT],
            _ => &[],
        };
        let (count, next, at_end) = match node {
            Node::Archive(file) => {
                let (count, next) = self.archive.read_dir(file, cursor, output, |name| !hide.contains(&name))?;
                (count, next, next == self.archive.directory_end())
            }
            Node::Remote(_, Some(handle)) => self.mount_at(node.backing_mount())?
                .read_dir(handle, cursor, output, hide)?,
            Node::Remote(_, None) => return Err(EBADF),
            Node::Tmp(node, _) if node.is_directory() => {
                return self.temp().read_dir(node, cursor, output, File::ROOT.inode());
            }
            Node::Tmp(..) | Node::TmpDevice(..) | Node::RemoteDevice(..) => return Err(ENOTDIR),
        };
        if root && at_end && output.len() - count >= DIRENT_BYTES {
            let inode = self.temp().stat(TmpNode::ROOT)?.st_ino;
            DirEntry::encode(&mut output[count..count + DIRENT_BYTES], inode, DT_DIR, TMP_MOUNT);
            let used = count + DIRENT_BYTES;

            // If the mount is unavailable recover on the next getdents.
            let (more, next) = self.list_dev(&mut output[used..]).unwrap_or((0, ROOT_AFTER_TMP));
            Ok((used + more, next))
        } else {
            Ok((count, next))
        }
    }

    fn list_dev(&mut self, output: &mut [u8]) -> Result<(usize, u64), u32> {
        if self.devices.is_none() { return self.list_net(output); }
        if output.len() < DIRENT_BYTES {
            return Ok((0, ROOT_AFTER_TMP));
        }
        let stat = self.mount(true)?.stat(DEV_MOUNT)?;
        DirEntry::encode(output, stat.st_ino, DT_DIR, DEV_MOUNT);
        let (more, next) = self.list_net(&mut output[DIRENT_BYTES..]).unwrap_or((0, ROOT_AFTER_DEV));
        Ok((DIRENT_BYTES + more, next))
    }

    fn list_net(&mut self, output: &mut [u8]) -> Result<(usize, u64), u32> {
        let Some(port) = self.networks[self.network_group].as_deref_mut() else { return Ok((0, ROOT_END)); };
        if output.len() < DIRENT_BYTES { return Ok((0, ROOT_AFTER_DEV)); }
        let stat = port.stat(b"net")?;
        DirEntry::encode(output, stat.st_ino, DT_DIR, b"net");
        Ok((DIRENT_BYTES, ROOT_END))
    }
}
