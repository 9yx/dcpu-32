//! Packet-oriented socket requests through the same buffer and wait ports as streams.
use super::{read_reply, rights_fd_flags, PipeIo, PipeRequest, PipeState, ReceiveControl, ENOSYS};
use crate::{
    descriptors::{Descriptors, OpenFile, OpenFiles, PacketSocketId, RightSet},
    protocol::*,
    socket::{SocketKind, DATAGRAM_MAX, DATAGRAM_PREFIX, MSG_CTRUNC, MSG_EOR, MSG_NOSIGNAL, MSG_PEEK, MSG_TRUNC, SCM_MAX_FD},
    EAGAIN, EINVAL, EMSGSIZE, EOPNOTSUPP, EPIPE,
};
use dcpu32_os_abi::IO_BUFFER_MAX;

#[derive(Clone, Copy)]
enum ReceiveOutput {
    Inline,
    Buffer,
    Vector { control: ReceiveControl, address: bool },
}

#[derive(Clone, Copy)]
pub(in super::super) struct PacketRead {
    socket: PacketSocketId,
    capacity: usize,
    output: ReceiveOutput,
    nonblocking: bool,
    peek: bool,
    full_length: bool,
    sequenced: bool,
}

impl PacketRead {
    pub(super) fn ready(self, files: &OpenFiles) -> bool {
        files.packet_receive_ready(self.socket, self.nonblocking)
    }

    pub(super) fn try_receive(
        self, descriptors: &mut Descriptors, files: &mut OpenFiles, scratch: &mut [u8],
        mut copy: impl FnMut(&[u8]) -> Result<(), u32>,
    ) -> Option<Message> {
        let record = match files.peek_packet(self.socket, self.nonblocking)? {
            Ok(record) => record,
            Err(errno) => return Some([errno, 0, 0, 0]),
        };
        let queued = record.is_some();
        let data = record.map_or(&[][..], |packet| packet.bytes);
        let count = self.capacity.min(data.len());
        let result = if self.full_length { data.len() } else { count } as u32;
        let status = SOCKET_RECORD | if count < data.len() {
            MSG_TRUNC as u32
        } else if queued && self.sequenced {
            MSG_EOR as u32
        } else {
            0
        };
        let reply = match self.output {
            ReceiveOutput::Inline => {
                let mut bytes = [0; INLINE];
                bytes[..count].copy_from_slice(&data[..count]);
                read_reply(result, bytes)
            }
            mode => {
                let (name_len, control) = match mode {
                    ReceiveOutput::Vector { control, address } => (if address { DATAGRAM_PREFIX } else { 0 }, control),
                    _ => (0, ReceiveControl { capacity: 0, fd_flags: 0 }),
                };
                let prefix = name_len + control.capacity * 4;
                let Some(buffer) = scratch.get_mut(..prefix + count) else {
                    return Some([ENOSYS, 0, 0, 0]);
                };
                buffer[..prefix].fill(0);
                if name_len != 0 {
                    if record.is_some_and(|packet| packet.netlink) {
                        let address = crate::netlink::Address::KERNEL.bytes();
                        buffer[0] = address.len() as u8;
                        buffer[1..1+address.len()].copy_from_slice(&address);
                    } else if let Some(address) = record.and_then(|packet| packet.source) {
                        let address = address.bytes();
                        buffer[0] = address.len() as u8;
                        buffer[1..1 + address.len()].copy_from_slice(address);
                    }
                }
                let rights = record.and_then(|packet| packet.rights);
                let offered = rights.map_or(0, RightSet::len);
                let mut slots = [0; SCM_MAX_FD];
                let placed = descriptors.receive_slots(&mut slots[..control.capacity.min(offered)]);
                for (bytes, fd) in buffer[name_len..prefix].chunks_exact_mut(4).zip(&slots[..placed]) {
                    bytes.copy_from_slice(&fd.to_le_bytes());
                }
                buffer[prefix..].copy_from_slice(&data[..count]);
                let copied = if buffer.len() > IO_BUFFER_MAX {
                    // The client keeps tentative metadata private until the reply succeeds.
                    let (metadata, payload) = buffer.split_at(prefix);
                    copy(metadata).and_then(|()| copy(payload))
                } else if buffer.is_empty() {
                    Ok(())
                } else {
                    copy(buffer)
                };
                match copied {
                    Ok(()) => (),
                    Err(EAGAIN) => return None,
                    Err(errno) => return Some([errno, 0, 0, 0]),
                }
                if let Some(rights) = rights.filter(|_| placed != 0).copied() {
                    descriptors.install_rights(files, rights, &slots[..placed], control.fd_flags);
                }
                let status = status | if placed < offered { MSG_CTRUNC as u32 } else { 0 };
                let marker = if matches!(mode, ReceiveOutput::Buffer) { READ_PIPE } else { 0 };
                [0, result | marker, placed as u32, status]
            }
        };
        if queued && !self.peek {
            files.consume_packet(self.socket);
        }
        Some(reply)
    }
}

#[derive(Clone, Copy)]
pub(in super::super) struct PacketWrite {
    sender: PacketSocketId,
    target: PacketSocketId,
    count: usize,
    nonblocking: bool,
    connected: bool,
}

