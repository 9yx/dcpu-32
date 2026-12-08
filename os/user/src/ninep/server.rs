//! Synchronous 9P session and its export port.

use super::{
    attributes::{self, SetAttributes},
    wire::{
        self, DirectoryEntry, Frame, Qid, StatFs, Writer, EPROTO, HEADER, MAX_WALK, MIN_MSIZE, NOFID,
        NOTAG, VERSION,
    },
};
use crate::stat::{Stat, S_IFBLK, S_IFCHR, S_IFIFO, S_IFMT, S_IFSOCK};
use crate::{SharedExtent, AT_REMOVEDIR, EBADF, EINVAL, EIO, EMFILE, EOVERFLOW, EROFS, O_APPEND};

const DEFAULT_FIDS: usize = 16;
// Each semaphore can retain an anchor and a separate I/O fid.
pub(super) const MAX_FIDS: usize = 96 + 2 * (crate::tmpfs::SEMAPHORES + crate::named_message_queue::QUEUES_MAX);
const ENOSYS: u32 = 38;

/// Creation metadata supplied by the 9P client. The export checks authority.
pub struct Create<'a> {
    pub name: &'a [u8],
    pub mode: u32,
    pub gid: u32,
    /// A file is opened with these flags. None creates a directory.
    pub flags: Option<u32>,
}

/// Storage operations used by the 9P server. An export is bound to its
/// authenticated context before handling any wire requests.
pub trait Tree {
    type Node: Copy;

    fn attach(&mut self, user: &[u8], uid: u32, export: &[u8]) -> Result<Self::Node, u32>;
    fn walk(&mut self, parent: Self::Node, name: &[u8]) -> Result<Self::Node, u32>;
    fn qid(&self, node: Self::Node) -> Qid;
    fn stat(&self, node: Self::Node) -> Stat;
    fn birth_time(&self, _node: Self::Node) -> Option<crate::stat::Timespec> { None }
    /// Fetch link counts that require I/O only when requested by the client.
    fn link_count(&mut self, _node: Self::Node) -> Result<Option<u32>, u32> {
        Ok(None)
    }
    fn getattr(&self, node: Self::Node) -> Result<Stat, u32> {
        Ok(self.stat(node))
    }
    fn stat_open(&self, node: Self::Node, _io_node: Self::Node) -> Result<Stat, u32> {
        self.getattr(node)
    }
    fn host_watch(
        &mut self,
        _node: Self::Node,
        _watch: crate::linux_inotify::HostWatch,
        _output: &mut [u8],
    ) -> Result<usize, u32> {
        Err(crate::EOPNOTSUPP)
    }

    fn seek_region(&self, node: Self::Node, offset: u64, whence: u32) -> Result<u64, u32> {
        crate::filesystem::seek_dense(self.getattr(node)?, offset, whence)
    }

