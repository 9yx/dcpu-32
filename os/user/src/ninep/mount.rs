//! 9P adapter for the POSIX boot filesystem ports.

use super::{
    client::DirectoryProgress,
    devices::DeviceNode,
    wire::EPROTO,
    tmp_mount::TmpMount, Client, Fid, Opened, Qid, TerminalConnection, Walk,
};
use crate::{
    config::{signed_file_size_bits, VolumeLimit},
    credentials::FileAccess,
    dirent::{DirEntry, DIRENT_BYTES, NAME_MAX},
    filesystem::{LinkSource, LookupHandle, LookupMetadata, MetadataChange, Node, RemoteEntry, RemoteObject, SpecialFile, TemporaryPort, DEV_MOUNT, DEV_PREFIX, DEV_MOUNT_ID},
    pathname::AbsolutePath,
    protocol::{ABSOLUTE_MEMBER_MAX, PATH_MAX},
    server::{ArchivePort, RemoteHandle},
    stat::{Stat, S_IFDIR, S_IFMT},
    terminal::TerminalDevice,
    EBADF, EBUSY, EINVAL, EMFILE, ENAMETOOLONG, ENOENT, ENXIO, EOVERFLOW, EROFS, O_DIRECTORY,
    O_RDONLY, O_WRONLY,
};

use super::client::{ClientState, MountExchange};
type Exchange = fn(&mut [u8], usize) -> Result<usize, u32>;

fn lookup_attributes(
    client: &mut Client<'_, MountExchange>, fid: Fid, device: u32, metadata: LookupMetadata,
) -> Result<(Qid, Stat), u32> {
    match metadata {
        LookupMetadata::Full => client.getattr(fid, device),
        LookupMetadata::Identity => {
            let (qid, access) = client.getattr_access(fid)?;
            let mut stat = Stat::device(device, qid.path, access.mode);
            stat.st_uid = access.uid;
            stat.st_gid = access.gid;
            Ok((qid, stat))
        }
    }
}
// Reserve the last two local handles for the boot console.
const OPEN_FILES: usize = u32::BITS as usize - 2;
const BOOT_INPUT: RemoteHandle = RemoteHandle::new(OPEN_FILES);
const BOOT_OUTPUT: RemoteHandle = RemoteHandle::new(OPEN_FILES + 1);

#[derive(Clone, Copy)]
struct OpenFile {
    file: Opened,
    directory: Option<Directory>,
    refs: u8,
    terminal: bool,
    extent: bool,
}

#[derive(Clone, Copy)]
enum Directory {
    Path(AbsolutePath),
    Anchor(Fid),
}

pub struct ArchiveMount<'a> {
    pub(super) client: Client<'a, MountExchange>,
    pub(super) tmp: Option<TmpMount>,
    root: Option<Fid>,
    root_qid: Option<Qid>,
    mutable_root: bool,
    root_is_exfat: bool,
    files: [Option<OpenFile>; OPEN_FILES],
    console: Option<[Opened; 2]>,
    device: u32,
    terminal: Option<&'a mut TerminalConnection>,
}

impl<'a> ArchiveMount<'a> {
    pub const fn new(frame: &'a mut [u8], exchange: Exchange) -> Self {
        Self::with_exchange(frame, MountExchange::Direct(exchange))
    }

    const fn with_exchange(frame: &'a mut [u8], transport: MountExchange) -> Self {
        Self {
            client: Client::with_state(frame, transport, ClientState::NEW),
            root: None,
            root_qid: None,
            mutable_root: false,
            root_is_exfat: false,
            tmp: None,
            files: [None; OPEN_FILES],
            console: None,
            device: 1,
            terminal: None,
        }
    }

    pub const fn network(frame: &'a mut [u8], exchange: fn(usize, &mut [u8], usize) -> Result<usize, u32>, group: usize) -> Self {
        let mut mount = Self::with_exchange(frame, MountExchange::Namespace(group, exchange));
        mount.device = crate::filesystem::NETWORK_DEVICE + group as u32;
        mount
    }

    pub const fn devices(frame: &'a mut [u8], exchange: Exchange) -> Self {
        let mut mount = Self::new(frame, exchange);
        mount.device = DEV_MOUNT_ID;
        mount
    }

    pub fn connect(&mut self) -> Result<(), u32> {
        self.root().map(|_| ())
    }

    pub const fn with_terminal(mut self, terminal: &'a mut TerminalConnection) -> Self {
        self.terminal = Some(terminal);
        self
    }

    pub const fn with_tmpfs(mut self) -> Self {
        self.tmp = Some(TmpMount::new());
        self
    }

    pub(super) fn root(&mut self) -> Result<Fid, u32> {
        if let Some(root) = self.root {
            return Ok(root);
        }
        self.client.negotiate_with_fallback(dcpu32_os_abi::IO_BUFFER_MAX)?;
        // The kernel authorizes the POSIX service to speak for its callers.
        let (root, qid) = self.client.attach(0, b"root", b"")?;
        if self.device == 1 {
            self.mutable_root = self.client.getattr_access(root)
                .is_ok_and(|(_, access)| access.mode & 0o222 != 0);
            if !self.mutable_root {
                self.root_is_exfat = self.client.stat_fs(root).is_ok_and(|stat| stat.kind == super::EXFAT_SUPER_MAGIC);
            }
        }
        self.root = Some(root);
        self.root_qid = Some(qid);
        Ok(root)
    }

    fn walk(&mut self, path: &[u8]) -> Result<Fid, u32> {
        let path = if crate::filesystem::network_mount(self.device).is_some() {
            if path == b"net" { b"".as_slice() } else { path.strip_prefix(b"net/").ok_or(ENOENT)? }
        } else if self.device == DEV_MOUNT_ID {
            if path == DEV_MOUNT {
                b"".as_slice()
            } else {
                path.strip_prefix(DEV_PREFIX).ok_or(ENOENT)?
            }
        } else {
            path
        };
        let root = self.root()?;
        self.walk_from(root, path).map(|(fid, _)| fid)
    }

    pub(super) fn walk_from(&mut self, root: Fid, path: &[u8]) -> Result<(Fid, Option<Qid>), u32> {
        let mut current = root;
        let mut components = path
            .split(|&byte| byte == b'/')
            .filter(|part| !part.is_empty())
            .peekable();
        let mut single_component = false;
        loop {
            let result = if single_component {
                self.client.walk(current, components.next().as_slice())
            } else {
                let before_walk = components.clone();
                match self.client.walk_chunk(current, &mut components) {
                    // A partial reply contains neither the failure errno nor a new fid.
                    Ok(Walk::Partial { .. }) => {
                        components = before_walk;
                        single_component = true;
                        continue;
                    }
                    result => result,
                }
            };
            if current != root {
                let _ = self.client.clunk(current);
            }
            let Walk::Complete { fid, qid } = result? else {
                return Err(EPROTO);
            };
            if components.peek().is_none() {
                return Ok((fid, qid));
            }
            current = fid;
        }
    }

