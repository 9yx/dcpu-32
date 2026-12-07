//! Bounded datagram sessions sharing the network service's socket set.

use dcpu32_user::{EACCES, EADDRINUSE, EADDRNOTAVAIL, EAFNOSUPPORT, EAGAIN, EBADF, EINVAL, EMFILE, ENOBUFS, ENOTCONN, EOVERFLOW, EPERM, EPIPE};
use smoltcp::{
    iface::{SocketHandle, SocketSet},
    socket::udp::{PacketBuffer, PacketMetadata, SendError, Socket, UdpMetadata},
    wire::{IpAddress, IpCidr, IpEndpoint, IpListenEndpoint, IpVersion},
};
use crate::{address_family::{Family, wildcard}, ephemeral::find_port, Readiness};

pub const UDP_SESSIONS: usize = 4;
pub use dcpu32_user::socket::IPV4_UDP_PAYLOAD_MAX as UDP_PAYLOAD_MAX;
use dcpu32_user::socket::IPV6_UDP_PAYLOAD_MAX;
const QUEUE_PACKETS: usize = 4;
const QUEUE_BYTES: usize = QUEUE_PACKETS * UDP_PAYLOAD_MAX;
const MULTICAST_GROUPS: usize = 4;

pub struct UdpBuffers {
    ingress: [[u8; UDP_PAYLOAD_MAX]; UDP_SESSIONS],
    ingress_meta: [[PacketMetadata; 1]; UDP_SESSIONS],
    rx: [[u8; QUEUE_BYTES]; UDP_SESSIONS],
    tx: [[u8; QUEUE_BYTES]; UDP_SESSIONS],
    rx_meta: [[PacketMetadata; QUEUE_PACKETS]; UDP_SESSIONS],
    tx_meta: [[PacketMetadata; QUEUE_PACKETS]; UDP_SESSIONS],
}

impl UdpBuffers {
    pub const fn new() -> Self {
        Self {
            ingress: [[0; UDP_PAYLOAD_MAX]; UDP_SESSIONS],
            ingress_meta: [[PacketMetadata::EMPTY; 1]; UDP_SESSIONS],
            rx: [[0; QUEUE_BYTES]; UDP_SESSIONS],
            tx: [[0; QUEUE_BYTES]; UDP_SESSIONS],
            rx_meta: [[PacketMetadata::EMPTY; QUEUE_PACKETS]; UDP_SESSIONS],
            tx_meta: [[PacketMetadata::EMPTY; QUEUE_PACKETS]; UDP_SESSIONS],
        }
    }
}

impl Default for UdpBuffers {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Copy)]
struct Peer {
    address: IpEndpoint,
    source: IpAddress,
}

#[derive(Clone, Copy)]
struct Membership {
    address: IpAddress,
    managed: bool,
}

struct Entry<'a> {
    socket: SocketHandle,
    receive: PacketBuffer<'a>,
    id: u32,
    owner: u32,
    opens: u16,
    family: Family,
    broadcast: bool,
    reuseaddr: bool,
    bind_order: u32,
    local: IpListenEndpoint,
    peer: Option<Peer>,
    groups: [Option<Membership>; MULTICAST_GROUPS],
    receive_closed: bool,
    send_closed: bool,
}

impl Entry<'_> {
    fn receives(&self, port: u16, destination: IpAddress, metadata: &UdpMetadata) -> bool {
        self.local.port == port && self.family.binds(self.local.addr, destination.version())
            && self.local.addr.is_none_or(|bound| bound.is_unspecified() || bound == destination)
            && (!destination.is_multicast() || self.membership(destination).is_some())
            && peer_matches(self.peer, metadata)
    }

    fn membership(&self, address: IpAddress) -> Option<Membership> {
        self.groups.iter().flatten().copied().find(|group| group.address == address)
    }

    fn queue(&mut self, packet: &[u8], metadata: UdpMetadata) {
        // Keep normal demultiplexing even after shutdown, but queue no new records.
        if self.receive_closed {
            return;
        }
        if let Ok(buffer) = self.receive.enqueue(packet.len(), metadata) {
            buffer.copy_from_slice(packet);
        }
    }
}