    fn stat_fs(&mut self, _node: Self::Node) -> Result<StatFs, u32> {
        Err(ENOSYS)
    }
    /// Return the storage member path and whether the boot root exports proc.
    fn boot_mount(&self, _node: Self::Node) -> Result<(&[u8], bool), u32> {
        Err(ENOSYS)
    }
    /// Obtain a readable page extent and record the file access.
    fn shared_extent(&mut self, _node: Self::Node, _acquire: bool, _writable: bool) -> Result<SharedExtent, u32> {
        Err(ENOSYS)
    }
    fn release_extent(&mut self, _node: Self::Node) -> Result<(), u32> { Ok(()) }
    fn write_extent(&mut self, _node: Self::Node, _range: core::ops::Range<u32>) -> Result<(), u32> {
        Err(ENOSYS)
    }
    fn allocate(&mut self, _node: Self::Node, _range: core::ops::Range<u64>) -> Result<(), u32> {
        Err(crate::EOPNOTSUPP)
    }
    fn supports_allocation(&self, _node: Self::Node) -> bool {
        false
    }
    fn read_link(&mut self, node: Self::Node, output: &mut [u8]) -> Result<usize, u32>;
    fn open(&mut self, node: Self::Node, flags: u32) -> Result<(), u32>;
    /// Return the node used for I/O and close on this open fid. Its walked
    /// node keeps the QID and owns the retained reference.
    fn open_io(&mut self, node: Self::Node, flags: u32, _process: u32) -> Result<Self::Node, u32> {
        self.open(node, flags)?;
        Ok(node)
    }
    fn read(&mut self, node: Self::Node, offset: u64, output: &mut [u8]) -> Result<usize, u32>;
    fn create(&mut self, _directory: Self::Node, _request: Create<'_>) -> Result<Self::Node, u32> {
        Err(EROFS)
    }
    fn proc_mapping(&mut self, _lease: u32, _file: crate::filesystem::MapFileIdentity, _name: &[u8]) -> Result<(), u32> { Err(crate::EOPNOTSUPP) }
    fn proc_fds(&mut self, _pid: u32, _fds: u32, _exe: bool) -> Result<(), u32> { Err(crate::EOPNOTSUPP) }
    fn file_seals(&mut self, _node: Self::Node, _op: u32, _arg: u32) -> Result<u32, u32> { Err(EINVAL) }
    fn create_unnamed(&mut self, _directory: Self::Node, _mode: u32, _uid: u32, _gid: u32) -> Result<Self::Node, u32> {
        Err(crate::EOPNOTSUPP)
    }
    fn write(&mut self, _node: Self::Node, _offset: u64, _input: &[u8]) -> Result<usize, u32> {
        Err(EROFS)
    }
    /// Append in a single storage operation, regardless of the wire offset.
    fn append(&mut self, _node: Self::Node, _input: &[u8]) -> Result<usize, u32> {
        Err(EROFS)
    }
    fn sync(&mut self, _node: Self::Node, _data_only: bool) -> Result<(), u32> {
        Err(ENOSYS)
    }
    fn close(&mut self, _node: Self::Node) {}
    fn pty_read_state(&self, _node: Self::Node) -> Result<Option<crate::pty::PtyReadState>, u32> {
        Err(crate::ENOTTY)
    }
    fn pty_attrs(
        &mut self, _io_node: Self::Node, _change: Option<(u32, crate::termios::Termios)>,
    ) -> Result<crate::termios::Termios, u32> {
        Err(crate::ENOTTY)
    }
    fn pty_peek(&mut self, _io_node: Self::Node, _output: &mut [u8]) -> Result<usize, u32> {
        Err(crate::ENOTTY)
    }
    fn pty_control(&mut self, _io_node: Self::Node, _control: crate::pty::PtyControl) -> Result<u32, u32> {
        Err(crate::ENOTTY)
    }
    fn unlink(&mut self, _directory: Self::Node, _name: &[u8], _remove_dir: bool) -> Result<(), u32> {
        Err(EROFS)
    }
    fn mknod_socket(&mut self, _directory: Self::Node, _name: &[u8], _mode: u32, _gid: u32) -> Result<Self::Node, u32> {
        Err(EROFS)
    }
    fn mknod_device(
        &mut self, _directory: Self::Node, _name: &[u8], _mode: u32, _gid: u32, _device: u32,
    ) -> Result<Self::Node, u32> {
        Err(EROFS)
    }
    fn mknod_fifo(&mut self, _directory: Self::Node, _name: &[u8], _mode: u32, _gid: u32) -> Result<Self::Node, u32> {
        Err(EROFS)
    }
    fn symlink(&mut self, _directory: Self::Node, _name: &[u8], _target: &[u8], _gid: u32) -> Result<Self::Node, u32> {
        Err(EROFS)
    }
    fn link(&mut self, _directory: Self::Node, _target: Self::Node, _name: &[u8]) -> Result<(), u32> {
        Err(EROFS)
    }
    fn rename(&mut self, _old: (Self::Node, &[u8]), _new: (Self::Node, &[u8])) -> Result<(), u32> {
        Err(EROFS)
    }
    /// Some carries the established access mode of an open fid.
    fn setattr(&mut self, _node: Self::Node, _request: SetAttributes, _writable: Option<bool>) -> Result<(), u32> {
        Err(EROFS)
    }
    // Mutable trees may keep objects alive for both opened and unopened fids.
    fn retain(&mut self, _node: Self::Node) {}
    fn release(&mut self, _node: Self::Node) {}

    fn visit_directory(
        &mut self,
        node: Self::Node,
        offset: u64,
        visit: impl FnMut(DirectoryEntry<'_>) -> bool,
    ) -> Result<(), u32>;
}

#[derive(Clone, Copy)]
struct Fid<N> {
    number: u32,
    node: N,
    opened: Option<(u32, N)>,
    // The value records permission established when the mapping was made.
    extent: Option<bool>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum HandleError {
    InvalidFrame,
    ReplyBufferTooSmall,
}

pub(super) enum FileIo<'a> {
    Read(u64, &'a mut [u8]),
    Write(Option<u64>, &'a [u8]),
}

impl FileIo<'_> {
    fn perform<T: Tree>(self, tree: &mut T, node: T::Node) -> Result<usize, u32> {
        match self {
            Self::Read(offset, output) => tree.read(node, offset, output),
            Self::Write(Some(offset), input) => tree.write(node, offset, input),
            Self::Write(None, input) => tree.append(node, input),
        }
    }
}

/// One connection. The caller supplies a reply buffer at least as large as
/// the connection's transport limit. The server has no requests in flight
/// between calls, so flush acknowledges an already completed or absent tag.
pub struct Session<T: Tree> {
    tree: T,
    connection: Connection<T::Node>,
}

/// Per-attachment transport state. Distinct connections can serve the same
/// tree while negotiating their own message sizes and owning their own fids.
pub struct Connection<N: Copy> {
    transport_limit: u32,
    msize: Option<usize>,
    fids: [Option<Fid<N>>; MAX_FIDS],
    capacity: usize,
    local_page_grants: bool,
    hold_open_fids: bool,
}

impl<T: Tree> Session<T> {
    pub fn tree_mut(&mut self) -> &mut T {
        &mut self.tree
    }

    pub const fn new(tree: T, transport_limit: u32) -> Self {
        Self::with_capacity(tree, transport_limit, DEFAULT_FIDS)
    }

    pub const fn with_device_capacity(tree: T, transport_limit: u32) -> Self {
        // Include boot console fids, the root and a transient lookup fid.
        Self::with_capacity(tree, transport_limit, crate::filesystem::RemoteHandle::PER_MOUNT + 2)
    }

    pub const fn with_capacity(tree: T, transport_limit: u32, capacity: usize) -> Self {
        Self { tree, connection: Connection::new(transport_limit, capacity) }
    }

    /// Enable only on the kernel-authenticated boot filesystem endpoint.
    pub const fn with_local_page_grants(mut self) -> Self {
        self.connection.local_page_grants = true;
        self
    }

    pub fn handle(&mut self, input: &[u8], output: &mut [u8]) -> Result<usize, HandleError> {
        self.handle_for_process(input, output, 0)
    }