    pub(super) fn copy_link(client: &mut Client<'_, MountExchange>, fid: Fid, output: &mut [u8]) -> Result<usize, u32> {
        let target = client.link_target(fid)?;
        if target.len() >= PATH_MAX { return Err(crate::ERANGE); }
        let count = output.len().min(target.len());
        output[..count].copy_from_slice(&target[..count]);
        Ok(count)
    }

    fn with_fid<T>(
        &mut self,
        path: &[u8],
        use_fid: impl FnOnce(&mut Client<'a, MountExchange>, Fid) -> Result<T, u32>,
    ) -> Result<T, u32> {
        let fid = self.walk(path)?;
        let result = use_fid(&mut self.client, fid);
        let closed = self.client.clunk(fid);
        result.and_then(|value| closed.map(|()| value))
    }

    pub(super) fn stat_at_fid(&mut self, anchor: Fid, name: &[u8], device: u32) -> Result<(Qid, Stat), u32> {
        let (fid, _) = self.walk_from(anchor, name)?;
        let result = self.client.getattr(fid, device);
        let closed = self.client.clunk(fid);
        result.and_then(|value| closed.map(|()| value))
    }

    fn open_entry(&self, handle: RemoteHandle) -> Result<OpenFile, u32> {
        self.files
            .get(handle.index())
            .copied()
            .flatten()
            .ok_or(EBADF)
    }

    fn file(&self, handle: RemoteHandle) -> Result<OpenFile, u32> {
        let entry = self.open_entry(handle)?;
        if entry.terminal { Err(EBADF) } else { Ok(entry) }
    }

    fn terminal_file(&self, handle: RemoteHandle) -> Result<Opened, u32> {
        if let Some(index) = handle.index().checked_sub(OPEN_FILES) {
            return self.console.as_ref().and_then(|files| files.get(index)).copied().ok_or(EBADF);
        }
        let entry = self.open_entry(handle)?;
        if entry.terminal { Ok(entry.file) } else { Err(EBADF) }
    }

    fn check_open_flags(&self, flags: u32, stat:Stat) -> Result<(), u32> {
        let write = flags & (O_WRONLY | crate::O_RDWR | crate::O_TRUNC) != 0;
        if write && stat.st_dev!=super::boot::CGROUP_DEVICE && !(stat.st_dev == super::boot::PROC_DEVICE && super::boot::proc_map_inode(stat.st_ino)) && self.device == 1 && !self.mutable_root { Err(EROFS) } else { Ok(()) }
    }

    fn open_file(
        &mut self, path: &[u8], stat: Stat, directory: bool, flags: u32,
    ) -> Result<RemoteHandle, u32> {
        let slot = self.files.iter().position(Option::is_none).ok_or(EMFILE)?;
        if let Some(device) = Node::Remote(stat, None).terminal_device().filter(|_| self.device == DEV_MOUNT_ID) {
            let file = self.terminal.as_deref_mut().ok_or(ENXIO)?.open(device, stat.st_ino, flags)?;
            self.files[slot] = Some(OpenFile { file, directory: None, refs: 1, terminal: true, extent: false });
            return Ok(RemoteHandle::new(slot));
        }
        let walked = self.walk(path)?;
        let live = crate::filesystem::network_mount(self.device).is_some() || self.mutable_root || self.root_is_exfat
            || matches!(stat.st_dev, super::placed::DISK_DEVICE | super::boot::PROC_DEVICE | super::boot::CGROUP_DEVICE);
        let directory = directory.then(|| if live {
            Directory::Anchor(walked)
        } else {
            Directory::Path(AbsolutePath::from_member(path))
        });
        self.open_walked(slot, walked, stat, flags, directory)
    }

    fn open_walked(
        &mut self, slot: usize, walked: Fid, stat: Stat, flags: u32, directory: Option<Directory>,
    ) -> Result<RemoteHandle, u32> {
        let anchor = matches!(directory, Some(Directory::Anchor(_)));
        let fid = if anchor {
            match self.walk_from(walked, b"") {
                Ok((clone, _)) => clone,
                Err(error) => {
                    let _ = self.client.clunk(walked);
                    return Err(error);
                }
            }
        } else {
            walked
        };
        let result = self.client.open(fid, flags).and_then(|file| {
            if file.qid.path == stat.st_ino {
                Ok(file)
            } else {
                Err(EPROTO)
            }
        });
        let file = match result {
            Ok(file) => file,
            Err(errno) => {
                let _ = self.client.clunk(fid);
                if anchor {
                    let _ = self.client.clunk(walked);
                }
                return Err(errno);
            }
        };
        self.files[slot] = Some(OpenFile {
            file, directory, refs: 1, terminal: false, extent: false,
        });
        Ok(RemoteHandle::new(slot))
    }

    fn parent(&mut self, path: &[u8]) -> Result<Fid, u32> {
        let parent = path.iter().rposition(|&byte| byte == b'/').map_or(0, |offset| offset);
        self.walk(&path[..parent])
    }

    fn with_entry_parent<T>(
        &mut self, entry: RemoteEntry<'_>, use_parent: impl FnOnce(&mut Self, Fid, &[u8]) -> Result<T, u32>,
    ) -> Result<T, u32> {
        match entry {
            RemoteEntry::Anchored(parent, name) => use_parent(self, Fid(parent.0), name),
            RemoteEntry::Path(path) => {
                let name = path.rsplit(|&byte| byte == b'/').next().ok_or(ENOENT)?;
                let parent = self.parent(path)?;
                let result = use_parent(self, parent, name);
                let closed = self.client.clunk(parent);
                result.and_then(|value| closed.map(|()| value))
            }
        }
    }

    fn set_created_owner(&mut self, fid: Fid, uid: u32) -> Result<(), u32> {
        if uid == 0 {
            return Ok(());
        }
        self.client.setattr(fid, super::SetAttributes { uid: Some(uid), ..Default::default() })
    }

    fn create_at_fid(
        &mut self, slot: usize, parent: Fid, name: &[u8], access: FileAccess, flags: u32,
    ) -> Result<(Stat, RemoteHandle), u32> {
        // Tlcreate changes its input fid to the new file. Keep the parent for rollback.
        let (fid, _) = self.walk_from(parent, b"")?;
        let flags = flags & (crate::O_WRONLY | crate::O_RDWR | crate::O_TRUNC) | crate::O_EXCL;
        let file = match self.client.create(fid, name, flags, access.mode, access.gid) {
            Ok(file) => file,
            Err(error) => {
                let _ = self.client.clunk(fid);
                return Err(error);
            }
        };
        let stat = self.set_created_owner(file.fid, access.uid)
            .and_then(|()| self.client.getattr(file.fid, self.device))
            .and_then(|(qid, stat)| if qid.path == file.qid.path { Ok(super::placed::mounted_stat(qid, stat)) } else { Err(EPROTO) });
        let stat = match stat {
            Ok(stat) => stat,
            Err(error) => {
                let _ = self.client.clunk(file.fid);
                let _ = self.client.unlink(parent, name, 0);
                return Err(error);
            }
        };
        self.files[slot] = Some(OpenFile { file, directory: None, refs: 1, terminal: false, extent: false });
        Ok((stat, RemoteHandle::new(slot)))
    }

    fn own_new_entry(&mut self, parent: Fid, name: &[u8], uid: u32, flags: u32) -> Result<(), u32> {
        if uid == 0 {
            return Ok(());
        }
        let result = (|| {
            let (fid, _) = self.walk_from(parent, name)?;
            let changed = self.set_created_owner(fid, uid);
            changed.and(self.client.clunk(fid))
        })();
        if result.is_err() {
            let _ = self.client.unlink(parent, name, flags);
        }
        result
    }

    fn with_object<T>(
        &mut self, object: RemoteObject<'_>, use_fid: impl FnOnce(&mut Client<'a, MountExchange>, Fid) -> Result<T, u32>,
    ) -> Result<T, u32> {
        match object {
            RemoteObject::Open(handle) => {
                let fid = self.file(handle)?.file.fid;
                use_fid(&mut self.client, fid)
            }
            RemoteObject::Lookup(handle) => use_fid(&mut self.client, Fid(handle.0)),
            RemoteObject::Path(path) => self.with_fid(path, use_fid),
        }
    }

