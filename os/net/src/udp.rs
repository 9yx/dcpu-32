//! Bounded datagram sessions sharing the network service's socket set.

use dcpu32_user::{EADDRINUSE, EADDRNOTAVAIL, EAFNOSUPPORT, EAGAIN, EBADF, EINVAL, EMFILE, ENOPROTOOPT, ENOTCONN, EOVERFLOW, EPERM};
use smoltcp::{
    iface::{SocketHandle, SocketSet},
    socket::udp::{PacketBuffer, PacketMetadata, SendError, Socket, UdpMetadata},
    wire::{IpAddress, IpCidr, IpEndpoint, IpListenEndpoint, IpVersion},
};
use crate::wildcard;

pub const UDP_SESSIONS: usize = 4;
pub use dcpu32_user::socket::IPV4_UDP_PAYLOAD_MAX as UDP_PAYLOAD_MAX;
use dcpu32_user::socket::IPV6_UDP_PAYLOAD_MAX;
const QUEUE_PACKETS: usize = 4;
const QUEUE_BYTES: usize = QUEUE_PACKETS * UDP_PAYLOAD_MAX;
const FIRST_EPHEMERAL: u16 = 49152;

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

struct Entry<'a> {
    socket: SocketHandle,
    receive: PacketBuffer<'a>,
    id: u32,
    owner: u32,
    opens: u16,
    version: IpVersion,
    v6only: bool,
    local: IpListenEndpoint,
    peer: Option<Peer>,
}

impl Entry<'_> {
    fn binds_family(&self, address: Option<IpAddress>, family: IpVersion) -> bool {
        address.map_or(
            family == self.version || (self.version == IpVersion::Ipv6 && !self.v6only),
            |address| address.version() == family,
        )
    }
}

fn wire_endpoint(version: IpVersion, mut endpoint: IpEndpoint) -> IpEndpoint {
    if version == IpVersion::Ipv6 {
        if let IpAddress::Ipv4(address) = endpoint.addr {
            endpoint.addr = address.to_ipv6_mapped().into();
        }
    }
    endpoint
}

pub(crate) struct Sessions<'a> {
    entries: [Entry<'a>; UDP_SESSIONS],
    next: u32,
}

