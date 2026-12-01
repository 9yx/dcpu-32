//! Bounded message queues owned by local datagram socket descriptions.
use super::{LocalSocket, OpenFiles, RightSet};
use crate::{
    poll::{POLLOUT, READ_EVENTS},
    socket::{UnixAddress, DATAGRAM_MAX, SHUT_RD, SHUT_WR},
    EAGAIN, ECONNREFUSED, EDESTADDRREQ, EMSGSIZE, ENFILE, ENOTCONN, EPERM, EPIPE, EPROTOTYPE,
};

const PACKETS: usize = u16::BITS as usize;
const INBOX_LIMIT: usize = 8;
pub(super) const INBOX_BYTES: usize = INBOX_LIMIT * DATAGRAM_MAX;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct DatagramId {
    slot: usize,
    generation: u64,
}

#[derive(Clone, Copy)]
pub(super) struct Datagram {
    id: DatagramId,
    peer: Option<DatagramId>,
    inbox: [u8; INBOX_LIMIT],
    count: usize,
    read_closed: bool,
    write_closed: bool,
}

impl Datagram {
    fn new(id: DatagramId) -> Self {
        Self { id, peer: None, inbox: [0; INBOX_LIMIT], count: 0, read_closed: false, write_closed: false }
    }

    fn allows_sender(&self, sender: DatagramId) -> bool {
        self.peer.is_none_or(|peer| peer == sender)
    }

    pub(super) fn take_inbox(&mut self) -> ([u8; INBOX_LIMIT], usize) {
        (self.inbox, core::mem::take(&mut self.count))
    }
}

struct Packet {
    source: Option<UnixAddress>,
    rights: Option<RightSet>,
    len: usize,
    bytes: [u8; DATAGRAM_MAX],
}

impl Packet {
    const EMPTY: Self = Self { source: None, rights: None, len: 0, bytes: [0; DATAGRAM_MAX] };
}

#[derive(Clone, Copy)]
pub(crate) struct DatagramRecord<'a> {
    pub(crate) source: Option<UnixAddress>,
    pub(crate) bytes: &'a [u8],
    pub(crate) rights: Option<&'a RightSet>,
}

pub(super) struct Datagrams {
    last_generation: u64,
    used: u16,
    packets: [Packet; PACKETS],
}

impl Datagrams {
    pub(super) const fn new() -> Self {
        Self { last_generation: 0, used: 0, packets: [const { Packet::EMPTY }; PACKETS] }
    }

    pub(super) fn socket(&mut self, slot: usize, nonblocking: bool) -> Result<LocalSocket, u32> {
        let generation = self.last_generation.checked_add(1).ok_or(ENFILE)?;
        self.last_generation = generation;
        let mut socket = LocalSocket::new(nonblocking, None);
        socket.datagram = Some(Datagram::new(DatagramId { slot, generation }));
        Ok(socket)
    }

    fn remove(&mut self, slot: u8) -> Option<RightSet> {
        self.used &= !(1 << slot);
        self.packets[slot as usize].rights.take()
    }

    pub(super) fn all_rights(&self) -> impl Iterator<Item = &RightSet> {
        self.packets.iter().filter_map(|packet| packet.rights.as_ref())
    }

    pub(super) fn inbox_rights<'a>(&'a self, datagram: &'a Datagram) -> impl Iterator<Item = &'a RightSet> {
        datagram.inbox[..datagram.count].iter().filter_map(|&slot| self.packets[slot as usize].rights.as_ref())
    }
}

impl OpenFiles {
    pub(super) fn datagram_pair(&mut self, first: usize, second: usize, nonblocking: bool)
        -> Result<(LocalSocket, LocalSocket), u32> {
        let mut a = self.datagrams.socket(first, nonblocking)?;
        let mut b = self.datagrams.socket(second, nonblocking)?;
        let (a_state, b_state) = (a.datagram.as_mut().unwrap(), b.datagram.as_mut().unwrap());
        a_state.peer = Some(b_state.id);
        b_state.peer = Some(a_state.id);
        Ok((a, b))
    }

    pub(crate) fn datagram_id(&self, socket: usize) -> Option<DatagramId> {
        self.sockets.get(socket)?.as_ref()?.datagram.as_ref().map(|datagram| datagram.id)
    }

