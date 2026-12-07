//! 9P exchange adapter for guest TCP streams and UDP datagrams.

use core::{
    fmt::{self, Write},
    net::{Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV4, SocketAddrV6},
};

use super::{Client, Fid, Opened, Walk};
use crate::{poll::READ_EVENTS, socket::{InterfaceInfo, INTERFACE_BYTES, IPV4_UDP_PAYLOAD_MAX, udp_payload_limit},
    server::{InternetSocket, MulticastGroup, NetworkPort, STREAM_BYTES}, EAFNOSUPPORT, EBADF, ENODEV, ENOENT, ENFILE, EIO, O_RDONLY, O_RDWR, O_WRONLY};

const IPV4_HEADER: usize = 6;
const IPV6_HEADER: usize = 18;
const UDP_RECORD_BYTES: usize = IPV6_HEADER + IPV4_UDP_PAYLOAD_MAX;

const CONNECTIONS: usize = 4;

use super::client::{ClientState, MountExchange};
type Exchange = fn(&mut [u8], usize) -> Result<usize, u32>;

#[derive(Clone, Copy)]
struct Connection {
    control: Opened,
    data: Option<Opened>,
    events: Option<Opened>,
    read_start: usize,
    read_end: usize,
    name: [u8; 11],
    name_length: usize,
    kind: InternetSocket,
    peer: Option<SocketAddr>,
}

impl Connection {
    fn transport(&self) -> &[u8] {
        transport(self.kind)
    }

    fn name(&self) -> &[u8] {
        &self.name[..self.name_length]
    }

    fn datagram(&self) -> bool {
        self.kind.datagram()
    }

    fn ipv6(&self) -> bool {
        self.kind.ipv6()
    }

    fn header(&self) -> usize {
        if self.ipv6() { IPV6_HEADER } else { IPV4_HEADER }
    }
}

fn transport(socket: InternetSocket) -> &'static [u8] {
    match socket {
        InternetSocket::Tcp4 => b"tcp",
        InternetSocket::Tcp6 => b"tcp6",
        InternetSocket::Udp4 => b"udp",
        InternetSocket::Udp6 => b"udp6",
    }
}

pub struct NetworkMount<'a> {
    client: Client<'a, MountExchange>,
    root: Option<Fid>,
    identity: Option<InterfaceInfo>,
    connections: [Option<Connection>; CONNECTIONS],
    pending: [Option<(Connection, SocketAddr)>; CONNECTIONS],
    received: [[u8; UDP_RECORD_BYTES]; CONNECTIONS],
}

impl<'a> NetworkMount<'a> {
    pub const fn new(frame: &'a mut [u8], exchange: Exchange) -> Self {
        Self::with_exchange(frame, MountExchange::Direct(exchange))
    }

    pub const fn namespace(frame: &'a mut [u8], exchange: fn(usize, &mut [u8], usize) -> Result<usize, u32>, group: usize) -> Self {
        Self::with_exchange(frame, MountExchange::Namespace(group, exchange))
    }

    const fn with_exchange(frame: &'a mut [u8], transport: MountExchange) -> Self {
        Self { client: Client::with_state(frame, transport, ClientState::NEW), root: None, identity: None, connections: [None; CONNECTIONS], pending: [None; CONNECTIONS], received: [[0; UDP_RECORD_BYTES]; CONNECTIONS] }
    }

    fn scoped_address(&self, handle: u8, address: SocketAddr) -> Result<SocketAddr, u32> {
        if address.is_ipv6() != self.connection(handle)?.ipv6() {
            return Err(EAFNOSUPPORT);
        }
        let SocketAddr::V6(address) = address else { return Ok(address); };
        let index = self.interface_index();
        if address.scope_id() != 0 && address.scope_id() != index {
            return Err(ENODEV);
        }
        Ok(scoped_ipv6(*address.ip(), address.port(), index))
    }

    fn interface_index(&self) -> u32 {
        self.identity.as_ref().map_or(0, InterfaceInfo::index)
    }

