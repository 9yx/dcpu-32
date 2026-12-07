//! Bounded message queues owned by packet-oriented local sockets.
use super::{LocalSocket, OpenFiles, RightSet};
use crate::{
    poll::{POLLERR, POLLHUP, POLLOUT, READ_EVENTS},
    socket::{SocketKind, UnixAddress, DATAGRAM_MAX, SHUT_RD, SHUT_WR},
    EAGAIN, ECONNREFUSED, ECONNRESET, EDESTADDRREQ, EINVAL, EMSGSIZE, ENFILE, ENOTCONN, EPERM, EPIPE, EPROTOTYPE,
};

const PACKETS: usize = u16::BITS as usize;
const INBOX_LIMIT: usize = 8;
pub(super) const INBOX_BYTES: usize = INBOX_LIMIT * DATAGRAM_MAX;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct PacketSocketId {
    slot: usize,
    generation: u64,
}

#[derive(Clone, Copy)]
pub(super) struct PacketSocket {
    id: PacketSocketId,
    peer: Option<PacketSocketId>,
    inbox: [u8; INBOX_LIMIT],
    count: usize,
    read_closed: bool,
    write_closed: bool,
}

impl PacketSocket {
    fn new(id: PacketSocketId) -> Self {
        Self { id, peer: None, inbox: [0; INBOX_LIMIT], count: 0, read_closed: false, write_closed: false }
    }

    fn allows_sender(&self, sender: PacketSocketId) -> bool {
        self.peer.is_none_or(|peer| peer == sender)
    }

    pub(super) fn is_connected(&self) -> bool {
        self.peer.is_some()
    }

    fn link(&mut self, peer: &mut Self) {
        self.peer = Some(peer.id);
        peer.peer = Some(self.id);
    }

    pub(super) fn take_inbox(&mut self) -> ([u8; INBOX_LIMIT], usize) {
        (self.inbox, core::mem::take(&mut self.count))
    }
}

struct Packet {
    source: Option<UnixAddress>,
    rights: Option<RightSet>,
    len: usize,
    groups: u32,
    bytes: [u8; DATAGRAM_MAX],
}

impl Packet {
    const EMPTY: Self = Self { source: None, rights: None, len: 0, groups: 0, bytes: [0; DATAGRAM_MAX] };
}

#[derive(Clone, Copy)]
pub(crate) struct PacketRecord<'a> {
    pub(crate) source: Option<UnixAddress>,
    pub(crate) netlink: Option<crate::netlink::Address>,
    pub(crate) bytes: &'a [u8],
    pub(crate) rights: Option<&'a RightSet>,
}

pub(super) struct PacketSockets {
    last_generation: u64,
    used: u16,
    packets: [Packet; PACKETS],
}

impl PacketSockets {
    pub(super) const fn new() -> Self {
        Self { last_generation: 0, used: 0, packets: [const { Packet::EMPTY }; PACKETS] }
    }

    pub(super) fn can_create_socket(&self) -> bool {
        self.last_generation < u64::MAX
    }

    pub(super) fn socket(&mut self, slot: usize, kind: SocketKind, nonblocking: bool) -> Result<LocalSocket, u32> {
        let generation = self.last_generation.checked_add(1).ok_or(ENFILE)?;
        self.last_generation = generation;
        let mut socket = LocalSocket::new(nonblocking, None);
        socket.kind = kind;
        socket.packet = Some(PacketSocket::new(PacketSocketId { slot, generation }));
        Ok(socket)
    }

    fn remove(&mut self, slot: u8) -> Option<RightSet> {
        self.used &= !(1 << slot);
        self.packets[slot as usize].rights.take()
    }

    pub(super) fn all_rights(&self) -> impl Iterator<Item = &RightSet> {
        self.packets.iter().filter_map(|packet| packet.rights.as_ref())
    }