fn peer_matches(peer: Option<Peer>, metadata: &UdpMetadata) -> bool {
    peer.is_none_or(|peer| metadata.endpoint == peer.address && metadata.local_address == Some(peer.source))
}

fn is_broadcast(destination: IpAddress, addresses: &[IpCidr]) -> bool {
    let IpAddress::Ipv4(address) = destination else { return false; };
    address.is_broadcast() || addresses.iter().any(|cidr| {
        matches!(cidr, IpCidr::Ipv4(cidr) if cidr.broadcast() == Some(address))
    })
}

fn check_peer(entry: &Entry<'_>, peer: IpEndpoint, addresses: &[IpCidr]) -> Result<(), u32> {
    if peer.port == 0 || peer.addr.is_unspecified() {
        return Err(EINVAL);
    }
    if !entry.family.binds(entry.local.addr, peer.addr.version()) {
        return Err(EAFNOSUPPORT);
    }
    if !entry.broadcast && is_broadcast(peer.addr, addresses) {
        return Err(EACCES);
    }
    Ok(())
}

pub(crate) struct Sessions<'a> {
    entries: [Entry<'a>; UDP_SESSIONS],
    next: u32,
    next_bind: u32,
    port_entropy: fn() -> Result<u16, u32>,
}

impl<'a> Sessions<'a> {
    pub fn new(sockets: &mut SocketSet<'a>, buffers: &'a mut UdpBuffers, port_entropy: fn() -> Result<u16, u32>) -> Self {
        let mut ingress = buffers.ingress.iter_mut().zip(&mut buffers.ingress_meta);
        let mut receive = buffers.rx.iter_mut().zip(&mut buffers.rx_meta);
        let mut transmit = buffers.tx.iter_mut().zip(&mut buffers.tx_meta);
        let entries = core::array::from_fn(|_| {
            let (ingress, ingress_meta) = ingress.next().unwrap();
            let (rx, rx_meta) = receive.next().unwrap();
            let (tx, tx_meta) = transmit.next().unwrap();
            let socket = sockets.add(Socket::new(
                PacketBuffer::new(&mut ingress_meta[..], &mut ingress[..]),
                PacketBuffer::new(&mut tx_meta[..], &mut tx[..]),
            ));
            Entry {
                socket, receive: PacketBuffer::new(&mut rx_meta[..], &mut rx[..]),
                id: 0, owner: 0, opens: 0, family: Family::new(IpVersion::Ipv4),
                broadcast: false, reuseaddr: false, bind_order: 0, local: IpListenEndpoint::default(), peer: None,
                groups: [None; MULTICAST_GROUPS],
                receive_closed: false, send_closed: false,
            }
        });
        Self { entries, next: 1, next_bind: 1, port_entropy }
    }

