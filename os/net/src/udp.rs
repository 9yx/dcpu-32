//! Bounded IPv4 datagram sessions sharing the network service's socket set.

use core::net::{Ipv4Addr, SocketAddrV4};

use dcpu32_user::{EADDRINUSE, EADDRNOTAVAIL, EAGAIN, EBADF, EINVAL, EMFILE, ENOTCONN, EOVERFLOW, EPERM};
use smoltcp::{
    iface::{SocketHandle, SocketSet},
    socket::udp::{PacketBuffer, PacketMetadata, SendError, Socket, UdpMetadata},
    wire::{IpAddress, IpEndpoint, IpListenEndpoint},
};

pub const UDP_SESSIONS: usize = 4;
pub use dcpu32_user::socket::IPV4_UDP_PAYLOAD_MAX as UDP_PAYLOAD_MAX;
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
    address: SocketAddrV4,
    source: Ipv4Addr,
}

struct Entry {
    socket: SocketHandle,
    id: u32,
    owner: u32,
    opens: u16,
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
            Entry { socket, id: 0, owner: 0, opens: 0, peer: None }
        });
        Self { entries, next: 1 }
    }

    fn find(&self, id: u32) -> Result<&Entry, u32> {
        self.entries.iter().find(|entry| entry.opens != 0 && entry.id == id).ok_or(EBADF)
    }

    pub fn exists(&self, id: u32) -> bool {
        self.find(id).is_ok()
    }

    pub fn ids(&self) -> impl Iterator<Item = u32> + '_ {
        self.entries.iter().filter(|entry| entry.opens != 0).map(|entry| entry.id)
    }

    pub fn open(&mut self, id: Option<u32>, owner: u32) -> Result<u32, u32> {
        if let Some(id) = id {
            let entry = self.entries.iter_mut().find(|entry| entry.opens != 0 && entry.id == id).ok_or(EBADF)?;
            if entry.owner != owner {
                return Err(EPERM);
            }
            entry.opens = entry.opens.checked_add(1).ok_or(EOVERFLOW)?;
            return Ok(id);
        }
        let entry = self.entries.iter_mut().find(|entry| entry.opens == 0).ok_or(EMFILE)?;
        let id = self.next;
        self.next = id.checked_add(1).ok_or(EOVERFLOW)?;
        *entry = Entry { socket: entry.socket, id, owner, opens: 1, peer: None };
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

    pub fn bind(&self, sockets: &mut SocketSet<'_>, id: u32, address: Ipv4Addr, port: u16) -> Result<(), u32> {
        let entry = self.find(id)?;
        if sockets.get::<Socket>(entry.socket).is_open() {
            return Err(EINVAL);
        }
        let address = (!address.is_unspecified()).then_some(IpAddress::Ipv4(address));
        let busy = |port| self.entries.iter().any(|entry| {
            let bound = sockets.get::<Socket>(entry.socket).endpoint();
            bound.port == port && (bound.addr == address || bound.addr.is_none() || address.is_none())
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
        &mut self, sockets: &mut SocketSet<'_>, id: u32, address: SocketAddrV4, source: Option<Ipv4Addr>,
    ) -> Result<(), u32> {
        if address.port() == 0 || address.ip().is_unspecified() {
            return Err(EINVAL);
        }
        let entry = self.find(id)?;
        let endpoint = sockets.get::<Socket>(entry.socket).endpoint();
        let source = match endpoint.addr {
            Some(IpAddress::Ipv4(source)) => source,
            None => source.ok_or(EADDRNOTAVAIL)?,
        };
        if endpoint.port == 0 {
            self.bind(sockets, id, Ipv4Addr::UNSPECIFIED, 0)?;
        }
        let entry = self.entries.iter_mut().find(|entry| entry.opens != 0 && entry.id == id).ok_or(EBADF)?;
        entry.peer = Some(Peer { address, source });
        Self::filter(sockets.get_mut::<Socket>(entry.socket), entry.peer);
        Ok(())
    }

    pub fn disconnect(&mut self, id: u32) -> Result<(), u32> {
        let entry = self.entries.iter_mut().find(|entry| entry.opens != 0 && entry.id == id).ok_or(EBADF)?;
        entry.peer = None;
        Ok(())
    }

    pub fn local(&self, sockets: &SocketSet<'_>, id: u32) -> Result<SocketAddrV4, u32> {
        let entry = self.find(id)?;
        let endpoint = sockets.get::<Socket>(entry.socket).endpoint();
        let IpAddress::Ipv4(address) = endpoint.addr.unwrap_or_else(|| {
            IpAddress::Ipv4(entry.peer.map_or(Ipv4Addr::UNSPECIFIED, |peer| peer.source))
        });
        Ok(SocketAddrV4::new(address, endpoint.port))
    }

    pub fn remote(&self, id: u32) -> Result<SocketAddrV4, u32> {
        self.find(id)?.peer.map(|peer| peer.address).ok_or(ENOTCONN)
    }

    fn filter(socket: &mut Socket<'_>, peer: Option<Peer>) {
        let Some(peer) = peer else { return; };
        let remote = IpEndpoint::new((*peer.address.ip()).into(), peer.address.port());
        let local = Some(IpAddress::Ipv4(peer.source));
        while socket.peek().is_ok_and(|(_, metadata)| metadata.endpoint != remote || metadata.local_address != local) {
            let _ = socket.recv();
        }
    }

    pub fn maintain(&self, sockets: &mut SocketSet<'_>) {
        for entry in &self.entries {
            if entry.peer.is_some() {
                Self::filter(sockets.get_mut::<Socket>(entry.socket), entry.peer);
            }
        }
    }

    pub fn readiness(&self, sockets: &mut SocketSet<'_>, id: u32) -> Result<(bool, bool), u32> {
        let entry = self.find(id)?;
        let socket = sockets.get_mut::<Socket>(entry.socket);
        Self::filter(socket, entry.peer);
        Ok((socket.can_recv(), socket.can_send()))
    }

    pub fn send(&self, sockets: &mut SocketSet<'_>, id: u32, peer: SocketAddrV4, bytes: &[u8]) -> Result<(), u32> {
        if peer.port() == 0 || peer.ip().is_unspecified() {
            return Err(EINVAL);
        }
        if bytes.len() > UDP_PAYLOAD_MAX {
            return Err(dcpu32_user::EMSGSIZE);
        }
        let entry = self.find(id)?;
        if !sockets.get::<Socket>(entry.socket).is_open() {
            self.bind(sockets, id, Ipv4Addr::UNSPECIFIED, 0)?;
        }
        let mut metadata = UdpMetadata::from(IpEndpoint::new((*peer.ip()).into(), peer.port()));
        metadata.local_address = entry.peer.map(|selected| IpAddress::Ipv4(selected.source));
        sockets.get_mut::<Socket>(entry.socket).send_slice(bytes, metadata)
            .map_err(|error| match error {
                SendError::BufferFull => EAGAIN,
                SendError::Unaddressable => EINVAL,
            })
    }

    pub fn receive(
        &self, sockets: &mut SocketSet<'_>, id: u32,
        deliver: impl FnOnce(SocketAddrV4, &[u8]) -> Result<usize, u32>,
    ) -> Result<usize, u32> {
        let entry = self.find(id)?;
        let socket = sockets.get_mut::<Socket>(entry.socket);
        Self::filter(socket, entry.peer);
        let (bytes, metadata) = socket.peek().map_err(|_| EAGAIN)?;
        let IpAddress::Ipv4(address) = metadata.endpoint.addr;
        let size = deliver(SocketAddrV4::new(address, metadata.endpoint.port), bytes)?;
        socket.recv().map_err(|_| EAGAIN)?;
        Ok(size)
    }
}