impl PacketWrite {
    pub(super) fn ready(self, files: &OpenFiles) -> bool {
        files.packet_send_ready(self.sender, self.target, self.nonblocking)
    }

    pub(super) fn try_send(self, files: &mut OpenFiles, scratch: &[u8], rights: Option<&RightSet>) -> Option<Message> {
        let offset = if self.connected { rights.map_or(0, |rights| rights.len() * 4) } else { 0 };
        let payload = &scratch[offset..offset + self.count];
        Some(match files.send_packet(self.sender, self.target, payload, self.nonblocking, self.connected, rights)? {
            Ok(count) => [0, count as u32, 0, 0],
            Err(EPIPE) => [EPIPE, 0, NO_SIGPIPE, 0],
            Err(errno) => [errno, 0, 0, 0],
        })
    }
}

impl PipeState {
    pub(super) fn prepare_packet(
        &mut self, request: Message, socket: PacketSocketId, index: usize, descriptors: &Descriptors, files: &mut OpenFiles,
        copy_input: impl FnOnce(&mut [u8]) -> Result<(), u32>,
    ) -> PipeRequest {
        let [header, _, lo, hi] = request;
        let op = header & 0xffff;
        let flags = ((header & !SOCKET_VECTOR) >> 16) as i32;
        let vector = header & SOCKET_VECTOR != 0;
        let nonblocking = files.is_nonblocking(OpenFile::Socket(index));
        let sequenced = files.socket(index).kind == SocketKind::SeqPacket;
        let (count, output) = match op {
            READ if flags as usize <= INLINE => (flags as usize, ReceiveOutput::Inline),
            READ_BUFFER if header == op => (hi as usize, ReceiveOutput::Buffer),
            READ_VECTOR if header == op => (hi as usize, ReceiveOutput::Vector {
                control: ReceiveControl { capacity: 0, fd_flags: 0 }, address: false,
            }),
            SOCKET_RECV | SOCKET_RECVFROM => {
                let allowed = MSG_PEEK | SOCKET_DONTWAIT | SOCKET_RECV_FULL_LENGTH;
                let allowed = if vector {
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
                let address = op == SOCKET_RECVFROM;
                let prefix = control * 4 + if address { DATAGRAM_PREFIX } else { 0 };
                let output = if vector {
                    ReceiveOutput::Vector { control: ReceiveControl { capacity: control, fd_flags: rights_fd_flags(flags) }, address }
                } else {
                    ReceiveOutput::Buffer
                };
                let Some(capacity) = (hi as usize).checked_sub(prefix) else { return error(EINVAL); };
                return PipeRequest::Io(PipeIo::PacketRead(PacketRead {
                    socket, capacity, output, nonblocking: nonblocking || flags & SOCKET_DONTWAIT != 0,
                    peek: flags & MSG_PEEK != 0, full_length: flags & SOCKET_RECV_FULL_LENGTH != 0, sequenced,
                }));
            }
            WRITE if flags as usize <= INLINE => {
                let bytes = [lo.to_le_bytes(), hi.to_le_bytes()];
                self.write.bytes[..INLINE].copy_from_slice(bytes.as_flattened());
                return self.packet_write(socket, files.packet_peer(index), flags as usize, nonblocking, true);
            }
            WRITE_FILE_BUFFER | WRITE_VECTOR | SOCKET_SEND => {
                let allowed = MSG_NOSIGNAL | SOCKET_DONTWAIT | SOCKET_SEND_CAPPED | SOCKET_RIGHTS_MASK
                    | if sequenced { SOCKET_SEND_EOR } else { 0 };
                if op == SOCKET_SEND && flags & !allowed != 0 {
                    return error(EOPNOTSUPP);
                }
                let offered = if op == SOCKET_SEND { ((flags & SOCKET_RIGHTS_MASK) >> SOCKET_RIGHTS_SHIFT) as usize } else { 0 };
                if offered > SCM_MAX_FD || (offered != 0 && !vector) {
                    return error(EINVAL);
                }
                let prefix = offered * 4;
                let Some(count) = (hi as usize).checked_sub(prefix) else { return error(EINVAL); };
                if count > DATAGRAM_MAX || flags & SOCKET_SEND_CAPPED != 0 {
                    return error(EMSGSIZE);
                }
                if hi != 0 {
                    if let Err(errno) = copy_input(&mut self.write.bytes[..prefix + count]) {
                        return error(errno);
                    }
                }
                if offered != 0 {
                    match descriptors.resolve_rights(&self.write.bytes[..prefix]) {
                        Ok(rights) => self.rights = Some(rights),
                        Err(errno) => return error(errno),
                    }
                }
                return self.packet_write(socket, files.packet_peer(index), count,
                    nonblocking || flags & SOCKET_DONTWAIT != 0, true);
            }
            _ => return PipeRequest::Other,
        };
        if count == 0 {
            return PipeRequest::Reply([0; 4]);
        }
        PipeRequest::Io(PipeIo::PacketRead(PacketRead {
            socket, capacity: count, output, nonblocking, peek: false, full_length: false, sequenced,
        }))
    }

    pub(in super::super) fn prepare_sendto(
        &mut self, sender: PacketSocketId, target: PacketSocketId, size: usize, nonblocking: bool, connected: bool,
        rights: Option<RightSet>,
        copy_input: impl FnOnce(&mut [u8]) -> Result<(), u32>,
    ) -> PipeRequest {
        if size > DATAGRAM_MAX {
            return error(EMSGSIZE);
        }
        if size != 0 {
            let offset = if connected { rights.as_ref().map_or(0, |rights| rights.len() * 4) } else { 0 };
            if let Err(errno) = copy_input(&mut self.write.bytes[offset..offset + size]) {
                return error(errno);
            }
        }
        self.rights = rights;
        self.packet_write(sender, Ok(target), size, nonblocking, connected)
    }

    fn packet_write(
        &self, sender: PacketSocketId, target: Result<PacketSocketId, u32>, count: usize, nonblocking: bool, connected: bool,
    ) -> PipeRequest {
        match target {
            Ok(target) => PipeRequest::Io(PipeIo::PacketWrite(PacketWrite { sender, target, count, nonblocking, connected })),
            Err(errno) => error(errno),
        }
    }
}

fn error(errno: u32) -> PipeRequest {
    PipeRequest::Reply([errno, 0, 0, 0])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{socket::{SocketKind, UnixAddress, DATAGRAM_METADATA_MAX}, EBADF};

    #[test]
    fn a_failed_second_datagram_copy_leaves_rights_and_payload_queued() {
        const EFAULT: u32 = 14;
        let mut files = OpenFiles::new();
        let mut descriptors = Descriptors::new();
        let (sender, receiver) = descriptors.socket_pair(SocketKind::Datagram, 0, &mut files).unwrap();
        let (_, writer) = descriptors.pipe(0, &mut files).unwrap();
        let name = UnixAddress::new(b"/sender").unwrap();
        let sender_index = descriptors.socket_index(sender).unwrap();
        files.socket(sender_index).binding = Some(((4, 1), name));
        let mut state = PipeState::new();
        let mut fs = crate::filesystem::FileSystem::new(crate::archive::NoDisk);
        let mut scratch = [0; DATAGRAM_METADATA_MAX + DATAGRAM_MAX];
        let flags = SOCKET_VECTOR | (SCM_MAX_FD as u32) << (16 + SOCKET_RIGHTS_SHIFT);
        let send = [SOCKET_SEND | flags, sender, 0, IO_BUFFER_MAX as u32];
        let PipeRequest::Io(io) = state.prepare(send, &mut descriptors, &mut files, |input| {
            let (prefix, data) = input.split_at_mut(SCM_MAX_FD * 4);
            for bytes in prefix.chunks_exact_mut(4) {
                bytes.copy_from_slice(&writer.to_le_bytes());
            }
            data.fill(b'd');
            Ok(())
        }) else { panic!("expected a datagram send") };
        assert_eq!(state.submit(&mut descriptors, &mut files, &mut fs, io, &mut scratch, || unreachable!(), |_| unreachable!()),
            Some([0, DATAGRAM_MAX as u32, 0, 0]));
        descriptors.close(writer, &mut files).unwrap();

        let receive = [SOCKET_RECVFROM | flags, receiver, 0, scratch.len() as u32];
        let PipeRequest::Io(io) = state.prepare(receive, &mut descriptors, &mut files, |_| unreachable!())
            else { panic!("expected a datagram receive") };
        for errno in [EFAULT, EAGAIN] {
            let mut copies = 0;
            let reply = state.submit(&mut descriptors, &mut files, &mut fs, io, &mut scratch, || unreachable!(), |bytes| {
                copies += 1;
                if copies == 1 {
                    assert_eq!(bytes.len(), DATAGRAM_METADATA_MAX);
                    assert_eq!(&bytes[1..1 + name.bytes().len()], name.bytes());
                    Ok(())
                } else {
                    assert_eq!(bytes.len(), DATAGRAM_MAX);
                    Err(errno)
                }
            });
            assert_eq!(copies, 2);
            assert_eq!(reply, (errno == EFAULT).then_some([EFAULT, 0, 0, 0]));
            assert!(matches!(descriptors.get(writer), Err(EBADF)));
            assert_eq!(state.cancel(), errno == EAGAIN);
        }

        let mut copies = 0;
        assert_eq!(state.submit(&mut descriptors, &mut files, &mut fs, io, &mut scratch, || unreachable!(), |bytes| {
            copies += 1;
            if copies == 2 {
                assert!(bytes.iter().all(|&byte| byte == b'd'));
            }
            Ok(())
        }), Some([0, DATAGRAM_MAX as u32, (SCM_MAX_FD - writer as usize) as u32, SOCKET_RECORD | MSG_CTRUNC as u32]));
        assert_eq!(copies, 2);
        assert!(descriptors.get(writer).is_ok());
        let receiver = files.packet_id(descriptors.socket_index(receiver).unwrap()).unwrap();
        assert!(matches!(files.peek_packet(receiver, true), Some(Err(EAGAIN))));
    }
}
