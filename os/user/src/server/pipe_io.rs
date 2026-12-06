//! Assemble pipe and socket I/O and retain requests while a stream is blocked.
use super::read_reply;
use crate::{
    archive::BlockDevice,
    descriptors::{Descriptors, FileDescription, OpenFile, OpenFiles, RightSet},
    filesystem::FileSystem,
    pipe::{End, PIPE_BUF},
    protocol::*,
    pty::PtyControl,
    terminal::ReadTimer,
    socket::{socket_type, MSG_CTRUNC, MSG_NOSIGNAL, MSG_PEEK, SCM_MAX_FD},
    EAGAIN, EBADF, EINVAL, ENOBUFS, ENOTCONN, ENOTSOCK, EOPNOTSUPP, EPIPE, FD_CLOEXEC, FD_CLOFORK,
};
use dcpu32_os_abi::IO_BUFFER_MAX;

const ENOSYS: u32 = 38;
mod packet;
use packet::{PacketRead, PacketWrite};

#[derive(Clone, Copy)]
pub(super) enum PipeIo {
    Read { index: usize, count: usize, wait: bool, nonblocking: bool, fifo: Option<usize> },
    ReadBuffer {
        index: usize, count: usize, peek: bool, vector: bool, nonblocking: bool,
        control: Option<ReceiveControl>, fifo: Option<usize>,
    },
    Write {
        index: usize, count: usize, large: bool, stream: bool, no_signal: bool,
        remaining: usize, nonblocking: bool, fifo: Option<usize>,
    },
    Pty { index: usize, transfer: PtyTransfer, count: usize, nonblocking: bool },
    PacketRead(PacketRead),
    PacketWrite(PacketWrite),
}

#[derive(Clone, Copy)]
pub(super) enum PtyTransfer {
    ReadInline,
    ReadBuffer,
    ReadVector,
    Write,
    Flow(u32),
}

impl PtyTransfer {
    fn completed(self, count: usize, inline: [u8; INLINE]) -> Message {
        match self {
            Self::ReadInline => read_reply(count as u32, inline),
            Self::ReadBuffer => [0, READ_PIPE | count as u32, 0, 0],
            _ => [0, count as u32, 0, 0],
        }
    }
}

impl PipeIo {
    pub(super) fn check_pty_access<D: BlockDevice>(
        self, files: &OpenFiles, fs: &mut FileSystem<'_, D>, caller: u32, deferred: bool,
        control: fn(u32, Message) -> Result<Message, u32>,
    ) -> Result<(), u32> {
        use dcpu32_os_abi::terminal::{ACCESS, CHANGE, READ as READ_ACCESS, WRITE as WRITE_ACCESS};
        let Self::Pty { index, transfer, .. } = self else { return Ok(()); };
        let node = files.file_ref(index).node;
        let Some(slave) = node.pty_slave() else { return Ok(()); };
        let kind = match transfer {
            PtyTransfer::Write => WRITE_ACCESS,
            PtyTransfer::Flow(_) => CHANGE,
            _ => READ_ACCESS,
        };
        let access = |kind| control(caller, [ACCESS, slave.number(), kind, u32::from(deferred)]);
        let [check_stop, _, _, _] = access(kind)?;
        if check_stop != 0 && fs.pty_attrs(node, None)?.c_lflag & crate::termios::TOSTOP != 0 {
            access(CHANGE)?;
        }
        Ok(())
    }

    pub(super) fn local_completion_ready(self, state: &PipeState, files: &mut OpenFiles, scratch_len: usize) -> bool {
        match self {
            Self::Read { index, count, wait, nonblocking, .. } => {
                files.pipes.get(index).readable_count(count, wait, nonblocking).is_some()
            }
            Self::ReadBuffer { index, count, control, nonblocking, .. } => {
                let prefix = control.map_or(0, |control| control.capacity * 4);
                let control_only = count == 0 && prefix != 0;
                let packet = files.pending_rights(index, count.max(usize::from(control_only)));
                let count = packet.as_ref().map_or(count, |(limit, _)| count.min(*limit));
                prefix + count > scratch_len ||
                    files.pipes.get(index).readable_count(count.max(usize::from(control_only)), true, nonblocking).is_some()
            }
            Self::Write { index, count, large, stream, nonblocking, .. } => {
                let rights_full = state.rights.is_some_and(|rights| !rights.files().is_empty())
                    && count != 0 && files.rights_full();
                let pipe = files.pipes.get(index);
                rights_full || pipe.writable_count(count, large, stream, nonblocking).is_some()
            }
            Self::PacketRead(read) => read.ready(files),
            Self::PacketWrite(write) => write.ready(files),
            Self::Pty { .. } => false,
        }
    }

