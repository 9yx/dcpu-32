use crate::{
    filesystem::{Node, OpenTarget, RemoteHandle},
    pipe::{self, End, FifoEnd, Pipes},
    resource::Rlimit,
    socket::{
        SocketKind, UnixAddress, DATAGRAM_MAX, SHUT_RD, SHUT_RDWR, SHUT_WR,
        SOL_SOCKET, SOMAXCONN, MAX_SOCKET_TIMEOUT, SO_ACCEPTCONN, SO_ERROR, SO_RCVBUF, SO_RCVTIMEO,
        SO_SNDBUF, SO_SNDTIMEO, SO_TYPE,
    },
    EAGAIN, EBADF, EDOM, EINVAL, EMFILE, ENOPROTOOPT, ENOTCONN, ENOTSOCK, FD_CLOEXEC, FD_CLOFORK,
    F_DUPFD, F_DUPFD_CLOEXEC, F_DUPFD_CLOFORK,
    F_GETFD, F_GETFL, F_SETFD, F_SETFL, O_ACCMODE, O_APPEND, O_CLOEXEC, O_CLOFORK,
    O_DSYNC, O_NONBLOCK, O_RDONLY, O_RDWR, O_RSYNC, O_SYNC, O_WRONLY,
};
use crate::tmpfs::TmpPins;
use dcpu32_os_abi::MAX_TASKS;

mod connect;
mod packet;
mod rights;
use connect::ConnectQueue;
pub(crate) use packet::PacketSocketId;
pub(crate) use rights::RightSet;
use crate::record_locks::{LockFile, Owner, RecordLocks};

pub(crate) const OPEN_MAX: usize = 32;
pub(crate) const LINUX_OBJECTS: usize = 32;
pub(crate) const FILE_DESCRIPTIONS: usize = OPEN_MAX * MAX_TASKS;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum OpenFile {
    Console(usize, End),
    Filesystem(usize),
    Pipe(usize, End),
    Socket(usize),
}

const SOCKETS: usize = OPEN_MAX;

#[derive(Clone, Copy)]
pub(crate) struct LocalSocket {
    pub(crate) kind: SocketKind,
    pub(crate) queues: Option<(usize, usize)>,
    packet: Option<packet::PacketSocket>,
    pub(crate) binding: Option<((u32, u64), UnixAddress)>,
    pub(crate) peer: UnixAddress,
    pub(crate) internet: Option<u8>,
    pub(crate) network_group: usize,
    pub(crate) netlink: Option<(u32,i32)>,
    pub(crate) netlink_groups: u32,
    pub(crate) bpf_filter: Option<OpenFile>,
    connect_error: Option<(u32, bool)>,
    nonblocking: bool,
    timeout: [u64; 2],
    refs: usize,
    accepted: bool,
    backlog: u8,
    pending: [u8; SOMAXCONN],
    count: u8,
}

impl LocalSocket {
    fn new(nonblocking: bool, queues: Option<(usize, usize)>) -> Self {
        Self {
            kind: SocketKind::Stream, queues, packet: None, binding: None, peer: UnixAddress::UNNAMED,
            connect_error: None, nonblocking, accepted: false, internet: None, network_group: 0,
            netlink: None, netlink_groups: 0, bpf_filter: None,
            timeout: [0; 2], refs: 1,
            backlog: 0, pending: [0; SOMAXCONN], count: 0,
        }
    }

    pub(crate) fn internet_listening(&mut self) {
        self.backlog = 1;
    }

    pub(crate) fn has_error(&self) -> bool {
        self.connect_error.is_some_and(|(_, unread)| unread)
    }

    pub(crate) fn is_connected(&self) -> bool {
        self.queues.is_some() || self.packet.is_some_and(|packet| packet.is_connected())
    }

    pub(crate) fn is_listening(&self) -> bool {
        self.backlog != 0
    }

    pub(crate) fn option(&mut self, level: i32, name: i32) -> Result<u64, u32> {
        match (level, name) {
            (SOL_SOCKET, SO_TYPE) => Ok(self.netlink.map_or(self.kind.number(), |(_, kind)| kind) as u64),
            (SOL_SOCKET, SO_ACCEPTCONN) => Ok(u64::from(self.is_listening())),
            (SOL_SOCKET, SO_SNDBUF) if self.packet.is_some() => Ok(DATAGRAM_MAX as u64),
            (SOL_SOCKET, SO_RCVBUF) if self.packet.is_some() => Ok(packet::INBOX_BYTES as u64),
            (SOL_SOCKET, SO_SNDBUF | SO_RCVBUF) => Ok(pipe::CAPACITY as u64),
            (SOL_SOCKET, SO_ERROR) => Ok(u64::from(self.take_error())),
            (SOL_SOCKET, SO_RCVTIMEO) => Ok(self.timeout(End::Read)),
            (SOL_SOCKET, SO_SNDTIMEO) => Ok(self.timeout(End::Write)),
            _ => Err(ENOPROTOOPT),
        }
    }

    pub(crate) fn timeout(&self, end: End) -> u64 {
        self.timeout[end as usize]
    }

    pub(crate) fn set_timeout(&mut self, option: i32, duration: u64) -> Result<(), u32> {
        let end = match option {
            SO_RCVTIMEO => End::Read,
            SO_SNDTIMEO => End::Write,
            _ => return Err(ENOPROTOOPT),
        };
        if duration > MAX_SOCKET_TIMEOUT {
            return Err(EDOM);
        }
        self.timeout[end as usize] = duration;
        Ok(())
    }

    fn take_error(&mut self) -> u32 {
        self.connect_error.as_mut().map_or(0, |(errno, unread)| {
            if core::mem::take(unread) { *errno } else { 0 }
        })
    }

    pub(crate) fn has_pending(&self) -> bool {
        self.count != 0
    }

    pub(crate) fn address(&self) -> UnixAddress {
        self.binding.map_or(UnixAddress::UNNAMED, |(_, address)| address)
    }
}

#[derive(Clone, Copy)]
pub(crate) struct FileDescription {
    pub(crate) mount: usize,
    pub(crate) mount_serial: Option<u32>,
    pub(crate) node: Node,
    pub(crate) linux: Option<usize>,
    pub(crate) memfd: bool,
    pub(crate) fifo: Option<FifoEnd>,
    pub(crate) offset: u64,
    pub(crate) flags: u32,
    pub(crate) typed_memory: Option<TypedMemoryMode>,
    nonblocking: bool,
    refs: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum TypedMemoryMode {
    Selected,
    Allocate,
    Contiguous,
    KeepAvailable,
}

impl TypedMemoryMode {
    pub(crate) fn from_flags(flags: u32) -> Result<Self, u32> {
        use dcpu32_os_abi::vm::*;
        match flags {
            0 => Ok(Self::Selected),
            POSIX_TYPED_MEM_ALLOCATE_CONTIG => Ok(Self::Contiguous),
            POSIX_TYPED_MEM_MAP_ALLOCATABLE => Ok(Self::KeepAvailable),
            POSIX_TYPED_MEM_ALLOCATE => Ok(Self::Allocate),
            _ => Err(crate::EINVAL),
        }
    }
}

pub(crate) struct Opened {
    pub(crate) fd: u32,
    pub(crate) waiting: Option<FifoOpenWait>,
}

pub(crate) struct FifoOpenWait {
    file: OpenFile,
    fifo: FifoEnd,
    before: u64,
    flags: u8,
}

impl FifoOpenWait {
    pub(crate) fn ready(&self, files: &OpenFiles) -> bool {
        files.pipes.fifo_opened(self.fifo, self.before)
    }