    fn open_file(&mut self, path: &[&[u8]], flags: u32) -> Result<Opened, u32> {
        let root = match self.root {
            Some(root) => root,
            None => {
                self.client.negotiate().map_err(|error| {
                    if error == ENODEV { crate::EAFNOSUPPORT } else { error }
                })?;
                let (root, _) = self.client.attach(0, b"root", b"")?;
                self.root = Some(root);
                root
            }
        };
        let Walk::Complete { fid, .. } = self.client.walk(root, path)? else {
            return Err(ENOENT);
        };
        let result = self.client.open(fid, flags);
        if result.is_err() {
            let _ = self.client.clunk(fid);
        }
        result
    }

    fn connection(&self, handle: u8) -> Result<Connection, u32> {
        self.connections.get(handle as usize).copied().flatten().ok_or(EBADF)
    }

    fn claim(&mut self, path: &[&[u8]], kind: InternetSocket) -> Result<Connection, u32> {
        let control = self.open_file(path, O_RDWR)?;
        let mut name = [0; 11];
        let result = self.client.read(control, 0, &mut name).and_then(|length| {
            let id = name.get(..length).and_then(|bytes| bytes.strip_suffix(b"\n")).ok_or(EIO)?;
            if id.is_empty() || id[0] == b'0' || !id.iter().all(u8::is_ascii_digit) {
                return Err(EIO);
            }
            Ok(id.len())
        });
        match result {
            Ok(name_length) => Ok(Connection { control, data: None, events: None, read_start: 0, read_end: 0, name, name_length, kind, peer: None }),
            Err(error) => {
                let _ = self.client.clunk(control.fid);
                Err(error)
            }
        }
    }

    fn data(&mut self, handle: u8) -> Result<Opened, u32> {
        let connection = self.connection(handle)?;
        if let Some(data) = connection.data {
            return Ok(data);
        }
        let data = self.open_file(&[connection.transport(), connection.name(), b"data"], O_RDWR)?;
        self.connections[handle as usize].as_mut().expect("active socket").data = Some(data);
        Ok(data)
    }

    fn control(&mut self, handle: u8, command: fmt::Arguments<'_>) -> Result<(), u32> {
        let file = self.connection(handle)?.control;
        let mut line = Command { buffer: [0; 64], length: 0 };
        line.write_fmt(command).map_err(|_| EIO)?;
        let bytes = &line.buffer[..line.length];
        if self.client.write(file, 0, bytes)? == bytes.len() { Ok(()) } else { Err(EIO) }
    }

    fn read_socket_code(&mut self, handle: u8, name: &[u8]) -> Result<u32, u32> {
        let connection = self.connection(handle)?;
        let file = self.open_file(&[connection.transport(), connection.name(), name], O_RDONLY)?;
        let mut bytes = [0; 4];
        let result = self.client.read(file, 0, &mut bytes);
        let release = self.client.clunk(file.fid);
        if result? != bytes.len() {
            return Err(EIO);
        }
        release?;
        Ok(u32::from_le_bytes(bytes))
    }
}