    pub(super) fn inbox_rights<'a>(&'a self, endpoint: &'a PacketSocket) -> impl Iterator<Item = &'a RightSet> {
        endpoint.inbox[..endpoint.count].iter().filter_map(|&slot| self.packets[slot as usize].rights.as_ref())
    }
}

impl OpenFiles {
    pub(super) fn packet_pair(&mut self, first: usize, second: usize, kind: SocketKind, nonblocking: bool)
        -> Result<(LocalSocket, LocalSocket), u32> {
        let mut a = self.packets.socket(first, kind, nonblocking)?;
        let mut b = self.packets.socket(second, kind, nonblocking)?;
        a.packet.as_mut().unwrap().link(b.packet.as_mut().unwrap());
        Ok((a, b))
    }

    pub(super) fn connect_packet(&mut self, client: usize, accepted: usize) -> Result<LocalSocket, u32> {
        let mut server = self.packets.socket(accepted, SocketKind::SeqPacket, false)?;
        self.socket(client).packet.as_mut().unwrap().link(server.packet.as_mut().unwrap());
        Ok(server)
    }

    pub(crate) fn packet_id(&self, socket: usize) -> Option<PacketSocketId> {
        self.sockets.get(socket)?.as_ref()?.packet.as_ref().map(|endpoint| endpoint.id)
    }

    fn packet(&self, id: PacketSocketId) -> Option<&PacketSocket> {
        self.sockets[id.slot].as_ref()?.packet.as_ref().filter(|endpoint| endpoint.id == id)
    }

    pub(crate) fn datagram_target(&self, inode: (u32, u64)) -> Result<PacketSocketId, u32> {
        let index = self.bound_socket_index(inode).ok_or(ECONNREFUSED)?;
        let socket = self.sockets[index].as_ref().unwrap();
        if socket.kind != SocketKind::Datagram {
            return Err(EPROTOTYPE);
        }
        Ok(socket.packet.unwrap().id)
    }

    pub(crate) fn connect_datagram(&mut self, socket: usize, peer: Option<PacketSocketId>) -> Result<(), u32> {
        let endpoint = self.socket(socket);
        if endpoint.kind != SocketKind::Datagram {
            return Err(if endpoint.kind == SocketKind::SeqPacket { EINVAL } else { EPROTOTYPE });
        }
        let sender = endpoint.packet.unwrap().id;
        let mut name = UnixAddress::UNNAMED;
        if let Some(peer) = peer {
            let receiver = self.packet(peer).ok_or(ECONNREFUSED)?;
            if !receiver.allows_sender(sender) {
                return Err(EPERM);
            }
            name = self.sockets[peer.slot].as_ref().unwrap().address();
        }
        let endpoint = self.sockets[socket].as_mut().unwrap();
        endpoint.peer = name;
        let packet = endpoint.packet.as_mut().unwrap();
        if core::mem::replace(&mut packet.peer, peer).is_some_and(|previous| Some(previous) != peer) {
            self.discard_packet_inbox(socket);
        }
        Ok(())
    }

    pub(crate) fn packet_peer(&self, socket: usize) -> Result<PacketSocketId, u32> {
        let socket = self.sockets[socket].as_ref().unwrap();
        socket.packet.unwrap().peer.ok_or(if socket.kind == SocketKind::SeqPacket { ENOTCONN } else { EDESTADDRREQ })
    }

    pub(crate) fn packet_peer_name(&self, socket: usize) -> Result<UnixAddress, u32> {
        let peer = self.packet_peer(socket).map_err(|_| ENOTCONN)?;
        Ok(if self.packet(peer).is_some() {
            self.sockets[peer.slot].as_ref().unwrap().address()
        } else {
            self.sockets[socket].as_ref().unwrap().peer
        })
    }

    pub(crate) fn shutdown_packet(&mut self, socket: usize, how: i32) {
        let packet = self.sockets[socket].as_mut().unwrap().packet.as_mut().unwrap();
        if how != SHUT_WR {
            packet.read_closed = true;
        }
        if how != SHUT_RD {
            packet.write_closed = true;
        }
    }