    fn datagram(&self, id: DatagramId) -> Option<&Datagram> {
        self.sockets[id.slot].as_ref()?.datagram.as_ref().filter(|datagram| datagram.id == id)
    }

    pub(crate) fn datagram_target(&self, inode: u64) -> Result<DatagramId, u32> {
        let socket = self.sockets.iter().flatten().find(|socket| {
            socket.binding.is_some_and(|(bound, _)| bound == inode)
        }).ok_or(ECONNREFUSED)?;
        socket.datagram.map(|datagram| datagram.id).ok_or(EPROTOTYPE)
    }

    pub(crate) fn connect_datagram(&mut self, socket: usize, peer: Option<DatagramId>) -> Result<(), u32> {
        let sender = self.datagram_id(socket).ok_or(EPROTOTYPE)?;
        let mut name = UnixAddress::UNNAMED;
        if let Some(peer) = peer {
            let receiver = self.datagram(peer).ok_or(ECONNREFUSED)?;
            if !receiver.allows_sender(sender) {
                return Err(EPERM);
            }
            name = self.sockets[peer.slot].as_ref().unwrap().address();
        }
        let endpoint = self.sockets[socket].as_mut().unwrap();
        endpoint.peer = name;
        let datagram = endpoint.datagram.as_mut().unwrap();
        if core::mem::replace(&mut datagram.peer, peer).is_some_and(|previous| Some(previous) != peer) {
            self.discard_datagram_inbox(socket);
        }
        Ok(())
    }

    pub(crate) fn datagram_peer(&self, socket: usize) -> Result<DatagramId, u32> {
        self.sockets[socket].as_ref().unwrap().datagram.as_ref().unwrap().peer.ok_or(EDESTADDRREQ)
    }

    pub(crate) fn datagram_peer_name(&self, socket: usize) -> Result<UnixAddress, u32> {
        let peer = self.datagram_peer(socket).map_err(|_| ENOTCONN)?;
        Ok(if self.datagram(peer).is_some() {
            self.sockets[peer.slot].as_ref().unwrap().address()
        } else {
            self.sockets[socket].as_ref().unwrap().peer
        })
    }

    pub(crate) fn shutdown_datagram(&mut self, socket: usize, how: i32) {
        let datagram = self.sockets[socket].as_mut().unwrap().datagram.as_mut().unwrap();
        if how != SHUT_WR {
            datagram.read_closed = true;
        }
        if how != SHUT_RD {
            datagram.write_closed = true;
        }
    }

    pub(crate) fn send_datagram(
        &mut self, sender: DatagramId, target: DatagramId, bytes: &[u8], nonblocking: bool, connected: bool,
        rights: Option<&RightSet>,
    ) -> Option<Result<usize, u32>> {
        if bytes.len() > DATAGRAM_MAX {
            return Some(Err(EMSGSIZE));
        }
        let Some(source) = self.datagram(sender) else { return Some(Err(ENOTCONN)); };
        if source.write_closed {
            return Some(Err(EPIPE));
        }
        let Some(receiver) = self.datagram(target) else {
            if connected {
                let source = self.sockets[sender.slot].as_mut().unwrap().datagram.as_mut().unwrap();
                if source.peer == Some(target) {
                    source.peer = None;
                    self.discard_datagram_inbox(sender.slot);
                }
            }
            return Some(Err(ECONNREFUSED));
        };
        if !receiver.allows_sender(sender) {
            return Some(Err(EPERM));
        }
        if receiver.read_closed {
            return Some(Err(EPIPE));
        }
        if receiver.count == INBOX_LIMIT || self.datagrams.used == u16::MAX {
            return nonblocking.then_some(Err(EAGAIN));
        }
        let source = self.sockets[sender.slot].as_ref().unwrap().binding.map(|(_, address)| address);
        if let Some(rights) = rights {
            self.retain_queued_rights(rights);
        }
        let slot = self.datagrams.used.trailing_ones() as usize;
        let packet = &mut self.datagrams.packets[slot];
        packet.source = source;
        packet.rights = rights.copied();
        packet.len = bytes.len();
        packet.bytes[..packet.len].copy_from_slice(bytes);
        self.datagrams.used |= 1 << slot;
        let receiver = self.sockets[target.slot].as_mut().unwrap().datagram.as_mut().unwrap();
        receiver.inbox[receiver.count] = slot as u8;
        receiver.count += 1;
        Some(Ok(packet.len))
    }