    pub(crate) fn cancel(self, files: &mut OpenFiles) {
        files.release_reference(self.file, None);
    }

    pub(crate) fn complete(self, descriptors: &mut Descriptors, files: &mut OpenFiles) -> Result<u32, u32> {
        let fd = descriptors.free_slot_from(0).inspect_err(|_| {
            files.release_reference(self.file, None);
        })?;
        descriptors.slots[fd] = Some(self.file);
        descriptors.flags[fd] = self.flags;
        Ok(fd as u32)
    }
}

impl FileDescription {
    pub(crate) fn can_read(&self) -> bool {
        matches!(self.flags & O_ACCMODE, O_RDONLY | O_RDWR)
    }

    pub(crate) fn can_write(&self) -> bool {
        matches!(self.flags & O_ACCMODE, O_WRONLY | O_RDWR)
    }
}

/// One open file description per open, shared by dup and fork. At most one
/// distinct description can be referenced per descriptor across all tasks.
pub(crate) struct OpenFiles {
    pub(crate) release_epoch: u32,
    pub(crate) released_tmp_nodes: u64,
    memfd_names: [[u8; crate::memfd::NAME_MAX + 1]; crate::tmpfs::FILES],
    pub(crate) bpf: [Option<crate::ebpf_objects::Object>; LINUX_OBJECTS],
    file: [Option<FileDescription>; FILE_DESCRIPTIONS],
    mappings: [Option<MappingLease>; dcpu32_os_abi::vm::MAPPING_SLOTS],
    last_mapping_origin: u64,
    released_remote: [u32; crate::filesystem::REMOTE_MOUNTS],
    closed_tmp: [u32; FILE_DESCRIPTIONS.div_ceil(32)],
    pending_tmp_close:bool,
    released_network: u32,
    released_pty_masters: u32,
    // Each boot client has two console descriptions. Descendants and
    // duplicates retain the boot client's index, so their status is shared.
    console: [[bool; 2]; MAX_TASKS],
    console_refs: usize,
    // The two transport fids live until the device mount shuts down.
    boot_console: Option<[RemoteHandle; 2]>,
    pub(crate) terminal_handshake_owner: Option<OpenFile>,
    sockets: [Option<LocalSocket>; SOCKETS],
    next_abstract_inode: u64,
    packets: packet::PacketSockets,
    rights: rights::Queues,
    connects: ConnectQueue,
    pub(crate) locks: RecordLocks,
    pub(crate) pipes: Pipes,
}

#[derive(Clone, Copy)]
struct MappingLease {
    file: usize,
    object: Option<LockFile>,
    origin: u64,
    writable: bool,
}

impl OpenFiles {
    pub(crate) const fn new() -> Self {
        Self {
            release_epoch: 0,
            released_tmp_nodes: 0,
            memfd_names: [[0; crate::memfd::NAME_MAX + 1]; crate::tmpfs::FILES],
            bpf: [const {None}; LINUX_OBJECTS],
            file: [None; OPEN_MAX * MAX_TASKS],
            mappings: [None; dcpu32_os_abi::vm::MAPPING_SLOTS],
            last_mapping_origin: 0,
            released_remote: [0; crate::filesystem::REMOTE_MOUNTS],
            closed_tmp: [0; FILE_DESCRIPTIONS.div_ceil(32)],pending_tmp_close:false,
            released_network: 0,
            released_pty_masters: 0,
            console: [[false; 2]; MAX_TASKS],
            console_refs: 0,
            boot_console: None,
            terminal_handshake_owner: None,
            sockets: [None; SOCKETS],
            next_abstract_inode: 1,
            packets: packet::PacketSockets::new(),
            rights: rights::Queues::new(),
            connects: ConnectQueue::new(),
            locks: RecordLocks::new(),
            pipes: Pipes::new(),
        }
    }

    pub(crate) fn name_memfd(&mut self, index: usize, name: &[u8]) {
        let desc = self.file(index);
        let Node::Tmp(node, _) = desc.node else { unreachable!() };
        desc.memfd = true;
        self.memfd_names[node.0][..name.len()].copy_from_slice(name);
        self.memfd_names[node.0][name.len()] = 0;
    }

    pub(crate) fn memfd_name(&self, index: usize) -> Option<&[u8]> {
        let desc = self.file_ref(index);
        if !desc.memfd { return None; }
        let Node::Tmp(node, _) = desc.node else { return None; };
        let name = &self.memfd_names[node.0];
        Some(&name[..name.iter().position(|&b| b == 0)?])
    }

    pub(crate) fn abstract_socket(&self, source: usize, name: &[u8]) -> Option<(u32, u64)> {
        let source = self.sockets[source].as_ref()?;
        self.sockets.iter().flatten().filter(|s| !s.accepted && s.kind == source.kind
            && s.network_group == source.network_group).find_map(|s| {
                let (inode, address) = s.binding?;
                (address.abstract_name() == Some(name)).then_some(inode)
            })
    }

    pub(crate) fn bind_abstract(&mut self, socket: usize, name: &[u8]) -> Result<(u32, u64), u32> {
        if self.abstract_socket(socket, name).is_some() { return Err(crate::EADDRINUSE); }
        let inode = self.next_abstract_inode;
        self.next_abstract_inode = inode.checked_add(1).ok_or(crate::EOVERFLOW)?;
        Ok((u32::MAX - 4, inode))
    }

    pub(crate) fn pins_network(&self, group: usize) -> bool {
        self.sockets.iter().flatten().any(|socket| socket.network_group == group)
    }

    pub(crate) fn netlink_bind(&mut self, socket: usize, requested: u32, pid: u32) -> Result<u32,u32> {
        let state = self.socket(socket).netlink.ok_or(EINVAL)?;
        if state.0 != 0 {
            return if requested == 0 || requested == state.0 { Ok(state.0) } else { Err(EINVAL) };
        }
        let group = self.socket(socket).network_group;
        let used = |p| self.sockets.iter().flatten().any(|s| s.network_group == group && s.netlink.is_some_and(|(port,_)|port==p));
        let mut port=if requested==0 {pid} else {requested};
        if used(port) {
            if requested!=0 {return Err(crate::EADDRINUSE)}
            port=(1..=SOCKETS as u32+1).map(|i|u32::MAX-i).find(|&p|!used(p)).ok_or(crate::EADDRINUSE)?;
        }
        self.socket(socket).netlink=Some((port,state.1)); Ok(port)
    }

    pub(crate) fn file(&mut self, index: usize) -> &mut FileDescription {
        self.file[index]
            .as_mut()
            .expect("open file description")
    }