    pub(super) fn notify_packet_close(&mut self, kind: SocketKind, endpoint: PacketSocket, unaccepted: bool) {
        if kind == SocketKind::SeqPacket && (unaccepted || endpoint.count != 0) {
            if let Some(peer) = endpoint.peer.filter(|&peer| {
                self.packet(peer).is_some_and(|peer| peer.peer == Some(endpoint.id))
            }) {
                self.socket(peer.slot).connect_error = Some((ECONNRESET, true));
            }
        }
    }

    pub(crate) fn can_reply_netlink(&self, receiver: PacketSocketId) -> Result<(), u32> {
        let socket = self.packet(receiver).ok_or(ENOTCONN)?;
        if socket.read_closed || socket.write_closed { return Err(EPIPE); }
        if socket.count == INBOX_LIMIT || self.packets.used == u16::MAX { return Err(EAGAIN); }
        Ok(())
    }

    pub(crate) fn packet_send_ready(&self, sender: PacketSocketId, target: PacketSocketId, nonblocking: bool) -> bool {
        if nonblocking {
            return true;
        }
        let (Some(source), Some(receiver)) = (self.packet(sender), self.packet(target)) else {
            return true;
        };
        let local = self.sockets[sender.slot].as_ref().unwrap();
        source.write_closed || receiver.read_closed || !receiver.allows_sender(sender)
            || (local.kind == SocketKind::SeqPacket && local.has_error())
            || self.sockets[target.slot].as_ref().unwrap().bpf_filter.is_some()
            || self.packet_space(receiver)
    }

    fn packet_space(&self, receiver: &PacketSocket) -> bool {
        receiver.count < INBOX_LIMIT && self.packets.used != u16::MAX
    }

