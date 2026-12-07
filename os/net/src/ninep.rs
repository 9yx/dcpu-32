//! 9P2000.L entry adapter for the userspace network stack.

use core::{net::{IpAddr, Ipv4Addr, Ipv6Addr}, str};
use dcpu32_user::{
    dirent::{DT_CHR, DT_DIR, DT_REG},
    ninep::{DirectoryEntry, Qid, Tree},
    poll::{POLLERR, POLLHUP, POLLIN, POLLOUT, POLLRDNORM},
    socket::{InterfaceInfo, INTERFACE_BYTES},
    stat::{Stat, S_IFCHR, S_IFDIR, S_IFREG},
    EADDRNOTAVAIL, EINVAL, EISDIR, ENOBUFS, ENOENT, ENOTDIR, EPERM, O_ACCMODE, O_DIRECTORY, O_RDONLY, O_RDWR,
};
use smoltcp::{iface::{Interface, MulticastError, PollIngressSingleResult, PollResult, SocketStorage}, phy::Device, socket::tcp::State, time::Instant, wire::{IpAddress, IpEndpoint, IpVersion}};

use crate::{tcp::Sessions, udp::Sessions as UdpSessions, Readiness};
mod udp;
mod route;
pub use udp::UdpNode;
pub use crate::udp::{UdpBuffers, UDP_PAYLOAD_MAX, UDP_SESSIONS};
pub use crate::tcp::{BUFFER_BYTES, SESSIONS};

const DEVICE: u32 = 0x4e45_5400;
const POLL_BATCH: usize = 8;
const fn endpoint_size(version: IpVersion) -> usize {
    match version {
        IpVersion::Ipv4 => 6,
        IpVersion::Ipv6 => 18,
    }
}

fn encode_endpoint(socket: IpEndpoint, output: &mut [u8]) {
    let end = endpoint_size(socket.addr.version());
    match socket.addr {
        IpAddress::Ipv4(address) => output[..4].copy_from_slice(&address.octets()),
        IpAddress::Ipv6(address) => output[..16].copy_from_slice(&address.octets()),
    }
    output[end - 2..end].copy_from_slice(&socket.port.to_be_bytes());
}

fn address_and_port(endpoint: &str) -> Result<(IpAddress, u16), u32> {
    let (address, port) = endpoint.split_once('!').ok_or(EINVAL)?;
    let address = address.parse::<IpAddr>().map_err(|_| EINVAL)?;
    Ok((address.into(), port.parse().map_err(|_| EINVAL)?))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Node {
    Root,
    Interfaces,
    Route,
    Tcp(IpVersion),
    Clone(IpVersion),
    Connection(u32),
    Control(u32),
    Data(u32),
    Status(u32),
    Accept(u32),
    Local(u32),
    Remote(u32),
    ConnectResult(u32),
    SocketError(u32),
    Events(u32),
    NoDelay(u32),
    V6Only(u32),
    ReuseAddr(u32),
    Udp(UdpNode),
}

impl Node {
    fn kind(self) -> u8 {
        match self {
            Self::Root | Self::Tcp(_) | Self::Connection(_) => DT_DIR,
            Self::Data(_) => DT_CHR,
            Self::Udp(node) => node.kind(),
            _ => DT_REG,
        }
    }

    fn read_only(self) -> bool {
        matches!(self, Self::Interfaces | Self::Local(_) | Self::Remote(_) | Self::Status(_) | Self::ConnectResult(_) | Self::SocketError(_) | Self::Events(_)
            | Self::Udp(UdpNode::Local(_) | UdpNode::Remote(_) | UdpNode::Events(_)))
    }

    fn id(self) -> Option<u32> {
        match self {
            Self::Control(id) | Self::Data(id) | Self::Status(id) | Self::Accept(id)
            | Self::Connection(id) | Self::Local(id) | Self::Remote(id) | Self::ConnectResult(id) | Self::SocketError(id) | Self::Events(id)
            | Self::NoDelay(id) | Self::V6Only(id) | Self::ReuseAddr(id) => Some(id),
            _ => None,
        }
    }
}

pub struct TcpExport<'a, D> {
    sessions: Sessions<'a>,
    udp: Option<UdpSessions<'a>>,
    interface: Interface,
    identity: Option<InterfaceInfo>,
    route_reply: [u8; dcpu32_user::netlink::ROUTE_BYTES],
    route_length: usize,
    device: D,
    now: Instant,
    egress_first: bool,
    loopback_up: Option<bool>,
}