    pub(crate) fn is_live(&self, file:OpenFile, console:impl FnOnce()->bool)->bool {
        match file {
            OpenFile::Filesystem(i)=>self.file[i].is_some(),
            OpenFile::Socket(i)=>self.sockets[i].is_some(),
            OpenFile::Pipe(i,end)=>self.pipes.has_reference(i,end),
            OpenFile::Console(..)=>console(),
        }
    }

    pub(crate) fn linux_id(&self,file: OpenFile)->Option<usize>{
        let OpenFile::Filesystem(i)=file else{return None};
        self.file.get(i)?.as_ref()?.linux
    }

    pub(crate) fn mark_inode_slots(&self, device:u32, used:&mut [bool]) {
        for file in self.file.iter().flatten() {
            if let Node::Remote(stat,None)=file.node {if stat.st_dev==device {if let Some(slot)=used.get_mut(stat.st_ino as usize){*slot=true;}}}
        }
    }

    pub(crate) fn file_ref(&self, index: usize) -> &FileDescription {
        self.file[index].as_ref().expect("open file description")
    }

    pub(crate) fn socket(&mut self, index: usize) -> &mut LocalSocket {
        self.sockets[index].as_mut().expect("open socket")
    }

    pub(crate) fn internet_handle(&self,index:usize)->Option<u8> {
        self.sockets.get(index)?.as_ref()?.internet
    }

    pub(crate) fn socket_binding(&self, index: usize) -> Option<(u32, u64)> {
        self.sockets[index].as_ref()?.binding.map(|(inode, _)| inode)
    }

    fn bound_socket_index(&self, inode: (u32, u64)) -> Option<usize> {
        self.sockets.iter().position(|entry| entry.is_some_and(|socket| {
            !socket.accepted && socket.binding.is_some_and(|(bound, _)| bound == inode)
        }))
    }

    /// Read and write access to the one console shared by boot descriptors
    /// and descriptions opened through the controlling-terminal device.
    pub(crate) fn terminal_access(&self, file: OpenFile) -> Option<(bool, bool)> {
        match file {
            OpenFile::Console(_, end) => Some((end == End::Read, end == End::Write)),
            OpenFile::Filesystem(index) => {
                let file = self.file[index].as_ref().expect("open file description");
                file.node.terminal_device().map(|_| (file.can_read(), file.can_write()))
            }
            _ => None,
        }
    }

    pub(crate) fn has_open_terminal(&self) -> bool {
        self.console_refs != 0 || self.file.iter().flatten().any(|file| file.node.terminal_device().is_some())
    }

    pub(crate) fn mount_boot_console(&mut self, handles: [RemoteHandle; 2]) {
        self.boot_console = Some(handles);
    }

    pub(crate) fn terminal_handle(&self, file: OpenFile) -> Option<RemoteHandle> {
        match file {
            OpenFile::Console(_, end) => self.boot_console.map(|handles| handles[end as usize]),
            OpenFile::Filesystem(index) => {
                let node = self.file[index].as_ref()?.node;
                node.terminal_device().and_then(|_| node.remote_handle())
            }
            _ => None,
        }
    }

    pub(crate) fn queue(&mut self, file: OpenFile, direction: End) -> Option<usize> {
        match file {
            OpenFile::Pipe(index, end) if end == direction => Some(index),
            OpenFile::Filesystem(index) => self.file(index).fifo
                .filter(|fifo| fifo.end == direction)
                .map(|fifo| fifo.queue),
            OpenFile::Socket(index) => self.socket(index).queues.map(|(input, output)| {
                match direction {
                    End::Read => input,
                    End::Write => output,
                }
            }),
            _ => None,
        }
    }

    pub(crate) fn tmp_pins(&self) -> TmpPins {
        self.file.iter().flatten().fold(TmpPins::EMPTY, |pins, file| pins | file.node.tmp_pin())
    }

    pub(crate) fn take_closed_network(&mut self) -> u32 {
        core::mem::take(&mut self.released_network)
    }

    fn release_tmp_notice(&mut self, node: Node) {
        if let Node::Tmp(_, Some(slot)) = node {
            let slot = usize::from(slot);
            self.closed_tmp[slot / 32] |= 1 << (slot % 32);
            self.pending_tmp_close = true;
        }
    }

    pub(crate) fn drain_closed_tmp(&mut self, mut close: impl FnMut(usize)) {
        if !core::mem::take(&mut self.pending_tmp_close) { return; }
        for (word, bits) in self.closed_tmp.iter_mut().enumerate() {
            let mut closed = core::mem::take(bits);
            while closed != 0 {
                close(word * 32 + closed.trailing_zeros() as usize);
                closed &= closed - 1;
            }
        }
    }

    pub(crate) fn take_closed_remote(&mut self) -> [u32; crate::filesystem::REMOTE_MOUNTS] {
        core::mem::replace(&mut self.released_remote, [0; crate::filesystem::REMOTE_MOUNTS])
    }

    pub(crate) fn take_closed_pty_masters(&mut self) -> u32 {
        core::mem::take(&mut self.released_pty_masters)
    }

    fn release_remote_node(&mut self, node: Node) {
        if let Node::RemoteDevice(_, inode, _) = node {
            self.released_remote[inode.mount()] |= 1 << inode.index();
        }
        if let Some(handle) = node.remote_handle() {
            let bit = 1 << handle.index();
            if node.is_pty() && node.pty_slave().is_none() {
                self.released_pty_masters |= bit;
            } else {
                self.released_remote[handle.mount()] |= bit;
            }
        }
    }

    fn status(&mut self, file: OpenFile) -> &mut bool {
        match file {
            OpenFile::Filesystem(index) => &mut self.file(index).nonblocking,
            OpenFile::Console(index, end) => &mut self.console[index][end as usize],
            OpenFile::Pipe(index, end) => self.pipes.get(index).nonblocking(end),
            OpenFile::Socket(index) => &mut self.socket(index).nonblocking,
        }
    }

    pub(crate) fn is_nonblocking(&mut self, file: OpenFile) -> bool {
        *self.status(file)
    }

    pub(crate) fn socket_timeout(&mut self, file: OpenFile, end: End) -> u64 {
        match file {
            OpenFile::Socket(index) if !self.socket(index).nonblocking => self.socket(index).timeout(end),
            _ => 0,
        }
    }

    fn set_nonblocking(&mut self, file: OpenFile, nonblocking: bool) {
        *self.status(file) = nonblocking;
        if let OpenFile::Socket(index) = file {
            if let Some((input, output)) = self.socket(index).queues {
                *self.pipes.get(input).nonblocking(End::Read) = nonblocking;
                *self.pipes.get(output).nonblocking(End::Write) = nonblocking;
            }
        }
    }

