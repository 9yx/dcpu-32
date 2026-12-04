//! Open file descriptions carried by the receive queues of local sockets.
use super::{Descriptors, OpenFile, OpenFiles, SOCKETS};
use crate::{pipe::{End, PIPES}, socket::SCM_MAX_FD};

const PACKETS: usize = u32::BITS as usize;
const _: () = assert!(SOCKETS <= u32::BITS as usize);

#[derive(Clone, Copy)]
pub(crate) struct RightSet {
    files: [OpenFile; SCM_MAX_FD],
    len: usize,
}

impl RightSet {
    pub(crate) const EMPTY: Self = Self {
        files: [OpenFile::Console(0, End::Read); SCM_MAX_FD], len: 0,
    };

    pub(crate) fn len(&self) -> usize {
        self.len
    }

    pub(crate) fn files(&self) -> &[OpenFile] {
        &self.files[..self.len]
    }

    fn sockets(&self) -> impl Iterator<Item = usize> + '_ {
        self.files().iter().filter_map(|file| match *file {
            OpenFile::Socket(index) => Some(index),
            _ => None,
        })
    }
}

struct Packet {
    queue: usize,
    first: usize,
    past: usize,
    rights: RightSet,
}

pub(super) struct Queues {
    packets: [Option<Packet>; PACKETS],
    live: u32,
    by_queue: [u32; PIPES],
    socket_references: usize,
    needs_collection: bool,
}

fn indices(mut mask: u32) -> impl Iterator<Item = usize> {
    core::iter::from_fn(move || {
        if mask == 0 {
            return None;
        }
        let index = mask.trailing_zeros() as usize;
        mask &= mask - 1;
        Some(index)
    })
}

impl Queues {
    pub(super) const fn new() -> Self {
        Self {
            packets: [const { None }; PACKETS], live: 0, by_queue: [0; PIPES],
            socket_references: 0, needs_collection: false,
        }
    }

    pub(super) fn socket_released(&mut self) {
        self.needs_collection |= self.socket_references != 0;
    }

    fn insert(&mut self, packet: Packet) {
        let index = self.live.trailing_ones() as usize;
        let bit = 1 << index;
        self.live |= bit;
        self.by_queue[packet.queue] |= bit;
        self.packets[index] = Some(packet);
    }

    fn take(&mut self, index: usize) -> Option<RightSet> {
        let packet = self.packets[index].take()?;
        self.by_queue[packet.queue] &= !(1 << index);
        self.live &= !(1 << index);
        Some(packet.rights)
    }

    fn packets(&self, mask: u32) -> impl Iterator<Item = &Packet> {
        indices(mask).map(|index| self.packets[index].as_ref().unwrap())
    }
}

impl Descriptors {
    pub(crate) fn resolve_rights(&self, bytes: &[u8]) -> Result<RightSet, u32> {
        let mut rights = RightSet::EMPTY;
        for word in bytes.chunks_exact(4) {
            let fd = u32::from_le_bytes(word.try_into().unwrap());
            rights.files[rights.len] = self.get(fd)?;
            rights.len += 1;
        }
        Ok(rights)
    }

    pub(crate) fn receive_slots(&self, slots: &mut [u32]) -> usize {
        let limit = self.open_limit.rlim_cur as usize;
        let free = self.slots[..limit].iter().enumerate().filter(|(_, file)| file.is_none());
        let mut count = 0;
        for (out, (slot, _)) in slots.iter_mut().zip(free) {
            *out = slot as u32;
            count += 1;
        }
        count
    }

    pub(crate) fn install_rights(&mut self, files: &mut OpenFiles, rights: RightSet, slots: &[u32], flags: u8) {
        for (&slot, &file) in slots.iter().zip(rights.files()) {
            let slot = slot as usize;
            debug_assert!(self.slots[slot].is_none());
            files.retain(file);
            self.slots[slot] = Some(file);
            self.flags[slot] = flags;
        }
    }
}

impl OpenFiles {
    pub(crate) fn queued_right(&self, file: OpenFile) -> bool {
        self.rights.packets(self.rights.live).map(|p| &p.rights)
            .chain(self.packets.all_rights()).any(|rights| rights.files().contains(&file))
    }

    pub(crate) fn rights_full(&self) -> bool {
        self.rights.live == u32::MAX
    }

    pub(crate) fn queue_rights(&mut self, queue: usize, first: usize, count: usize, rights: RightSet) {
        self.retain_queued_rights(&rights);
        self.rights.insert(Packet { queue, first, past: first + count, rights });
    }