    fn find(&self, id: u32) -> Result<&Entry<'a>, u32> {
        self.entries.iter().find(|entry| entry.opens != 0 && entry.id == id).ok_or(EBADF)
    }

    fn find_mut(&mut self, id: u32) -> Result<&mut Entry<'a>, u32> {
        self.entries.iter_mut().find(|entry| entry.opens != 0 && entry.id == id).ok_or(EBADF)
    }

    pub fn exists(&self, id: u32) -> bool {
        self.find(id).is_ok()
    }

    pub fn version(&self, id: u32) -> Result<IpVersion, u32> {
        Ok(self.find(id)?.family.version)
    }

    pub fn v6only(&mut self, id: u32, value: Option<bool>) -> Result<bool, u32> {
        let entry = self.find_mut(id)?;
        entry.family.v6only(value, entry.local.port != 0)
    }

    pub fn broadcast(&mut self, id: u32, value: Option<bool>) -> Result<bool, u32> {
        let entry = self.find_mut(id)?;
        if let Some(value) = value {
            entry.broadcast = value;
        }
        Ok(entry.broadcast)
    }

    pub fn reuseaddr(&mut self, id: u32, value: Option<bool>) -> Result<bool, u32> {
        let entry = self.find_mut(id)?;
        if let Some(value) = value {
            entry.reuseaddr = value;
        }
        Ok(entry.reuseaddr)
    }

    pub fn native_address(&self, id: u32, address: IpAddress) -> Result<IpAddress, u32> {
        self.find(id)?.family.native_address(address)
    }

    pub fn ids(&self, version: IpVersion) -> impl Iterator<Item = u32> + '_ {
        self.entries.iter().filter(move |entry| entry.opens != 0 && entry.family.version == version).map(|entry| entry.id)
    }

    pub fn open(&mut self, id: u32, owner: u32) -> Result<(), u32> {
        let entry = self.find_mut(id)?;
        if entry.owner != owner {
            return Err(EPERM);
        }
        entry.opens = entry.opens.checked_add(1).ok_or(EOVERFLOW)?;
        Ok(())
    }

    pub fn allocate(&mut self, version: IpVersion, owner: u32) -> Result<u32, u32> {
        let entry = self.entries.iter_mut().find(|entry| entry.opens == 0).ok_or(EMFILE)?;
        let id = self.next;
        self.next = id.checked_add(1).ok_or(EOVERFLOW)?;
        entry.id = id;
        entry.owner = owner;
        entry.opens = 1;
        entry.family = Family::new(version);
        entry.broadcast = false;
        entry.reuseaddr = false;
        entry.receive_closed = false;
        entry.send_closed = false;
        Ok(id)
    }

    pub fn close(&mut self, sockets: &mut SocketSet<'_>, id: u32, mut unsubscribe: impl FnMut(IpAddress)) {
        if let Some(entry) = self.entries.iter_mut().find(|entry| entry.opens != 0 && entry.id == id) {
            entry.opens -= 1;
            if entry.opens == 0 {
                entry.peer = None;
                entry.local = IpListenEndpoint::default();
                while entry.receive.dequeue().is_ok() {}
                sockets.get_mut::<Socket>(entry.socket).close();
                let groups = core::mem::take(&mut entry.groups);
                for group in groups.into_iter().flatten() {
                    if group.managed && self.group(group.address).is_none() {
                        unsubscribe(group.address);
                    }
                }
            }
        }
    }

    fn group(&self, address: IpAddress) -> Option<Membership> {
        self.entries.iter().find_map(|entry| entry.membership(address))
    }

    pub fn join(&mut self, id: u32, address: IpAddress, subscribe: impl FnOnce(IpAddress) -> Result<bool, u32>) -> Result<(), u32> {
        let entry = self.find(id)?;
        if entry.family.version != address.version() || !address.is_multicast() {
            return Err(EINVAL);
        }
        if entry.membership(address).is_some() {
            return Err(EADDRINUSE);
        }
        let slot = entry.groups.iter().position(Option::is_none).ok_or(ENOBUFS)?;
        let membership = match self.group(address) {
            Some(existing) => existing,
            None => Membership { address, managed: subscribe(address)? },
        };
        self.find_mut(id)?.groups[slot] = Some(membership);
        Ok(())
    }

    pub fn leave(&mut self, id: u32, address: IpAddress, unsubscribe: impl FnOnce(IpAddress)) -> Result<(), u32> {
        let entry = self.find_mut(id)?;
        let slot = entry.groups.iter_mut()
            .find(|group| group.is_some_and(|group| group.address == address)).ok_or(EADDRNOTAVAIL)?;
        let group = slot.take().unwrap();
        if group.managed && self.group(address).is_none() {
            unsubscribe(address);
        }
        Ok(())
    }

    pub fn bind(&mut self, sockets: &mut SocketSet<'_>, id: u32, address: IpAddress, port: u16) -> Result<(), u32> {
        let entry = self.find(id)?;
        if !entry.family.binds(None, address.version()) {
            return Err(EAFNOSUPPORT);
        }
        if entry.local.port != 0 {
            return Err(EINVAL);
        }
        let address = (!address.is_unspecified() || address.version() != entry.family.version).then_some(address);
        let busy = |port, reuseaddr| self.entries.iter().any(|other| {
            let bound = other.local;
            bound.port == port && entry.family.overlaps(address, other.family, bound.addr)
                && !(reuseaddr && other.reuseaddr)
        });
        let port = if port == 0 {
            find_port((self.port_entropy)()?, |port| busy(port, false))?
        } else if busy(port, entry.reuseaddr) {
            return Err(EADDRINUSE);
        } else {
            port
        };
        let local = IpListenEndpoint { addr: address, port };
        // The socket-layer filter still checks the group. The NIC must pick a unicast source for sends.
        let stack_endpoint = IpListenEndpoint { addr: address.filter(|ip| !ip.is_unspecified() && !ip.is_multicast()), port };
        let bind_order = self.next_bind;
        let next_bind = bind_order.checked_add(1).ok_or(EOVERFLOW)?;
        sockets.get_mut::<Socket>(entry.socket).bind(stack_endpoint).map_err(|_| EINVAL)?;
        self.next_bind = next_bind;
        let entry = self.find_mut(id)?;
        entry.local = local;
        entry.bind_order = bind_order;
        Ok(())
    }

    pub fn connect(
        &mut self, sockets: &mut SocketSet<'_>, id: u32, address: IpEndpoint, source: Option<IpAddress>,
        addresses: &[IpCidr],
    ) -> Result<(), u32> {
        let entry = self.find(id)?;
        check_peer(entry, address, addresses)?;
        let endpoint = entry.local;
        let source = endpoint.addr.filter(|ip| !ip.is_unspecified() && !ip.is_multicast())
            .or(source).filter(|source| !source.is_unspecified()).ok_or(EADDRNOTAVAIL)?;
        if endpoint.port == 0 {
            self.bind(sockets, id, wildcard(entry.family.version), 0)?;
        }
        let entry = self.find_mut(id)?;
        entry.peer = Some(Peer { address, source });
        Self::filter(entry);
        Ok(())
    }

    pub fn disconnect(&mut self, id: u32) -> Result<(), u32> {
        let entry = self.find_mut(id)?;
        entry.peer = None;
        Ok(())
    }

    pub fn shutdown(&mut self, id: u32, receive: bool, send: bool) -> Result<(), u32> {
        let entry = self.find_mut(id)?;
        if entry.peer.is_none() {
            return Err(ENOTCONN);
        }
        entry.receive_closed |= receive;
        entry.send_closed |= send;
        Ok(())
    }

    pub fn local(&self, id: u32) -> Result<IpEndpoint, u32> {
        let entry = self.find(id)?;
        let endpoint = entry.local;
        let address = entry.peer.map(|peer| peer.source).or(endpoint.addr).unwrap_or_else(|| wildcard(entry.family.version));
        Ok(entry.family.wire_endpoint(IpEndpoint::new(address, endpoint.port)))
    }

    pub fn remote(&self, id: u32) -> Result<IpEndpoint, u32> {
        let entry = self.find(id)?;
        entry.peer.map(|peer| entry.family.wire_endpoint(peer.address)).ok_or(ENOTCONN)
    }

    fn filter(entry: &mut Entry<'_>) {
        while entry.receive.peek().is_ok_and(|(metadata, _)| !peer_matches(entry.peer, metadata)) {
            let _ = entry.receive.dequeue();
        }
    }

    pub fn dispatch(&mut self, sockets: &mut SocketSet<'_>, addresses: &[IpCidr]) {
        for index in 0..self.entries.len() {
            let ingress = &self.entries[index];
            let port = ingress.local.port;
            let socket = sockets.get_mut::<Socket>(ingress.socket);
            while let Ok((packet, metadata)) = socket.recv() {
                let Some(destination) = metadata.local_address else { continue; };
                let version = destination.version();
                // smoltcp delivers to its first matching socket, even for the other family.
                let targets = self.entries.iter_mut().filter(|entry| entry.receives(port, destination, &metadata));
                if destination.is_multicast() || is_broadcast(destination, addresses) {
                    for target in targets {
                        target.queue(packet, metadata);
                    }
                } else if let Some(target) = targets.max_by_key(|entry| (
                    entry.peer.is_some(), entry.local.addr == Some(destination),
                    entry.family.version == version, entry.bind_order,
                )) {
                    target.queue(packet, metadata);
                }
            }
        }
    }

    pub fn readiness(&mut self, sockets: &SocketSet<'_>, id: u32) -> Result<Readiness, u32> {
        let entry = self.find_mut(id)?;
        Self::filter(entry);
        let hangup = entry.receive_closed && entry.send_closed;
        Ok(Readiness {
            read_hangup: entry.receive_closed,
            read: entry.receive_closed || !entry.receive.is_empty(),
            write: !hangup && (entry.send_closed || sockets.get::<Socket>(entry.socket).can_send()),
            hangup,
            error: false,
        })
    }

    fn checked_destination(&self, id: u32, peer: IpEndpoint, count: usize, addresses: &[IpCidr]) -> Result<IpEndpoint, u32> {
        let entry = self.find(id)?;
        if entry.send_closed {
            return Err(EPIPE);
        }
        let peer = IpEndpoint { addr: entry.family.native_address(peer.addr)?, ..peer };
        check_peer(entry, peer, addresses)?;
        let family = peer.addr.version();
        let limit = if family == IpVersion::Ipv6 { IPV6_UDP_PAYLOAD_MAX } else { UDP_PAYLOAD_MAX };
        if count > limit {
            return Err(dcpu32_user::EMSGSIZE);
        }
        Ok(peer)
    }

    pub fn send_ready(&self, sockets: &SocketSet<'_>, id: u32, peer: IpEndpoint, count: usize, addresses: &[IpCidr])
        -> Result<(), u32>
    {
        self.checked_destination(id, peer, count, addresses)?;
        let socket = sockets.get::<Socket>(self.find(id)?.socket);
        let available = socket.payload_send_capacity() - socket.send_queue();
        if !socket.can_send() || count > available {
            return Err(EAGAIN);
        }
        // The socket's enqueue still checks contiguous space and wrap padding.
        Ok(())
    }

    pub fn send(
        &mut self, sockets: &mut SocketSet<'_>, id: u32, peer: IpEndpoint, bytes: &[u8], addresses: &[IpCidr],
    ) -> Result<(), u32> {
        let peer = self.checked_destination(id, peer, bytes.len(), addresses)?;
        let family = peer.addr.version();
        let entry = self.find(id)?;
        if entry.local.port == 0 {
            self.bind(sockets, id, wildcard(entry.family.version), 0)?;
        }
        let entry = self.find(id)?;
        let mut metadata = UdpMetadata::from(peer);
        metadata.local_address = entry.peer.map(|selected| selected.source).filter(|source| source.version() == family);
        sockets.get_mut::<Socket>(entry.socket).send_slice(bytes, metadata)
            .map_err(|error| match error {
                SendError::BufferFull => EAGAIN,
                SendError::Unaddressable => EINVAL,
            })
    }

    pub fn receive(
        &mut self, id: u32,
        deliver: impl FnOnce(IpEndpoint, &[u8]) -> Result<usize, u32>,
    ) -> Result<usize, u32> {
        let entry = self.find_mut(id)?;
        Self::filter(entry);
        if entry.receive_closed && entry.receive.is_empty() {
            return Ok(0);
        }
        let family = entry.family;
        entry.receive.dequeue_with(|metadata, bytes| deliver(family.wire_endpoint(metadata.endpoint), bytes))
            .map_err(|_| EAGAIN)?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ephemeral::FIRST_PORT;
    use smoltcp::iface::SocketStorage;

    #[test]
    fn send_readiness_checks_the_datagram_without_binding_or_enqueueing() {
        let mut storage = [SocketStorage::EMPTY; UDP_SESSIONS];
        let mut buffers = UdpBuffers::new();
        let mut sockets = SocketSet::new(&mut storage[..]);
        let mut sessions = Sessions::new(&mut sockets, &mut buffers, || Ok(0));
        let id = sessions.allocate(IpVersion::Ipv4, 1).unwrap();
        let peer = IpEndpoint::new(IpAddress::v4(127, 0, 0, 1), 9000);
        let handle = sessions.find(id).unwrap().socket;
        assert_eq!(sessions.send_ready(&sockets, id, peer, UDP_PAYLOAD_MAX, &[]), Ok(()));
        assert_eq!(sessions.local(id).unwrap().port, 0);
        assert_eq!(sockets.get::<Socket>(handle).send_queue(), 0);
        for _ in 0..QUEUE_PACKETS {
            sessions.send(&mut sockets, id, peer, &[], &[]).unwrap();
        }
        // Empty datagrams use slots even though they use no payload bytes.
        assert_eq!(sockets.get::<Socket>(handle).send_queue(), 0);
        assert_eq!(sessions.send_ready(&sockets, id, peer, 0, &[]), Err(EAGAIN));
        assert_eq!(sessions.send_ready(&sockets, id, peer, UDP_PAYLOAD_MAX + 1, &[]), Err(dcpu32_user::EMSGSIZE));
        assert_eq!(sessions.send_ready(&sockets, id, IpEndpoint::new(peer.addr, 0), 0, &[]), Err(EINVAL));
    }

    #[test]
    fn multicast_subscription_follows_the_last_socket_and_open_reference() {
        let mut storage = [SocketStorage::EMPTY; UDP_SESSIONS];
        let mut buffers = UdpBuffers::new();
        let mut sockets = SocketSet::new(&mut storage[..]);
        let mut sessions = Sessions::new(&mut sockets, &mut buffers, || Ok(0));
        let first = sessions.allocate(IpVersion::Ipv6, 1).unwrap();
        let second = sessions.allocate(IpVersion::Ipv6, 2).unwrap();
        let group = IpAddress::v6(0xff02, 0, 0, 0, 0, 0, 0, 0x1234);
        assert_eq!(sessions.join(first, group, |_| Err(ENOBUFS)), Err(ENOBUFS));
        sessions.join(first, group, |_| Ok(true)).unwrap();
        sessions.join(second, group, |_| panic!("already subscribed")).unwrap();
        sessions.open(first, 1).unwrap();
        sessions.close(&mut sockets, first, |_| panic!("two sockets are joined"));
        assert!(sessions.find(first).unwrap().membership(group).is_some());
        sessions.close(&mut sockets, first, |_| panic!("the second socket is still joined"));
        sessions.leave(second, group, |left| assert_eq!(left, group)).unwrap();
        assert!(sessions.group(group).is_none());
    }

    #[test]
    fn automatic_bind_wraps_and_respects_address_families() {
        let mut storage = [SocketStorage::EMPTY; UDP_SESSIONS];
        let mut buffers = UdpBuffers::new();
        let mut sockets = SocketSet::new(&mut storage[..]);
        let mut sessions = Sessions::new(&mut sockets, &mut buffers, || Ok(u16::MAX));
        let ipv4 = wildcard(IpVersion::Ipv4);
        let ipv6 = wildcard(IpVersion::Ipv6);

        let fixed = sessions.allocate(IpVersion::Ipv4, 1).unwrap();
        sessions.reuseaddr(fixed, Some(true)).unwrap();
        sessions.bind(&mut sockets, fixed, ipv4, u16::MAX).unwrap();

        let automatic = sessions.allocate(IpVersion::Ipv4, 1).unwrap();
        sessions.reuseaddr(automatic, Some(true)).unwrap();
        sessions.bind(&mut sockets, automatic, ipv4, 0).unwrap();
        assert_eq!(sessions.local(automatic).unwrap().port, FIRST_PORT);

        let native_ipv6 = sessions.allocate(IpVersion::Ipv6, 1).unwrap();
        sessions.bind(&mut sockets, native_ipv6, ipv6, 0).unwrap();
        assert_eq!(sessions.local(native_ipv6).unwrap().port, u16::MAX);

        let dual_stack = sessions.allocate(IpVersion::Ipv6, 1).unwrap();
        sessions.v6only(dual_stack, Some(false)).unwrap();
        sessions.bind(&mut sockets, dual_stack, ipv6, 0).unwrap();
        assert_eq!(sessions.local(dual_stack).unwrap().port, FIRST_PORT + 1);
    }

    #[test]
    fn entropy_failure_leaves_the_socket_unbound() {
        let mut storage = [SocketStorage::EMPTY; UDP_SESSIONS];
        let mut buffers = UdpBuffers::new();
        let mut sockets = SocketSet::new(&mut storage[..]);
        let mut sessions = Sessions::new(&mut sockets, &mut buffers, || Err(EAGAIN));
        let socket = sessions.allocate(IpVersion::Ipv4, 1).unwrap();
        let address = wildcard(IpVersion::Ipv4);

        assert_eq!(sessions.bind(&mut sockets, socket, address, 0), Err(EAGAIN));
        assert_eq!(sessions.local(socket).unwrap().port, 0);
        sessions.bind(&mut sockets, socket, address, FIRST_PORT).unwrap();
        assert_eq!(sessions.local(socket).unwrap().port, FIRST_PORT);
    }
}