impl NetworkPort for NetworkMount<'_> {
    fn route(&mut self, request: &[u8], reply: &mut [u8]) -> Result<usize,u32> {
        let file = self.open_file(&[b"route"], O_RDWR)?;
        let result = self.client.write(file,0,request).and_then(|n| {
            if n != request.len() { return Err(EIO); }
            self.client.read(file,0,reply)
        });
        let close = self.client.clunk(file.fid);
        let n = result?;
        close?;
        Ok(n)
    }
    fn interface(&mut self) -> Result<Option<InterfaceInfo>, u32> {
        if self.identity.is_none() {
            let file = match self.open_file(&[b"interfaces"], O_RDONLY) {
                Ok(file) => file,
                Err(ENOENT | EAFNOSUPPORT) => return Ok(None),
                Err(error) => return Err(error),
            };
            let mut bytes = [0; INTERFACE_BYTES];
            let result = self.client.read(file, 0, &mut bytes);
            let release = self.client.clunk(file.fid);
            if result? != bytes.len() { return Err(EIO); }
            release?;
            self.identity = Some(InterfaceInfo::from_wire(&bytes).ok_or(EIO)?);
        }
        Ok(self.identity)
    }

    fn open(&mut self, kind: InternetSocket) -> Result<u8, u32> {
        let slot = self.connections.iter().position(Option::is_none).ok_or(ENFILE)?;
        if kind.ipv6() { self.interface()?; }
        let connection = self.claim(&[transport(kind), b"clone"], kind)
            .map_err(|error| if kind.ipv6() && error == ENOENT { EAFNOSUPPORT } else { error })?;
        self.connections[slot] = Some(connection);
        Ok(slot as u8)
    }

    fn kind(&self, handle: u8) -> Result<InternetSocket, u32> {
        Ok(self.connection(handle)?.kind)
    }

    fn close(&mut self, handle: u8) {
        if let Some((pending, _)) = self.pending[handle as usize].take() {
            let _ = self.client.clunk(pending.control.fid);
        }
        if let Some(connection) = self.connections[handle as usize].take() {
            if let Some(data) = connection.data {
                let _ = self.client.clunk(data.fid);
            }
            if let Some(events) = connection.events {
                let _ = self.client.clunk(events.fid);
            }
            let _ = self.client.clunk(connection.control.fid);
        }
    }

    fn accept(
        &mut self, listener: u8, deliver_peer: &mut dyn FnMut(SocketAddr) -> Result<(), u32>,
    ) -> Result<u8, u32> {
        let slot = self.connections.iter().position(Option::is_none).ok_or(ENFILE)?;
        let parent = self.connection(listener)?;
        let listener = listener as usize;
        let (connection, peer) = match self.pending[listener] {
            Some(pending) => pending,
            None => {
                let connection = self.claim(&[parent.transport(), parent.name(), b"accept"], parent.kind)?;
                let peer = match self.read_endpoint(connection, true) {
                    Ok(peer) => peer,
                    Err(error) => {
                        let _ = self.client.clunk(connection.control.fid);
                        return Err(if error == crate::ENOTCONN { crate::ECONNABORTED } else { error });
                    }
                };
                self.pending[listener] = Some((connection, peer));
                (connection, peer)
            }
        };
        // Keep the accepted fid with the listener if the caller's buffer rejects the address.
        deliver_peer(peer)?;
        self.pending[listener] = None;
        self.connections[slot] = Some(connection);
        Ok(slot as u8)
    }

    fn receive(
        &mut self, handle: u8, count: usize, peek: bool,
        deliver: &mut dyn FnMut(&[u8]) -> Result<(), u32>,
    ) -> Result<usize, u32> {
        let data = self.data(handle)?;
        let slot = handle as usize;
        let connection = self.connections[slot].as_mut().expect("active socket");
        if connection.read_start == connection.read_end {
            let limit = count.min(STREAM_BYTES);
            let received = self.client.read(data, 0, &mut self.received[slot][..limit])?;
            connection.read_start = 0;
            connection.read_end = received;
        }
        let end = (connection.read_start + count).min(connection.read_end);
        let bytes = &self.received[slot][connection.read_start..end];
        if !bytes.is_empty() {
            deliver(bytes)?;
        }
        if !peek {
            connection.read_start = end;
        }
        Ok(bytes.len())
    }

    fn send(&mut self, handle: u8, bytes: &[u8]) -> Result<usize, u32> {
        let data = self.data(handle)?;
        if bytes.is_empty() {
            self.client.write_empty(data)
        } else {
            self.client.write(data, 0, bytes)
        }
    }

    fn datagram_send_ready(&mut self, handle: u8, peer: SocketAddr, count: usize) -> Result<(), u32> {
        let peer = self.scoped_address(handle, peer)?;
        self.control(handle, format_args!("send-ready {}!{} {}", peer.ip(), peer.port(), count))
    }

    fn send_datagram(&mut self, handle: u8, peer: SocketAddr, bytes: &[u8]) -> Result<(), u32> {
        let connection = self.connection(handle)?;
        let peer = self.scoped_address(handle, peer)?;
        if bytes.len() > udp_payload_limit(peer) {
            return Err(crate::EMSGSIZE);
        }
        let data = self.data(handle)?;
        let mut record = [0; UDP_RECORD_BYTES];
        let header = connection.header();
        match peer {
            SocketAddr::V4(peer) => record[..4].copy_from_slice(&peer.ip().octets()),
            SocketAddr::V6(peer) => record[..16].copy_from_slice(&peer.ip().octets()),
        }
        record[header - 2..header].copy_from_slice(&peer.port().to_be_bytes());
        let length = header + bytes.len();
        record[header..length].copy_from_slice(bytes);
        if self.client.write(data, 0, &record[..length])? == length { Ok(()) } else { Err(EIO) }
    }

    fn receive_datagram(
        &mut self, handle: u8, peek: bool, deliver: &mut dyn FnMut(SocketAddr, &[u8]) -> Result<(), u32>,
    ) -> Result<(), u32> {
        let data = self.data(handle)?;
        let slot = handle as usize;
        let scope = self.interface_index();
        let connection = self.connections[slot].as_mut().expect("active socket");
        let record = &mut self.received[slot];
        let header = connection.header();
        let length = if connection.read_end == 0 {
            self.client.read(data, 0, record)?
        } else {
            connection.read_end
        };
        if length == 0 {
            return Ok(());
        }
        if length < header {
            return Err(EIO);
        }
        let peer = decode_endpoint(&record[..header], scope);
        if length > header + udp_payload_limit(peer) {
            return Err(EIO);
        }
        connection.read_end = length;
        deliver(peer, &record[header..length])?;
        if !peek {
            connection.read_end = 0;
        }
        Ok(())
    }

    fn connect(&mut self, handle: u8, address: SocketAddr) -> Result<(), u32> {
        let address = self.scoped_address(handle, address)?;
        self.control(handle, format_args!("connect {}!{}", address.ip(), address.port()))?;
        let slot = handle as usize;
        let scope = self.interface_index();
        let connection = self.connections[slot].as_mut().expect("active socket");
        if connection.datagram() {
            connection.peer = Some(address);
            if connection.read_end != 0 && decode_endpoint(&self.received[slot][..connection.header()], scope) != address {
                connection.read_end = 0;
            }
        }
        Ok(())
    }

    fn disconnect_datagram(&mut self, handle: u8) -> Result<(), u32> {
        self.control(handle, format_args!("disconnect"))?;
        self.connections[handle as usize].as_mut().expect("active socket").peer = None;
        Ok(())
    }

    fn connect_status(&mut self, handle: u8) -> Result<u32, u32> {
        self.read_socket_code(handle, b"connect-result")
    }

    fn socket_error(&mut self, handle: u8) -> Result<u32, u32> {
        if self.connection(handle)?.datagram() {
            return Ok(0);
        }
        self.read_socket_code(handle, b"error")
    }

    fn tcp_nodelay(&mut self, handle: u8, value: Option<bool>) -> Result<bool, u32> {
        self.boolean_option(handle, b"nodelay", value)
    }

    fn v6only(&mut self, handle: u8, value: Option<bool>) -> Result<bool, u32> {
        self.boolean_option(handle, b"v6only", value)
    }

    fn udp_broadcast(&mut self, handle: u8, value: Option<bool>) -> Result<bool, u32> {
        self.boolean_option(handle, b"broadcast", value)
    }

    fn multicast_membership(&mut self, handle: u8, membership: MulticastGroup, join: bool) -> Result<(), u32> {
        let connection = self.connection(handle)?;
        if !connection.datagram() {
            return Err(crate::ENOPROTOOPT);
        }
        let command = if join { "join" } else { "leave" };
        match membership {
            MulticastGroup::V4 { group, interface } if !connection.ipv6() => {
                if !group.is_multicast() {
                    return Err(crate::EINVAL);
                }
                self.control(handle, format_args!("{command} {group} {interface}"))
            }
            MulticastGroup::V6 { group, index } if connection.ipv6() => {
                if index != 0 && index != self.interface_index() {
                    return Err(ENODEV);
                }
                if !group.is_multicast() {
                    return Err(crate::EINVAL);
                }
                self.control(handle, format_args!("{command} {group}"))
            }
            _ => Err(crate::ENOPROTOOPT),
        }
    }

    fn reuseaddr(&mut self, handle: u8, value: Option<bool>) -> Result<bool, u32> {
        self.boolean_option(handle, b"reuseaddr", value)
    }

    fn events(&mut self, handle: u8) -> Result<i16, u32> {
        let connection = self.connection(handle)?;
        let slot = handle as usize;
        let file = match connection.events {
            Some(file) => file,
            None => {
                let file = self.open_file(&[connection.transport(), connection.name(), b"events"], O_RDONLY)?;
                self.connections[slot].as_mut().expect("active socket").events = Some(file);
                file
            }
        };
        let mut bytes = [0; 2];
        if self.client.read(file, 0, &mut bytes)? != bytes.len() {
            return Err(EIO);
        }
        let mut events = i16::from_le_bytes(bytes);
        if connection.read_start != connection.read_end || self.pending[slot].is_some() {
            events |= READ_EVENTS;
        }
        Ok(events)
    }

    fn shutdown(&mut self, handle: u8, receive: bool, send: bool) -> Result<(), u32> {
        let direction = match (receive, send) {
            (true, false) => "read",
            (false, true) => "write",
            (true, true) => "both",
            (false, false) => return Err(crate::EINVAL),
        };
        self.control(handle, format_args!("shutdown {direction}"))?;
        if receive && !self.connection(handle)?.datagram() {
            let connection = self.connections[handle as usize].as_mut().expect("active socket");
            connection.read_start = 0;
            connection.read_end = 0;
        }
        Ok(())
    }

    fn bind(&mut self, handle: u8, address: SocketAddr) -> Result<(), u32> {
        let address = self.scoped_address(handle, address)?;
        self.control(handle, format_args!("bind {}!{}", address.ip(), address.port()))
    }

    fn listen(&mut self, handle: u8, backlog: i32) -> Result<(), u32> {
        let mut local = self.endpoint(handle, false)?;
        if local.port() == 0 {
            self.bind(handle, local)?;
            local = self.endpoint(handle, false)?;
        }
        self.control(handle, format_args!("listen {} {}", local.port(), backlog.max(0)))
    }

    fn endpoint(&mut self, handle: u8, peer: bool) -> Result<SocketAddr, u32> {
        self.read_endpoint(self.connection(handle)?, peer)
    }
}

