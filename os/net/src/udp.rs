//! Bounded datagram sessions sharing the network service's socket set.

use core::net::{Ipv4Addr, Ipv6Addr};

use dcpu32_user::{EADDRINUSE, EADDRNOTAVAIL, EAFNOSUPPORT, EAGAIN, EBADF, EINVAL, EMFILE, ENOTCONN, EOVERFLOW, EPERM};
use smoltcp::{
    iface::{SocketHandle, SocketSet},
    socket::udp::{PacketBuffer, PacketMetadata, SendError, Socket, UdpMetadata},
    wire::{IpAddress, IpEndpoint, IpListenEndpoint, IpVersion},
};

pub const UDP_SESSIONS: usize = 4;
pub use dcpu32_user::socket::IPV4_UDP_PAYLOAD_MAX as UDP_PAYLOAD_MAX;
pub const IPV6_PAYLOAD_MAX: usize = UDP_PAYLOAD_MAX - 20;
const QUEUE_PACKETS: usize = 4;
const QUEUE_BYTES: usize = QUEUE_PACKETS * UDP_PAYLOAD_MAX;
const FIRST_EPHEMERAL: u16 = 49152;

pub struct UdpBuffers {
    rx: [[u8; QUEUE_BYTES]; UDP_SESSIONS],
    tx: [[u8; QUEUE_BYTES]; UDP_SESSIONS],
    rx_meta: [[PacketMetadata; QUEUE_PACKETS]; UDP_SESSIONS],
    tx_meta: [[PacketMetadata; QUEUE_PACKETS]; UDP_SESSIONS],
}