    fn file_system_stats(&mut self, object: RemoteObject<'_>) -> Result<super::StatFs, u32> {
        self.with_object(object, Client::stat_fs)
    }

    fn live_directory<'b>(
        &mut self, origin: Fid, mut child: Qid, output: &'b mut [u8; ABSOLUTE_MEMBER_MAX],
    ) -> Result<&'b [u8], u32> {
        let root = self.root_qid.ok_or(EPROTO)?;
        let mut at = origin;
        let mut start = output.len();
        let result: Result<usize, u32> = (|| {
            while child.path != root.path {
                let (parent, qid) = self.walk_from(at, b"..")?;
                if at != origin {
                    let _ = self.client.clunk(at);
                }
                at = parent;
                let (clone, _) = self.walk_from(parent, b"")?;
                let mut name = [0; NAME_MAX];
                let length = self.client.open(clone, O_RDONLY | O_DIRECTORY)
                    .and_then(|file| self.child_name(file, child, &mut name));
                let _ = self.client.clunk(clone);
                let length = length?;
                let next = start.checked_sub(length + 1).ok_or(ENAMETOOLONG)?;
                output[next] = b'/';
                output[next + 1..start].copy_from_slice(&name[..length]);
                start = next;
                child = qid.ok_or(EPROTO)?;
            }
            Ok(if start == output.len() { start } else { start + 1 })
        })();
        if at != origin {
            let _ = self.client.clunk(at);
        }
        Ok(&output[result?..])
    }

    fn create_special(
        &mut self, entry: RemoteEntry<'_>, access: FileAccess, kind: SpecialFile,
    ) -> Result<Qid, u32> {
        self.root()?;
        if !self.mutable_root {
            return Err(EROFS);
        }
        self.with_entry_parent(entry, |mount, parent, name| {
            let qid = match kind {
                SpecialFile::Fifo => mount.client.mknod_fifo(parent, name, access.mode, access.gid)?,
                SpecialFile::Socket => mount.client.mknod_socket(parent, name, access.mode, access.gid)?,
            };
            mount.own_new_entry(parent, name, access.uid, 0)?;
            Ok(qid)
        })
    }
}