    /// Supply the caller from the authenticated transport envelope, or zero
    /// for an exchange without a process context.
    pub fn handle_for_process(&mut self, input: &[u8], output: &mut [u8], process: u32) -> Result<usize, HandleError> {
        self.handle_with_io(input, output, process, |tree, node, io| io.perform(tree, node))
    }

    pub fn export_mut(&mut self) -> &mut T {
        &mut self.tree
    }

    pub(super) fn handle_with_io(
        &mut self, input: &[u8], output: &mut [u8], process: u32,
        io: impl FnMut(&mut T, T::Node, FileIo<'_>) -> Result<usize, u32>,
    ) -> Result<usize, HandleError> {
        self.connection.handle_with_io(&mut self.tree, input, output, process, io)
    }
}

impl<N: Copy> Connection<N> {
    pub const fn new(transport_limit: u32, capacity: usize) -> Self {
        assert!(capacity != 0 && capacity <= MAX_FIDS);
        Self {
            transport_limit,
            msize: None,
            fids: [None; MAX_FIDS],
            capacity,
            local_page_grants: false,
            hold_open_fids: false,
        }
    }

    /// Allow the local POSIX server to reopen a descriptor through procfs.
    pub const fn with_held_fids(mut self) -> Self {
        self.hold_open_fids = true;
        self
    }

    pub fn handle<T: Tree<Node = N>>(&mut self, tree: &mut T, input: &[u8], output: &mut [u8], process: u32) -> Result<usize, HandleError> {
        self.handle_with_io(tree, input, output, process, |tree, node, io| io.perform(tree, node))
    }