    pub(crate) fn peek_datagram(&self, socket: DatagramId, nonblocking: bool)
        -> Option<Result<Option<DatagramRecord<'_>>, u32>> {
        let Some(endpoint) = self.datagram(socket) else { return Some(Err(ENOTCONN)); };
        if endpoint.count != 0 {
            let packet = &self.datagrams.packets[endpoint.inbox[0] as usize];
            return Some(Ok(Some(DatagramRecord {
                source: packet.source, bytes: &packet.bytes[..packet.len], rights: packet.rights.as_ref(),
            })));
        }
        if nonblocking {
            return Some(Err(EAGAIN));
        }
        endpoint.read_closed.then_some(Ok(None))
    }

    pub(crate) fn consume_datagram(&mut self, socket: DatagramId) {
        let endpoint = self.sockets[socket.slot].as_mut().unwrap().datagram.as_mut().unwrap();
        let slot = endpoint.inbox[0];
        endpoint.inbox.copy_within(1..endpoint.count, 0);
        endpoint.count -= 1;
        self.release_datagram_record(slot);
    }

    pub(super) fn discard_datagram_inbox(&mut self, socket: usize) {
        if let Some(datagram) = self.sockets[socket].as_mut().and_then(|socket| socket.datagram.as_mut()) {
            let inbox = datagram.take_inbox();
            self.release_datagram_records(inbox);
        }
    }

    pub(super) fn release_datagram_records(&mut self, (slots, count): ([u8; INBOX_LIMIT], usize)) {
        for &slot in &slots[..count] {
            self.release_datagram_record(slot);
        }
    }

    fn release_datagram_record(&mut self, slot: u8) {
        if let Some(rights) = self.datagrams.remove(slot) {
            self.release_queued_rights(&rights);
        }
    }

    pub(crate) fn datagram_events(&self, socket: DatagramId) -> i16 {
        let endpoint = self.datagram(socket).unwrap();
        let readable = if endpoint.count != 0 || endpoint.read_closed { READ_EVENTS } else { 0 };
        let writable = match endpoint.peer {
            Some(peer) => match self.datagram(peer) {
                Some(receiver) if receiver.read_closed || endpoint.write_closed => POLLOUT,
                Some(receiver) if receiver.count == INBOX_LIMIT || self.datagrams.used == u16::MAX => 0,
                Some(_) => POLLOUT,
                None => POLLOUT,
            },
            None => POLLOUT,
        };
        readable | writable
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{descriptors::Descriptors, socket::SocketKind};

    #[test]
    fn a_deferred_datagram_does_not_target_a_recycled_socket_slot() {
        let mut files = OpenFiles::new();
        let mut descriptors = Descriptors::new();
        let (a, b) = descriptors.socket_pair(SocketKind::Datagram, 0, &mut files).unwrap();
        let sender = files.datagram_id(descriptors.socket_index(a).unwrap()).unwrap();
        let target = files.datagram_peer(descriptors.socket_index(a).unwrap()).unwrap();
        for _ in 0..INBOX_LIMIT {
            assert_eq!(files.send_datagram(sender, target, b"queued", false, true, None), Some(Ok(6)));
        }
        assert_eq!(files.send_datagram(sender, target, b"waiting", false, true, None), None);
        descriptors.close(b, &mut files).unwrap();
        let replacement = descriptors.socket(SocketKind::Datagram, 0, &mut files).unwrap();
        let replacement = files.datagram_id(descriptors.socket_index(replacement).unwrap()).unwrap();
        assert_eq!(replacement.slot, target.slot);
        assert_ne!(replacement.generation, target.generation);
        assert_eq!(files.send_datagram(sender, target, b"waiting", false, true, None), Some(Err(ECONNREFUSED)));
        assert!(matches!(files.peek_datagram(replacement, true), Some(Err(EAGAIN))));
    }
}