    pub(super) fn retain_queued_rights(&mut self, rights: &RightSet) {
        self.rights.socket_references += rights.sockets().count();
        for &file in rights.files() {
            self.retain(file);
        }
    }

    pub(super) fn release_queued_rights(&mut self, rights: &RightSet) {
        self.rights.socket_references -= rights.sockets().count();
        for &file in rights.files() {
            // Closing a queued reference is separate from closing a process fd.
            self.release_reference(file, None);
        }
    }

    pub(crate) fn pending_rights(&self, queue: usize, count: usize) -> Option<(usize, RightSet)> {
        self.rights.packets(self.rights.by_queue[queue]).filter(|packet| packet.first < count)
            .min_by_key(|packet| packet.first)
            .map(|packet| (packet.past.min(count), packet.rights))
    }

    pub(crate) fn consume_rights(&mut self, queue: usize, count: usize) {
        let mut consumed = 0;
        for index in indices(self.rights.by_queue[queue]) {
            let packet = self.rights.packets[index].as_mut().unwrap();
            if packet.first < count {
                consumed |= 1 << index;
            } else {
                packet.first -= count;
                packet.past -= count;
            }
        }
        self.release_packets(consumed);
    }

    pub(crate) fn consume_head_rights(&mut self, queue: usize) {
        if let Some(index) = indices(self.rights.by_queue[queue]).find(|&index| {
            self.rights.packets[index].as_ref().unwrap().first == 0
        }) {
            self.release_packets(1 << index);
        }
    }

    pub(super) fn discard_rights(&mut self, queue: usize) {
        self.release_packets(self.rights.by_queue[queue]);
    }

    fn release_packets(&mut self, packets: u32) {
        for index in indices(packets) {
            if let Some(rights) = self.rights.take(index) {
                self.release_queued_rights(&rights);
            }
        }
    }