    pub(crate) fn send_packet(
        &mut self, sender: PacketSocketId, target: PacketSocketId, bytes: &[u8], nonblocking: bool, connected: bool,
        rights: Option<&RightSet>,
    ) -> Option<Result<usize, u32>> {
        if bytes.len() > DATAGRAM_MAX {
            return Some(Err(EMSGSIZE));
        }
        let Some(source) = self.packet(sender).copied() else { return Some(Err(ENOTCONN)); };
        let endpoint = self.socket(sender.slot);
        let sequenced = endpoint.kind == SocketKind::SeqPacket;
        if sequenced {
            let errno = endpoint.take_error();
            if errno != 0 {
                return Some(Err(errno));
            }
        }
        if source.write_closed {
            return Some(Err(EPIPE));
        }
        let Some(receiver) = self.packet(target) else {
            if sequenced {
                return Some(Err(EPIPE));
            }
            if connected {
                let source = self.sockets[sender.slot].as_mut().unwrap().packet.as_mut().unwrap();
                if source.peer == Some(target) {
                    source.peer = None;
                    self.discard_packet_inbox(sender.slot);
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
        let full = !self.packet_space(receiver);
        let mut accepted=bytes.len();
        if let Some(filter)=self.socket(target.slot).bpf_filter {
            let limit=self.linux_id(filter).and_then(|id|self.run_bpf(id,bytes,Default::default())).unwrap_or(0);
            if limit==0{return Some(Ok(bytes.len()));}
            accepted=accepted.min(limit as usize);
        }
        if full {
            return nonblocking.then_some(Err(EAGAIN));
        }
        let source = self.sockets[sender.slot].as_ref().unwrap().binding.map(|(_, address)| address);
        if let Some(rights) = rights {
            self.retain_queued_rights(rights);
        }
        self.enqueue_packet(target, &bytes[..accepted], source, rights.copied(), 0);
        Some(Ok(bytes.len()))
    }

    fn enqueue_packet(
        &mut self, target: PacketSocketId, bytes: &[u8], source: Option<UnixAddress>,
        rights: Option<RightSet>, groups: u32,
    ) {
        let slot = self.packets.used.trailing_ones() as usize;
        let packet = &mut self.packets.packets[slot];
        packet.source = source;
        packet.rights = rights;
        packet.len = bytes.len();
        packet.groups = groups;
        packet.bytes[..packet.len].copy_from_slice(bytes);
        self.packets.used |= 1 << slot;
        let receiver = self.sockets[target.slot].as_mut().unwrap().packet.as_mut().unwrap();
        receiver.inbox[receiver.count] = slot as u8;
        receiver.count += 1;
    }

    pub(crate) fn notify_route(
        &mut self, namespace: usize, group: u32, bytes: &[u8], reserved: Option<PacketSocketId>,
    ) {
        for index in 0..self.sockets.len() {
            let Some(socket) = self.sockets[index].as_ref() else { continue; };
            if socket.netlink.is_none() || socket.network_group != namespace || socket.netlink_groups & group == 0 {
                continue;
            }
            let Some(packet) = socket.packet else { continue; };
            if packet.read_closed { continue; }
            let reserved_inbox = usize::from(reserved == Some(packet.id));
            let reserved_pool = usize::from(reserved.is_some());
            if bytes.len() > DATAGRAM_MAX || packet.count + reserved_inbox >= INBOX_LIMIT
                || self.packets.used.count_ones() as usize + reserved_pool >= PACKETS
            {
                self.socket(index).connect_error = Some((crate::ENOBUFS, true));
                continue;
            }
            self.enqueue_packet(packet.id, bytes, None, None, group);
        }
    }

    pub(crate) fn packet_receive_ready(&self, socket: PacketSocketId, nonblocking: bool) -> bool {
        let Some(endpoint) = self.packet(socket) else { return true; };
        let local = self.sockets[socket.slot].as_ref().unwrap();
        nonblocking || endpoint.count != 0 || endpoint.read_closed
            || (local.kind == SocketKind::SeqPacket
                && (local.has_error() || endpoint.peer.is_none() || self.packet_read_closed(endpoint)))
    }

    pub(crate) fn peek_packet(&mut self, socket: PacketSocketId, nonblocking: bool)
        -> Option<Result<Option<PacketRecord<'_>>, u32>> {
        let Some(endpoint) = self.packet(socket).copied() else { return Some(Err(ENOTCONN)); };
        let local = self.socket(socket.slot);
        let sequenced = local.kind == SocketKind::SeqPacket;
        if local.netlink.is_some() {
            let errno = local.take_error();
            if errno != 0 { return Some(Err(errno)); }
        }
        if sequenced {
            let errno = local.take_error();
            if errno != 0 {
                return Some(Err(errno));
            }
            if endpoint.peer.is_none() {
                return Some(Err(ENOTCONN));
            }
        }
        if endpoint.count != 0 {
            let packet = &self.packets.packets[endpoint.inbox[0] as usize];
            return Some(Ok(Some(PacketRecord {
                netlink: self.sockets[socket.slot].as_ref().and_then(|s| s.netlink)
                    .map(|_| crate::netlink::Address { port: 0, groups: packet.groups }),
                source: packet.source, bytes: &packet.bytes[..packet.len], rights: packet.rights.as_ref(),
            })));
        }
        if sequenced && self.packet_read_closed(&endpoint) {
            return Some(Ok(None));
        }
        if nonblocking {
            return Some(Err(EAGAIN));
        }
        endpoint.read_closed.then_some(Ok(None))
    }

    fn packet_read_closed(&self, endpoint: &PacketSocket) -> bool {
        endpoint.read_closed || endpoint.peer.and_then(|peer| self.packet(peer)).is_none_or(|peer| peer.write_closed)
    }

    pub(crate) fn consume_packet(&mut self, socket: PacketSocketId) {
        let endpoint = self.sockets[socket.slot].as_mut().unwrap().packet.as_mut().unwrap();
        let slot = endpoint.inbox[0];
        endpoint.inbox.copy_within(1..endpoint.count, 0);
        endpoint.count -= 1;
        self.release_packet_record(slot);
    }

    pub(super) fn discard_packet_inbox(&mut self, socket: usize) {
        if let Some(endpoint) = self.sockets[socket].as_mut() {
            let kind = endpoint.kind;
            let Some(packet) = endpoint.packet.as_mut() else { return; };
            let state = *packet;
            let inbox = packet.take_inbox();
            self.notify_packet_close(kind, state, false);
            self.release_packet_records(inbox);
        }
    }

    pub(super) fn release_packet_records(&mut self, (slots, count): ([u8; INBOX_LIMIT], usize)) {
        for &slot in &slots[..count] {
            self.release_packet_record(slot);
        }
    }

    fn release_packet_record(&mut self, slot: u8) {
        if let Some(rights) = self.packets.remove(slot) {
            self.release_queued_rights(&rights);
        }
    }

    pub(crate) fn packet_events(&self, socket: PacketSocketId) -> i16 {
        let endpoint = self.packet(socket).unwrap();
        let local = self.sockets[socket.slot].as_ref().unwrap();
        let peer = endpoint.peer.and_then(|peer| self.packet(peer));
        let mut events = match peer {
            Some(receiver) if !receiver.read_closed && !endpoint.write_closed
                && (receiver.count == INBOX_LIMIT || self.packets.used == u16::MAX) => 0,
            _ => POLLOUT,
        };
        let sequenced = local.kind == SocketKind::SeqPacket;
        let read_closed = endpoint.read_closed || (sequenced && endpoint.is_connected() && self.packet_read_closed(endpoint));
        if read_closed {
            events |= crate::poll::POLLRDHUP;
        }
        if endpoint.count != 0 || read_closed {
            events |= READ_EVENTS;
        }
        if sequenced && (peer.is_none() || (read_closed && (endpoint.write_closed || peer.is_some_and(|peer| peer.read_closed)))) {
            events |= POLLHUP;
        }
        if local.has_error() {
            events |= POLLERR;
        }
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::descriptors::Descriptors;

    #[test]
    fn a_deferred_datagram_does_not_target_a_recycled_socket_slot() {
        let mut files = OpenFiles::new();
        let mut descriptors = Descriptors::new();
        let (a, b) = descriptors.socket_pair(SocketKind::Datagram, 0, &mut files).unwrap();
        let sender = files.packet_id(descriptors.socket_index(a).unwrap()).unwrap();
        let target = files.packet_peer(descriptors.socket_index(a).unwrap()).unwrap();
        assert!(!files.packet_receive_ready(target, false));
        for _ in 0..INBOX_LIMIT {
            assert!(files.packet_send_ready(sender, target, false));
            assert_eq!(files.send_packet(sender, target, b"queued", false, true, None), Some(Ok(6)));
        }
        assert!(files.packet_receive_ready(target, false));
        assert!(!files.packet_send_ready(sender, target, false));
        assert!(files.packet_send_ready(sender, target, true));
        assert_eq!(files.send_packet(sender, target, b"waiting", false, true, None), None);
        descriptors.close(b, &mut files).unwrap();
        let replacement = descriptors.socket(SocketKind::Datagram, 0, &mut files).unwrap();
        let replacement = files.packet_id(descriptors.socket_index(replacement).unwrap()).unwrap();
        assert_eq!(replacement.slot, target.slot);
        assert_ne!(replacement.generation, target.generation);
        assert!(files.packet_send_ready(sender, target, false));
        assert_eq!(files.send_packet(sender, target, b"waiting", false, true, None), Some(Err(ECONNREFUSED)));
        assert!(matches!(files.peek_packet(replacement, true), Some(Err(EAGAIN))));
    }
}