    pub(crate) fn run_bpf(&mut self, id: usize, packet: &[u8], metadata: crate::ebpf_vm::PacketMetadata) -> Option<u32> {
        use crate::ebpf_objects::Object;
        if !matches!(self.bpf.get(id)?, Some(Object::Program(p)) if p.kind == crate::ebpf_objects::SOCKET_FILTER) {
            return None;
        }
        let Some(Object::Program(program)) = self.bpf[id].take() else {
            unreachable!()
        };
        let result = crate::ebpf_vm::execute_verified(&program.code, packet, metadata, &mut self.bpf);
        self.bpf[id] = Some(Object::Program(program));
        result
    }
    pub(crate) fn trace_request(&mut self, id: usize, program_id: u32, pid: u32, tid: u32, operation: u32) -> bool {
        self.run_event(id, program_id, crate::ebpf_objects::TRACEPOINT, pid, tid, operation)
    }

    pub(crate) fn run_event(&mut self, id: usize, program_id: u32, kind: u32, pid: u32, tid: u32, event: u32) -> bool {
        use crate::ebpf_objects::Object;
        // IDs never repeat, even if a closed descriptor's storage slot is reused.
        if !matches!(&self.bpf[id], Some(Object::Program(p)) if p.id == program_id && p.kind == kind) {
            return false;
        }
        let Some(Object::Program(program)) = self.bpf[id].take() else { unreachable!() };
        let result = crate::ebpf_vm::execute_trace_verified(&program.code, pid, tid, event, &mut self.bpf);
        self.bpf[id] = Some(Object::Program(program));
        result.is_some()
    }

    pub(crate) fn run_profile_event(&mut self, id: usize, sample: &dcpu32_os_abi::profile::Sample) -> bool {
        use crate::ebpf_objects::{Object, PROFILE_EVENT};
        if !matches!(&self.bpf[id], Some(Object::Program(p)) if p.kind == PROFILE_EVENT) { return false; }
        let Some(Object::Program(program)) = self.bpf[id].take() else { unreachable!() };
        let result = crate::ebpf_vm::execute_profile_verified(&program.code, sample, &mut self.bpf);
        self.bpf[id] = Some(Object::Program(program));
        result.is_some()
    }

    pub(crate) fn retain(&mut self, file: OpenFile) {
        match file {
            OpenFile::Console(..) => self.console_refs += 1,
            OpenFile::Filesystem(index) => self.file(index).refs += 1,
            OpenFile::Pipe(index, end) => self.pipes.retain(index, end),
            OpenFile::Socket(index) => self.socket(index).refs += 1,
        }
    }

    fn release(&mut self, file: OpenFile, pid: u32) {
        self.release_reference(file, Some(pid))
    }

    pub(crate) fn sync_node(&self, file: OpenFile) -> Result<Node, u32> {
        let OpenFile::Filesystem(index) = file else { return Err(EINVAL); };
        let file = self.file_ref(index);
        if file.fifo.is_some() || !file.node.supports_file_sync() {
            return Err(EINVAL);
        }
        Ok(file.node)
    }

    pub(crate) fn release_io(&mut self, file: OpenFile) {
        self.release_reference(file, None);
    }

    pub(crate) fn retain_mapping(&mut self, file: usize) -> Result<u32, u32> {
        self.add_mapping(file, None, 0)
    }

    pub(crate) fn retain_shared_mapping(&mut self, file: usize) -> Result<(u32, bool), u32> {
        self.retain_shared_mapping_from(file, 0)
    }

    pub(crate) fn retain_shared_mapping_from(&mut self, file: usize, origin: u64) -> Result<(u32, bool), u32> {
        let object = self.file_ref(file).node.locking_file().ok_or(crate::EIO)?;
        if let Some(lease) = self.mappings.iter().position(|lease| {
            lease.is_some_and(|lease| lease.object == Some(object) && lease.origin == origin)
        }).map(|slot| slot as u32 + 1) {
            return Ok((lease, false));
        }
        self.add_mapping(file, Some(object), origin).map(|lease| (lease, true))
    }

    pub(crate) fn shared_mapping_lease(&self, object: LockFile) -> Option<u32> {
        self.mappings.iter().position(|lease| lease.is_some_and(|lease| lease.object == Some(object) && lease.origin == 0))
            .map(|slot| slot as u32 + 1)
    }

    pub(crate) fn shared_mapping_leases(&self, object: LockFile) -> impl Iterator<Item = u32> + '_ {
        self.mappings.iter().enumerate().filter_map(move |(slot, entry)| {
            entry.filter(|lease| lease.object == Some(object)).map(|_| slot as u32 + 1)
        })
    }

    pub(crate) fn typed_mapping_leases(&self) -> u64 {
        // All typed descriptions currently refer to the one exported RAM pool.
        self.mappings[..dcpu32_os_abi::vm::FILE_MAPPING_SLOTS].iter().enumerate().fold(0, |mask, (slot, entry)| {
            if entry.is_some_and(|entry| entry.origin != 0) { mask | (1 << slot) } else { mask }
        })
    }

    pub(crate) fn mapping_origin(&self, lease: u32) -> Option<u64> {
        let origin = self.mappings.get(lease.checked_sub(1)? as usize)?.as_ref()?.origin;
        (origin != 0).then_some(origin)
    }

    fn add_mapping(&mut self, file: usize, object: Option<LockFile>, origin: u64) -> Result<u32, u32> {
        use dcpu32_os_abi::vm::{FILE_MAPPING_SLOTS, MAPPING_SLOTS};
        let semaphore = object.is_some() && matches!(self.file_ref(file).node, Node::Tmp(node, _) if node.is_semaphore());
        let mut range = if semaphore { FILE_MAPPING_SLOTS..MAPPING_SLOTS } else { 0..FILE_MAPPING_SLOTS };
        let slot = range.find(|&slot| self.mappings[slot].is_none()).ok_or(crate::EMFILE)?;
        self.retain(OpenFile::Filesystem(file));
        self.mappings[slot] = Some(MappingLease { file, object, origin, writable: false });
        Ok(slot as u32 + 1)
    }

    pub(crate) fn release_mapping(&mut self, lease: u32) {
        let lease = self.mappings[(lease - 1) as usize].take().expect("active mapping lease");
        self.release_reference(OpenFile::Filesystem(lease.file), None);
    }

    pub(crate) fn shared_mapping_node(&self, lease: u32) -> Option<Node> {
        let mapping = self.mappings.get(lease.checked_sub(1)? as usize)?.as_ref()?;
        mapping.object?;
        Some(self.file_ref(mapping.file).node)
    }

    pub(crate) fn last_shared_mapping_node(&self, lease: u32) -> Option<Node> {
        let node = self.shared_mapping_node(lease)?;
        let slot = (lease - 1) as usize;
        let file = self.mappings[slot]?.file;
        let other = self.mappings.iter().enumerate().any(|(index, entry)| {
            index != slot && entry.is_some_and(|entry| entry.file == file && entry.object.is_some())
        });
        (!other).then_some(node)
    }

    pub(crate) fn mark_mapping_writable(&mut self, lease: u32) {
        self.mappings[(lease - 1) as usize].as_mut().expect("active mapping").writable = true;
    }

    pub(crate) fn mapping_can_write(&self, lease: u32) -> bool {
        self.mappings[(lease - 1) as usize].is_some_and(|mapping| mapping.writable)
    }