impl<'a, D: Device> TcpExport<'a, D> {
    pub fn new(
        interface: Interface, device: D,
        storage: &'a mut [SocketStorage<'a>],
        receive: &'a mut [[u8; BUFFER_BYTES]; SESSIONS],
        transmit: &'a mut [[u8; BUFFER_BYTES]; SESSIONS],
        port_entropy: fn() -> Result<u16, u32>,
    ) -> Self {
        let listen_ipv4 = interface.ipv4_addr().unwrap_or(Ipv4Addr::UNSPECIFIED);
        let listen_ipv6 = interface.ipv6_addr().unwrap_or(Ipv6Addr::UNSPECIFIED);
        Self {
            sessions: Sessions::new(storage, receive, transmit, listen_ipv4, listen_ipv6, port_entropy),
            udp: None, interface, identity: None, route_reply: [0; dcpu32_user::netlink::ROUTE_BYTES], route_length: 0, device, now: Instant::from_micros(0), egress_first: false, loopback_up: None,
        }
    }

    pub fn with_loopback(mut self) -> Self {
        self.identity = InterfaceInfo::new(1, b"lo");
        self.loopback_up = Some(false);
        self
    }

    fn has_ipv6(&self) -> bool {
        self.loopback_up.is_some() || self.interface.ipv6_addr().is_some()
    }

    pub fn with_identity(mut self, identity: InterfaceInfo) -> Self {
        self.identity = Some(identity);
        self
    }

    /// Serve another configured unicast address on wildcard IPv6 TCP listeners.
    /// Storage must include SESSIONS extra slots for the internal listeners.
    pub fn with_additional_tcp_binding(
        mut self,
        address: IpAddress,
        receive: &'a mut [[u8; BUFFER_BYTES]; SESSIONS],
        transmit: &'a mut [[u8; BUFFER_BYTES]; SESSIONS],
    ) -> Self {
        assert!(self.interface.has_ip_addr(address));
        self.sessions.add_listen_binding(address, receive, transmit);
        self
    }

    /// Enable UDP in the same socket set. Storage must include UDP_SESSIONS extra slots.
    pub fn with_udp(mut self, buffers: &'a mut UdpBuffers) -> Self {
        self.udp = Some(UdpSessions::new(&mut self.sessions.sockets, buffers, self.sessions.port_entropy));
        self
    }

    pub fn poll(&mut self, now: Instant) {
        if self.loopback_up == Some(false) { self.now = now; return; }
        self.interface.poll_maintenance(now);
        // Ingress can use the only transmit slot to send an immediate response.
        // Alternate first use of that slot between ingress and queued output.
        let egress_first = self.egress_first;
        self.egress_first = !egress_first;
        if egress_first {
            self.interface.poll_egress(now, &mut self.device, &mut self.sessions.sockets);
        }
        let mut active = self.sessions.observe_ingress(0);
        // Run socket maintenance and 9P requests between batches even with continuous ingress.
        for _ in 0..POLL_BATCH {
            match self.interface.poll_ingress_single(now, &mut self.device, &mut self.sessions.sockets) {
                PollIngressSingleResult::None => break,
                PollIngressSingleResult::PacketProcessed => {}
                PollIngressSingleResult::SocketStateChanged => {
                    active = self.sessions.observe_ingress(active);
                    if let Some(udp) = &mut self.udp {
                        udp.dispatch(&mut self.sessions.sockets, self.interface.ip_addrs());
                    }
                }
            }
        }
        for _ in usize::from(egress_first)..POLL_BATCH {
            if self.interface.poll_egress(now, &mut self.device, &mut self.sessions.sockets) == PollResult::None {
                break;
            }
        }
        self.now = now;
        self.sessions.maintain(now);
    }

    fn udp_control(&mut self, id: u32, input: &[u8]) -> Result<(), u32> {
        let mut words = str::from_utf8(input).map_err(|_| EINVAL)?.split_ascii_whitespace();
        let udp = self.udp.as_mut().ok_or(ENOENT)?;
        let sockets = &mut self.sessions.sockets;
        match (words.next(), words.next(), words.next(), words.next()) {
            (Some("bind"), Some(endpoint), None, None) => {
                let (address, port) = address_and_port(endpoint)?;
                let address = udp.native_address(id, address)?;
                if !address.is_unspecified()
                    && !address.is_multicast()
                    && !self.interface.has_ip_addr(address)
                {
                    return Err(EADDRNOTAVAIL);
                }
                udp.bind(sockets, id, address, port)
            }
            (Some("connect"), Some(endpoint), None, None) => {
                let (address, port) = address_and_port(endpoint)?;
                let address = udp.native_address(id, address)?;
                if address.is_unspecified() || port == 0 { return Err(EINVAL); }
                let source = self.interface.get_source_address(&address);
                udp.connect(sockets, id, IpEndpoint::new(address, port), source, self.interface.ip_addrs())
            }
            (Some("send-ready"), Some(endpoint), Some(count), None) => {
                let (address, port) = address_and_port(endpoint)?;
                let count = count.parse::<usize>().map_err(|_| EINVAL)?;
                udp.send_ready(sockets, id, IpEndpoint::new(address, port), count, self.interface.ip_addrs())
            }
            (Some("disconnect"), None, None, None) => udp.disconnect(id),
            (Some("shutdown"), Some(direction), None, None) => {
                let (receive, send) = shutdown_directions(direction)?;
                udp.shutdown(id, receive, send)
            }
            (Some(operation @ ("join" | "leave")), Some(group), interface, None) => {
                let group = IpAddress::from(group.parse::<IpAddr>().map_err(|_| EINVAL)?);
                if let Some(interface) = interface {
                    if group.version() != IpVersion::Ipv4 {
                        return Err(EINVAL);
                    }
                    let address = interface.parse::<Ipv4Addr>().map_err(|_| EINVAL)?;
                    if !address.is_unspecified() && !self.interface.has_ip_addr(address) {
                        return Err(dcpu32_user::ENODEV);
                    }
                }
                if operation == "join" {
                    udp.join(id, group, |group| {
                        if self.interface.has_multicast_group(group) {
                            return Ok(false);
                        }
                        self.interface.join_multicast_group(group).map_err(|error| match error {
                            MulticastError::GroupTableFull => ENOBUFS,
                            MulticastError::Unaddressable => EINVAL,
                        })?;
                        Ok(true)
                    })
                } else {
                    udp.leave(id, group, |group| {
                        let _ = self.interface.leave_multicast_group(group);
                    })
                }
            }
            _ => Err(EINVAL),
        }
    }

    fn control(&mut self, id: u32, input: &[u8]) -> Result<(), u32> {
        let mut words = str::from_utf8(input).map_err(|_| EINVAL)?.split_ascii_whitespace();
        match (words.next(), words.next(), words.next(), words.next()) {
            (Some("bind"), Some(endpoint), None, None) => {
                let (address, port) = address_and_port(endpoint)?;
                let address = self.sessions.native_address(id, address)?;
                let address = if address.is_unspecified() {
                    (address.version() != self.sessions.version(id)?).then_some(address)
                } else if self.interface.has_ip_addr(address) {
                    Some(address)
                } else {
                    return Err(EADDRNOTAVAIL);
                };
                self.sessions.bind(id, address, port)
            }
            (Some("listen"), Some(port), Some(backlog), None) => self.sessions.listen_queue(
                id, port.parse().map_err(|_| EINVAL)?, backlog.parse().map_err(|_| EINVAL)?,
            ),
            (Some("announce"), Some(port), None, None) => self.sessions.listen(id, port.parse().map_err(|_| EINVAL)?),
            (Some("connect"), Some(endpoint), None, None) => {
                let (address, port) = address_and_port(endpoint)?;
                let address = self.sessions.native_address(id, address)?;
                let source = if address.is_unspecified() { None } else { self.interface.get_source_address(&address) };
                self.sessions.connect(id, IpEndpoint::new(address, port), source, self.interface.context(), self.now)
            }
            (Some("shutdown"), Some(direction), None, None) => {
                let (receive, send) = shutdown_directions(direction)?;
                self.sessions.shutdown(id, receive, send)
            }
            (Some("hangup"), None, None, None) => self.sessions.hangup(id),
            _ => Err(EINVAL),
        }
    }
}