    /// Break cycles reachable only through pending accepts and queued rights.
    pub(crate) fn collect_socket_rights(&mut self) {
        if !core::mem::take(&mut self.rights.needs_collection) || self.rights.socket_references == 0 {
            return;
        }
        let mut incoming = [0; SOCKETS];
        for listener in self.sockets.iter().flatten() {
            for &pending in &listener.pending[..usize::from(listener.count)] {
                incoming[usize::from(pending)] += 1;
            }
        }
        let queued = self.rights.packets(self.rights.live).map(|packet| &packet.rights)
            .chain(self.packets.all_rights());
        for rights in queued {
            for target in rights.sockets() {
                incoming[target] += 1;
            }
        }

        let mut reachable = 0u32;
        let mut live = 0u32;
        for (index, socket) in self.sockets.iter().enumerate() {
            if let Some(socket) = socket {
                live |= 1 << index;
                if socket.refs > incoming[index] {
                    reachable |= 1 << index;
                }
            }
        }
        let mut visit = reachable;
        while let Some(index) = indices(visit).next() {
            visit &= !(1 << index);
            let socket = self.sockets[index].as_ref().unwrap();
            let mut children = 0u32;
            for &pending in &socket.pending[..usize::from(socket.count)] {
                children |= 1 << pending;
            }
            if let Some((input, _)) = socket.queues {
                for packet in self.rights.packets(self.rights.by_queue[input]) {
                    for target in packet.rights.sockets() {
                        children |= 1 << target;
                    }
                }
            }
            if let Some(packet) = &socket.packet {
                for rights in self.packets.inbox_rights(packet) {
                    for target in rights.sockets() {
                        children |= 1 << target;
                    }
                }
            }
            visit |= children & !reachable;
            reachable |= children;
        }
        for index in indices(live & !reachable) {
            if let Some((input, _)) = self.sockets[index].and_then(|socket| socket.queues) {
                self.discard_rights(input);
            }
            self.discard_packet_inbox(index);
        }
        self.rights.needs_collection = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{socket::UnixAddress, EPIPE};

    fn send_reference(descriptors: &Descriptors, files: &mut OpenFiles, sender: u32, offered: u32) {
        let output = files.queue(descriptors.get(sender).unwrap(), End::Write).unwrap();
        let pipe = files.pipes.get(output);
        let first = pipe.queued_bytes();
        assert_eq!(pipe.write(b"x", false, true, false), Some(Ok(1)));
        let rights = descriptors.resolve_rights(&offered.to_le_bytes()).unwrap();
        files.queue_rights(output, first, 1, rights);
    }

    #[test]
    fn a_listener_and_an_unaccepted_socket_cannot_keep_each_other_alive() {
        let mut files = OpenFiles::new();
        let mut descriptors = Descriptors::new();
        let listener = descriptors.socket(crate::socket::SocketKind::Stream, 0, &mut files).unwrap();
        let address = UnixAddress::new(b"/listener").unwrap();
        let listener_index = descriptors.socket_index(listener).unwrap();
        files.socket(listener_index).binding = Some(((4, 1), address));
        descriptors.listen(listener, 1, &mut files).unwrap();
        let client = descriptors.socket(crate::socket::SocketKind::Stream, 0, &mut files).unwrap();
        let client_index = descriptors.socket_index(client).unwrap();
        assert_eq!(files.start_connect(client_index, (1, 1), || Ok(0)), Err(crate::ECONNREFUSED));
        assert_eq!(files.start_connect(client_index, (4, 1), || Ok(0)), Ok(false));
        send_reference(&descriptors, &mut files, client, listener);

        descriptors.close(listener, &mut files).unwrap();
        files.collect_socket_rights();
        assert_eq!(files.sockets.iter().flatten().count(), 1);
        let output = files.queue(descriptors.get(client).unwrap(), End::Write).unwrap();
        assert_eq!(files.pipes.get(output).write(b"x", false, true, false), Some(Err(EPIPE)));
    }

    #[test]
    fn a_live_descriptor_keeps_transitively_reachable_socket_rights() {
        let mut files = OpenFiles::new();
        let mut descriptors = Descriptors::new();
        let (root, a) = descriptors.socket_pair(crate::socket::SocketKind::Stream, 0, &mut files).unwrap();
        let (b, c) = descriptors.socket_pair(crate::socket::SocketKind::Stream, 0, &mut files).unwrap();
        send_reference(&descriptors, &mut files, a, b);
        send_reference(&descriptors, &mut files, c, a);
        for fd in [a, b, c] {
            descriptors.close(fd, &mut files).unwrap();
        }
        files.collect_socket_rights();
        assert_eq!(files.sockets.iter().flatten().count(), 3);
        descriptors.close(root, &mut files).unwrap();
        files.collect_socket_rights();
        assert_eq!(files.sockets.iter().flatten().count(), 0);
    }

    #[test]
    fn a_mixed_datagram_and_stream_cycle_is_collected() {
        use crate::socket::SocketKind;
        let mut files = OpenFiles::new();
        let mut descriptors = Descriptors::new();
        let (stream_tx, stream_rx) = descriptors.socket_pair(SocketKind::Stream, 0, &mut files).unwrap();
        let (datagram_tx, datagram_rx) = descriptors.socket_pair(SocketKind::Datagram, 0, &mut files).unwrap();
        send_reference(&descriptors, &mut files, stream_tx, datagram_rx);
        let sender = files.packet_id(descriptors.socket_index(datagram_tx).unwrap()).unwrap();
        let target = files.packet_id(descriptors.socket_index(datagram_rx).unwrap()).unwrap();
        let rights = descriptors.resolve_rights(&stream_rx.to_le_bytes()).unwrap();
        assert_eq!(files.send_packet(sender, target, b"", false, true, Some(&rights)), Some(Ok(0)));
        for fd in [stream_tx, datagram_tx, stream_rx, datagram_rx] {
            descriptors.close(fd, &mut files).unwrap();
        }
        files.collect_socket_rights();
        assert_eq!(files.sockets.iter().flatten().count(), 0);
    }

    #[test]
    fn collecting_an_unread_sequenced_record_resets_the_surviving_peer() {
        use crate::{socket::SocketKind, ECONNRESET};
        let mut files = OpenFiles::new();
        let mut descriptors = Descriptors::new();
        let (a, b) = descriptors.socket_pair(SocketKind::SeqPacket, 0, &mut files).unwrap();
        let index = descriptors.socket_index(a).unwrap();
        let sender = files.packet_id(index).unwrap();
        let target = files.packet_peer(index).unwrap();
        let rights = descriptors.resolve_rights(&b.to_le_bytes()).unwrap();
        assert_eq!(files.send_packet(sender, target, b"lost", false, true, Some(&rights)), Some(Ok(4)));
        descriptors.close(b, &mut files).unwrap();
        files.collect_socket_rights();
        assert_eq!(files.sockets.iter().flatten().count(), 1);
        assert!(matches!(files.peek_packet(sender, true), Some(Err(ECONNRESET))));
        assert!(matches!(files.peek_packet(sender, true), Some(Ok(None))));
    }
}