    fn release_reference(&mut self, file: OpenFile, pid: Option<u32>) {
        self.release_epoch = self.release_epoch.wrapping_add(1);
        match file {
            OpenFile::Console(..) => self.console_refs -= 1,
            OpenFile::Filesystem(index) => {
                let description = self.file(index);
                description.refs -= 1;
                let description = *description;
                if !self.locks.is_empty() {
                    if let Some(file) = description.node.locking_file() {
                        if let Some(pid) = pid {
                            self.locks.clear(file, Owner::Process(pid));
                        }
                        if description.refs == 0 {
                            self.locks.clear(file, Owner::Description(index));
                        }
                    }
                }
                if description.refs == 0 {
                    self.released_tmp_nodes |= description.node.tmp_pin().ordinary_files();
                    self.release_tmp_notice(description.node);
                    self.file[index] = None;
                    if let Some(id)=description.linux {
                        if let Some(crate::ebpf_objects::Object::Program(program))=self.bpf[id].take() {
                            for &file in program.maps.iter(){self.release_io(file);}
                        }
                    }
                    if self.terminal_handshake_owner == Some(file) {
                        self.terminal_handshake_owner = None;
                    }
                    if let Some(fifo) = description.fifo {
                        self.pipes.release(fifo.queue, fifo.end);
                    }
                    self.release_remote_node(description.node);
                }
            }
            OpenFile::Pipe(index, end) => self.pipes.release(index, end),
            OpenFile::Socket(index) => {
                self.rights.socket_released();
                let socket = self.socket(index);
                socket.refs -= 1;
                if socket.refs == 0 {
                    self.connects.close(index);
                    let mut socket = self.sockets[index].take().unwrap();
                    if let Some(file)=socket.bpf_filter {self.release_io(file);}
                    if let Some(handle) = socket.internet {
                        self.released_network |= 1 << handle;
                    }
                    if let Some(packet) = &mut socket.packet {
                        self.notify_packet_close(socket.kind, *packet, false);
                        self.release_packet_records(packet.take_inbox());
                    }
                    for &pending in &socket.pending[..usize::from(socket.count)] {
                        let pending = usize::from(pending);
                        let endpoint = self.socket(pending);
                        if let Some(packet) = endpoint.packet {
                            let kind = endpoint.kind;
                            self.notify_packet_close(kind, packet, true);
                        }
                        self.release_reference(OpenFile::Socket(pending), pid);
                    }
                    if let Some((input, output)) = socket.queues {
                        self.discard_rights(input);
                        self.pipes.release(input, End::Read);
                        self.pipes.release(output, End::Write);
                    }
                }
            }
        }
    }
}

const IO_PINS: usize = 8;

#[derive(Clone, Copy)]
struct IoPin {
    key: u32,
    file: OpenFile,
}

/// Per-process descriptor numbers. Copying a reference requires retaining its
/// open description, so the table deliberately has no Clone or Copy impl.
pub(crate) struct Descriptors {
    slots: [Option<OpenFile>; OPEN_MAX],
    mapping_origins: [u64; OPEN_MAX],
    io_pins: [Option<IoPin>; IO_PINS],
    last_io_key: u32,
    flags: [u8; OPEN_MAX],
    pid: u32,
    open_limit: Rlimit,
}

