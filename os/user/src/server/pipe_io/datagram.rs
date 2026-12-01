//! POSIX datagram requests through the same buffer and wait ports as streams.
use super::{read_reply, PipeIo, PipeRequest, PipeState, ENOSYS};
use crate::{
    descriptors::{DatagramId, OpenFile, OpenFiles},
    protocol::*,
    socket::{DATAGRAM_MAX, DATAGRAM_PREFIX, MSG_NOSIGNAL, MSG_PEEK, MSG_TRUNC, SCM_MAX_FD},
    EAGAIN, EINVAL, EMSGSIZE, EOPNOTSUPP, EPIPE,
};

#[derive(Clone, Copy)]
enum ReceiveOutput {
    Inline,
    Buffer,
    Vector(usize),
    Address,
}

#[derive(Clone, Copy)]
pub(in super::super) struct DatagramRead {
    socket: DatagramId,
    capacity: usize,
    output: ReceiveOutput,
    nonblocking: bool,
    peek: bool,
    full_length: bool,
}

impl DatagramRead {
    pub(super) fn try_receive(
        self, files: &mut OpenFiles, scratch: &mut [u8], copy: impl FnOnce(&[u8]) -> Result<(), u32>,
    ) -> Option<Message> {
        let record = match files.peek_datagram(self.socket, self.nonblocking)? {
            Ok(record) => record,
            Err(errno) => return Some([errno, 0, 0, 0]),
        };
        let (source, data) = record.unwrap_or((None, &[]));
        let count = self.capacity.min(data.len());
        let result = if self.full_length { data.len() } else { count } as u32;
        let status = SOCKET_RECORD | if count < data.len() { MSG_TRUNC as u32 } else { 0 };
        let reply = match self.output {
            ReceiveOutput::Inline => {
                let mut bytes = [0; INLINE];
                bytes[..count].copy_from_slice(&data[..count]);
                read_reply(result, bytes)
            }
            mode => {
                let prefix = match mode {
                    ReceiveOutput::Address => DATAGRAM_PREFIX,
                    ReceiveOutput::Vector(bytes) => bytes,
                    _ => 0,
                };
                let Some(buffer) = scratch.get_mut(..prefix + count) else {
                    return Some([ENOSYS, 0, 0, 0]);
                };
                buffer[..prefix].fill(0);
                if matches!(mode, ReceiveOutput::Address) {
                    if let Some(address) = source {
                        let address = address.bytes();
                        buffer[0] = address.len() as u8;
                        buffer[1..1 + address.len()].copy_from_slice(address);
                    }
                }
                buffer[prefix..].copy_from_slice(&data[..count]);
                if !buffer.is_empty() {
                    match copy(buffer) {
                        Ok(()) => (),
                        Err(EAGAIN) => return None,
                        Err(errno) => return Some([errno, 0, 0, 0]),
                    }
                }
                let marker = if matches!(mode, ReceiveOutput::Buffer) { READ_PIPE } else { 0 };
                [0, result | marker, 0, status]
            }
        };
        if record.is_some() && !self.peek {
            files.consume_datagram(self.socket);
        }
        Some(reply)
    }
}

#[derive(Clone, Copy)]
pub(in super::super) struct DatagramWrite {
    sender: DatagramId,
    target: DatagramId,
    count: usize,
    nonblocking: bool,
    connected: bool,
}

impl DatagramWrite {
    pub(super) fn try_send(self, files: &mut OpenFiles, scratch: &[u8]) -> Option<Message> {
        Some(match files.send_datagram(self.sender, self.target, &scratch[..self.count], self.nonblocking, self.connected)? {
            Ok(count) => [0, count as u32, 0, 0],
            Err(EPIPE) => [EPIPE, 0, NO_SIGPIPE, 0],
            Err(errno) => [errno, 0, 0, 0],
        })
    }
}