    pub(super) fn completed_fifo_io(self, reply: Option<Message>) -> Option<(usize, End)> {
        let [errno, transferred, _, _] = reply?;
        if errno != 0 {
            return None;
        }
        match self {
            // Inline continuations belong to the read that already marked access.
            Self::Read { count, fifo, wait: true, .. } | Self::ReadBuffer { count, fifo, .. } if count != 0 => {
                fifo.map(|index| (index, End::Read))
            }
            Self::Write { fifo, .. } if transferred != 0 => fifo.map(|index| (index, End::Write)),
            _ => None,
        }
    }

    pub(super) fn end(self) -> End {
        match self {
            Self::Write { .. } | Self::PacketWrite(_)
            | Self::Pty { transfer: PtyTransfer::Write | PtyTransfer::Flow(_), .. } => End::Write,
            _ => End::Read,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct ReceiveControl {
    capacity: usize,
    fd_flags: u8,
}

struct PipeWrite {
    bytes: [u8; IO_BUFFER_MAX],
    size: usize,
    received: usize,
    large: bool,
}

impl PipeWrite {
    const fn new() -> Self {
        Self { bytes: [0; IO_BUFFER_MAX], size: 0, received: 0, large: false }
    }

    fn begin(&mut self, size: usize, large: bool) {
        self.size = size;
        self.received = 0;
        self.large = large;
    }

    fn append(&mut self, offset: usize, count: usize, words: [u32; 2]) -> Result<bool, u32> {
        if count == 0 || count > INLINE || offset != self.received
            || count > self.size - self.received
        {
            self.begin(0, false);
            return Err(EINVAL);
        }
        let bytes = words.map(u32::to_le_bytes);
        let end = offset + count;
        self.bytes[offset..end].copy_from_slice(&bytes.as_flattened()[..count]);
        self.received = end;
        Ok(end == self.size)
    }
}

pub(super) enum PipeRequest {
    Other,
    Io(PipeIo),
    Reply(Message),
}

pub(super) struct PipeState {
    write: PipeWrite,
    rights: Option<RightSet>,
    pending: Option<PipeIo>,
    held: Option<OpenFile>,
    rights_held: bool,
    pty_timer: ReadTimer,
}

impl PipeState {
    pub(super) fn internet_buffer(&mut self) -> &mut [u8] {
        &mut self.write.bytes
    }

    pub(super) const fn new() -> Self {
        Self {
            write: PipeWrite::new(), rights: None, pending: None, held: None, rights_held: false,
            pty_timer: ReadTimer::IDLE,
        }
    }

    pub(super) fn reset(&mut self, files: &mut OpenFiles) {
        self.write.begin(0, false);
        self.release_hold(files);
        self.rights = None;
        self.pending = None;
        self.pty_timer = ReadTimer::IDLE;
    }

    pub(super) fn hold(&mut self, file: OpenFile, files: &mut OpenFiles) {
        if self.held.is_none() {
            files.retain(file);
            self.held = Some(file);
        }
    }

    pub(super) fn release_hold(&mut self, files: &mut OpenFiles) {
        if let Some(file) = self.held.take() {
            files.release_io(file);
        }
        if core::mem::take(&mut self.rights_held) {
            for &file in self.rights.as_ref().unwrap().files() {
                files.release_io(file);
            }
        }
    }

    pub(super) fn hold_rights(&mut self, files: &mut OpenFiles) {
        if let Some(rights) = &self.rights {
            for &file in rights.files() {
                files.retain(file);
            }
            self.rights_held = true;
        }
    }

    pub(super) fn submit<D: BlockDevice>(
        &mut self, descriptors: &mut Descriptors, files: &mut OpenFiles, fs: &mut FileSystem<'_, D>,
        io: PipeIo, scratch: &mut [u8], clock: fn() -> Result<u64, u32>,
        copy: impl FnMut(&[u8]) -> Result<(), u32>,
    ) -> Option<Message> {
        // The kernel keeps this process asleep until the server sends a reply.
        // Its pending write therefore retains exclusive use of this buffer.
        let reply = self.try_pipe(descriptors, files, fs, io, scratch, clock, copy, None);
        if reply.is_none() {
            self.pending = Some(io);
        }
        reply
    }

    pub(super) fn pending(&self) -> Option<PipeIo> {
        self.pending
    }

    pub(super) fn pty_deadline(&self) -> Option<u64> {
        self.pending.and(self.pty_timer.deadline)
    }

    pub(super) fn suspend_pty_timer(&mut self) {
        self.pty_timer = ReadTimer::IDLE;
    }

    pub(super) fn stage_pty_write(
        &mut self, io: PipeIo, operation: u32, copy_input: impl FnOnce(&mut [u8]) -> Result<(), u32>,
    ) -> Result<(), u32> {
        if let PipeIo::Pty { transfer: PtyTransfer::Write, count, .. } = io {
            if operation != WRITE {
                copy_input(&mut self.write.bytes[..count])?;
            }
        }
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn cancel(&mut self) -> bool {
        self.pending.take().is_some()
    }

    pub(super) fn resume<D: BlockDevice>(
        &mut self, descriptors: &mut Descriptors, files: &mut OpenFiles, fs: &mut FileSystem<'_, D>,
        scratch: &mut [u8], clock: fn() -> Result<u64, u32>,
        copy: impl FnMut(&[u8]) -> Result<(), u32>,
        mut admit_pty: impl FnMut() -> bool,
    ) -> Option<Message> {
        let reply = self.try_pipe(descriptors, files, fs, self.pending?, scratch, clock, copy, Some(&mut admit_pty))?;
        self.pending = None;
        Some(reply)
    }

    fn try_pipe<D: BlockDevice>(
        &mut self, descriptors: &mut Descriptors, files: &mut OpenFiles, fs: &mut FileSystem<'_, D>,
        io: PipeIo, scratch: &mut [u8], clock: fn() -> Result<u64, u32>,
        mut copy: impl FnMut(&[u8]) -> Result<(), u32>,
        mut admit_pty: Option<&mut dyn FnMut() -> bool>,
    ) -> Option<Message> {
        match io {
            PipeIo::Pty { index, transfer, count, nonblocking } => {
                let node = files.file_ref(index).node;
                let reading = matches!(transfer, PtyTransfer::ReadInline | PtyTransfer::ReadBuffer | PtyTransfer::ReadVector);
                let deferred = admit_pty.is_some();
                let mut admit = || admit_pty.as_mut().is_none_or(|admit| admit());
                if !nonblocking && reading {
                    match fs.pty_read_state(node) {
                        Ok(Some(state)) => match self.pty_timer.ready(
                            // MIN counts received bytes, independent of the caller's buffer size.
                            state.controls, usize::MAX, state.available, state.received, clock,
                        ) {
                            Ok(false) => return None,
                            Ok(true) if state.available == 0 => return admit().then(|| transfer.completed(0, [0; INLINE])),
                            Ok(true) => (),
                            Err(error) => return admit().then_some([error, 0, 0, 0]),
                        },
                        Ok(None) => self.pty_timer = ReadTimer::IDLE,
                        Err(error) => return admit().then_some([error, 0, 0, 0]),
                    }
                }
                if deferred {
                    let readiness = match transfer {
                        PtyTransfer::Write => Some(PtyControl::WriteReady { first: self.write.bytes[0] }),
                        PtyTransfer::Flow(action) => Some(PtyControl::FlowReady { action }),
                        _ => None,
                    };
                    if let Some(control) = readiness {
                        match fs.pty_control(node, control) {
                            Err(EAGAIN) if !nonblocking => return None,
                            Err(errno) => return admit().then_some([errno, 0, 0, 0]),
                            Ok(_) if !admit() => return None,
                            Ok(_) => (),
                        }
                    }
                }
                let mut interrupted = false;
                let mut inline = [0; INLINE];
                let result = match transfer {
                    PtyTransfer::ReadInline if !deferred => fs.read(node, 0, &mut inline[..count]),
                    PtyTransfer::ReadInline | PtyTransfer::ReadBuffer | PtyTransfer::ReadVector => fs.read_pty(node, count, |bytes| {
                        let result = if !admit() {
                            Err(EAGAIN)
                        } else if matches!(transfer, PtyTransfer::ReadInline) {
                            inline[..bytes.len()].copy_from_slice(bytes);
                            Ok(())
                        } else if bytes.is_empty() {
                            Ok(())
                        } else {
                            copy(bytes)
                        };
                        interrupted = result == Err(EAGAIN);
                        result
                    }),
                    PtyTransfer::Write => fs.write_pty(node, &self.write.bytes[..count]),
                    PtyTransfer::Flow(action) => fs.pty_control(node, PtyControl::Flow { action }).map(|_| 0),
                };
                match result {
                    Ok(n) => Some(transfer.completed(n, inline)),
                    Err(EAGAIN) if !nonblocking || interrupted => None,
                    Err(errno) => (!reading || admit()).then_some([errno, 0, 0, 0]),
                }
            }
            PipeIo::PacketRead(read) => read.try_receive(descriptors, files, scratch, copy),
            PipeIo::PacketWrite(write) => write.try_send(files, &self.write.bytes, self.rights.as_ref()),
            PipeIo::Read { index, count, wait, nonblocking, .. } => {
                let mut bytes = [0; INLINE];
                let count = files.pending_rights(index, count).map_or(count, |(limit, _)| limit);
                let result = files.pipes.get(index).read(&mut bytes[..count], wait, nonblocking)?;
                Some(match result {
                    Ok(n) => {
                        files.consume_rights(index, n);
                        read_reply(n as u32 | READ_PIPE, bytes)
                    }
                    Err(errno) => [errno, 0, 0, 0],
                })
            }
            PipeIo::ReadBuffer { index, count, peek, vector, nonblocking, control, .. } => {
                let prefix = control.map_or(0, |control| control.capacity * 4);
                let control_only = count == 0 && prefix != 0;
                let packet = files.pending_rights(index, count.max(usize::from(control_only)));
                let count = packet.as_ref().map_or(count, |(limit, _)| count.min(*limit));
                let Some(buffer) = scratch.get_mut(..prefix + count) else {
                    return Some([ENOSYS, 0, 0, 0]);
                };
                let mut first_byte = [0];
                let output = if control_only { &mut first_byte[..] } else { &mut buffer[prefix..] };
                let available = match files.pipes.get(index).peek(output, true, nonblocking)? {
                    Ok(n) => n,
                    Err(errno) => return Some([errno, 0, 0, 0]),
                };
                let n = if control_only { 0 } else { available };
                let result = n as u32 | if vector { 0 } else { READ_PIPE };
                if available == 0 || (control_only && packet.is_none()) {
                    return Some([0, result, 0, 0]);
                }
                buffer[..prefix].fill(0);
                let copied = match packet {
                    Some((_, rights)) if prefix != 0 => {
                        let mut slots = [0; SCM_MAX_FD];
                        let placed = descriptors.receive_slots(&mut slots[..(prefix / 4).min(rights.len())]);
                        let slots = &slots[..placed];
                        for (bytes, fd) in buffer[..prefix].chunks_exact_mut(4).zip(slots) {
                            bytes.copy_from_slice(&fd.to_le_bytes());
                        }
                        copy(&buffer[..prefix + n]).map(|()| {
                            descriptors.install_rights(files, rights, slots, control.unwrap().fd_flags);
                            (placed, rights.len())
                        })
                    }
                    _ => copy(&buffer[..prefix + n]).map(|()| (0, packet.map_or(0, |(_, rights)| rights.len()))),
                };
                let (placed, offered) = match copied {
                    Ok(counts) => counts,
                    Err(EAGAIN) => return None,
                    Err(errno) => return Some([errno, 0, 0, 0]),
                };
                if !peek {
                    if control_only {
                        files.consume_head_rights(index);
                    } else {
                        files.pipes.get(index).consume(n);
                        files.consume_rights(index, n);
                    }
                }
                let status = if placed < offered { MSG_CTRUNC as u32 } else { 0 };
                Some([0, result, placed as u32, status])
            }
            PipeIo::Write { index, count, large, stream, no_signal, remaining, nonblocking, .. } => {
                let prefix = self.rights.as_ref().map_or(0, |rights| rights.len() * 4);
                if prefix != 0 && count != 0 && !files.pipes.get(index).write_disconnected() && files.rights_full() {
                    return Some([ENOBUFS, 0, 0, 0]);
                }
                let pipe = files.pipes.get(index);
                let first = pipe.queued_bytes();
                let result = pipe.write(&self.write.bytes[prefix..prefix + count], large, stream, nonblocking)?;
                Some(match result {
                    Ok(n) => {
                        if let Some(rights) = self.rights.filter(|_| n != 0) {
                            files.queue_rights(index, first, n, rights);
                        }
                        [0, n as u32, if n < remaining { WRITE_VECTOR_MORE } else { 0 }, 0]
                    }
                    Err(EPIPE) if no_signal || (stream && pipe.local_write_shutdown()) => {
                        [EPIPE, 0, NO_SIGPIPE, 0]
                    }
                    Err(errno) => [errno, 0, 0, 0],
                })
            }
        }
    }

    fn prepare_pty(
        &mut self, index: usize, file: FileDescription, nonblocking: bool, request: Message,
    ) -> PipeRequest {
        let [header, _, lo, hi] = request;
        let op = header & 0xffff;
        let inline = (header >> 16) as usize;
        let length = hi as usize;
        let (transfer, count, mode) = match op {
            READ => (PtyTransfer::ReadInline, inline, file.can_read()),
            WRITE => (PtyTransfer::Write, inline, file.can_write()),
            READ_BUFFER if header == op => (PtyTransfer::ReadBuffer, length, file.can_read()),
            READ_VECTOR if header == op => (PtyTransfer::ReadVector, length, file.can_read()),
            WRITE_VECTOR if header == op => (PtyTransfer::Write, length, file.can_write()),
            WRITE_FILE_BUFFER if header == op || header == op | ((SOCKET_SEND_CAPPED as u32) << 16) => {
                (PtyTransfer::Write, length, file.can_write())
            }
            _ => return PipeRequest::Other,
        };
        let maximum = match op {
            READ | WRITE => INLINE,
            READ_VECTOR | WRITE_VECTOR => i32::MAX as usize,
            _ => IO_BUFFER_MAX,
        };
        if !mode {
            return PipeRequest::Reply([EBADF, 0, 0, 0]);
        }
        if count > maximum || (matches!(op, READ_BUFFER | WRITE_FILE_BUFFER) && count == 0) {
            return PipeRequest::Reply([EINVAL, 0, 0, 0]);
        }
        let count = count.min(IO_BUFFER_MAX);
        if count == 0 {
            return PipeRequest::Reply([0; 4]);
        }
        if op == WRITE {
            self.write.bytes[..4].copy_from_slice(&lo.to_le_bytes());
            self.write.bytes[4..INLINE].copy_from_slice(&hi.to_le_bytes());
        }
        PipeRequest::Io(PipeIo::Pty { index, transfer, count, nonblocking })
    }

    pub(super) fn prepare(
        &mut self,
        request: Message,
        descriptors: &mut Descriptors,
        files: &mut OpenFiles,
        copy_input: impl FnOnce(&mut [u8]) -> Result<(), u32>,
    ) -> PipeRequest {
        let [header, fd, lo, hi] = request;
        let op = header & 0xffff;
        let count = (header >> 16) as usize;
        let socket_vector = header & SOCKET_VECTOR != 0;
        let socket_flags = ((header & !SOCKET_VECTOR) >> 16) as i32;
        if op != PIPE_WRITE_CHUNK {
            self.reset(files);
        }
        let file = descriptors.get(fd);
        if matches!(op, READ | WRITE | READ_BUFFER | WRITE_FILE_BUFFER | READ_VECTOR | WRITE_VECTOR | TCFLOW) {
            if let Ok(description @ OpenFile::Filesystem(index)) = file {
                let file = *files.file_ref(index);
                if file.node.is_pty() {
                    if header == TCFLOW && hi == 0 {
                        // Explicit flow bytes use the existing stream wait when the peer queue is full.
                        return PipeRequest::Io(PipeIo::Pty {
                            index, transfer: PtyTransfer::Flow(lo), count: 0, nonblocking: false,
                        });
                    }
                    let nonblocking = files.is_nonblocking(description);
                    return self.prepare_pty(index, file, nonblocking, request);
                }
            }
        }
        if matches!(op, READ | WRITE | READ_BUFFER | WRITE_FILE_BUFFER | READ_VECTOR | WRITE_VECTOR
            | SOCKET_SEND | SOCKET_RECV | SOCKET_RECVFROM) {
            if let Ok(OpenFile::Socket(index)) = file {
                if let Some(socket) = files.packet_id(index) {
                    return self.prepare_packet(request, socket, index, descriptors, files, copy_input);
                }
            }
        }
        let stream = matches!(file, Ok(OpenFile::Socket(_)));
        let nonblocking = |files: &mut OpenFiles| file.is_ok_and(|file| files.is_nonblocking(file));
        let queues = match file {
            Ok(OpenFile::Socket(index)) if matches!(
                op, READ | WRITE | READ_BUFFER | WRITE_FILE_BUFFER | READ_VECTOR | WRITE_VECTOR | SOCKET_RECV | SOCKET_SEND
            ) => match files.socket(index).queues {
                Some(queues) => Some(queues),
                None => return PipeRequest::Reply([ENOTCONN, 0, 0, 0]),
            },
            _ => None,
        };
        let reply = match op {
            PIPE => return match descriptors.pipe(fd, files) {
                Ok((read, write)) => PipeRequest::Reply([0, read, write, 0]),
                Err(errno) => PipeRequest::Reply([errno, 0, 0, 0]),
            },
            SOCKETPAIR if header == SOCKETPAIR => return match socket_type(fd as i32, lo as i32, hi as i32)
                .and_then(|(kind, flags)| descriptors.socket_pair(kind, flags, files))
            {
                Ok((first, second)) => PipeRequest::Reply([0, first, second, 0]),
                Err(errno) => PipeRequest::Reply([errno, 0, 0, 0]),
            },
            SOCKET_RECVFROM => return match file {
                Ok(OpenFile::Socket(_)) => PipeRequest::Reply([EOPNOTSUPP, 0, 0, 0]),
                _ => not_socket(file),
            },
            READ_VECTOR | WRITE_VECTOR if header == op => {
                let Some(file) = file.ok() else {
                    return PipeRequest::Other;
                };
                let direction = if op == READ_VECTOR { End::Read } else { End::Write };
                let Some(index) = files.queue(file, direction) else {
                    return PipeRequest::Other;
                };
                if hi == 0 {
                    return PipeRequest::Reply([0; 4]);
                }
                let size = hi as usize;
                let count = size.min(IO_BUFFER_MAX);
                let nonblocking = files.is_nonblocking(file);
                if direction == End::Read {
                    return PipeRequest::Io(PipeIo::ReadBuffer {
                        index, count, peek: false, vector: true, nonblocking, control: None,
                        fifo: fifo_description(files, Ok(file)),
                    });
                }
                if let Err(errno) = copy_input(&mut self.write.bytes[..count]) {
                    return PipeRequest::Reply([errno, 0, 0, 0]);
                }
                let large = size > PIPE_BUF;
                let blocking_pipe = !stream && large && !nonblocking;
                return PipeRequest::Io(PipeIo::Write {
                    index, count, large, stream, no_signal: false, nonblocking,
                    remaining: if blocking_pipe { size } else { 0 },
                    fifo: fifo_description(files, Ok(file)),
                });
            }
            READ_BUFFER | SOCKET_RECV if header == READ_BUFFER || op == SOCKET_RECV => {
                let Some((input, _)) = queues else {
                    return if op == SOCKET_RECV { not_socket(file) } else { PipeRequest::Other };
                };
                let allowed = MSG_PEEK | SOCKET_DONTWAIT | if socket_vector {
                    SOCKET_RIGHTS_MASK | SOCKET_RIGHTS_CLOEXEC | SOCKET_RIGHTS_CLOFORK
                        | SOCKET_RECV_UNTIL | SOCKET_RECV_UNTIMED
                } else { 0 };
                if socket_flags & !allowed != 0 {
                    return PipeRequest::Reply([EOPNOTSUPP, 0, 0, 0]);
                }
                let capacity = ((socket_flags & SOCKET_RIGHTS_MASK) >> SOCKET_RIGHTS_SHIFT) as usize;
                if capacity > SCM_MAX_FD || (hi as usize) < capacity * 4 {
                    return PipeRequest::Reply([EINVAL, 0, 0, 0]);
                }
                let count = (hi as usize).min(IO_BUFFER_MAX) - capacity * 4;
                if hi == 0 && op == SOCKET_RECV {
                    return PipeRequest::Reply([0; 4]);
                }
                if !socket_vector && !(1..=IO_BUFFER_MAX).contains(&(hi as usize)) {
                    return PipeRequest::Reply([EINVAL, 0, 0, 0]);
                }
                let peek = socket_flags & MSG_PEEK != 0;
                return PipeRequest::Io(PipeIo::ReadBuffer {
                    index: input, count, peek, vector: socket_vector,
                    nonblocking: socket_flags & SOCKET_DONTWAIT != 0 || nonblocking(files),
                    control: socket_vector.then_some(ReceiveControl { capacity, fd_flags: rights_fd_flags(socket_flags) }), fifo: None,
                });
            }
            WRITE_FILE_BUFFER | SOCKET_SEND if header == WRITE_FILE_BUFFER || op == SOCKET_SEND
                || header == WRITE_FILE_BUFFER | ((SOCKET_SEND_CAPPED as u32) << 16) => {
                let Some((_, output)) = queues else {
                    return if op == SOCKET_SEND { not_socket(file) } else { PipeRequest::Other };
                };
                let allowed = MSG_NOSIGNAL | SOCKET_DONTWAIT | SOCKET_SEND_CAPPED
                    | if socket_vector { SOCKET_RIGHTS_MASK } else { 0 };
                if socket_flags & !allowed != 0 {
                    return PipeRequest::Reply([EOPNOTSUPP, 0, 0, 0]);
                }
                let size = hi as usize;
                if (!socket_vector && size > IO_BUFFER_MAX) || (size == 0 && op != SOCKET_SEND) {
                    return PipeRequest::Reply([EINVAL, 0, 0, 0]);
                }
                let size = size.min(IO_BUFFER_MAX);
                let count = ((socket_flags & SOCKET_RIGHTS_MASK) >> SOCKET_RIGHTS_SHIFT) as usize;
                let prefix = count * 4;
                if count > SCM_MAX_FD || size < prefix {
                    return PipeRequest::Reply([EINVAL, 0, 0, 0]);
                }
                if size != 0 {
                    if let Err(errno) = copy_input(&mut self.write.bytes[..size]) {
                        return PipeRequest::Reply([errno, 0, 0, 0]);
                    }
                }
                if prefix != 0 {
                    self.rights = match descriptors.resolve_rights(&self.write.bytes[..prefix]) {
                        Ok(rights) => Some(rights),
                        Err(errno) => return PipeRequest::Reply([errno, 0, 0, 0]),
                    };
                }
                let no_signal = socket_flags & MSG_NOSIGNAL != 0;
                return PipeRequest::Io(PipeIo::Write {
                    index: output, count: size - prefix, large: false, stream, no_signal, remaining: 0, fifo: None,
                    nonblocking: socket_flags & SOCKET_DONTWAIT != 0 || nonblocking(files),
                });
            }
            READ | PIPE_READ_MORE => match file.ok().and_then(|file| files.queue(file, End::Read)) {
                Some(index) if count <= INLINE => {
                    return PipeRequest::Io(PipeIo::Read {
                        index, count, wait: op == READ, nonblocking: nonblocking(files),
                        fifo: fifo_description(files, file),
                    });
                }
                _ if op == READ => return PipeRequest::Other,
                _ => Err(EINVAL),
            },
            WRITE => match file.ok().and_then(|file| files.queue(file, End::Write)) {
                Some(index) if count <= INLINE => {
                    let bytes = [lo.to_le_bytes(), hi.to_le_bytes()];
                    self.write.bytes[..INLINE].copy_from_slice(bytes.as_flattened());
                    return PipeRequest::Io(PipeIo::Write {
                        index, count, large: false, stream, no_signal: false, remaining: 0,
                        nonblocking: nonblocking(files), fifo: fifo_description(files, file),
                    });
                }
                _ => return PipeRequest::Other,
            },
            PIPE_WRITE_BEGIN if (1..=PIPE_BUF).contains(&count) && lo <= 1 => match file {
                Ok(file) if !stream && files.queue(file, End::Write).is_some() => {
                    self.write.begin(count, lo != 0);
                    self.hold(file, files);
                    Ok(1)
                }
                Ok(OpenFile::Console(_, End::Write)) => Ok(0),
                _ => Err(EBADF),
            },
            PIPE_WRITE_CHUNK => match self.write.append(fd as usize, count, [lo, hi]) {
                Ok(true) => {
                    let size = self.write.size;
                    let large = self.write.large;
                    let file = self.held.ok_or(EBADF);
                    self.write.begin(0, false);
                    let Some(index) = file.ok().and_then(|file| files.queue(file, End::Write)) else {
                        return PipeRequest::Reply([EBADF, 0, 0, 0]);
                    };
                    return PipeRequest::Io(PipeIo::Write {
                        index, count: size, large, stream: false, no_signal: false, remaining: 0,
                        nonblocking: file.is_ok_and(|file| files.is_nonblocking(file)),
                        fifo: fifo_description(files, file),
                    });
                }
                Ok(false) => Ok(0),
                Err(errno) => {
                    self.release_hold(files);
                    Err(errno)
                }
            },
            PIPE_WRITE_BEGIN => Err(EINVAL),
            _ => return PipeRequest::Other,
        };
        PipeRequest::Reply(match reply {
            Ok(value) => [0, value, 0, 0],
            Err(errno) => [errno, 0, 0, 0],
        })
    }
}

fn rights_fd_flags(flags: i32) -> u8 {
    (u32::from(flags & SOCKET_RIGHTS_CLOEXEC != 0) * FD_CLOEXEC
        | u32::from(flags & SOCKET_RIGHTS_CLOFORK != 0) * FD_CLOFORK) as u8
}

fn fifo_description(files: &mut OpenFiles, file: Result<OpenFile, u32>) -> Option<usize> {
    let Ok(OpenFile::Filesystem(index)) = file else { return None };
    files.file(index).fifo.map(|_| index)
}

fn not_socket(file: Result<OpenFile, u32>) -> PipeRequest {
    PipeRequest::Reply([file.err().unwrap_or(ENOTSOCK), 0, 0, 0])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn socket_buffer_read_keeps_bytes_when_output_copy_fails() {
        const EFAULT: u32 = 14;
        let mut descriptors = Descriptors::new();
        let mut files = OpenFiles::new();
        let index = files.pipes.create(false).unwrap();
        let mut state = PipeState::new();
        let mut fs = crate::filesystem::FileSystem::new(crate::archive::NoDisk);
        let mut scratch = [0; 32];
        let message = b"socket queue";
        let io = PipeIo::ReadBuffer { index, count: scratch.len(), peek: false, vector: false, nonblocking: false, control: None, fifo: None };

        assert_eq!(state.submit(&mut descriptors, &mut files, &mut fs, io, &mut scratch, || unreachable!(), |_| unreachable!()), None);
        assert_eq!(files.pipes.get(index).write(message, false, true, false), Some(Ok(message.len())));
        assert_eq!(state.resume(&mut descriptors, &mut files, &mut fs, &mut scratch, || unreachable!(), |_| Err(EAGAIN), || unreachable!()), None);
        assert_eq!(state.resume(&mut descriptors, &mut files, &mut fs, &mut scratch, || unreachable!(), |_| Err(EFAULT), || unreachable!()), Some([EFAULT, 0, 0, 0]));
        assert_eq!(state.submit(&mut descriptors, &mut files, &mut fs, io, &mut scratch, || unreachable!(), |data| {
            assert_eq!(data, message);
            Ok(())
        }), Some([0, READ_PIPE | message.len() as u32, 0, 0]));
        assert_eq!(state.submit(&mut descriptors, &mut files, &mut fs, io, &mut scratch, || unreachable!(), |_| unreachable!()), None);
    }

    #[test]
    fn socket_vectors_use_the_queue_limit_and_preserve_unconsumed_bytes() {
        let mut descriptors = Descriptors::new();
        let mut files = OpenFiles::new();
        let (sender, receiver) = descriptors.socket_pair(crate::socket::SocketKind::Stream, 0, &mut files).unwrap();
        let mut state = PipeState::new();
        let mut fs = crate::filesystem::FileSystem::new(crate::archive::NoDisk);
        let mut scratch = [0; IO_BUFFER_MAX];
        let request = [SOCKET_SEND | SOCKET_VECTOR, sender, 0, (IO_BUFFER_MAX + 1) as u32];
        let PipeRequest::Io(io) = state.prepare(request, &mut descriptors, &mut files, |data| {
            assert_eq!(data.len(), IO_BUFFER_MAX);
            data.fill(b'x');
            Ok(())
        }) else { panic!("expected vector write") };
        assert_eq!(state.submit(&mut descriptors, &mut files, &mut fs, io, &mut scratch, || unreachable!(), |_| unreachable!()),
            Some([0, IO_BUFFER_MAX as u32, 0, 0]));

        for peek in [0, MSG_PEEK, 0] {
            let request = [SOCKET_RECV | SOCKET_VECTOR | ((peek as u32) << 16), receiver, 0, 2];
            let PipeRequest::Io(io) = state.prepare(request, &mut descriptors, &mut files, |_| unreachable!())
                else { panic!("expected vector read") };
            assert_eq!(state.submit(&mut descriptors, &mut files, &mut fs, io, &mut scratch, || unreachable!(), |data| {
                assert_eq!(data, b"xx");
                Ok(())
            }), Some([0, 2, 0, 0]));
        }
        let request = [SOCKET_RECV | SOCKET_VECTOR, receiver, 0, IO_BUFFER_MAX as u32];
        let PipeRequest::Io(io) = state.prepare(request, &mut descriptors, &mut files, |_| unreachable!())
            else { panic!("expected remaining vector data") };
        assert_eq!(state.submit(&mut descriptors, &mut files, &mut fs, io, &mut scratch, || unreachable!(), |data| {
            assert_eq!(data.len(), IO_BUFFER_MAX - 4);
            Ok(())
        }), Some([0, (IO_BUFFER_MAX - 4) as u32, 0, 0]));
    }

    #[test]
    fn a_failed_control_copy_changes_neither_the_descriptor_table_nor_the_stream() {
        const EFAULT: u32 = 14;
        let mut descriptors = Descriptors::new();
        let mut files = OpenFiles::new();
        let (sender, receiver) = descriptors.socket_pair(crate::socket::SocketKind::Stream, 0, &mut files).unwrap();
        let (reader, writer) = descriptors.pipe(0, &mut files).unwrap();
        let mut state = PipeState::new();
        let mut fs = crate::filesystem::FileSystem::new(crate::archive::NoDisk);
        let mut scratch = [0; 32];
        let flags = SOCKET_VECTOR | (1 << (16 + SOCKET_RIGHTS_SHIFT));
        let PipeRequest::Io(io) = state.prepare([SOCKET_SEND | flags, sender, 0, 5], &mut descriptors, &mut files, |data| {
            data[..4].copy_from_slice(&writer.to_le_bytes());
            data[4] = b'x';
            Ok(())
        }) else { panic!("expected a sendmsg operation") };
        assert_eq!(state.submit(&mut descriptors, &mut files, &mut fs, io, &mut scratch, || unreachable!(), |_| unreachable!()), Some([0, 1, 0, 0]));
        descriptors.close(writer, &mut files).unwrap();

        let request = [SOCKET_RECV | flags, receiver, 0, 8];
        let PipeRequest::Io(io) = state.prepare(request, &mut descriptors, &mut files, |_| unreachable!())
            else { panic!("expected a recvmsg operation") };
        assert_eq!(state.submit(&mut descriptors, &mut files, &mut fs, io, &mut scratch, || unreachable!(), |_| Err(EFAULT)), Some([EFAULT, 0, 0, 0]));
        assert!(matches!(descriptors.get(writer), Err(EBADF)));
        assert_eq!(state.submit(&mut descriptors, &mut files, &mut fs, io, &mut scratch, || unreachable!(), |data| {
            assert_eq!(data[..4], writer.to_le_bytes());
            assert_eq!(&data[4..], b"x");
            Ok(())
        }), Some([0, 1, 1, 0]));
        let index = files.queue(descriptors.get(reader).unwrap(), End::Read).unwrap();
        assert_eq!(files.pipes.get(index).read(&mut [0], true, true), Some(Err(EAGAIN)));
        descriptors.close(writer, &mut files).unwrap();
        assert_eq!(files.pipes.get(index).read(&mut [0], true, true), Some(Ok(0)));
    }
}