impl Descriptors {
    pub(crate) fn open_files(&self) -> impl Iterator<Item = OpenFile> + '_ {
        self.slots.iter().flatten().copied()
    }

    pub(crate) const fn new() -> Self {
        Self {
            slots: [None; OPEN_MAX],
            mapping_origins: [0; OPEN_MAX],
            io_pins: [None; IO_PINS],
            last_io_key: 0,
            flags: [0; OPEN_MAX],
            pid: 0,
            open_limit: Rlimit { rlim_cur: OPEN_MAX as u32, rlim_max: OPEN_MAX as u32 },
        }
    }

    pub(crate) fn bind_console(&mut self, slot: usize, files: &mut OpenFiles) {
        self.pid = slot as u32 + 1;
        self.slots[0] = Some(OpenFile::Console(slot, End::Read));
        self.slots[1] = Some(OpenFile::Console(slot, End::Write));
        self.slots[2] = self.slots[1];
        files.console_refs += 3;
    }

    pub(crate) fn inherited(&self, files: &mut OpenFiles, pid: u32) -> Self {
        self.copy_table(files, pid, FD_CLOFORK)
    }

    pub(crate) fn empty_for_child(&self,pid:u32)->Self {
        Self{pid,open_limit:self.open_limit,last_io_key:self.last_io_key,..Self::new()}
    }
    pub(crate) fn as_caller<R>(&mut self,pid:u32,limit:Rlimit, f:impl FnOnce(&mut Self)->R)->R {
        let saved=(self.pid,self.open_limit); self.pid=pid; self.open_limit=limit;
        let result=f(self); (self.pid,self.open_limit)=saved; result
    }
    pub(crate) fn set_caller(&mut self,pid:u32){self.pid=pid;}

    pub(crate) fn unshared(&self, files: &mut OpenFiles) -> Self {
        self.copy_table(files, self.pid, 0)
    }

    /// The open limit and asynchronous-I/O pins belong to the process even
    /// after a caller splits its descriptor numbers from another thread.
    pub(crate) fn swap_table(&mut self, other: &mut Self) {
        core::mem::swap(&mut self.slots, &mut other.slots);
        core::mem::swap(&mut self.mapping_origins, &mut other.mapping_origins);
        core::mem::swap(&mut self.flags, &mut other.flags);
        core::mem::swap(&mut self.pid, &mut other.pid);
    }

    fn copy_table(&self, files: &mut OpenFiles, pid: u32, exclude: u32) -> Self {
        let mut inherited = Self {
            pid, open_limit: self.open_limit, last_io_key: self.last_io_key, ..Self::new()
        };
        for (fd, file) in self.slots.iter().copied().enumerate() {
            if let Some(file) = file.filter(|_| u32::from(self.flags[fd]) & exclude == 0) {
                files.retain(file);
                inherited.slots[fd] = Some(file);
                inherited.mapping_origins[fd] = self.mapping_origins[fd];
                inherited.flags[fd] = self.flags[fd];
            }
        }
        inherited
    }

    pub(crate) fn open_limit(&self) -> Rlimit {
        self.open_limit
    }

    pub(crate) fn set_open_limit(&mut self, limit: Rlimit, privileged: bool) -> Result<(), u32> {
        self.open_limit.validate_change(limit, privileged)?;
        if limit.rlim_max > OPEN_MAX as u32 {
            return Err(EINVAL);
        }
        self.open_limit = limit;
        Ok(())
    }

    pub(crate) fn close_all(&mut self, files: &mut OpenFiles) {
        self.close_slots(files);
        self.release_io_pins(files);
    }

    pub(crate) fn close_slots(&mut self, files: &mut OpenFiles) {
        for slot in &mut self.slots {
            if let Some(file) = slot.take() {
                files.release(file, self.pid);
            }
        }
        self.flags.fill(0);
        self.mapping_origins.fill(0);
    }

    pub(crate) fn pin_io(&mut self, file: OpenFile, files: &mut OpenFiles) -> Result<u32, u32> {
        let slot = self.io_pins.iter_mut().find(|entry| entry.is_none()).ok_or(EAGAIN)?;
        let key = self.last_io_key.checked_add(1).ok_or(crate::EOVERFLOW)?;
        self.last_io_key = key;
        files.retain(file);
        *slot = Some(IoPin { key, file });
        Ok(key)
    }

    pub(crate) fn pinned_file(&self, key: u32) -> Result<OpenFile, u32> {
        self.io_pins.iter().flatten().find(|pin| pin.key == key).map(|pin| pin.file).ok_or(EBADF)
    }

    pub(crate) fn unpin_io(&mut self, key: u32, files: &mut OpenFiles) -> Result<u32, u32> {
        let entry = self.io_pins.iter_mut().find(|entry| entry.is_some_and(|pin| pin.key == key)).ok_or(EBADF)?;
        files.release_io(entry.take().expect("located I/O pin").file);
        Ok(0)
    }

    fn release_io_pins(&mut self, files: &mut OpenFiles) {
        for entry in &mut self.io_pins {
            if let Some(pin) = entry.take() {
                files.release_io(pin.file);
            }
        }
    }

    pub(crate) fn contains(&self, file: OpenFile) -> bool {
        self.slots.contains(&Some(file))
    }

    pub(crate) fn get(&self, fd: u32) -> Result<OpenFile, u32> {
        self.slots.get(fd as usize).copied().flatten().ok_or(EBADF)
    }

    pub(crate) fn mapping_origin(&mut self, fd: u32, files: &mut OpenFiles) -> Result<u64, u32> {
        self.get(fd)?;
        let origin = &mut self.mapping_origins[fd as usize];
        if *origin == 0 {
            files.last_mapping_origin = files.last_mapping_origin.checked_add(1).ok_or(crate::EOVERFLOW)?;
            *origin = files.last_mapping_origin;
        }
        Ok(*origin)
    }

    pub(crate) fn mapping_fd(&self, origin: u64) -> Option<u32> {
        self.mapping_origins.iter().position(|candidate| *candidate == origin).map(|fd| fd as u32)
    }

    pub(crate) fn close_range(&mut self, first: u32, last: u32, flags: u32,
                              files: &mut OpenFiles) -> Result<u32, u32> {
        use crate::linux_file::{CLOSE_RANGE_CLOEXEC, CLOSE_RANGE_UNSHARE};
        if first > last || flags & !(CLOSE_RANGE_CLOEXEC | CLOSE_RANGE_UNSHARE) != 0 {
            return Err(EINVAL);
        }
        for fd in first..=last.min(OPEN_MAX as u32 - 1) {
            if flags & CLOSE_RANGE_CLOEXEC != 0 {
                if self.slots[fd as usize].is_some() { self.flags[fd as usize] |= FD_CLOEXEC as u8; }
            } else {
                let _ = self.close(fd, files);
            }
        }
        Ok(0)
    }

    pub(crate) fn close(&mut self, fd: u32, files: &mut OpenFiles) -> Result<u32, u32> {
        let file = self.get(fd)?;
        self.slots[fd as usize] = None;
        self.mapping_origins[fd as usize] = 0;
        self.flags[fd as usize] = 0;
        files.release(file, self.pid);
        Ok(0)
    }

    pub(crate) fn dup(&mut self, fd: u32, files: &mut OpenFiles) -> Result<u32, u32> {
        self.dup_from(self.get(fd)?, 0, 0, files)
    }

    pub(crate) fn dup2(&mut self, fd: u32, target: u32, files: &mut OpenFiles) -> Result<u32, u32> {
        let file = self.get(fd)?;
        if target == fd {
            return Ok(target);
        }
        self.replace(file, target, 0, files)
    }

    pub(crate) fn dup3(
        &mut self,
        fd: u32,
        target: u32,
        flags: u32,
        files: &mut OpenFiles,
    ) -> Result<u32, u32> {
        if fd == target || flags & !(O_CLOEXEC | O_CLOFORK) != 0 {
            return Err(EINVAL);
        }
        self.replace(self.get(fd)?, target, fd_flags(flags), files)
    }

    pub(crate) fn dup_from(
        &mut self,
        file: OpenFile,
        first: u32,
        flags: u8,
        files: &mut OpenFiles,
    ) -> Result<u32, u32> {
        let slot = self.free_slot_from(first as usize)?;
        self.replace(file, slot as u32, flags, files)
    }

    pub(crate) fn replace(
        &mut self,
        file: OpenFile,
        target: u32,
        flags: u8,
        files: &mut OpenFiles,
    ) -> Result<u32, u32> {
        if target >= self.open_limit.rlim_cur {
            return Err(EBADF);
        }
        let slot = &mut self.slots[target as usize];
        self.mapping_origins[target as usize] = 0;
        self.flags[target as usize] = flags;
        files.retain(file);
        if let Some(previous) = slot.replace(file) {
            files.release(previous, self.pid);
        }
        Ok(target)
    }

    pub(crate) fn fcntl(
        &mut self,
        fd: u32,
        command: u32,
        arg: u32,
        files: &mut OpenFiles,
    ) -> Result<u32, u32> {
        let file = self.get(fd)?;
        match command {
            F_DUPFD | F_DUPFD_CLOEXEC | F_DUPFD_CLOFORK if arg >= self.open_limit.rlim_cur => Err(EINVAL),
            F_DUPFD => self.dup_from(file, arg, 0, files),
            F_DUPFD_CLOEXEC => self.dup_from(file, arg, FD_CLOEXEC as u8, files),
            F_DUPFD_CLOFORK => self.dup_from(file, arg, FD_CLOFORK as u8, files),
            F_GETFD => Ok(self.flags[fd as usize] as u32),
            F_SETFD => {
                self.flags[fd as usize] = (arg & (FD_CLOEXEC | FD_CLOFORK)) as u8;
                Ok(0)
            }
            F_GETFL => {
                let status = match file {
                    OpenFile::Filesystem(index) => files.file(index).flags,
                    OpenFile::Console(_, End::Write) | OpenFile::Pipe(_, End::Write) => O_WRONLY,
                    OpenFile::Socket(_) => O_RDWR,
                    _ => O_RDONLY,
                };
                Ok(status
                    | if files.is_nonblocking(file) {
                        O_NONBLOCK
                    } else {
                        0
                    })
            }
            F_SETFL => {
                files.set_nonblocking(file, arg & O_NONBLOCK != 0);
                if let OpenFile::Filesystem(index) = file {
                    let description = files.file(index);
                    let mutable = O_APPEND | O_DSYNC | O_RSYNC | O_SYNC;
                    description.flags = (description.flags & !mutable) | (arg & mutable);
                }
                Ok(0)
            }
            _ => Err(EINVAL),
        }
    }

    pub(crate) fn open(
        &mut self,
        flags: u32,
        files: &mut OpenFiles,
        open: impl FnOnce(&OpenFiles, u16) -> Result<OpenTarget, u32>,
    ) -> Result<Opened, u32> {
        let fd = self.free_slot_from(0)?;
        let index = files
            .file
            .iter()
            .position(Option::is_none)
            .ok_or(EMFILE)?;
        let nonblocking = flags & O_NONBLOCK != 0;
        let file = OpenFile::Filesystem(index);
        let descriptor_flags = fd_flags(flags);
        let (node, fifo, waiting) = match open(files, index as u16)? {
            OpenTarget::File(node) => (node, None, None),
            OpenTarget::Pipe(node,queue,end)=>{
                let (fifo,wait)=files.pipes.reopen(queue,end,nonblocking)
                    .inspect_err(|_| files.release_tmp_notice(node))?;
                (node,Some(fifo),wait.map(|before|FifoOpenWait{file,fifo,before,flags:descriptor_flags}))
            }
            OpenTarget::Fifo(node, id, end) => {
                let (fifo, wait) = files.pipes.open_fifo(id, end, nonblocking).inspect_err(|_| {
                    files.release_tmp_notice(node);
                    files.release_remote_node(node);
                })?;
                let waiting = wait.map(|before| FifoOpenWait { file, fifo, before, flags: descriptor_flags });
                (node, Some(fifo), waiting)
            }
        };
        files.file[index] = Some(FileDescription {
            mount: 0, mount_serial: None,
            linux: None, memfd: false,
            node,
            fifo,
            offset: 0,
            flags: flags & (O_ACCMODE | O_APPEND | O_DSYNC | O_RSYNC | O_SYNC),
            typed_memory: None,
            nonblocking,
            refs: 1,
        });
        if waiting.is_none() {
            self.slots[fd] = Some(file);
            self.flags[fd] = descriptor_flags;
        }
        Ok(Opened { fd: fd as u32, waiting })
    }

    pub(crate) fn pipe(&mut self, flags: u32, files: &mut OpenFiles) -> Result<(u32, u32), u32> {
        if flags & !(O_CLOEXEC | O_CLOFORK | O_NONBLOCK) != 0 {
            return Err(EINVAL);
        }
        let read = self.free_slot_from(0)?;
        let write = self.free_slot_from(read + 1)?;
        let index = files.pipes.create(flags & O_NONBLOCK != 0)?;
        self.slots[read] = Some(OpenFile::Pipe(index, End::Read));
        self.slots[write] = Some(OpenFile::Pipe(index, End::Write));
        let descriptor_flags = fd_flags(flags);
        self.flags[read] = descriptor_flags;
        self.flags[write] = descriptor_flags;
        Ok((read as u32, write as u32))
    }

    pub(crate) fn socket(&mut self, kind: SocketKind, flags: u32, files: &mut OpenFiles) -> Result<u32, u32> {
        let fd = self.free_slot_from(0)?;
        let index = files.sockets.iter().position(Option::is_none).ok_or(crate::ENFILE)?;
        let nonblocking = flags & O_NONBLOCK != 0;
        let socket = match kind {
            SocketKind::Stream => LocalSocket::new(nonblocking, None),
            SocketKind::Datagram | SocketKind::SeqPacket => files.packets.socket(index, kind, nonblocking)?,
        };
        files.sockets[index] = Some(socket);
        self.slots[fd] = Some(OpenFile::Socket(index));
        self.flags[fd] = fd_flags(flags);
        Ok(fd as u32)
    }

    pub(crate) fn internet_socket(
        &mut self, kind: SocketKind, flags: u32, files: &mut OpenFiles, open: impl FnOnce() -> Result<u8, u32>,
    ) -> Result<u32, u32> {
        let fd = self.free_slot_from(0)?;
        let index = files.sockets.iter().position(Option::is_none).ok_or(crate::ENFILE)?;
        let handle = open()?;
        let mut socket = LocalSocket::new(flags & O_NONBLOCK != 0, None);
        socket.kind = kind;
        socket.internet = Some(handle);
        files.sockets[index] = Some(socket);
        self.slots[fd] = Some(OpenFile::Socket(index));
        self.flags[fd] = fd_flags(flags);
        Ok(fd as u32)
    }

    pub(crate) fn socket_index(&self, fd: u32) -> Result<usize, u32> {
        match self.get(fd)? {
            OpenFile::Socket(index) => Ok(index),
            _ => Err(ENOTSOCK),
        }
    }

    pub(crate) fn listen(&self, fd: u32, backlog: i32, files: &mut OpenFiles) -> Result<u32, u32> {
        let index = self.socket_index(fd)?;
        if files.socket(index).kind == SocketKind::Datagram {
            return Err(crate::EOPNOTSUPP);
        }
        if files.connecting(index) {
            return Err(EINVAL);
        }
        let socket = files.socket(index);
        if socket.binding.is_none() || socket.is_connected() {
            return Err(EINVAL);
        }
        socket.backlog = backlog.clamp(1, SOMAXCONN as i32) as u8;
        Ok(0)
    }

    pub(crate) fn accept(
        &mut self, listener: usize, flags: u32, files: &mut OpenFiles,
        copy: impl FnOnce(&[u8]) -> Result<(), u32>,
        admit: impl FnOnce() -> bool,
    ) -> Option<Result<(u32, u32), u32>> {
        let socket = files.socket(listener);
        if socket.kind == SocketKind::Datagram {
            return admit().then_some(Err(crate::EOPNOTSUPP));
        }
        if socket.backlog == 0 {
            return admit().then_some(Err(EINVAL));
        }
        let fd = match self.free_slot_from(0) {
            Ok(fd) => fd,
            Err(errno) => return admit().then_some(Err(errno)),
        };
        if !socket.has_pending() {
            return (socket.nonblocking && admit()).then_some(Err(EAGAIN));
        }
        if !admit() {
            return None;
        }
        let accepted = usize::from(socket.pending[0]);
        let result = (|| {
            let address = files.socket(accepted).peer;
            copy(address.bytes())?;
            let socket = files.socket(listener);
            socket.pending.copy_within(1..usize::from(socket.count), 0);
            socket.count -= 1;
            let file = OpenFile::Socket(accepted);
            files.set_nonblocking(file, flags & O_NONBLOCK != 0);
            self.flags[fd] = fd_flags(flags);
            self.slots[fd] = Some(file);
            Ok((fd as u32, address.bytes().len() as u32))
        })();
        Some(result)
    }

    pub(crate) fn socket_pair(
        &mut self, kind: SocketKind, flags: u32, files: &mut OpenFiles,
    ) -> Result<(u32, u32), u32> {
        let first = self.free_slot_from(0)?;
        let second = self.free_slot_from(first + 1)?;
        let mut available = files.sockets.iter().enumerate().filter(|(_, slot)| slot.is_none());
        let first_socket = available.next().ok_or(crate::ENFILE)?.0;
        let second_socket = available.next().ok_or(crate::ENFILE)?.0;
        let nonblocking = flags & O_NONBLOCK != 0;
        let (first_endpoint, second_endpoint) = match kind {
            SocketKind::Stream => {
                let (input, output) = files.pipes.create_pair(nonblocking)?;
                (LocalSocket::new(nonblocking, Some((input, output))), LocalSocket::new(nonblocking, Some((output, input))))
            }
            SocketKind::Datagram | SocketKind::SeqPacket => files.packet_pair(first_socket, second_socket, kind, nonblocking)?,
        };
        files.sockets[first_socket] = Some(first_endpoint);
        files.sockets[second_socket] = Some(second_endpoint);
        self.slots[first] = Some(OpenFile::Socket(first_socket));
        self.slots[second] = Some(OpenFile::Socket(second_socket));
        self.flags[first] = fd_flags(flags);
        self.flags[second] = self.flags[first];
        Ok((first as u32, second as u32))
    }

    pub(crate) fn shutdown(&self, fd: u32, how: i32, files: &mut OpenFiles) -> Result<u32, u32> {
        let index = self.socket_index(fd)?;
        if !matches!(how, SHUT_RD | SHUT_WR | SHUT_RDWR) {
            return Err(EINVAL);
        }
        if files.packet_id(index).is_some() {
            files.shutdown_packet(index, how);
            return Ok(0);
        }
        let (input, output) = files.socket(index).queues.ok_or(ENOTCONN)?;
        if !files.pipes.peer_connected(input, output) {
            return Err(ENOTCONN);
        }
        if how != SHUT_WR {
            files.pipes.get(input).shutdown(End::Read);
            files.discard_rights(input);
        }
        if how != SHUT_RD {
            files.pipes.get(output).shutdown(End::Write);
        }
        Ok(0)
    }

    pub(crate) fn close_on_exec(&mut self, files: &mut OpenFiles) {
        self.release_io_pins(files);
        for fd in 0..OPEN_MAX {
            if u32::from(self.flags[fd]) & FD_CLOEXEC != 0 {
                self.close(fd as u32, files)
                    .expect("marked descriptor is open");
            }
        }
    }

    pub(crate) fn free_slot_from(&self, first: usize) -> Result<usize, u32> {
        self.slots.get(first..self.open_limit.rlim_cur as usize).ok_or(EMFILE)?
            .iter()
            .position(Option::is_none)
            .map(|pos| first + pos)
            .ok_or(EMFILE)
    }
}