impl PipeState {
    pub(super) fn prepare_datagram(
        &mut self, request: Message, socket: DatagramId, index: usize, files: &mut OpenFiles,
        copy_input: impl FnOnce(&mut [u8]) -> Result<(), u32>,
    ) -> PipeRequest {
        let [header, _, lo, hi] = request;
        let op = header & 0xffff;
        let flags = ((header & !SOCKET_VECTOR) >> 16) as i32;
        let vector = header & SOCKET_VECTOR != 0;
        let nonblocking = files.is_nonblocking(OpenFile::Socket(index));
        let (count, output) = match op {
            READ if flags as usize <= INLINE => (flags as usize, ReceiveOutput::Inline),
            READ_BUFFER if header == op => (hi as usize, ReceiveOutput::Buffer),
            READ_VECTOR if header == op => (hi as usize, ReceiveOutput::Vector(0)),
            SOCKET_RECV | SOCKET_RECVFROM => {
                let allowed = MSG_PEEK | SOCKET_DONTWAIT | SOCKET_RECV_FULL_LENGTH;
                let allowed = if vector && op == SOCKET_RECV {
                    allowed | SOCKET_RIGHTS_MASK | SOCKET_RIGHTS_CLOEXEC | SOCKET_RIGHTS_CLOFORK
                        | SOCKET_RECV_UNTIL | SOCKET_RECV_UNTIMED
                } else { allowed };
                if flags & !allowed != 0 {
                    return error(EOPNOTSUPP);
                }
                let control = ((flags & SOCKET_RIGHTS_MASK) >> SOCKET_RIGHTS_SHIFT) as usize;
                if control > SCM_MAX_FD || (op == SOCKET_RECVFROM && !vector) {
                    return error(EINVAL);
                }
                let (prefix, output) = if op == SOCKET_RECVFROM {
                    (DATAGRAM_PREFIX, ReceiveOutput::Address)
                } else if vector {
                    (control * 4, ReceiveOutput::Vector(control * 4))
                } else {
                    (0, ReceiveOutput::Buffer)
                };
                let Some(capacity) = (hi as usize).checked_sub(prefix) else { return error(EINVAL); };
                return PipeRequest::Io(PipeIo::DatagramRead(DatagramRead {
                    socket, capacity, output, nonblocking: nonblocking || flags & SOCKET_DONTWAIT != 0,
                    peek: flags & MSG_PEEK != 0, full_length: flags & SOCKET_RECV_FULL_LENGTH != 0,
                }));
            }
            WRITE if flags as usize <= INLINE => {
                let bytes = [lo.to_le_bytes(), hi.to_le_bytes()];
                self.write.bytes[..INLINE].copy_from_slice(bytes.as_flattened());
                return self.datagram_write(socket, files.datagram_peer(index), flags as usize, nonblocking, true);
            }
            WRITE_FILE_BUFFER | WRITE_VECTOR | SOCKET_SEND => {
                if op == SOCKET_SEND && flags & !(MSG_NOSIGNAL | SOCKET_DONTWAIT | SOCKET_SEND_CAPPED | SOCKET_RIGHTS_MASK) != 0 {
                    return error(EOPNOTSUPP);
                }
                if op == SOCKET_SEND && flags & SOCKET_RIGHTS_MASK != 0 {
                    return error(EOPNOTSUPP);
                }
                if hi as usize > DATAGRAM_MAX || flags & SOCKET_SEND_CAPPED != 0 {
                    return error(EMSGSIZE);
                }
                let count = hi as usize;
                if count != 0 {
                    if let Err(errno) = copy_input(&mut self.write.bytes[..count]) {
                        return error(errno);
                    }
                }
                return self.datagram_write(socket, files.datagram_peer(index), count,
                    nonblocking || flags & SOCKET_DONTWAIT != 0, true);
            }
            _ => return PipeRequest::Other,
        };
        if count == 0 {
            return PipeRequest::Reply([0; 4]);
        }
        PipeRequest::Io(PipeIo::DatagramRead(DatagramRead {
            socket, capacity: count, output, nonblocking, peek: false, full_length: false,
        }))
    }

    pub(in super::super) fn prepare_sendto(
        &mut self, sender: DatagramId, target: DatagramId, size: usize, nonblocking: bool,
        copy_input: impl FnOnce(&mut [u8]) -> Result<(), u32>,
    ) -> PipeRequest {
        if size > DATAGRAM_MAX {
            return error(EMSGSIZE);
        }
        if size != 0 {
            if let Err(errno) = copy_input(&mut self.write.bytes[..size]) {
                return error(errno);
            }
        }
        self.datagram_write(sender, Ok(target), size, nonblocking, false)
    }

    fn datagram_write(
        &self, sender: DatagramId, target: Result<DatagramId, u32>, count: usize, nonblocking: bool, connected: bool,
    ) -> PipeRequest {
        match target {
            Ok(target) => PipeRequest::Io(PipeIo::DatagramWrite(DatagramWrite { sender, target, count, nonblocking, connected })),
            Err(errno) => error(errno),
        }
    }
}

fn error(errno: u32) -> PipeRequest {
    PipeRequest::Reply([errno, 0, 0, 0])
}