impl<'a> Sessions<'a> {
    pub fn new(sockets: &mut SocketSet<'a>, buffers: &'a mut UdpBuffers) -> Self {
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
                id: 0, owner: 0, opens: 0, version: IpVersion::Ipv4, v6only: true,
                local: IpListenEndpoint::default(), peer: None,
            }
        });
        Self { entries, next: 1 }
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
        Ok(self.find(id)?.version)
    }

    pub fn v6only(&mut self, id: u32, value: Option<bool>) -> Result<bool, u32> {
        let entry = self.find_mut(id)?;
        if entry.version != IpVersion::Ipv6 {
            return Err(ENOPROTOOPT);
        }
        if let Some(value) = value {
            if entry.local.port != 0 && value != entry.v6only {
                return Err(EINVAL);
            }
            entry.v6only = value;
        }
        Ok(entry.v6only)
    }

    pub fn native_address(&self, id: u32, address: IpAddress) -> Result<IpAddress, u32> {
        let entry = self.find(id)?;
        if address.version() != entry.version {
            return Err(EAFNOSUPPORT);
        }
        if let IpAddress::Ipv6(address) = address {
            if let Some(mapped) = address.to_ipv4_mapped() {
                return if entry.v6only { Err(EAFNOSUPPORT) } else { Ok(mapped.into()) };
            }
        }
        Ok(address)
    }

    pub fn ids(&self, version: IpVersion) -> impl Iterator<Item = u32> + '_ {
        self.entries.iter().filter(move |entry| entry.opens != 0 && entry.version == version).map(|entry| entry.id)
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
        entry.version = version;
        entry.v6only = true;
        Ok(id)
    }

    pub fn close(&mut self, sockets: &mut SocketSet<'_>, id: u32) {
        if let Some(entry) = self.entries.iter_mut().find(|entry| entry.opens != 0 && entry.id == id) {
            entry.opens -= 1;
            if entry.opens == 0 {
                entry.peer = None;
                entry.local = IpListenEndpoint::default();
                while entry.receive.dequeue().is_ok() {}
                sockets.get_mut::<Socket>(entry.socket).close();
            }
        }
    }

    pub fn bind(&mut self, sockets: &mut SocketSet<'_>, id: u32, address: IpAddress, port: u16) -> Result<(), u32> {
        let entry = self.find(id)?;
        if !entry.binds_family(None, address.version()) {
            return Err(EAFNOSUPPORT);
        }
        if entry.local.port != 0 {
            return Err(EINVAL);
        }
        let address = (!address.is_unspecified() || address.version() != entry.version).then_some(address);
        let busy = |port| self.entries.iter().any(|other| {
            let bound = other.local;
            bound.port == port
                && (bound.addr == address || bound.addr.is_none_or(|ip| ip.is_unspecified())
                    || address.is_none_or(|ip| ip.is_unspecified()))
                && [IpVersion::Ipv4, IpVersion::Ipv6].into_iter().any(|family| {
                    entry.binds_family(address, family) && other.binds_family(bound.addr, family)
                })
        });
        let port = if port == 0 {
            (FIRST_EPHEMERAL..FIRST_EPHEMERAL + UDP_SESSIONS as u16)
                .find(|port| !busy(*port)).ok_or(EADDRINUSE)?
        } else if busy(port) {
            return Err(EADDRINUSE);
        } else {
            port
        };
        let local = IpListenEndpoint { addr: address, port };
        let stack_endpoint = IpListenEndpoint { addr: address.filter(|ip| !ip.is_unspecified()), port };
        sockets.get_mut::<Socket>(entry.socket).bind(stack_endpoint).map_err(|_| EINVAL)?;
        self.find_mut(id)?.local = local;
        Ok(())
    }

    pub fn connect(
        &mut self, sockets: &mut SocketSet<'_>, id: u32, address: IpEndpoint, source: Option<IpAddress>,
    ) -> Result<(), u32> {
        if address.port == 0 || address.addr.is_unspecified() {
            return Err(EINVAL);
        }
        let entry = self.find(id)?;
        if !entry.binds_family(entry.local.addr, address.addr.version()) {
            return Err(EAFNOSUPPORT);
        }
        let endpoint = entry.local;
        let source = endpoint.addr.filter(|ip| !ip.is_unspecified())
            .or(source).filter(|source| !source.is_unspecified()).ok_or(EADDRNOTAVAIL)?;
        if endpoint.port == 0 {
            self.bind(sockets, id, wildcard(entry.version), 0)?;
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

    pub fn local(&self, id: u32) -> Result<IpEndpoint, u32> {
        let entry = self.find(id)?;
        let endpoint = entry.local;
        let address = entry.peer.map(|peer| peer.source).or(endpoint.addr).unwrap_or_else(|| wildcard(entry.version));
        Ok(wire_endpoint(entry.version, IpEndpoint::new(address, endpoint.port)))
    }

    pub fn remote(&self, id: u32) -> Result<IpEndpoint, u32> {
        let entry = self.find(id)?;
        entry.peer.map(|peer| wire_endpoint(entry.version, peer.address)).ok_or(ENOTCONN)
    }

    fn peer_matches(peer: Option<Peer>, metadata: &UdpMetadata) -> bool {
        peer.is_none_or(|peer| metadata.endpoint == peer.address && metadata.local_address == Some(peer.source))
    }

    fn filter(entry: &mut Entry<'_>) {
        while entry.receive.peek().is_ok_and(|(metadata, _)| !Self::peer_matches(entry.peer, metadata)) {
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
                let group = destination.is_multicast() || match destination {
                    IpAddress::Ipv4(address) => address.is_broadcast() || addresses.iter().any(|cidr| {
                        matches!(cidr, IpCidr::Ipv4(cidr) if cidr.broadcast() == Some(address))
                    }),
                    IpAddress::Ipv6(_) => false,
                };
                // smoltcp delivers to its first matching socket, even for the other family.
                let target = self.entries.iter_mut().find(|entry| {
                    entry.local.port == port && entry.binds_family(entry.local.addr, version)
                        && (group || entry.local.addr.is_none_or(|bound| bound.is_unspecified() || bound == destination))
                        && Self::peer_matches(entry.peer, &metadata)
                });
                if let Some(target) = target {
                    if let Ok(buffer) = target.receive.enqueue(packet.len(), metadata) {
                        buffer.copy_from_slice(packet);
                    }
                }
            }
        }
    }

    pub fn readiness(&mut self, sockets: &SocketSet<'_>, id: u32) -> Result<(bool, bool), u32> {
        let entry = self.find_mut(id)?;
        Self::filter(entry);
        Ok((!entry.receive.is_empty(), sockets.get::<Socket>(entry.socket).can_send()))
    }

    pub fn send(&mut self, sockets: &mut SocketSet<'_>, id: u32, peer: IpEndpoint, bytes: &[u8]) -> Result<(), u32> {
        let peer = IpEndpoint { addr: self.native_address(id, peer.addr)?, ..peer };
        if peer.port == 0 || peer.addr.is_unspecified() {
            return Err(EINVAL);
        }
        let entry = self.find(id)?;
        let family = peer.addr.version();
        if !entry.binds_family(entry.local.addr, family) {
            return Err(EAFNOSUPPORT);
        }
        let limit = if family == IpVersion::Ipv6 { IPV6_UDP_PAYLOAD_MAX } else { UDP_PAYLOAD_MAX };
        if bytes.len() > limit {
            return Err(dcpu32_user::EMSGSIZE);
        }
        if entry.local.port == 0 {
            self.bind(sockets, id, wildcard(entry.version), 0)?;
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
        let version = entry.version;
        entry.receive.dequeue_with(|metadata, bytes| deliver(wire_endpoint(version, metadata.endpoint), bytes))
            .map_err(|_| EAGAIN)?
    }
}