impl UdpBuffers {
    pub const fn new() -> Self {
        Self {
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

struct Entry {
    socket: SocketHandle,
    id: u32,
    owner: u32,
    opens: u16,
    version: IpVersion,
    peer: Option<Peer>,
}

pub(crate) struct Sessions {
    entries: [Entry; UDP_SESSIONS],
    next: u32,
}

impl Sessions {
    pub fn new<'a>(sockets: &mut SocketSet<'a>, buffers: &'a mut UdpBuffers) -> Self {
        let mut receive = buffers.rx.iter_mut().zip(&mut buffers.rx_meta);
        let mut transmit = buffers.tx.iter_mut().zip(&mut buffers.tx_meta);
        let entries = core::array::from_fn(|_| {
            let (rx, rx_meta) = receive.next().unwrap();
            let (tx, tx_meta) = transmit.next().unwrap();
            let socket = sockets.add(Socket::new(
                PacketBuffer::new(&mut rx_meta[..], &mut rx[..]),
                PacketBuffer::new(&mut tx_meta[..], &mut tx[..]),
            ));
            Entry { socket, id: 0, owner: 0, opens: 0, version: IpVersion::Ipv4, peer: None }
        });
        Self { entries, next: 1 }
    }

    fn find(&self, id: u32) -> Result<&Entry, u32> {
        self.entries.iter().find(|entry| entry.opens != 0 && entry.id == id).ok_or(EBADF)
    }

    pub fn exists(&self, id: u32) -> bool {
        self.find(id).is_ok()
    }

    pub fn version(&self, id: u32) -> Result<IpVersion, u32> {
        Ok(self.find(id)?.version)
    }

    pub fn ids(&self, version: IpVersion) -> impl Iterator<Item = u32> + '_ {
        self.entries.iter().filter(move |entry| entry.opens != 0 && entry.version == version).map(|entry| entry.id)
    }

    pub fn open(&mut self, id: u32, owner: u32) -> Result<(), u32> {
        let entry = self.entries.iter_mut().find(|entry| entry.opens != 0 && entry.id == id).ok_or(EBADF)?;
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
        *entry = Entry { socket: entry.socket, id, owner, opens: 1, version, peer: None };
        Ok(id)
    }

    pub fn close(&mut self, sockets: &mut SocketSet<'_>, id: u32) {
        if let Some(entry) = self.entries.iter_mut().find(|entry| entry.opens != 0 && entry.id == id) {
            entry.opens -= 1;
            if entry.opens == 0 {
                entry.peer = None;
                sockets.get_mut::<Socket>(entry.socket).close();
            }
        }
    }

    pub fn bind(&self, sockets: &mut SocketSet<'_>, id: u32, address: IpAddress, port: u16) -> Result<(), u32> {
        let entry = self.find(id)?;
        if address.version() != entry.version {
            return Err(EAFNOSUPPORT);
        }
        if sockets.get::<Socket>(entry.socket).is_open() {
            return Err(EINVAL);
        }
        let address = (!address.is_unspecified()).then_some(address);
        let busy = |port| self.entries.iter().any(|other| {
            let bound = sockets.get::<Socket>(other.socket).endpoint();
            // smoltcp can deliver broadcast/multicast to a wildcard socket of either family.
            bound.port == port && (entry.version != other.version
                || bound.addr == address || bound.addr.is_none() || address.is_none())
        });
        let port = if port == 0 {
            (FIRST_EPHEMERAL..FIRST_EPHEMERAL + UDP_SESSIONS as u16)
                .find(|port| !busy(*port)).ok_or(EADDRINUSE)?
        } else if busy(port) {
            return Err(EADDRINUSE);
        } else {
            port
        };
        sockets.get_mut::<Socket>(entry.socket).bind(IpListenEndpoint { addr: address, port }).map_err(|_| EINVAL)
    }

    pub fn connect(
        &mut self, sockets: &mut SocketSet<'_>, id: u32, address: IpEndpoint, source: Option<IpAddress>,
    ) -> Result<(), u32> {
        if address.port == 0 || address.addr.is_unspecified() {
            return Err(EINVAL);
        }
        let entry = self.find(id)?;
        if address.addr.version() != entry.version {
            return Err(EAFNOSUPPORT);
        }
        let endpoint = sockets.get::<Socket>(entry.socket).endpoint();
        let source = endpoint.addr.or(source).filter(|source| !source.is_unspecified()).ok_or(EADDRNOTAVAIL)?;
        if endpoint.port == 0 {
            self.bind(sockets, id, wildcard(entry.version), 0)?;
        }
        let entry = self.entries.iter_mut().find(|entry| entry.opens != 0 && entry.id == id).ok_or(EBADF)?;
        entry.peer = Some(Peer { address, source });
        Self::filter(sockets.get_mut::<Socket>(entry.socket), entry);
        Ok(())
    }

    pub fn disconnect(&mut self, id: u32) -> Result<(), u32> {
        let entry = self.entries.iter_mut().find(|entry| entry.opens != 0 && entry.id == id).ok_or(EBADF)?;
        entry.peer = None;
        Ok(())
    }

    pub fn local(&self, sockets: &SocketSet<'_>, id: u32) -> Result<IpEndpoint, u32> {
        let entry = self.find(id)?;
        let endpoint = sockets.get::<Socket>(entry.socket).endpoint();
        let address = endpoint.addr.unwrap_or_else(|| entry.peer.map_or(wildcard(entry.version), |peer| peer.source));
        Ok(IpEndpoint::new(address, endpoint.port))
    }

    pub fn remote(&self, id: u32) -> Result<IpEndpoint, u32> {
        self.find(id)?.peer.map(|peer| peer.address).ok_or(ENOTCONN)
    }

    fn filter(socket: &mut Socket<'_>, entry: &Entry) {
        while socket.peek().is_ok_and(|(_, metadata)| {
            metadata.endpoint.addr.version() != entry.version || entry.peer.is_some_and(|peer| {
                metadata.endpoint != peer.address || metadata.local_address != Some(peer.source)
            })
        }) {
            let _ = socket.recv();
        }
    }

    pub fn maintain(&self, sockets: &mut SocketSet<'_>) {
        for entry in &self.entries {
            if entry.opens != 0 {
                Self::filter(sockets.get_mut::<Socket>(entry.socket), entry);
            }
        }
    }

    pub fn readiness(&self, sockets: &mut SocketSet<'_>, id: u32) -> Result<(bool, bool), u32> {
        let entry = self.find(id)?;
        let socket = sockets.get_mut::<Socket>(entry.socket);
        Self::filter(socket, entry);
        Ok((socket.can_recv(), socket.can_send()))
    }

    pub fn send(&self, sockets: &mut SocketSet<'_>, id: u32, peer: IpEndpoint, bytes: &[u8]) -> Result<(), u32> {
        if peer.port == 0 || peer.addr.is_unspecified() {
            return Err(EINVAL);
        }
        let entry = self.find(id)?;
        if peer.addr.version() != entry.version {
            return Err(EAFNOSUPPORT);
        }
        let limit = if entry.version == IpVersion::Ipv6 { IPV6_PAYLOAD_MAX } else { UDP_PAYLOAD_MAX };
        if bytes.len() > limit {
            return Err(dcpu32_user::EMSGSIZE);
        }
        if !sockets.get::<Socket>(entry.socket).is_open() {
            self.bind(sockets, id, wildcard(entry.version), 0)?;
        }
        let mut metadata = UdpMetadata::from(peer);
        metadata.local_address = entry.peer.map(|selected| selected.source);
        sockets.get_mut::<Socket>(entry.socket).send_slice(bytes, metadata)
            .map_err(|error| match error {
                SendError::BufferFull => EAGAIN,
                SendError::Unaddressable => EINVAL,
            })
    }

    pub fn receive(
        &self, sockets: &mut SocketSet<'_>, id: u32,
        deliver: impl FnOnce(IpEndpoint, &[u8]) -> Result<usize, u32>,
    ) -> Result<usize, u32> {
        let entry = self.find(id)?;
        let socket = sockets.get_mut::<Socket>(entry.socket);
        Self::filter(socket, entry);
        let (bytes, metadata) = socket.peek().map_err(|_| EAGAIN)?;
        let size = deliver(metadata.endpoint, bytes)?;
        socket.recv().map_err(|_| EAGAIN)?;
        Ok(size)
    }
}

fn wildcard(version: IpVersion) -> IpAddress {
    match version {
        IpVersion::Ipv4 => Ipv4Addr::UNSPECIFIED.into(),
        IpVersion::Ipv6 => Ipv6Addr::UNSPECIFIED.into(),
    }
}