impl NetworkMount<'_> {
    fn boolean_option(&mut self, handle: u8, name: &[u8], value: Option<bool>) -> Result<bool, u32> {
        let connection = self.connection(handle)?;
        let flags = if value.is_some() { O_WRONLY } else { O_RDONLY };
        let file = self.open_file(&[connection.transport(), connection.name(), name], flags)?;
        let mut bytes = [u8::from(value.unwrap_or(false))];
        let transfer = if value.is_some() {
            self.client.write(file, 0, &bytes)
        } else {
            self.client.read(file, 0, &mut bytes)
        };
        let release = self.client.clunk(file.fid);
        if transfer? != 1 || bytes[0] > 1 {
            return Err(EIO);
        }
        release?;
        Ok(bytes[0] != 0)
    }

    fn read_endpoint(&mut self, connection: Connection, peer: bool) -> Result<SocketAddr, u32> {
        let name = if peer { b"remote".as_slice() } else { b"local" };
        if peer && connection.datagram() {
            return connection.peer.ok_or(crate::ENOTCONN);
        }
        let file = self.open_file(&[connection.transport(), connection.name(), name], O_RDONLY)?;
        let mut buffer = [0; IPV6_HEADER];
        let bytes = &mut buffer[..connection.header()];
        let result = self.client.read(file, 0, bytes);
        let release = self.client.clunk(file.fid);
        if result? != bytes.len() {
            return Err(EIO);
        }
        release?;
        Ok(decode_endpoint(bytes, self.interface_index()))
    }
}

fn decode_endpoint(bytes: &[u8], scope: u32) -> SocketAddr {
    let port = u16::from_be_bytes(bytes[bytes.len() - 2..].try_into().unwrap());
    if bytes.len() == IPV6_HEADER {
        let ip = Ipv6Addr::from(<[u8; 16]>::try_from(&bytes[..16]).unwrap());
        scoped_ipv6(ip, port, scope)
    } else {
        SocketAddrV4::new(Ipv4Addr::new(bytes[0], bytes[1], bytes[2], bytes[3]), port).into()
    }
}

fn scoped_ipv6(ip: Ipv6Addr, port: u16, index: u32) -> SocketAddr {
    let scope = if ip.is_unicast_link_local() { index } else { 0 };
    SocketAddrV6::new(ip, port, 0, scope).into()
}

struct Command {
    buffer: [u8; 64],
    length: usize,
}

impl Write for Command {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let end = self.length + text.len();
        self.buffer.get_mut(self.length..end).ok_or(fmt::Error)?.copy_from_slice(text.as_bytes());
        self.length = end;
        Ok(())
    }
}

mod namespaces;
pub use namespaces::NetworkNamespaces;