    fn handle_with_io<T: Tree<Node = N>>(
        &mut self, tree: &mut T, input: &[u8], output: &mut [u8], process: u32,
        io: impl FnMut(&mut T, N, FileIo<'_>) -> Result<usize, u32>,
    ) -> Result<usize, HandleError> {
        let frame = Frame::decode(input).ok_or(HandleError::InvalidFrame)?;
        let transport_limit = self.transport_limit as usize;
        let limit = if frame.kind == wire::TVERSION {
            transport_limit
        } else {
            self.msize.unwrap_or(transport_limit)
        };
        if input.len() > limit {
            return Err(HandleError::InvalidFrame);
        }
        // Until Rversion establishes msize, the reply buffer may be smaller
        // than the server's transport ceiling.
        let reply_limit = if frame.kind == wire::TVERSION { limit.min(output.len()) } else { limit };
        let output = output
            .get_mut(..reply_limit)
            .filter(|out| out.len() >= MIN_MSIZE)
            .ok_or(HandleError::ReplyBufferTooSmall)?;
        let tag = frame.tag;
        Ok(match self.dispatch(tree, frame, output, process, io) {
            Ok(len) => len,
            Err(errno) => {
                output[HEADER..HEADER + 4].copy_from_slice(&errno.to_le_bytes());
                wire::header(output, wire::RLERROR, tag, 4)
            }
        })
    }

    fn dispatch<T: Tree<Node = N>>(
        &mut self, tree: &mut T, frame: Frame<'_>, out: &mut [u8], process: u32,
        mut io: impl FnMut(&mut T, T::Node, FileIo<'_>) -> Result<usize, u32>,
    ) -> Result<usize, u32> {
        let Frame {
            kind,
            tag,
            mut body,
        } = frame;
        if kind == wire::TVERSION {
            let proposed = body.u32().ok_or(EINVAL)?;
            let version = body.string().ok_or(EINVAL)?;
            if tag != NOTAG || !body.done() || (proposed as usize) < MIN_MSIZE {
                return Err(EINVAL);
            }
            let msize = proposed.min(out.len() as u32);
            for slot in 0..self.capacity {
                self.unbind(tree, slot);
            }
            self.msize = (version == VERSION).then_some(msize as usize);
            let version = if self.msize.is_some() {
                VERSION
            } else {
                b"unknown"
            };
            out[HEADER..HEADER + 4].copy_from_slice(&msize.to_le_bytes());
            out[HEADER + 4..HEADER + 6].copy_from_slice(&(version.len() as u16).to_le_bytes());
            out[HEADER + 6..HEADER + 6 + version.len()].copy_from_slice(version);
            return Ok(wire::header(out, kind + 1, tag, 6 + version.len()));
        }
        if self.msize.is_none() || tag == NOTAG {
            return Err(EPROTO);
        }
        let payload = &mut out[HEADER..];
        let len = match kind {
            wire::TSTATFS => {
                let fid = body.u32().ok_or(EINVAL)?;
                if !body.done() {
                    return Err(EINVAL);
                }
                let node = self.entry(fid)?.node;
                tree.stat_fs(node)?.encode(&mut Writer::new(payload)).ok_or(EOVERFLOW)?
            }
            wire::TBOOTMOUNT => {
                let fid = body.u32().ok_or(EINVAL)?;
                if !body.done() {
                    return Err(EINVAL);
                }
                let (member, proc) = tree.boot_mount(self.entry(fid)?.node)?;
                let mut writer = Writer::new(payload);
                writer.bytes(&[u8::from(proc)]).ok_or(EOVERFLOW)?;
                writer.string(member).ok_or(EOVERFLOW)?;
                writer.len()
            }
            wire::TATTACH => {
                let fid = body.u32().ok_or(EINVAL)?;
                let afid = body.u32().ok_or(EINVAL)?;
                let user = body.string().ok_or(EINVAL)?;
                let export = body.string().ok_or(EINVAL)?;
                let uid = body.u32().ok_or(EINVAL)?;
                if afid != NOFID || !body.done() {
                    return Err(EINVAL);
                }
                let slot = self.free_fid(fid)?;
                let node = tree.attach(user, uid, export)?;
                tree.qid(node).encode(payload);
                self.bind(tree, slot, Fid { number: fid, node, opened: None, extent: None });
                Qid::SIZE
            }
            wire::TWALK => {
                let src = body.u32().ok_or(EINVAL)?;
                let dst = body.u32().ok_or(EINVAL)?;
                let count = usize::from(body.u16().ok_or(EINVAL)?);
                let mut names: [&[u8]; MAX_WALK] = [&[]; MAX_WALK];
                for name in names.get_mut(..count).ok_or(EINVAL)? {
                    *name = body.string().ok_or(EINVAL)?;
                    if name.is_empty() || *name == b"." || name.contains(&b'/') || name.contains(&0)
                    {
                        return Err(EINVAL);
                    }
                }
                if !body.done() {
                    return Err(EINVAL);
                }
                self.walk(tree, src, dst, &names[..count], payload)?
            }
            wire::TLOPEN => {
                let fid = body.u32().ok_or(EINVAL)?;
                let flags = body.u32().ok_or(EINVAL)?;
                let slot = self.find_fid(fid).ok_or(EBADF)?;
                let entry = self.fids[slot].as_mut().ok_or(EBADF)?;
                if entry.opened.is_some() || !body.done() || flags & wire::ACCESS_MODE == wire::ACCESS_MODE {
                    return Err(EINVAL);
                }
                if flags & wire::OPEN_SYNC_FLAGS != 0
                    && flags & wire::ACCESS_MODE != wire::OPEN_READ_ONLY
                    && tree.stat(entry.node).st_mode & S_IFMT == S_IFCHR
                {
                    return Err(crate::EOPNOTSUPP);
                }
                let io_node = tree.open_io(entry.node, flags & !wire::OPEN_SYNC_FLAGS, process)?;
                entry.opened = Some((flags, io_node));
                tree.qid(entry.node).encode(payload);
                payload[Qid::SIZE..Qid::SIZE + 4].fill(0);
                Qid::SIZE + 4
            }
            wire::TLCREATE | wire::TMKDIR => {
                let fid = body.u32().ok_or(EINVAL)?;
                let name = body.string().filter(|name| valid_name(name)).ok_or(EINVAL)?;
                let flags = if kind == wire::TLCREATE {
                    let flags = body.u32().ok_or(EINVAL)?;
                    if flags & wire::ACCESS_MODE == wire::ACCESS_MODE {
                        return Err(EINVAL);
                    }
                    Some(flags)
                } else {
                    None
                };
                let mode = body.u32().ok_or(EINVAL)?;
                let gid = body.u32().ok_or(EINVAL)?;
                if !body.done() {
                    return Err(EINVAL);
                }
                let slot = self.find_fid(fid).ok_or(EBADF)?;
                let directory = self.fids[slot].ok_or(EBADF)?;
                if flags.is_some() && directory.opened.is_some() {
                    return Err(EINVAL);
                }
                let open_flags = flags.map(|flags| flags & !wire::OPEN_SYNC_FLAGS);
                let node = tree.create(directory.node, Create { name, mode, gid, flags: open_flags })?;
                tree.qid(node).encode(payload);
                if flags.is_some() {
                    self.bind(tree, slot, Fid {
                        number: fid, node, opened: flags.map(|flags| (flags, node)), extent: None,
                    });
                    payload[Qid::SIZE..Qid::SIZE + 4].fill(0);
                    Qid::SIZE + 4
                } else {
                    Qid::SIZE
                }
            }
            wire::THOLDFID if self.hold_open_fids || self.local_page_grants => {
                let from=body.u32().ok_or(EINVAL)?;
                let dest=body.u32().ok_or(EINVAL)?;
                if !body.done(){return Err(EINVAL)}
                let node=self.entry(from)?.node;
                let slot=self.free_fid(dest)?;
                self.bind(tree, slot,Fid{number:dest,node,opened:None,extent:None});
                0
            }
            wire::TPROCMAP if self.local_page_grants => {
                let lease = body.u32().ok_or(EINVAL)?;
                let file = crate::filesystem::MapFileIdentity {
                    device: body.u32().ok_or(EINVAL)?, inode: body.u64().ok_or(EINVAL)?,
                    address: body.u32().ok_or(EINVAL)?, offset: body.u64().ok_or(EINVAL)?,
                };
                let name = body.string().ok_or(EINVAL)?;
                if !body.done() { return Err(EINVAL); }
                tree.proc_mapping(lease, file, name)?;
                0
            }
            wire::TPROCFDS if self.local_page_grants => {
                let pid=body.u32().ok_or(EINVAL)?;
                let fds=body.u32().ok_or(EINVAL)?;
                let exe=body.u32().ok_or(EINVAL)?;
                if exe>1 || !body.done(){return Err(EINVAL);}
                tree.proc_fds(pid,fds,exe==1)?;
                0
            }
            wire::TFILESEALS if self.local_page_grants => {
                let fid = body.u32().ok_or(EINVAL)?;
                let op = body.u32().ok_or(EINVAL)?;
                let arg = body.u32().ok_or(EINVAL)?;
                if !body.done() { return Err(EINVAL); }
                let bits = tree.file_seals(self.entry(fid)?.node, op, arg)?;
                payload[..4].copy_from_slice(&bits.to_le_bytes());
                4
            }
            wire::TTMPFILE if self.local_page_grants => {
                let fid = body.u32().ok_or(EINVAL)?;
                let mode = body.u32().ok_or(EINVAL)?;
                let uid = body.u32().ok_or(EINVAL)?;
                let gid = body.u32().ok_or(EINVAL)?;
                if mode & !0o600 != 0 || !body.done() {
                    return Err(EINVAL);
                }
                let slot = self.find_fid(fid).ok_or(EBADF)?;
                let directory = self.fids[slot].ok_or(EBADF)?;
                if directory.opened.is_some() {
                    return Err(EINVAL);
                }
                let node = tree.create_unnamed(directory.node, mode, uid, gid)?;
                tree.qid(node).encode(payload);
                self.bind(tree, slot, Fid { number: fid, node, opened: None, extent: None });
                Qid::SIZE
            }
            wire::TUNLINKAT => {
                let fid = body.u32().ok_or(EINVAL)?;
                let name = body.string().filter(|name| valid_name(name)).ok_or(EINVAL)?;
                let flags = body.u32().ok_or(EINVAL)?;
                if flags & !AT_REMOVEDIR != 0 || !body.done() {
                    return Err(EINVAL);
                }
                let node = self.entry(fid)?.node;
                tree.unlink(node, name, flags == AT_REMOVEDIR)?;
                0
            }
            wire::TMKNOD => {
                let directory = body.u32().ok_or(EINVAL)?;
                let name = body.string().filter(|name| valid_name(name)).ok_or(EINVAL)?;
                let mode = body.u32().ok_or(EINVAL)?;
                let major = body.u32().ok_or(EINVAL)?;
                let minor = body.u32().ok_or(EINVAL)?;
                let gid = body.u32().ok_or(EINVAL)?;
                if !body.done() || major > u32::from(u16::MAX) || minor > u32::from(u16::MAX) {
                    return Err(EINVAL);
                }
                let node = self.entry(directory)?.node;
                let device = major << 16 | minor;
                let special = match mode & !0o777 {
                    S_IFSOCK if device == 0 => tree.mknod_socket(node, name, mode & 0o777, gid)?,
                    S_IFIFO if device == 0 => tree.mknod_fifo(node, name, mode & 0o777, gid)?,
                    S_IFCHR | S_IFBLK => tree.mknod_device(node, name, mode, gid, device)?,
                    _ => return Err(EINVAL),
                };
                tree.qid(special).encode(payload);
                Qid::SIZE
            }
            wire::TSYMLINK => {
                let directory = body.u32().ok_or(EINVAL)?;
                let name = body.string().filter(|name| valid_name(name)).ok_or(EINVAL)?;
                let target = body.string().filter(|value| !value.contains(&0)).ok_or(EINVAL)?;
                let gid = body.u32().ok_or(EINVAL)?;
                if !body.done() {
                    return Err(EINVAL);
                }
                let node = self.entry(directory)?.node;
                let link = tree.symlink(node, name, target, gid)?;
                tree.qid(link).encode(payload);
                Qid::SIZE
            }
            wire::TLINK => {
                let directory = body.u32().ok_or(EINVAL)?;
                let target = body.u32().ok_or(EINVAL)?;
                let name = body.string().filter(|name| valid_name(name)).ok_or(EINVAL)?;
                if !body.done() {
                    return Err(EINVAL);
                }
                let directory = self.entry(directory)?.node;
                let target = self.entry(target)?.node;
                tree.link(directory, target, name)?;
                0
            }
            wire::TRENAMEAT => {
                let old_dir = body.u32().ok_or(EINVAL)?;
                let old_name = body.string().filter(|name| valid_name(name)).ok_or(EINVAL)?;
                let new_dir = body.u32().ok_or(EINVAL)?;
                let new_name = body.string().filter(|name| valid_name(name)).ok_or(EINVAL)?;
                if !body.done() {
                    return Err(EINVAL);
                }
                let old_dir = self.entry(old_dir)?.node;
                let new_dir = self.entry(new_dir)?.node;
                tree.rename((old_dir, old_name), (new_dir, new_name))?;
                0
            }
            wire::TSETATTR => {
                let fid = body.u32().ok_or(EINVAL)?;
                let request = SetAttributes::decode(body)?;
                let entry = self.entry(fid)?;
                let writable = entry.opened.map(|(flags, _)| flags & wire::ACCESS_MODE != wire::OPEN_READ_ONLY);
                tree.setattr(entry.node, request, writable)?;
                0
            }
            wire::TPTYREADSTATE => {
                let fid = body.u32().ok_or(EINVAL)?;
                if !body.done() {
                    return Err(EINVAL);
                }
                let (flags, node) = self.entry(fid)?.opened.ok_or(EBADF)?;
                if flags & wire::ACCESS_MODE == wire::OPEN_WRITE_ONLY {
                    return Err(EBADF);
                }
                let mut out = Writer::new(payload);
                if let Some(state) = tree.pty_read_state(node)? {
                    out.u16(state.controls).ok_or(EOVERFLOW)?;
                    out.u32(state.available as u32).ok_or(EOVERFLOW)?;
                    out.u32(state.received).ok_or(EOVERFLOW)?;
                }
                out.len()
            }
            wire::TPTYATTR => {
                use crate::termios::Termios;
                let fid = body.u32().ok_or(EINVAL)?;
                let change = if body.done() {
                    None
                } else {
                    let action = body.u32().ok_or(EINVAL)?;
                    let bytes = body.take(Termios::WIRE_LEN).ok_or(EINVAL)?;
                    Some((action, Termios::from_wire(bytes.try_into().unwrap())))
                };
                if !body.done() || payload.len() < Termios::WIRE_LEN {
                    return Err(EINVAL);
                }
                let (_, node) = self.entry(fid)?.opened.ok_or(EBADF)?;
                let attrs = tree.pty_attrs(node, change)?;
                payload[..Termios::WIRE_LEN].copy_from_slice(&attrs.to_wire());
                Termios::WIRE_LEN
            }
            wire::TPTYCONTROL => {
                use crate::pty::PtyControl;
                let fid = body.u32().ok_or(EINVAL)?;
                let control = match body.u32() {
                    Some(0) => PtyControl::Name,
                    Some(1) => PtyControl::Grant {
                        uid: body.u32().ok_or(EINVAL)?,
                        gid: body.u32().ok_or(EINVAL)?,
                    },
                    Some(2) => PtyControl::Unlock,
                    Some(3) => PtyControl::Events,
                    Some(4) => PtyControl::Consume { count: body.u32().ok_or(EINVAL)? },
                    Some(5) => PtyControl::WindowSize,
                    Some(6) => PtyControl::SetWindowSize(crate::termios::WinSize::decode(body.u32().ok_or(EINVAL)?)),
                    Some(7) => PtyControl::Flush { queue: body.u32().ok_or(EINVAL)? },
                    Some(8) => PtyControl::Flow { action: body.u32().ok_or(EINVAL)? },
                    Some(9) => PtyControl::Drain,
                    Some(10) => PtyControl::SendBreak,
                    Some(11) => PtyControl::TakeEvents,
                    Some(12) => PtyControl::AttributesDrainReady,
                    Some(13) => PtyControl::WriteReady {
                        first: u8::try_from(body.u32().ok_or(EINVAL)?).map_err(|_| EINVAL)?,
                    },
                    Some(14) => PtyControl::FlowReady { action: body.u32().ok_or(EINVAL)? },
                    Some(15) => PtyControl::OutputGeneration,
                    _ => return Err(EINVAL),
                };
                if !body.done() || payload.len() < 4 { return Err(EINVAL); }
                let (flags, node) = self.entry(fid)?.opened.ok_or(EBADF)?;
                if matches!(control, PtyControl::Consume { .. }) && flags & wire::ACCESS_MODE == wire::OPEN_WRITE_ONLY {
                    return Err(EBADF);
                }
                if matches!(control, PtyControl::WriteReady { .. }) && flags & wire::ACCESS_MODE == wire::OPEN_READ_ONLY {
                    return Err(EBADF);
                }
                payload[..4].copy_from_slice(&tree.pty_control(node, control)?.to_le_bytes());
                4
            }
            wire::TGETATTR => {
                let fid = body.u32().ok_or(EINVAL)?;
                let mask = body.u64().ok_or(EINVAL)?;
                if !body.done() {
                    return Err(EINVAL);
                }
                let entry = self.entry(fid)?;
                let mut stat = match entry.opened {
                    Some((_, io_node)) => tree.stat_open(entry.node, io_node)?,
                    None => tree.getattr(entry.node)?,
                };
                if mask & attributes::NLINK != 0 {
                    if let Some(links) = tree.link_count(entry.node)? {
                        stat.st_nlink = links;
                    }
                }
                let birth = if mask & attributes::BTIME != 0 { tree.birth_time(entry.node) } else { None };
                attributes::encode(payload, mask, tree.qid(entry.node), stat, birth).ok_or(EOVERFLOW)?
            }
            wire::TGETPAGES if self.local_page_grants => {
                let fid = body.u32().ok_or(EINVAL)?;
                let writer = if body.done() { None } else { Some(body.u32().ok_or(EINVAL)?) };
                if !body.done() {
                    return Err(EINVAL);
                }
                let slot = self.find_fid(fid).ok_or(EBADF)?;
                let entry = self.fids[slot].ok_or(EBADF)?;
                let (flags, _) = entry.opened.ok_or(EBADF)?;
                if flags & wire::ACCESS_MODE == wire::OPEN_WRITE_ONLY {
                    return Err(EBADF);
                }
                if let Some(writer) = writer {
                    let writer = self.entry(writer)?;
                    let (flags, _) = writer.opened.ok_or(EBADF)?;
                    if flags & wire::ACCESS_MODE != wire::OPEN_READ_WRITE
                        || tree.qid(writer.node).path != tree.qid(entry.node).path
                    {
                        return Err(crate::EACCES);
                    }
                }
                let writable = writer.is_some() || entry.extent == Some(true);
                let extent = tree.shared_extent(entry.node, entry.extent.is_none(), writable)?;
                self.fids[slot].as_mut().unwrap().extent = Some(writable);
                let mut out = Writer::new(payload);
                out.u32(extent.address).and_then(|_| out.u32(extent.bytes)).ok_or(EOVERFLOW)?;
                out.len()
            }
            wire::TPUTPAGES if self.local_page_grants => {
                let fid = body.u32().ok_or(EINVAL)?;
                if !body.done() {
                    return Err(EINVAL);
                }
                let slot = self.find_fid(fid).ok_or(EBADF)?;
                let entry = self.fids[slot].as_mut().ok_or(EBADF)?;
                if entry.opened.is_none() {
                    return Err(EBADF);
                }
                if entry.extent.is_some() {
                    tree.release_extent(entry.node)?;
                    entry.extent = None;
                }
                0
            }
            wire::TWRITEPAGES if self.local_page_grants => {
                let fid = body.u32().ok_or(EINVAL)?;
                let range = if body.done() {
                    0..u32::MAX
                } else {
                    let start = body.u32().ok_or(EINVAL)?;
                    let end = body.u32().ok_or(EINVAL)?;
                    let page = dcpu32_os_abi::vm::PAGE_SIZE;
                    if start >= end || (start | end) & (page - 1) != 0 || !body.done() {
                        return Err(EINVAL);
                    }
                    start..end
                };
                let entry = self.entry(fid)?;
                if entry.extent != Some(true) {
                    return Err(crate::EACCES);
                }
                tree.write_extent(entry.node, range)?;
                0
            }
            wire::TREADLINK => {
                let fid = body.u32().ok_or(EINVAL)?;
                if !body.done() {
                    return Err(EINVAL);
                }
                let node = self.entry(fid)?.node;
                let limit = (payload.len() - 2).min(u16::MAX as usize);
                let size = tree.read_link(node, &mut payload[2..2 + limit])?;
                if size > limit {
                    return Err(EIO);
                }
                payload[..2].copy_from_slice(&(size as u16).to_le_bytes());
                2 + size
            }
            wire::TREAD | wire::TREADDIR | wire::TPTYPEEK => {
                let fid = body.u32().ok_or(EINVAL)?;
                let offset = body.u64().ok_or(EINVAL)?;
                let count = body.u32().ok_or(EINVAL)? as usize;
                if !body.done() {
                    return Err(EINVAL);
                }
                let entry = self.entry(fid)?;
                let (flags, io_node) = entry.opened.ok_or(EBADF)?;
                if flags & wire::ACCESS_MODE == wire::OPEN_WRITE_ONLY {
                    return Err(EBADF);
                }
                let count = count.min(payload.len() - 4);
                let data = &mut payload[4..4 + count];
                let read = if kind == wire::TREADDIR {
                    let mut writer = Writer::new(data);
                    let mut full = false;
                    tree.visit_directory(entry.node, offset, |item| {
                        full = item.write(&mut writer).is_none();
                        !full
                    })?;
                    if full && writer.len() == 0 && count != 0 {
                        return Err(EOVERFLOW);
                    }
                    writer.len()
                } else if kind == wire::TPTYPEEK {
                    if offset != 0 {
                        return Err(EINVAL);
                    }
                    tree.pty_peek(io_node, data)?
                } else {
                    io(tree, io_node, FileIo::Read(offset, data))?
                };
                if read > count {
                    return Err(EIO);
                }
                payload[..4].copy_from_slice(&(read as u32).to_le_bytes());
                4 + read
            }
            wire::TWRITE | wire::TPTYWRITE => {
                let fid = body.u32().ok_or(EINVAL)?;
                let offset = body.u64().ok_or(EINVAL)?;
                let count = body.u32().ok_or(EINVAL)? as usize;
                let data = body.take(count).ok_or(EINVAL)?;
                if !body.done() {
                    return Err(EINVAL);
                }
                let entry = self.entry(fid)?;
                let (flags, io_node) = entry.opened.ok_or(EBADF)?;
                if flags & wire::ACCESS_MODE == wire::OPEN_READ_ONLY {
                    return Err(EBADF);
                }
                if kind == wire::TPTYWRITE {
                    if offset != 0 || payload.len() < 12 {
                        return Err(EINVAL);
                    }
                    tree.pty_read_state(io_node)?;
                    let (error, written) = match tree.write(io_node, 0, data) {
                        Ok(written) if written <= count => (0, written as u32),
                        Ok(_) => return Err(EIO),
                        Err(error) => (error, 0),
                    };
                    let events = tree.pty_control(io_node, crate::pty::PtyControl::TakeEvents)?;
                    payload[..4].copy_from_slice(&error.to_le_bytes());
                    payload[4..8].copy_from_slice(&written.to_le_bytes());
                    payload[8..12].copy_from_slice(&events.to_le_bytes());
                    return Ok(wire::header(out, kind + 1, tag, 12));
                }
                let offset = (flags & O_APPEND == 0).then_some(offset);
                let written = io(tree, io_node, FileIo::Write(offset, data))?;
                if written > count {
                    return Err(EIO);
                }
                if written != 0 && flags & wire::OPEN_SYNC_FLAGS != 0 {
                    tree.sync(io_node, flags & wire::OPEN_SYNC == 0)?;
                }
                payload[..4].copy_from_slice(&(written as u32).to_le_bytes());
                4
            }
            wire::TFSYNC => {
                let fid = body.u32().ok_or(EINVAL)?;
                let data_only = body.u32().ok_or(EINVAL)?;
                if data_only > 1 || !body.done() {
                    return Err(EINVAL);
                }
                let entry = self.entry(fid)?;
                let (_, io_node) = entry.opened.ok_or(EBADF)?;
                tree.sync(io_node, data_only != 0)?;
                0
            }
            wire::THOSTWATCH => {
                let fid = body.u32().ok_or(EINVAL)?;
                let watch = crate::linux_inotify::HostWatch {
                    op: body.u32().ok_or(EINVAL)?,
                    instance: body.u32().ok_or(EINVAL)?,
                    wd: body.u32().ok_or(EINVAL)? as i32,
                    mask: body.u32().ok_or(EINVAL)?,
                };
                let count = body.u32().ok_or(EINVAL)? as usize;
                if !body.done() { return Err(EINVAL); }
                let capacity = count.min(payload.len() - 4);
                let n = tree.host_watch(self.entry(fid)?.node, watch, &mut payload[4..4 + capacity])?;
                if n > capacity { return Err(EIO); }
                payload[..4].copy_from_slice(&(n as u32).to_le_bytes());
                4 + n
            }
            wire::TSEEK => {
                let fid = body.u32().ok_or(EINVAL)?;
                let offset = body.u64().ok_or(EINVAL)?;
                let whence = body.u32().ok_or(EINVAL)?;
                if !body.done() || !matches!(whence, crate::SEEK_DATA | crate::SEEK_HOLE) {
                    return Err(EINVAL);
                }
                let (_, node) = self.entry(fid)?.opened.ok_or(EBADF)?;
                let position = tree.seek_region(node, offset, whence)?;
                payload[..8].copy_from_slice(&position.to_le_bytes());
                8
            }
            wire::TALLOCATE => {
                let fid = body.u32().ok_or(EINVAL)?;
                let offset = body.u64().ok_or(EINVAL)?;
                let length = body.u64().ok_or(EINVAL)?;
                if !body.done() {
                    return Err(EINVAL);
                }
                let (flags, node) = self.entry(fid)?.opened.ok_or(EBADF)?;
                if flags & wire::ACCESS_MODE == wire::OPEN_READ_ONLY {
                    return Err(EBADF);
                }
                match tree.stat(node).st_mode & S_IFMT {
                    crate::stat::S_IFREG => (),
                    S_IFIFO => return Err(crate::ESPIPE),
                    _ => return Err(crate::ENODEV),
                }
                tree.allocate(node, crate::resource::allocation_range(offset, length)?)?;
                0
            }
            wire::TALLOCSUPPORT => {
                let fid = body.u32().ok_or(EINVAL)?;
                if !body.done() {
                    return Err(EINVAL);
                }
                let node = self.entry(fid)?.node;
                let regular = tree.stat(node).st_mode & S_IFMT == crate::stat::S_IFREG;
                payload[0] = u8::from(regular && tree.supports_allocation(node));
                1
            }
            wire::TCLUNK => {
                let fid = body.u32().ok_or(EINVAL)?;
                if !body.done() {
                    return Err(EINVAL);
                }
                let slot = self.find_fid(fid).ok_or(EBADF)?;
                self.unbind(tree, slot);
                0
            }
            wire::TFLUSH => {
                body.u16().ok_or(EINVAL)?;
                if !body.done() {
                    return Err(EINVAL);
                }
                0
            }
            _ => return Err(ENOSYS),
        };
        Ok(wire::header(out, kind + 1, tag, len))
    }

    fn walk<T: Tree<Node = N>>(
        &mut self, tree: &mut T,
        src: u32,
        dst: u32,
        names: &[&[u8]],
        payload: &mut [u8],
    ) -> Result<usize, u32> {
        let old = self.find_fid(src).ok_or(EBADF)?;
        let entry = self.fids[old].ok_or(EBADF)?;
        if entry.opened.is_some() {
            return Err(EINVAL);
        }
        let new = if src == dst { old } else { self.free_fid(dst)? };
        let maximum = 2 + names.len() * Qid::SIZE;
        if maximum > payload.len() {
            return Err(EOVERFLOW);
        }
        let mut node = entry.node;
        let mut count = 0;
        for &name in names {
            node = match tree.walk(node, name) {
                Ok(found) => found,
                Err(errno) if count == 0 => return Err(errno),
                Err(_) => break,
            };
            tree
                .qid(node)
                .encode(&mut payload[2 + count * Qid::SIZE..]);
            count += 1;
        }
        if count == names.len() {
            self.bind(tree, new, Fid { number: dst, node, opened: None, extent: None });
        }
        payload[..2].copy_from_slice(&(count as u16).to_le_bytes());
        Ok(2 + count * Qid::SIZE)
    }

    fn bind<T: Tree<Node = N>>(&mut self, tree: &mut T, slot: usize, fid: Fid<N>) {
        tree.retain(fid.node);
        self.unbind(tree, slot);
        self.fids[slot] = Some(fid);
    }

    fn unbind<T: Tree<Node = N>>(&mut self, tree: &mut T, slot: usize) {
        if let Some(entry) = self.fids[slot].take() {
            if entry.extent.is_some() {
                let _ = tree.release_extent(entry.node);
            }
            if let Some((_, io_node)) = entry.opened {
                tree.close(io_node);
            }
            tree.release(entry.node);
        }
    }

    fn find_fid(&self, number: u32) -> Option<usize> {
        self.fids[..self.capacity]
            .iter()
            .position(|entry| entry.is_some_and(|entry| entry.number == number))
    }

    fn free_fid(&self, number: u32) -> Result<usize, u32> {
        if number == NOFID || self.find_fid(number).is_some() {
            return Err(EINVAL);
        }
        self.fids[..self.capacity].iter().position(Option::is_none).ok_or(EMFILE)
    }

    fn entry(&self, number: u32) -> Result<Fid<N>, u32> {
        self.find_fid(number)
            .and_then(|slot| self.fids[slot])
            .ok_or(EBADF)
    }
}

fn valid_name(name: &[u8]) -> bool {
    !matches!(name, b"" | b"." | b"..") && !name.contains(&b'/') && !name.contains(&0)
}

#[cfg(test)]
mod sync_tests;