fn shutdown_directions(direction: &str) -> Result<(bool, bool), u32> {
    match direction {
        "read" => Ok((true, false)),
        "write" => Ok((false, true)),
        "both" => Ok((true, true)),
        _ => Err(EINVAL),
    }
}

fn event_bytes(ready: Readiness) -> [u8; 2] {
    let flags = (if ready.read { POLLIN | POLLRDNORM } else { 0 })
        | (if ready.write { POLLOUT } else { 0 })
        | (if ready.read_hangup { dcpu32_user::poll::POLLRDHUP } else { 0 })
        | (if ready.hangup { POLLHUP } else { 0 })
        | (if ready.error { POLLERR } else { 0 });
    flags.to_le_bytes()
}

impl<D: Device> Tree for TcpExport<'_, D> {
    type Node = Node;

    fn attach(&mut self, user: &[u8], uid: u32, export: &[u8]) -> Result<Node, u32> {
        if uid != 0 || user != b"root" {
            return Err(EPERM);
        }
        if !export.is_empty() {
            return Err(ENOENT);
        }
        Ok(Node::Root)
    }

    fn walk(&mut self, parent: Node, name: &[u8]) -> Result<Node, u32> {
        match (parent, name) {
            (Node::Root | Node::Tcp(_), b"..") => Ok(Node::Root),
            (Node::Root, b"route") if self.identity.is_some() => Ok(Node::Route),
            (Node::Root, b"interfaces") if self.identity.is_some() => Ok(Node::Interfaces),
            (Node::Root, b"tcp") => Ok(Node::Tcp(IpVersion::Ipv4)),
            (Node::Root, b"tcp6") if self.has_ipv6() => Ok(Node::Tcp(IpVersion::Ipv6)),
            (Node::Root, b"udp") if self.udp.is_some() => Ok(Node::Udp(UdpNode::Directory(IpVersion::Ipv4))),
            (Node::Root, b"udp6") if self.udp.is_some() && self.has_ipv6() =>
                Ok(Node::Udp(UdpNode::Directory(IpVersion::Ipv6))),
            (Node::Udp(UdpNode::Directory(_)), b"..") => Ok(Node::Root),
            (Node::Udp(node), name) => node.walk(self.udp.as_ref().ok_or(ENOENT)?, name).map(Node::Udp),
            (Node::Tcp(version), b"clone") => Ok(Node::Clone(version)),
            (Node::Tcp(version), name) => {
                let id = parse_id(name)?;
                (self.sessions.version(id) == Ok(version)).then_some(Node::Connection(id)).ok_or(ENOENT)
            }
            (Node::Connection(id), name) if self.sessions.exists(id) => match name {
                b".." => self.sessions.version(id).map(Node::Tcp),
                b"ctl" => Ok(Node::Control(id)),
                b"data" => Ok(Node::Data(id)),
                b"status" => Ok(Node::Status(id)),
                b"accept" => Ok(Node::Accept(id)),
                b"local" => Ok(Node::Local(id)),
                b"remote" => Ok(Node::Remote(id)),
                b"connect-result" => Ok(Node::ConnectResult(id)),
                b"error" => Ok(Node::SocketError(id)),
                b"events" => Ok(Node::Events(id)),
                b"nodelay" => Ok(Node::NoDelay(id)),
                b"v6only" if self.sessions.version(id) == Ok(IpVersion::Ipv6) => Ok(Node::V6Only(id)),
                b"reuseaddr" => Ok(Node::ReuseAddr(id)),
                _ => Err(ENOENT),
            },
            (Node::Root | Node::Connection(_), _) => Err(ENOENT),
            _ => Err(ENOTDIR),
        }
    }

    fn qid(&self, node: Node) -> Qid {
        let path = match node {
            Node::Root => 0,
            Node::Interfaces => 8 << 34,
            Node::Route => (8 << 34) | 1,
            Node::Tcp(IpVersion::Ipv4) => 1,
            Node::Clone(IpVersion::Ipv4) => 2,
            Node::Tcp(IpVersion::Ipv6) => 6 << 34,
            Node::Clone(IpVersion::Ipv6) => (6 << 34) | 1,
            Node::Connection(id) => u64::from(id) * 4,
            Node::Control(id) => u64::from(id) * 4 + 1,
            Node::Data(id) => u64::from(id) * 4 + 2,
            Node::Status(id) => u64::from(id) * 4 + 3,
            Node::Accept(id) => (1 << 34) | u64::from(id),
            Node::Local(id) => (2 << 34) | u64::from(id),
            Node::Remote(id) => (3 << 34) | u64::from(id),
            Node::ConnectResult(id) => (4 << 34) | u64::from(id),
            Node::Events(id) => (5 << 34) | u64::from(id),
            Node::NoDelay(id) => (7 << 34) | u64::from(id),
            Node::V6Only(id) => (9 << 34) | u64::from(id),
            Node::ReuseAddr(id) => (10 << 34) | u64::from(id),
            Node::SocketError(id) => (11 << 34) | u64::from(id),
            Node::Udp(node) => return node.qid(),
        };
        Qid::from_dirent(node.kind(), (u64::from(DEVICE) << 32) | path)
    }

    fn stat(&self, node: Node) -> Stat {
        let mode = match node.kind() {
            DT_DIR => S_IFDIR | 0o755,
            DT_CHR => S_IFCHR | 0o666,
            _ if node == Node::Route => S_IFREG | 0o600,
            // open_io checks the authenticated owner for every connection file.
            _ => S_IFREG | if node.read_only() { 0o444 } else { 0o666 },
        };
        let mut stat = Stat::device(DEVICE, self.qid(node).path, mode);
        stat.st_size = match node {
            Node::Interfaces => INTERFACE_BYTES as i64,
            Node::Local(id) | Node::Remote(id) => self.sessions.version(id)
                .map_or(0, |version| endpoint_size(version) as i64),
            Node::Udp(UdpNode::Local(id) | UdpNode::Remote(id)) => self.udp.as_ref()
                .and_then(|sessions| sessions.version(id).ok()).map_or(0, |version| endpoint_size(version) as i64),
            Node::ConnectResult(_) | Node::SocketError(_) => 4,
            Node::NoDelay(_) | Node::V6Only(_) | Node::ReuseAddr(_)
            | Node::Udp(UdpNode::V6Only(_) | UdpNode::Broadcast(_) | UdpNode::ReuseAddr(_)) => 1,
            Node::Events(_) | Node::Udp(UdpNode::Events(_)) => 2,
            _ => stat.st_size,
        };
        stat
    }

    fn stat_fs(&mut self, node: Node) -> Result<dcpu32_user::ninep::StatFs, u32> {
        self.getattr(node)?;
        Ok(dcpu32_user::ninep::StatFs {
            kind: DEVICE, block_size: 1, blocks: 0, blocks_free: 0, blocks_available: 0,
            files: 0, files_free: 0, id: u64::from(DEVICE), name_max: 255,
        })
    }

    fn getattr(&self, node: Node) -> Result<Stat, u32> {
        if let Node::Udp(node) = node {
            let sessions = self.udp.as_ref().ok_or(ENOENT)?;
            if node.id().is_some_and(|id| !sessions.exists(id)) {
                return Err(ENOENT);
            }
        } else if node.id().is_some_and(|id| !self.sessions.exists(id)) {
            return Err(ENOENT);
        }
        Ok(self.stat(node))
    }

    fn read_link(&mut self, _: Node, _: &mut [u8]) -> Result<usize, u32> {
        Err(EINVAL)
    }

    fn open(&mut self, node: Node, flags: u32) -> Result<(), u32> {
        self.getattr(node)?;
        let access = flags & O_ACCMODE;
        if node.kind() == DT_DIR {
            return if access == O_RDONLY { Ok(()) } else { Err(EISDIR) };
        }
        if flags & O_DIRECTORY != 0 {
            return Err(ENOTDIR);
        }
        if (matches!(node, Node::Clone(_) | Node::Accept(_) | Node::Udp(UdpNode::Clone(_))) && access != O_RDWR)
            || (node.read_only() && access != O_RDONLY)
        {
            return Err(EINVAL);
        }
        Ok(())
    }

    fn open_io(&mut self, node: Node, flags: u32, process: u32) -> Result<Node, u32> {
        self.open(node, flags)?;
        if node == Node::Route && process != dcpu32_os_abi::SERVER_PID { return Err(EPERM); }
        if process == 0 && node.kind() != DT_DIR {
            return Err(EPERM);
        }
        match node {
            Node::Udp(UdpNode::Clone(version)) => {
                let id = self.udp.as_mut().ok_or(ENOENT)?.allocate(version, process)?;
                Ok(Node::Udp(UdpNode::Control(id)))
            }
            Node::Udp(node) if node.kind() != DT_DIR => {
                self.udp.as_mut().ok_or(ENOENT)?.open(node.id().ok_or(EINVAL)?, process)?;
                Ok(Node::Udp(node))
            }
            Node::Clone(version) => Ok(Node::Control(self.sessions.allocate(version, process)?)),
            Node::Accept(id) => Ok(Node::Control(self.sessions.accept(id, process)?)),
            Node::Control(id) | Node::Data(id) | Node::Status(id) | Node::Local(id) | Node::Remote(id)
            | Node::ConnectResult(id) | Node::SocketError(id) | Node::Events(id) | Node::NoDelay(id) | Node::V6Only(id) | Node::ReuseAddr(id) => {
                self.sessions.open(id, process)?;
                Ok(node)
            }
            _ => Ok(node),
        }
    }

    fn stat_open(&self, _: Node, io: Node) -> Result<Stat, u32> {
        self.getattr(io)
    }

    fn close(&mut self, node: Node) {
        if let Node::Udp(UdpNode::Control(id) | UdpNode::Data(id) | UdpNode::Local(id) | UdpNode::Remote(id)
            | UdpNode::Events(id) | UdpNode::V6Only(id) | UdpNode::Broadcast(id) | UdpNode::ReuseAddr(id)) = node {
            if let Some(sessions) = &mut self.udp {
                sessions.close(&mut self.sessions.sockets, id, |group| {
                    let _ = self.interface.leave_multicast_group(group);
                });
            }
            return;
        }
        if let Node::Control(id) | Node::Data(id) | Node::Status(id) | Node::Local(id) | Node::Remote(id)
            | Node::ConnectResult(id) | Node::SocketError(id) | Node::Events(id) | Node::NoDelay(id) | Node::V6Only(id) | Node::ReuseAddr(id) = node {
            self.sessions.close(id);
        }
    }

    fn read(&mut self, node: Node, offset: u64, output: &mut [u8]) -> Result<usize, u32> {
        let mut digits = [0; 11];
        let mut endpoint = [0; endpoint_size(IpVersion::Ipv6)];
        let connect_result;
        let events;
        let nodelay;
        let v6only;
        let reuseaddr;
        let broadcast;
        let identity;
        let content: &[u8] = match node {
            Node::Route => &self.route_reply[..self.route_length],
            Node::Interfaces => {
                identity = self.identity.ok_or(ENOENT)?.to_wire();
                &identity
            }
            Node::Udp(UdpNode::Data(id)) => {
                if offset != 0 { return Err(EINVAL); }
                return self.udp.as_mut().ok_or(ENOENT)?.receive(id, |peer, bytes| {
                    udp::write_record(peer, bytes, output)
                });
            }
            Node::Udp(UdpNode::Control(id)) => {
                if !self.udp.as_ref().is_some_and(|sessions| sessions.exists(id)) { return Err(ENOENT); }
                digits[10] = b'\n';
                let start = decimal(id, &mut digits[..10]);
                &digits[start..]
            }
            Node::Udp(UdpNode::Local(id)) => {
                let address = self.udp.as_ref().ok_or(ENOENT)?.local(id)?;
                encode_endpoint(address, &mut endpoint);
                &endpoint[..endpoint_size(address.addr.version())]
            }
            Node::Udp(UdpNode::Remote(id)) => {
                let address = self.udp.as_ref().ok_or(ENOENT)?.remote(id)?;
                encode_endpoint(address, &mut endpoint);
                &endpoint[..endpoint_size(address.addr.version())]
            }
            Node::Udp(UdpNode::Events(id)) => {
                let ready = self.udp.as_mut().ok_or(ENOENT)?.readiness(&self.sessions.sockets, id)?;
                events = event_bytes(ready);
                &events
            }
            Node::Udp(UdpNode::V6Only(id)) => {
                v6only = [u8::from(self.udp.as_mut().ok_or(ENOENT)?.v6only(id, None)?)];
                &v6only
            }
            Node::Udp(UdpNode::Broadcast(id)) => {
                broadcast = [u8::from(self.udp.as_mut().ok_or(ENOENT)?.broadcast(id, None)?)];
                &broadcast
            }
            Node::Data(id) => return self.sessions.read(id, output),
            Node::Control(id) => {
                if !self.sessions.exists(id) {
                    return Err(ENOENT);
                }
                digits[10] = b'\n';
                let start = decimal(id, &mut digits[..10]);
                &digits[start..]
            }
            Node::Local(id) | Node::Remote(id) => {
                let address = self.sessions.endpoint(id, matches!(node, Node::Remote(_)))?;
                encode_endpoint(address, &mut endpoint);
                &endpoint[..endpoint_size(address.addr.version())]
            }
            Node::ConnectResult(id) => {
                connect_result = self.sessions.connect_status(id)?.to_le_bytes();
                &connect_result
            }
            Node::SocketError(id) => {
                if offset != 0 || output.len() < 4 {
                    return Err(EINVAL);
                }
                output[..4].copy_from_slice(&self.sessions.take_socket_error(id)?.to_le_bytes());
                return Ok(4);
            }
            Node::NoDelay(id) => {
                nodelay = [u8::from(self.sessions.nodelay(id, None)?)];
                &nodelay
            }
            Node::V6Only(id) => {
                v6only = [u8::from(self.sessions.v6only(id, None)?)];
                &v6only
            }
            Node::ReuseAddr(id) => {
                reuseaddr = [u8::from(self.sessions.reuseaddr(id, None)?)];
                &reuseaddr
            }
            Node::Udp(UdpNode::ReuseAddr(id)) => {
                reuseaddr = [u8::from(self.udp.as_mut().ok_or(ENOENT)?.reuseaddr(id, None)?)];
                &reuseaddr
            }
            Node::Events(id) => {
                events = event_bytes(self.sessions.readiness(id)?);
                &events
            }
            Node::Status(id) => self.sessions.listener_status(id)
                .unwrap_or(state_name(self.sessions.state(id)?)),
            _ => return Err(EISDIR),
        };
        let start = usize::try_from(offset).unwrap_or(usize::MAX).min(content.len());
        let length = output.len().min(content.len() - start);
        output[..length].copy_from_slice(&content[start..start + length]);
        Ok(length)
    }

    fn write(&mut self, node: Node, offset: u64, input: &[u8]) -> Result<usize, u32> {
        match node {
            Node::Route if offset == 0 => {
                self.route_length = route::exchange(&mut self.interface, &mut self.sessions, self.identity.ok_or(ENOENT)?,
                    self.device.capabilities().ip_mtu(), &mut self.loopback_up, input, &mut self.route_reply)?;
                Ok(input.len())
            }
            Node::Udp(UdpNode::Control(id)) if offset == 0 => self.udp_control(id, input).map(|()| input.len()),
            Node::Udp(UdpNode::V6Only(id)) if offset == 0 => match input {
                [value @ (0 | 1)] => self.udp.as_mut().ok_or(ENOENT)?.v6only(id, Some(*value != 0)).map(|_| 1),
                _ => Err(EINVAL),
            },
            Node::Udp(UdpNode::Broadcast(id)) if offset == 0 => match input {
                [value @ (0 | 1)] => self.udp.as_mut().ok_or(ENOENT)?.broadcast(id, Some(*value != 0)).map(|_| 1),
                _ => Err(EINVAL),
            },
            Node::Udp(UdpNode::Data(id)) if offset == 0 => {
                let sessions = self.udp.as_mut().ok_or(ENOENT)?;
                let (peer, bytes) = udp::split_record(sessions.version(id)?, input)?;
                sessions.send(&mut self.sessions.sockets, id, peer, bytes, self.interface.ip_addrs())?;
                Ok(input.len())
            }
            Node::Control(id) => self.control(id, input).map(|()| input.len()),
            Node::NoDelay(id) if offset == 0 => match input {
                [value @ (0 | 1)] => self.sessions.nodelay(id, Some(*value != 0)).map(|_| 1),
                _ => Err(EINVAL),
            },
            Node::V6Only(id) if offset == 0 => match input {
                [value @ (0 | 1)] => self.sessions.v6only(id, Some(*value != 0)).map(|_| 1),
                _ => Err(EINVAL),
            },
            Node::ReuseAddr(id) if offset == 0 => match input {
                [value @ (0 | 1)] => self.sessions.reuseaddr(id, Some(*value != 0)).map(|_| 1),
                _ => Err(EINVAL),
            },
            Node::Udp(UdpNode::ReuseAddr(id)) if offset == 0 => match input {
                [value @ (0 | 1)] => self.udp.as_mut().ok_or(ENOENT)?.reuseaddr(id, Some(*value != 0)).map(|_| 1),
                _ => Err(EINVAL),
            },
            Node::Data(id) => self.sessions.write(id, input),
            _ => Err(EINVAL),
        }
    }

    fn append(&mut self, node: Node, input: &[u8]) -> Result<usize, u32> {
        self.write(node, 0, input)
    }

    fn visit_directory(
        &mut self, node: Node, offset: u64, mut visit: impl FnMut(DirectoryEntry<'_>) -> bool,
    ) -> Result<(), u32> {
        let mut entry = |node: Node, next, name: &[u8]| {
            visit(DirectoryEntry { qid: self.qid(node), next, kind: node.kind(), name })
        };
        match node {
            Node::Root => {
                if offset == 0 && !entry(Node::Tcp(IpVersion::Ipv4), 1, b"tcp") { return Ok(()); }
                if offset < 2 && self.udp.is_some() {
                    if !entry(Node::Udp(UdpNode::Directory(IpVersion::Ipv4)), 2, b"udp") { return Ok(()); }
                }
                if offset < 3 && self.udp.is_some() && self.has_ipv6() {
                    if !entry(Node::Udp(UdpNode::Directory(IpVersion::Ipv6)), 3, b"udp6") { return Ok(()); }
                }
                if offset < 4 && self.has_ipv6() {
                    if !entry(Node::Tcp(IpVersion::Ipv6), 4, b"tcp6") { return Ok(()); }
                }
                if offset < 5 && self.identity.is_some() {
                    if !entry(Node::Interfaces, 5, b"interfaces") { return Ok(()); }
                }
                if offset < 6 && self.identity.is_some() { entry(Node::Route, 6, b"route"); }
            }
            Node::Tcp(version) => {
                if offset == 0 && !entry(Node::Clone(version), 1, b"clone") {
                    return Ok(());
                }
                let mut cookie = offset.max(1);
                while let Some(id) = self.sessions.ids(version).filter(|&id| u64::from(id) + 1 > cookie).min() {
                    let mut digits = [0; 10];
                    let start = decimal(id, &mut digits);
                    cookie = u64::from(id) + 1;
                    if !entry(Node::Connection(id), cookie, &digits[start..]) { break; }
                }
            }
            Node::Connection(id) if self.sessions.exists(id) => {
                for (index, (file, name)) in [
                    (Node::Control(id), b"ctl".as_slice()),
                    (Node::Data(id), b"data"),
                    (Node::Status(id), b"status"),
                    (Node::Accept(id), b"accept"),
                    (Node::Local(id), b"local"),
                    (Node::Remote(id), b"remote"),
                    (Node::ConnectResult(id), b"connect-result"),
                    (Node::Events(id), b"events"),
                    (Node::NoDelay(id), b"nodelay"),
                    (Node::V6Only(id), b"v6only"),
                    (Node::ReuseAddr(id), b"reuseaddr"),
                    (Node::SocketError(id), b"error"),
                ].into_iter().enumerate() {
                    if matches!(file, Node::V6Only(_)) && self.sessions.version(id) != Ok(IpVersion::Ipv6) {
                        continue;
                    }
                    let next = index as u64 + 1;
                    if next > offset && !entry(file, next, name) { break; }
                }
            }
            Node::Connection(_) => return Err(ENOENT),
            Node::Udp(node) => return node.visit(self.udp.as_ref().ok_or(ENOENT)?, offset, visit),
            _ => return Err(ENOTDIR),
        }
        Ok(())
    }
}