fn fd_flags(open_flags: u32) -> u8 {
    let exec = if open_flags & O_CLOEXEC != 0 {
        FD_CLOEXEC
    } else {
        0
    };
    let fork = if open_flags & O_CLOFORK != 0 {
        FD_CLOFORK
    } else {
        0
    };
    (exec | fork) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mapping_origin_tracks_the_descriptor_through_fork_but_not_number_reuse() {
        let mut files = OpenFiles::new();
        let mut parent = Descriptors::new();
        parent.bind_console(0, &mut files);
        let origin = parent.mapping_origin(1, &mut files).unwrap();
        let dup = parent.dup(1, &mut files).unwrap();
        assert_eq!(parent.mapping_fd(origin), Some(1));
        let child = parent.inherited(&mut files, 2);
        parent.dup2(dup, 1, &mut files).unwrap();
        assert_eq!(parent.mapping_fd(origin), None);
        assert_eq!(child.mapping_fd(origin), Some(1));
        assert_ne!(parent.mapping_origin(1, &mut files).unwrap(), origin);
    }

    #[test]
    fn abstract_socket_names_keep_embedded_nuls_and_are_scoped_by_namespace_and_type() {
        let mut files = OpenFiles::new();
        let mut descriptors = Descriptors::new();
        let address = UnixAddress::decode(&[1, 0, 0, b'q', 0]).unwrap();
        let name = address.abstract_name().unwrap();
        assert_eq!(name, b"q\0");
        assert!(address.path().is_none());
        for (group, kind) in [(0, SocketKind::Datagram), (1, SocketKind::Datagram), (0, SocketKind::Stream)] {
            let fd = descriptors.socket(kind, 0, &mut files).unwrap();
            let slot = descriptors.socket_index(fd).unwrap();
            files.socket(slot).network_group = group;
            let inode = files.bind_abstract(slot, name).unwrap();
            files.socket(slot).binding = Some((inode, address));
            assert_eq!(files.abstract_socket(slot, name), Some(inode));
            assert_eq!(files.abstract_socket(slot, b"q"), None);
            assert_eq!(files.bind_abstract(slot, name), Err(crate::EADDRINUSE));
        }
    }

    #[test]
    fn pinned_descriptions_have_separate_capacity_and_end_on_exec() {
        let mut files = OpenFiles::new();
        let mut parent = Descriptors::new();
        let fd = parent.open(O_RDONLY, &mut files, |_, _| {
            Ok(OpenTarget::File(Node::temporary(crate::tmpfs::TmpNode(0))))
        }).unwrap().fd;
        let file = parent.get(fd).unwrap();
        let OpenFile::Filesystem(index) = file else { unreachable!() };
        let keys: [u32; IO_PINS] = core::array::from_fn(|_| parent.pin_io(file, &mut files).unwrap());
        assert_eq!(files.file_ref(index).refs, IO_PINS + 1);
        assert_eq!(parent.pin_io(file, &mut files), Err(EAGAIN));
        let mut child = parent.inherited(&mut files, 2);
        for key in keys {
            assert!(matches!(child.pinned_file(key), Err(EBADF)));
        }
        let child_key = child.pin_io(file, &mut files).unwrap();
        assert!(!keys.contains(&child_key));
        child.close_all(&mut files);

        parent.close_on_exec(&mut files);
        assert_eq!(files.file_ref(index).refs, 1);
        for key in keys {
            assert!(matches!(parent.pinned_file(key), Err(EBADF)));
        }
        let new_key = parent.pin_io(file, &mut files).unwrap();
        assert!(!keys.contains(&new_key));
        assert_eq!(parent.unpin_io(new_key, &mut files), Ok(0));
        parent.close_all(&mut files);
        assert!(files.file[index].is_none());
    }

    #[test]
    fn socket_options_track_listening_without_consuming_the_error() {
        let mut socket = LocalSocket::new(false, None);
        assert_eq!(socket.option(SOL_SOCKET, SO_ACCEPTCONN), Ok(0));
        assert_eq!(socket.option(SOL_SOCKET, SO_TYPE), Ok(crate::socket::SOCK_STREAM as u64));
        socket.backlog = 1;
        socket.connect_error = Some((crate::ECONNREFUSED, true));
        assert_eq!(socket.option(SOL_SOCKET, SO_ACCEPTCONN), Ok(1));
        for name in [SO_SNDBUF, SO_RCVBUF] {
            assert_eq!(socket.option(SOL_SOCKET, name), Ok(pipe::CAPACITY as u64));
        }
        assert_eq!(socket.option(0, SO_ERROR), Err(ENOPROTOOPT));
        assert_eq!(socket.option(SOL_SOCKET, SO_ERROR), Ok(u64::from(crate::ECONNREFUSED)));
        assert_eq!(socket.option(SOL_SOCKET, SO_ERROR), Ok(0));
    }
}