impl ArchivePort for ArchiveMount<'_> {
    fn pty_read_state(&mut self, handle: RemoteHandle) -> Result<Option<crate::pty::PtyReadState>, u32> {
        let file = self.file(handle)?.file;
        self.client.pty_read_state(file)
    }

    fn pty_attrs(
        &mut self, handle: RemoteHandle, change: Option<(u32, crate::termios::Termios)>,
    ) -> Result<crate::termios::Termios, u32> {
        let file = self.file(handle)?.file;
        self.client.pty_attrs(file, change)
    }

    fn read_pty(
        &mut self, handle: RemoteHandle, count: usize,
        deliver: &mut dyn FnMut(&[u8]) -> Result<(), u32>,
    ) -> Result<usize, u32> {
        let file = self.file(handle)?.file;
        if count == 0 {
            return Ok(0);
        }
        let bytes = self.client.read_packet(super::wire::TPTYPEEK, file, 0, count)?;
        let count = bytes.len();
        // Admit the caller before consumption, even for an empty canonical EOF record.
        // The broker serializes device requests across peek, delivery and consume.
        deliver(bytes)?;
        self.client.pty_control(file, crate::pty::PtyControl::Consume { count: count as u32 })?;
        Ok(count)
    }

    fn pty_control(&mut self, handle: RemoteHandle, control: crate::pty::PtyControl) -> Result<u32, u32> {
        let file = self.file(handle)?.file;
        self.client.pty_control(file, control).map_err(|error| {
            if error == crate::ENOTTY { EINVAL } else { error }
        })
    }

    fn write_pty_input(&mut self, handle: RemoteHandle, input: &[u8]) -> Result<(Result<usize, u32>, u32), u32> {
        self.client.write_pty_input(self.file(handle)?.file, input)
    }
    fn cgroup_mount(&mut self)->bool{
        self.file_system_stats(RemoteObject::Path(b"sys/fs/cgroup")).is_ok_and(|s|s.kind==super::boot::CGROUP_MAGIC)
    }

    fn boot_mount(&mut self, output: &mut [u8]) -> Result<(usize, bool), u32> {
        let root = self.root()?;
        self.client.boot_mount(root, output)
    }

    fn path_limit(&mut self, object: RemoteObject<'_>, limit: VolumeLimit) -> Result<u32, u32> {
        let stats = self.file_system_stats(object)?;
        match (stats.kind, limit) {
            (_, VolumeLimit::NameBytes) => Ok(stats.name_max),
            (kind, VolumeLimit::CreateSymlinks) => {
                Ok(u32::from(kind == super::EXFAT_SUPER_MAGIC && self.mutable_root))
            }
            (super::USTAR_SUPER_MAGIC, limit) => Ok(crate::archive::path_limit(limit, stats.blocks)),
            (super::EXFAT_SUPER_MAGIC, VolumeLimit::Links) => Ok(crate::exfat_limits::LINK_MAX),
            (super::EXFAT_SUPER_MAGIC, VolumeLimit::SymlinkBytes) => Ok((crate::PATH_MAX - 1) as u32),
            (super::EXFAT_SUPER_MAGIC, VolumeLimit::FileSizeBits) => {
                let bytes = stats.blocks.saturating_mul(u64::from(stats.block_size));
                Ok(signed_file_size_bits(bytes))
            }
            (super::EXFAT_SUPER_MAGIC, VolumeLimit::TimestampResolution) => {
                Ok(crate::exfat_limits::ACCESS_RESOLUTION_NS)
            }
            (super::EXFAT_SUPER_MAGIC, VolumeLimit::AllocationBytes) => Ok(stats.block_size),
            _ => Err(EINVAL),
        }
    }

    fn nosuid(&mut self, object: RemoteObject<'_>) -> Result<bool, u32> {
        match self.file_system_stats(object) {
            Ok(stats) => Ok(matches!(stats.kind, super::EXFAT_SUPER_MAGIC | super::boot::PROC_SUPER_MAGIC | super::boot::HOST_SUPER_MAGIC)),
            Err(38 | crate::ENOTSUP) => Ok(false), // ENOSYS or EOPNOTSUPP
            Err(error) => Err(error),
        }
    }

    fn statvfs(&mut self, object: RemoteObject<'_>) -> Result<crate::statvfs::StatVfs, u32> {
        use crate::statvfs::{ST_NOSUID, ST_RDONLY};
        if self.device == DEV_MOUNT_ID {
            let root = self.root()?;
            return self.client.stat_fs(root)?.posix(ST_RDONLY | ST_NOSUID);
        }
        let stats = self.file_system_stats(object)?;
        let flags = if stats.kind==super::boot::CGROUP_MAGIC {ST_NOSUID} else if matches!(stats.kind, super::boot::PROC_SUPER_MAGIC | super::boot::HOST_SUPER_MAGIC) {
            ST_RDONLY | ST_NOSUID
        } else if matches!(stats.kind, super::USTAR_SUPER_MAGIC | super::placed::NAMESPACE_SUPER_MAGIC) {
            ST_RDONLY
        } else {
            let root = self.root()?;
            let (_, access) = self.client.getattr_access(root)?;
            let writable = if access.mode & 0o222 == 0 { ST_RDONLY } else { 0 };
            let nosuid = if stats.kind == super::EXFAT_SUPER_MAGIC { ST_NOSUID } else { 0 };
            writable | nosuid
        };
        stats.posix(flags)
    }

    fn has_open_files(&self) -> bool { self.files.iter().any(Option::is_some) }

    fn reset_connection(&mut self) {
        debug_assert!(!self.has_open_files());
        self.root = None;
        self.root_qid = None;
    }

    fn stat(&mut self, path: &[u8]) -> Result<Stat, u32> {
        self.lookup_stat(path, LookupMetadata::Full)
    }

    fn reopen(&mut self,handle:RemoteHandle, stat:Stat, flags:u32)->Result<RemoteHandle,u32>{
        self.check_open_flags(flags,stat)?;
        let slot=self.files.iter().position(Option::is_none).ok_or(EMFILE)?;
        let held=self.client.hold_fid(self.file(handle)?.file.fid)?;
        let dir=(stat.st_mode&S_IFMT==S_IFDIR).then_some(Directory::Anchor(held));
        self.open_walked(slot,held,stat,flags,dir)
    }
    fn host_watch(
        &mut self,
        object: Option<(RemoteObject<'_>, u64)>,
        watch: crate::linux_inotify::HostWatch,
        output: &mut [u8],
    ) -> Result<usize, u32> {
        if let Some((object, expected)) = object {
            self.with_object(object, |client, fid| {
                if client.getattr_access(fid)?.0.path != expected {
                    return Err(crate::EAGAIN);
                }
                client.host_watch(fid, watch, output)
            })
        } else {
            let fid = self.root()?;
            self.client.host_watch(fid, watch, output)
        }
    }

    fn proc_mapping(&mut self, lease: u32, file: crate::filesystem::MapFileIdentity, name: &[u8]) -> Result<(), u32> {
        self.root()?;
        self.client.proc_mapping(lease, file, name)
    }
    fn proc_fds(&mut self,pid:u32,mask:u32,exe:bool)->Result<(),u32>{
        self.root()?;
        self.client.proc_fds(pid,mask,exe)
    }
    fn lookup_stat(&mut self, path: &[u8], metadata: LookupMetadata) -> Result<Stat, u32> {
        let device = self.device;
        if path.is_empty() {
            let root = self.root()?;
            let (qid, stat) = lookup_attributes(&mut self.client, root, device, metadata)?;
            return Ok(super::placed::mounted_stat(qid, stat));
        }
        self.with_fid(path, |client, fid| {
            lookup_attributes(client, fid, device, metadata).map(|(qid, stat)| super::placed::mounted_stat(qid, stat))
        })
    }

    fn stat_child(&mut self, directory: RemoteHandle, name: &[u8]) -> Result<Option<Stat>, u32> {
        let Some(Directory::Anchor(anchor)) = self.file(directory)?.directory else {
            return Ok(None);
        };
        self.stat_at_fid(anchor, name, self.device)
            .map(|(qid, stat)| Some(super::placed::mounted_stat(qid, stat)))
    }

    fn read_link(&mut self, path: &[u8], output: &mut [u8]) -> Result<usize, u32> {
        self.with_fid(path, |client, fid| Self::copy_link(client, fid, output))
    }

    fn open(&mut self, path: &[u8], stat: Stat, directory: bool) -> Result<RemoteHandle, u32> {
        self.open_file(path, stat, directory, O_RDONLY)
    }

    fn open_flags(&mut self, path: &[u8], stat: Stat, flags: u32) -> Result<RemoteHandle, u32> {
        self.check_open_flags(flags,stat)?;
        self.open_file(path, stat, stat.st_mode & S_IFMT == S_IFDIR, flags)
    }

    fn open_child(&mut self, parent: RemoteHandle, name: &[u8], stat: Stat, flags: u32) -> Result<RemoteHandle, u32> {
        self.check_open_flags(flags,stat)?;
        let Some(Directory::Anchor(anchor)) = self.file(parent)?.directory else { return Err(EBADF) };
        let slot = self.files.iter().position(Option::is_none).ok_or(EMFILE)?;
        let (walked, qid) = self.walk_from(anchor, name)?;
        // Check before Tlopen, since O_TRUNC can change the object.
        if !qid.is_some_and(|qid| qid.path == stat.st_ino) {
            let _ = self.client.clunk(walked);
            return Err(crate::EAGAIN);
        }
        let directory = (stat.st_mode & S_IFMT == S_IFDIR).then_some(Directory::Anchor(walked));
        self.open_walked(slot, walked, stat, flags, directory)
    }

    fn start_lookup(&mut self, directory: RemoteHandle, metadata: LookupMetadata) -> Result<Option<(LookupHandle, Stat, bool)>, u32> {
        let Some(Directory::Anchor(anchor)) = self.file(directory)?.directory else { return Ok(None) };
        self.walk_lookup(LookupHandle(anchor.0, 0), b"", metadata).map(Some)
    }

    fn walk_lookup(&mut self, parent: LookupHandle, name: &[u8], metadata: LookupMetadata) -> Result<(LookupHandle, Stat, bool), u32> {
        let (walked, _) = self.walk_from(Fid(parent.0), name)?;
        match lookup_attributes(&mut self.client, walked, self.device, metadata) {
            Ok((qid, stat)) => Ok((LookupHandle(walked.0, 0), super::placed::mounted_stat(qid, stat),
                                   self.root_qid.is_some_and(|root| root.path == qid.path))),
            Err(error) => {
                let _ = self.client.clunk(walked);
                Err(error)
            }
        }
    }

    fn read_lookup_link(&mut self, link: LookupHandle, output: &mut [u8]) -> Result<usize, u32> {
        Self::copy_link(&mut self.client, Fid(link.0), output)
    }

    fn open_lookup(&mut self, target: LookupHandle, stat: Stat, flags: u32) -> Result<RemoteHandle, u32> {
        self.check_open_flags(flags,stat)?;
        let slot = self.files.iter().position(Option::is_none).ok_or(EMFILE)?;
        let (walked, _) = self.walk_from(Fid(target.0), b"")?;
        let directory = (stat.st_mode & S_IFMT == S_IFDIR).then_some(Directory::Anchor(walked));
        self.open_walked(slot, walked, stat, flags, directory)
    }

    fn close_lookup(&mut self, target: LookupHandle) {
        let _ = self.client.clunk(Fid(target.0));
    }

    fn create_file(
        &mut self, path: &[u8], access: FileAccess, flags: u32,
    ) -> Result<(Stat, RemoteHandle), u32> {
        self.root()?;
        if !self.mutable_root {
            return Err(EROFS);
        }
        let slot = self.files.iter().position(Option::is_none).ok_or(EMFILE)?;
        let name = path.rsplit(|&byte| byte == b'/').next().ok_or(ENOENT)?;
        let parent = self.parent(path)?;
        let result = self.create_at_fid(slot, parent, name, access, flags);
        let _ = self.client.clunk(parent);
        result
    }

    fn create_lookup(
        &mut self, parent: LookupHandle, name: &[u8], access: FileAccess, flags: u32,
    ) -> Result<(Stat, RemoteHandle), u32> {
        if !self.mutable_root {
            return Err(EROFS);
        }
        let slot = self.files.iter().position(Option::is_none).ok_or(EMFILE)?;
        self.create_at_fid(slot, Fid(parent.0), name, access, flags)
    }

    fn create_directory(&mut self, entry: RemoteEntry<'_>, access: FileAccess) -> Result<(), u32> {
        self.root()?;
        self.with_entry_parent(entry, |mount, parent, name| {
            if !mount.mutable_root && mount.client.stat_fs(parent)?.kind!=super::boot::CGROUP_MAGIC{return Err(EROFS)}
            mount.client.mkdir(parent, name, access.mode, access.gid)?;
            mount.own_new_entry(parent, name, access.uid, crate::AT_REMOVEDIR)
        })
    }

    fn create_fifo(&mut self, entry: RemoteEntry<'_>, access: FileAccess) -> Result<(), u32> {
        self.create_special(entry, access, SpecialFile::Fifo).map(|_| ())
    }

    fn create_device(&mut self, entry: RemoteEntry<'_>, access: FileAccess, device: u32) -> Result<(), u32> {
        self.root()?;
        if !self.mutable_root {
            return Err(EROFS);
        }
        self.with_entry_parent(entry, |mount, parent, name| {
            mount.client.mknod_device(parent, name, access.mode, access.gid, device)?;
            mount.own_new_entry(parent, name, access.uid, 0)
        })
    }

    fn create_socket(&mut self, entry: RemoteEntry<'_>, access: FileAccess) -> Result<(u32, u64), u32> {
        let qid = self.create_special(entry, access, SpecialFile::Socket)?;
        Ok((super::placed::mounted_device(qid, self.device), qid.path))
    }

    fn symlink(&mut self, entry: RemoteEntry<'_>, target: &[u8], access: FileAccess) -> Result<(), u32> {
        self.root()?;
        if !self.mutable_root {
            return Err(EROFS);
        }
        self.with_entry_parent(entry, |mount, parent, name| {
            mount.client.symlink(parent, name, target, access.gid)?;
            mount.own_new_entry(parent, name, access.uid, 0)
        })
    }

    fn unlink(&mut self, path: &[u8], directory: bool) -> Result<(), u32> {
        let name = path.rsplit(|&byte| byte == b'/').next().ok_or(ENOENT)?;
        let parent = self.parent(path)?;
        let result = self.unlink_lookup(LookupHandle(parent.0, 0), name, directory);
        let close = self.client.clunk(parent);
        result.and(close)
    }

    fn unlink_lookup(&mut self, parent: LookupHandle, name: &[u8], directory: bool) -> Result<(), u32> {
        let flags = if directory { crate::AT_REMOVEDIR } else { 0 };
        self.client.unlink(Fid(parent.0), name, flags)
    }

    fn link(&mut self, source: LinkSource<'_>, target: RemoteEntry<'_>) -> Result<(), u32> {
        self.root()?;
        if !self.mutable_root {
            return Err(EROFS);
        }
        self.with_entry_parent(target, |mount, parent, name| match source {
            LinkSource::Path(path) => mount.with_fid(path, |client, file| client.link(parent, file, name)),
            LinkSource::Held(file) => mount.client.link(parent, Fid(file.0), name),
        })
    }

    fn rename(&mut self, old: &[u8], new: &[u8]) -> Result<(), u32> {
        self.rename_entries(RemoteEntry::Path(old), RemoteEntry::Path(new))
    }

    fn rename_entries(&mut self, old: RemoteEntry<'_>, new: RemoteEntry<'_>) -> Result<(), u32> {
        self.with_entry_parent(old, |mount, from, old_name| {
            mount.with_entry_parent(new, |mount, to, new_name| {
                mount.client.rename_at(from, old_name, to, new_name)
            })
        })
    }

    fn writable_at(&mut self, object: RemoteObject<'_>) -> Result<bool, u32> {
        if !self.mutable_root {
            return self.file_system_stats(object).map(|s|s.kind==super::boot::CGROUP_MAGIC).or_else(|e|if matches!(e,38|crate::ENOTSUP){Ok(false)}else{Err(e)});
        }
        match ArchivePort::statvfs(self, object) {
            Ok(info) => Ok(info.f_flag & crate::statvfs::ST_RDONLY == 0),
            Err(38 | crate::ENOTSUP) => Ok(false),
            Err(error) => Err(error),
        }
    }

    fn writable(&self) -> bool {
        self.mutable_root
    }

    fn immutable_file(&mut self, handle: RemoteHandle) -> Result<bool, u32> {
        match self.file_system_stats(RemoteObject::Open(handle)) {
            Ok(info) => Ok(info.kind == super::USTAR_SUPER_MAGIC),
            Err(38 | crate::ENOTSUP) => Ok(false),
            Err(error) => Err(error),
        }
    }

    fn shared_extent(
        &mut self, handle: RemoteHandle, writer: Option<RemoteHandle>,
    ) -> Result<Option<crate::SharedExtent>, u32> {
        let file = self.file(handle)?.file;
        if self.device != DEV_MOUNT_ID && !self.mutable_root && !self.root_is_exfat
            && file.qid.path & super::placed::DISK_QID == 0
        {
            return Ok(None);
        }
        let writer = writer.map(|handle| self.file(handle).map(|entry| entry.file)).transpose()?;
        // A failed reply can follow an acquired grant. Tputpages is idempotent.
        self.files[handle.index()].as_mut().unwrap().extent = true;
        match self.client.shared_extent(file, writer) {
            Ok(extent) => Ok(Some(extent)),
            Err(38 | crate::ENOTSUP) => {
                self.files[handle.index()].as_mut().unwrap().extent = false;
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    fn release_extent(&mut self, handle: RemoteHandle) -> Result<(), u32> {
        let entry = self.file(handle)?;
        if entry.extent {
            self.client.release_extent(entry.file)?;
            self.files[handle.index()].as_mut().unwrap().extent = false;
        }
        Ok(())
    }

    fn write_extent(&mut self, handle: RemoteHandle, range: core::ops::Range<u32>) -> Result<(), u32> {
        let file = self.file(handle)?.file;
        self.client.write_extent(file, range)
    }

    fn has_directory_anchor(&self, handle: RemoteHandle) -> bool {
        self.file(handle).is_ok_and(|file| matches!(file.directory, Some(Directory::Anchor(_))))
    }

    fn seek_region(&mut self, handle: RemoteHandle, offset: u64, whence: u32) -> Result<Option<u64>, u32> {
        let file = self.file(handle)?.file;
        self.client.seek_region(file, offset, whence)
    }

    fn stat_open(&mut self, handle: RemoteHandle) -> Result<Option<Stat>, u32> {
        let file = self.file(handle)?.file;
        match self.client.getattr(file.fid, self.device) {
            Ok((qid, stat)) => Ok(Some(super::placed::mounted_stat(qid, stat))),
            Err(38 | crate::ENOTSUP) if !self.mutable_root => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn mark_accessed(&mut self, handle: RemoteHandle) -> Result<(), u32> {
        let fid = self.file(handle)?.file.fid;
        self.client.setattr(fid, super::SetAttributes::access_now())
    }

    fn set_metadata(&mut self, object: RemoteObject<'_>, change: MetadataChange) -> Result<(), u32> {
        let request = super::SetAttributes {
            mode: change.mode,
            uid: change.ownership.map(|(uid, _)| uid),
            gid: change.ownership.map(|(_, gid)| gid),
            times: change.times,
            ctime: true,
            ..Default::default()
        };
        self.with_object(object, |client, fid| client.setattr(fid, request))
    }

    fn resize(&mut self, handle: RemoteHandle, length: u64) -> Result<(), u32> {
        if !self.mutable_root {
            return Err(EROFS);
        }
        let file = self.file(handle)?.file;
        self.client.setattr(file.fid, super::SetAttributes::truncate(length))
    }

    fn allocate(&mut self, handle: RemoteHandle, range: core::ops::Range<u64>) -> Result<(), u32> {
        if !self.mutable_root {
            return Err(EROFS);
        }
        let file = self.file(handle)?.file;
        self.client.reserve_space(file, range)
    }

    fn supports_allocation(&mut self, object: RemoteObject<'_>) -> Result<bool, u32> {
        if !self.mutable_root {
            return Ok(false);
        }
        self.with_object(object, Client::supports_allocation)
    }

    fn sync(&mut self, handle: RemoteHandle, data_only: bool) -> Result<(), u32> {
        let file = self.file(handle)?.file;
        self.client.sync(file, data_only)
    }

    fn sync_storage(&mut self) -> Result<(), u32> {
        let root = self.root()?;
        let mut path = [0; dcpu32_os_abi::BOOT_MOUNT_PATH_BYTES];
        let (length, _) = self.client.boot_mount(root, &mut path)?;
        let (fid, _) = self.walk_from(root, &path[1..length])?;
        let result = self.client.open(fid, O_RDONLY | O_DIRECTORY)
            .and_then(|file| self.client.sync(file, false));
        result.and(self.client.clunk(fid))
    }

    fn write(&mut self, handle: RemoteHandle, offset: u64, input: &[u8]) -> Result<usize, u32> {
        let file = self.file(handle)?.file;
        if self.device == 1 && super::boot::proc_map_inode(file.qid.path) {
            if input.len() > self.client.write_limit(file)? {
                return Err(crate::EINVAL);
            }
            return self.client.write(file, offset, input);
        }
        if self.device != DEV_MOUNT_ID && !self.mutable_root && !super::boot::cgroup_inode(file.qid.path) {
            return Err(EROFS);
        }
        if self.device == DEV_MOUNT_ID {
            return self.client.write(file, offset, input);
        }
        self.client.write_file(file, offset, input)
    }

    fn read_entropy(&mut self, output: &mut [u8]) -> Result<(), u32> {
        if self.device != DEV_MOUNT_ID {
            return Err(crate::ENOSYS);
        }
        let root = self.root()?;
        let node = DeviceNode::Entropy;
        let Walk::Complete { fid, .. } = self.client.walk(root, &[node.name()]).map_err(|error| if error == ENOENT { crate::ENOSYS } else { error })? else {
            return Err(crate::ENOSYS);
        };
        let result = self.client.open(fid, O_RDONLY).and_then(|file| {
            if file.qid != node.qid() {
                return Err(crate::ENOSYS);
            }
            if self.read_open(file, 0, output)? == output.len() {
                Ok(())
            } else {
                Err(crate::ENOSYS)
            }
        });
        let closed = self.client.clunk(fid);
        result.and(closed)
    }

    fn read(&mut self, handle: RemoteHandle, offset: u64, output: &mut [u8]) -> Result<usize, u32> {
        self.read_open(self.file(handle)?.file, offset, output)
    }

    fn boot_console(&mut self) -> Result<[RemoteHandle; 2], u32> {
        if self.console.is_some() {
            return Err(EBUSY);
        }
        let terminal = self.terminal.as_deref_mut().ok_or(ENXIO)?;
        let device = TerminalDevice::Controlling;
        let qid = DeviceNode::terminal(device).qid().path;
        let input = terminal.open(device, qid, O_RDONLY)?;
        match terminal.open(device, qid, O_WRONLY) {
            Ok(output) => {
                self.console = Some([input, output]);
                Ok([BOOT_INPUT, BOOT_OUTPUT])
            }
            Err(errno) => {
                terminal.close(input.fid);
                Err(errno)
            }
        }
    }

    fn read_terminal(
        &mut self, handle: RemoteHandle, count: usize, ready: &[u8],
        deliver: &mut dyn FnMut(&[u8]) -> Result<(), u32>,
    ) -> Result<usize, u32> {
        let file = self.terminal_file(handle)?;
        self.terminal.as_deref_mut().ok_or(ENXIO)?.read(file, count, ready, deliver)
    }

    fn write_terminal(
        &mut self, handle: RemoteHandle, input: &[u8], emit: &mut dyn FnMut(&[u8]),
    ) -> Result<usize, u32> {
        let file = self.terminal_file(handle)?;
        self.terminal.as_deref_mut().ok_or(ENXIO)?.write(file, input, emit)
    }

    fn read_dir(
        &mut self, handle: RemoteHandle, cursor: u64, output: &mut [u8], hide: &[&[u8]],
    ) -> Result<(usize, u64, bool), u32> {
        self.list_open(self.file(handle)?.file, cursor, output, hide)
    }

    fn temporary(&mut self) -> Option<&mut dyn TemporaryPort> {
        if self.tmp.is_some() { Some(self) } else { None }
    }

    fn directory<'b>(
        &mut self,
        handle: RemoteHandle,
        output: &'b mut [u8; ABSOLUTE_MEMBER_MAX],
    ) -> Result<&'b [u8], u32> {
        let opened = self.file(handle)?;
        match opened.directory.ok_or(crate::ENOTDIR)? {
            Directory::Anchor(anchor) => {
                let qid = opened.file.qid;
                if crate::filesystem::network_mount(self.device).is_none() {
                    return self.live_directory(anchor, qid, output);
                }
                let path = self.live_directory(anchor, qid, output)?;
                let start = path.as_ptr() as usize;
                let len = path.len();
                let start = start - output.as_ptr() as usize;
                let end = if len == 0 { 3 } else { 4 + len };
                if end > output.len() { return Err(ENAMETOOLONG); }
                if len != 0 { output.copy_within(start..start + len, 4); output[3] = b'/'; }
                output[..3].copy_from_slice(b"net");
                Ok(&output[..end])
            }
            Directory::Path(path) => {
                let bytes = path.member();
                output[..bytes.len()].copy_from_slice(bytes);
                Ok(&output[..bytes.len()])
            }
        }
    }

    fn retain(&mut self, handle: RemoteHandle) {
        self.files[handle.index()].as_mut().unwrap().refs += 1;
    }

    fn close(&mut self, handle: RemoteHandle) {
        if let Some(file) = self.files[handle.index()].as_mut() {
            file.refs -= 1;
            if file.refs != 0 {
                return;
            }
        }
        if let Some(file) = self.files[handle.index()].take() {
            if file.terminal {
                if let Some(terminal) = &mut self.terminal {
                    terminal.close(file.file.fid);
                }
                return;
            }
            let _ = self.client.clunk(file.file.fid);
            if let Some(Directory::Anchor(fid)) = file.directory {
                let _ = self.client.clunk(fid);
            }
        }
    }
}

impl ArchiveMount<'_> {
    pub(super) fn read_open(&mut self, file: Opened, offset: u64, output: &mut [u8]) -> Result<usize, u32> {
        let limit = self.client.transfer_limit(file);
        // Keep subsequent offsets and destinations word-aligned when the
        // original read is aligned. The last request can use the full limit.
        let word = size_of::<u32>();
        let intermediate = if limit < word { limit } else { limit / word * word };
        let mut done = 0;
        while done < output.len() {
            let remaining = output.len() - done;
            let chunk = if remaining > limit { intermediate } else { remaining };
            let position = offset.checked_add(done as u64).ok_or(EOVERFLOW)?;
            let count = match self
                .client
                .read(file, position, &mut output[done..done + chunk])
            {
                Ok(count) => count,
                Err(_) if done != 0 => return Ok(done),
                Err(errno) => return Err(errno),
            };
            done += count;
            if count < chunk || count == 0 {
                break;
            }
        }
        Ok(done)
    }

    pub(super) fn list_open(
        &mut self,
        file: Opened,
        mut cursor: u64,
        output: &mut [u8],
        hide: &[&[u8]],
    ) -> Result<(usize, u64, bool), u32> {
        let mut written = 0;
        let mut progress = DirectoryProgress::new(cursor);
        while output.len() - written >= DIRENT_BYTES {
            let slots = (output.len() - written) / DIRENT_BYTES;
            let limit = slots.saturating_mul(super::DirectoryEntry::HEADER_BYTES + NAME_MAX);
            let mut page = match self.client.read_directory(file, cursor, limit) {
                Ok(page) => page,
                Err(_) if written != 0 => break,
                Err(errno) => return Err(errno),
            };
            let mut seen = false;
            while let Some(record) = page.next_entry()? {
                seen = true;
                let name = record.name;
                if record.next == 0
                    || record.next == cursor
                    || name.is_empty()
                    || name.len() > NAME_MAX
                    || name.contains(&b'/')
                    || name.contains(&0)
                {
                    return Err(EPROTO);
                }
                cursor = record.next;
                if hide.contains(&name) {
                    continue;
                }
                DirEntry::encode(
                    &mut output[written..written + DIRENT_BYTES],
                    record.qid.path,
                    record.kind,
                    name,
                );
                written += DIRENT_BYTES;
                if output.len() - written < DIRENT_BYTES {
                    return Ok((written, cursor, false));
                }
            }
            if !seen {
                return Ok((written, cursor, true));
            }
            progress.advance(cursor)?;
        }
        Ok((written, cursor, false))
    }
}

#[cfg(test)]
mod entropy_tests {
    extern crate std;

    use super::*;
    use crate::ninep::{Session, StandardDevices};
    use std::cell::{Cell, RefCell};

    std::thread_local! {
        static FAIL: Cell<bool> = const { Cell::new(false) };
        static SERVER: RefCell<Session<StandardDevices>> = const {
            RefCell::new(Session::new(StandardDevices::with_entropy(source), 512))
        };
    }

    fn source(bytes: &mut [u8]) -> Result<(), u32> {
        bytes.fill(0x5a);
        if FAIL.with(Cell::get) { Err(crate::ENOSYS) } else { Ok(()) }
    }

    fn exchange(frame: &mut [u8], request: usize) -> Result<usize, u32> {
        let mut reply = [0; 512];
        let size = SERVER.with(|server| server.borrow_mut().handle(&frame[..request], &mut reply))
            .map_err(|_| EPROTO)?;
        frame[..size].copy_from_slice(&reply[..size]);
        Ok(size)
    }

    #[test]
    fn entropy_reads_the_device_export_and_clunks_on_source_failure() {
        let mut frame = [0; 512];
        let mut mount = ArchiveMount::devices(&mut frame, exchange);
        let mut bytes = [0; crate::protocol::ENTROPY_MAX];
        FAIL.with(|fail| fail.set(true));
        for _ in 0..128 {
            assert_eq!(mount.read_entropy(&mut bytes), Err(crate::ENOSYS));
            assert_eq!(bytes, [0; crate::protocol::ENTROPY_MAX]);
        }
        FAIL.with(|fail| fail.set(false));
        assert_eq!(mount.read_entropy(&mut bytes), Ok(()));
        assert_eq!(bytes, [0x5a; crate::protocol::ENTROPY_MAX]);
    }
}

#[cfg(test)]
mod pty_tests {
    extern crate std;

    use super::*;
    use crate::{ninep::{PtyExport, Session}, pty::PtyControl, EAGAIN, O_RDWR};
    use std::cell::RefCell;

    std::thread_local! {
        static SERVER: RefCell<Session<PtyExport>> = const {
            RefCell::new(Session::new(PtyExport::new(), 512))
        };
    }

    fn exchange(frame: &mut [u8], request: usize) -> Result<usize, u32> {
        let mut reply = [0; 512];
        let size = SERVER.with(|server| server.borrow_mut().handle(&frame[..request], &mut reply))
            .map_err(|_| EPROTO)?;
        frame[..size].copy_from_slice(&reply[..size]);
        Ok(size)
    }

    #[test]
    fn a_partial_walk_preserves_the_component_error_and_releases_fids() {
        let mut frame = [0; 512];
        let mut mount = ArchiveMount::devices(&mut frame, exchange);
        for _ in 0..128 {
            assert_eq!(mount.walk(b"dev/ptmx/child"), Err(crate::ENOTDIR));
        }
        assert!(mount.lookup_stat(b"dev/ptmx", LookupMetadata::Full).is_ok());
    }

    #[test]
    fn pty_buffer_copy_consumes_bytes_only_after_delivery() {
        let mut frame = [0; 512];
        let mut mount = ArchiveMount::devices(&mut frame, exchange);
        const EFAULT: u32 = 14;
        let master_name = b"dev/ptmx";
        let master = mount.lookup_stat(master_name, LookupMetadata::Full)
            .and_then(|stat| mount.open_flags(master_name, stat, O_RDWR)).unwrap();
        assert_eq!(mount.pty_control(master, PtyControl::Name), Ok(1));
        mount.pty_control(master, PtyControl::Grant { uid: 0, gid: 0 }).unwrap();
        mount.pty_control(master, PtyControl::Unlock).unwrap();
        let slave_name = b"dev/pts/1";
        let stat = mount.lookup_stat(slave_name, LookupMetadata::Full).unwrap();
        let slave = mount.open_flags(slave_name, stat, O_RDWR).unwrap();
        let writer = mount.open_flags(slave_name, stat, O_WRONLY).unwrap();
        assert_eq!(ArchivePort::write(&mut mount, master, 0, b"preserve"), Ok(8));
        assert!(matches!(mount.pty_read_state(writer), Err(EBADF)));
        assert!(mount.pty_read_state(master).unwrap().is_none());
        let state = mount.pty_read_state(slave).unwrap().unwrap();
        assert_eq!((state.controls, state.available, state.received), (1, 8, 8));
        assert_eq!(mount.read_pty(writer, 8, &mut |_| unreachable!()), Err(EBADF));
        assert_eq!(mount.pty_control(writer, PtyControl::Consume { count: 8 }), Err(EBADF));
        assert_eq!(mount.read_pty(slave, 8, &mut |_| Err(EAGAIN)), Err(EAGAIN));
        assert_eq!(mount.read_pty(slave, 8, &mut |_| Err(EFAULT)), Err(EFAULT));
        assert_eq!(mount.pty_control(slave, PtyControl::Consume { count: 9 }), Err(EINVAL));
        assert_eq!(mount.read_pty(slave, 3, &mut |bytes| {
            assert_eq!(bytes, b"pre");
            Ok(())
        }), Ok(3));
        assert_eq!(mount.read_pty(slave, 32, &mut |bytes| {
            assert_eq!(bytes, b"serve");
            Ok(())
        }), Ok(5));
        assert_eq!(mount.read_pty(slave, 8, &mut |_| unreachable!()), Err(EAGAIN));
        let state = mount.pty_read_state(slave).unwrap().unwrap();
        assert_eq!((state.available, state.received), (0, 8));

        let attrs = crate::termios::Termios { c_lflag: crate::termios::ICANON, ..crate::termios::Termios::INITIAL };
        mount.pty_attrs(slave, Some((crate::termios::TCSANOW, attrs))).unwrap();
        let eof = attrs.c_cc[crate::termios::VEOF];
        assert_eq!(ArchivePort::write(&mut mount, master, 0, &[eof]), Ok(1));
        assert_eq!(mount.read_pty(slave, 8, &mut |bytes| {
            assert!(bytes.is_empty());
            Err(EAGAIN)
        }), Err(EAGAIN));
        assert_eq!(mount.read_pty(slave, 8, &mut |bytes| {
            assert!(bytes.is_empty());
            Ok(())
        }), Ok(0));
        assert_eq!(mount.read_pty(slave, 8, &mut |_| unreachable!()), Err(EAGAIN));
    }
}