fn parse_id(name: &[u8]) -> Result<u32, u32> {
    if !matches!(name.first(), Some(b'1'..=b'9')) || !name.iter().all(u8::is_ascii_digit) {
        return Err(ENOENT);
    }
    str::from_utf8(name).map_err(|_| ENOENT)?.parse().map_err(|_| ENOENT)
}

fn decimal(mut value: u32, digits: &mut [u8]) -> usize {
    let mut at = digits.len();
    loop {
        at -= 1;
        digits[at] = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 { return at; }
    }
}

fn state_name(state: State) -> &'static [u8] {
    match state {
        State::Closed => b"closed\n",
        State::Listen => b"listen\n",
        State::SynSent | State::SynReceived => b"connecting\n",
        State::Established => b"established\n",
        State::CloseWait => b"close-wait\n",
        State::FinWait1 | State::FinWait2 | State::Closing | State::LastAck | State::TimeWait => b"closing\n",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use smoltcp::{iface::Config, phy::{DeviceCapabilities, Medium, RxToken, TxToken}, wire::{EthernetAddress, IpCidr}};

    #[derive(Default)]
    struct TestDevice {
        incoming: usize,
        first_transmit: Option<usize>,
    }
    struct EmptyFrame;

    impl RxToken for EmptyFrame {
        fn consume<R, F: FnOnce(&[u8]) -> R>(self, f: F) -> R { f(&[]) }
    }

    impl TxToken for EmptyFrame {
        fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, _: usize, _: F) -> R {
            panic!("unexpected transmission");
        }
    }

    impl Device for TestDevice {
        type RxToken<'a> = EmptyFrame;
        type TxToken<'a> = EmptyFrame;

        fn receive(&mut self, _: Instant) -> Option<(EmptyFrame, EmptyFrame)> {
            self.incoming = self.incoming.checked_sub(1)?;
            Some((EmptyFrame, EmptyFrame))
        }
        fn transmit(&mut self, _: Instant) -> Option<EmptyFrame> {
            self.first_transmit.get_or_insert(self.incoming);
            None
        }

        fn capabilities(&self) -> DeviceCapabilities {
            let mut capabilities = DeviceCapabilities::default();
            capabilities.medium = Medium::Ethernet;
            capabilities.max_transmission_unit = 1514;
            capabilities
        }
    }

    #[test]
    fn polling_leaves_work_for_the_next_turn_during_a_receive_burst() {
        let now = Instant::from_micros(0);
        for enable_udp in [false, true] {
            let mut device = TestDevice { incoming: 16, ..TestDevice::default() };
            let config = Config::new(EthernetAddress([2, 0, 0, 0, 0, 2]).into());
            let mut interface = Interface::new(config, &mut device, now);
            interface.update_ip_addrs(|addresses| {
                addresses.push(IpCidr::new(Ipv4Addr::new(10, 77, 0, 2).into(), 24)).unwrap();
            });
            let mut storage = [SocketStorage::EMPTY; SESSIONS + UDP_SESSIONS];
            let mut rx = [[0; BUFFER_BYTES]; SESSIONS];
            let mut tx = [[0; BUFFER_BYTES]; SESSIONS];
            let mut udp = UdpBuffers::new();
            let mut export = TcpExport::new(interface, device, &mut storage, &mut rx, &mut tx, || Ok(0));
            if enable_udp {
                export = export.with_udp(&mut udp);
            }
            let socket = export.open_io(Node::Clone(IpVersion::Ipv4), O_RDWR, 7).unwrap();
            export.write(socket, 0, b"connect 10.77.0.1!8080").unwrap();
            export.poll(now);
            assert_eq!(export.device.incoming, 8);
            assert_eq!(export.device.first_transmit.take(), Some(8));
            export.poll(now);
            assert_eq!(export.device.incoming, 0);
            assert_eq!(export.device.first_transmit, Some(8));
        }
    }

    #[test]
    fn route_file_is_broker_owned_and_rejects_malformed_requests_before_mutation() {
        let mut device = TestDevice::default();
        let config = Config::new(EthernetAddress([2,0,0,0,0,2]).into());
        let interface = Interface::new(config, &mut device, Instant::from_micros(0));
        let mut storage = [SocketStorage::EMPTY; SESSIONS];
        let mut rx = [[0; BUFFER_BYTES]; SESSIONS];
        let mut tx = [[0; BUFFER_BYTES]; SESSIONS];
        let mut export = TcpExport::new(interface, device, &mut storage, &mut rx, &mut tx, || Ok(0))
            .with_identity(InterfaceInfo::new(1,b"eth0").unwrap());
        assert!(matches!(export.open_io(Node::Route, O_RDWR, 37), Err(EPERM)));
        let node = export.open_io(Node::Route, O_RDWR, dcpu32_os_abi::SERVER_PID).unwrap();
        let mut request = [0; 40];
        request[8..12].copy_from_slice(&32u32.to_le_bytes());
        request[12..14].copy_from_slice(&dcpu32_user::netlink::RTM_NEWADDR.to_le_bytes());
        request[14..16].copy_from_slice(&0x605u16.to_le_bytes());
        request[24..32].copy_from_slice(&[2,24,0,0,1,0,0,0]);
        request[32..].copy_from_slice(&[8,0,2,0,10,77,0,3]);
        let mut response = [0; 96];
        for (privileged, attr_length, expected) in [(0,8,EPERM),(1,3,EINVAL),(1,8,0)] {
            request[0] = privileged;
            request[32] = attr_length;
            assert_eq!(export.write(node,0,&request), Ok(request.len()));
            assert!(export.read(node,0,&mut response).unwrap() >= 20);
            assert_eq!(i32::from_le_bytes(response[16..20].try_into().unwrap()), -(expected as i32));
            assert_eq!(export.interface.has_ip_addr(Ipv4Addr::new(10,77,0,3)), expected==0);
        }
    }

    #[test]
    fn connect_parses_ipv4_and_starts_a_single_outbound_connection() {
        let mut device = TestDevice::default();
        let config = Config::new(EthernetAddress([2, 0, 0, 0, 0, 2]).into());
        let mut interface = Interface::new(config, &mut device, Instant::from_micros(0));
        interface.update_ip_addrs(|addresses| {
            addresses.push(IpCidr::new(Ipv4Addr::new(10, 77, 0, 2).into(), 24)).unwrap();
        });
        let mut storage = [SocketStorage::EMPTY; SESSIONS];
        let mut rx = [[0; BUFFER_BYTES]; SESSIONS];
        let mut tx = [[0; BUFFER_BYTES]; SESSIONS];
        let mut export = TcpExport::new(interface, device, &mut storage, &mut rx, &mut tx, || Ok(0));
        let clone = Node::Clone(IpVersion::Ipv4);
        assert!(matches!(export.open_io(clone, O_RDWR, 0), Err(EPERM)));
        let control = export.open_io(clone, O_RDWR, 7).unwrap();
        assert_eq!(export.write(control, 0, b"connect 10.77.0.1!0"), Err(EINVAL));
        let id = control.id().unwrap();
        assert_eq!(export.write(control, 0, b"bind 10.77.0.3!0"), Err(EADDRNOTAVAIL));
        let bind = b"bind 10.77.0.2!0";
        assert_eq!(export.write(control, 0, bind), Ok(bind.len()));
        let mut endpoint = [0; 6];
        assert_eq!(export.read(Node::Local(id), 0, &mut endpoint), Ok(6));
        assert_eq!(endpoint, [10, 77, 0, 2, 0xc0, 0]);
        assert_eq!(export.read(Node::Remote(id), 0, &mut endpoint), Err(dcpu32_user::ENOTCONN));
        let connect = b"connect 10.77.0.1!8080";
        assert_eq!(export.write(control, 0, connect), Ok(connect.len()));
        assert_eq!(export.write(control, 0, connect), Err(dcpu32_user::EALREADY));
        let mut result = [0; 4];
        assert_eq!(export.read(Node::ConnectResult(id), 0, &mut result), Ok(4));
        assert_eq!(u32::from_le_bytes(result), dcpu32_user::EINPROGRESS);
        let mut status = [0; 32];
        assert_eq!(export.read(Node::Local(id), 4, &mut endpoint), Ok(2));
        assert_eq!(&endpoint[..2], &[0xc0, 0]);
        let size = export.read(Node::Status(id), 0, &mut status).unwrap();
        assert_eq!(&status[..size], b"connecting\n");
        export.poll(Instant::from_micros(30_000_000));
        assert_eq!(export.read(Node::ConnectResult(id), 0, &mut result), Ok(4));
        assert_eq!(u32::from_le_bytes(result), dcpu32_user::ETIMEDOUT);
    }
}
