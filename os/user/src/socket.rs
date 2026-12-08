//! Socket ABI and address encoding.
use core::net::{Ipv6Addr, SocketAddr, SocketAddrV6};

mod interface;
pub use interface::{InterfaceInfo, IF_NAMESIZE, INTERFACE_BYTES};
#[cfg(target_arch = "dcpu32")]
pub use interface::network_interface;

use crate::{
    EAFNOSUPPORT, EINVAL, EPROTONOSUPPORT, EPROTOTYPE, O_CLOEXEC, O_CLOFORK, O_NONBLOCK,
};
#[cfg(target_arch = "dcpu32")]
mod message;
#[cfg(target_arch = "dcpu32")]
pub use message::{
    recvmsg, recvmsg_from, recvmsg_from_ipv4, recvmsg_from_ipv6, recvmsg_with_rights, sendmsg,
    sendmsg_to, sendmsg_to_ipv4, sendmsg_to_ipv6,
    sendmsg_with_rights, ReceivedMessage,
};
#[cfg(target_arch = "dcpu32")]
pub use message::sendmsg_netlink;
#[cfg(target_arch = "dcpu32")]
pub(crate) use message::{recvmsg_from_raw, recvmsg_raw, sendmsg_raw, sendmsg_to_raw};
#[cfg(target_arch = "dcpu32")]
use crate::{
    client::restart_deferred,
    pthread::cancellation::pthread_testcancel,
    protocol::{
        CANCELLABLE_IO, READ_PIPE, SHUTDOWN, SOCKET, SOCKETPAIR, SOCKET_ACCEPT, SOCKET_BIND, SOCKET_CONNECT,
        SOCKET_ACCEPT_FLAGS_SHIFT, SOCKET_CONNECT_WAIT, SOCKET_GETOPT, SOCKET_LISTEN, SOCKET_NAME, SOCKET_SETOPT,
        SOCKET_DISCONNECT, SOCKET_DONTWAIT, SOCKET_PEER, SOCKET_RECV, SOCKET_RECV_DEADLINE,
        SOCKET_RECV_FULL_LENGTH, SOCKET_SEND, SOCKET_SEND_CAPPED, SOCKET_SEND_EOR, SOCKET_SET_TIMEOUT,
    },
    select::Timeval,
    transport::{call, call_buffer, call_buffer_words, call_read_buffer, call_words},
    uio::IoVec,
    EDOM, EIO, EMSGSIZE, ENOPROTOOPT, ENOTCONN, EOPNOTSUPP,
};
#[cfg(target_arch = "dcpu32")]
use dcpu32_os_abi::{signal::RESTART_DEFERRED, IO_BUFFER_MAX};

pub const AF_UNSPEC: i32 = 0;
pub const AF_UNIX: i32 = 1;
pub const AF_LOCAL: i32 = AF_UNIX;
pub const AF_INET: i32 = 2;
pub const AF_INET6: i32 = 10;
pub const IPPROTO_IP: i32 = 0;
pub const IP_ADD_MEMBERSHIP: i32 = 35;
pub const IP_DROP_MEMBERSHIP: i32 = 36;
pub const IPPROTO_TCP: i32 = 6;
pub const TCP_NODELAY: i32 = 1;
pub const IPPROTO_UDP: i32 = 17;
pub const IPPROTO_IPV6: i32 = 41;
pub const IPV6_JOIN_GROUP: i32 = 20;
pub const IPV6_LEAVE_GROUP: i32 = 21;
pub const IPV6_V6ONLY: i32 = 26;
pub const IPV4_UDP_PAYLOAD_MAX: usize = 1472;
pub const IPV6_UDP_PAYLOAD_MAX: usize = 1452;

pub(crate) fn udp_payload_limit(address: SocketAddr) -> usize {
    match address {
        SocketAddr::V6(address) if address.ip().to_ipv4_mapped().is_none() => IPV6_UDP_PAYLOAD_MAX,
        _ => IPV4_UDP_PAYLOAD_MAX,
    }
}
pub(crate) const IPV4_ADDRESS_BYTES: usize = 16;
pub(crate) const IPV6_ADDRESS_BYTES: usize = 28;

pub(crate) fn decode_ipv4(bytes: &[u8]) -> Result<core::net::SocketAddrV4, u32> {
    let bytes: &[u8; IPV4_ADDRESS_BYTES] = bytes.try_into().map_err(|_| EINVAL)?;
    if u16::from_le_bytes([bytes[0], bytes[1]]) != AF_INET as u16 {
        return Err(EAFNOSUPPORT);
    }
    let ip = core::net::Ipv4Addr::new(bytes[4], bytes[5], bytes[6], bytes[7]);
    Ok(core::net::SocketAddrV4::new(ip, u16::from_be_bytes([bytes[2], bytes[3]])))
}

pub(crate) fn encode_ipv4(address: core::net::SocketAddrV4) -> [u8; IPV4_ADDRESS_BYTES] {
    let mut bytes = [0; IPV4_ADDRESS_BYTES];
    bytes[..2].copy_from_slice(&(AF_INET as u16).to_le_bytes());
    bytes[2..4].copy_from_slice(&address.port().to_be_bytes());
    bytes[4..8].copy_from_slice(&address.ip().octets());
    bytes
}

pub(crate) fn decode_ipv6(bytes: &[u8]) -> Result<SocketAddrV6, u32> {
    let bytes: &[u8; IPV6_ADDRESS_BYTES] = bytes.try_into().map_err(|_| EINVAL)?;
    if u16::from_le_bytes([bytes[0], bytes[1]]) != AF_INET6 as u16 {
        return Err(EAFNOSUPPORT);
    }
    let port = u16::from_be_bytes([bytes[2], bytes[3]]);
    let address = Ipv6Addr::from(<[u8; 16]>::try_from(&bytes[8..24]).unwrap());
    let scope = u32::from_le_bytes(bytes[24..28].try_into().unwrap());
    // Flow information is reserved by the guest IPv6 stack.
    Ok(SocketAddrV6::new(address, port, 0, scope))
}

pub(crate) fn encode_ipv6(address: SocketAddrV6) -> [u8; IPV6_ADDRESS_BYTES] {
    let mut bytes = [0; IPV6_ADDRESS_BYTES];
    bytes[..2].copy_from_slice(&(AF_INET6 as u16).to_le_bytes());
    bytes[2..4].copy_from_slice(&address.port().to_be_bytes());
    bytes[8..24].copy_from_slice(&address.ip().octets());
    bytes[24..28].copy_from_slice(&address.scope_id().to_le_bytes());
    bytes
}

pub(crate) fn internet_address_bytes(family: u16) -> Option<usize> {
    match i32::from(family) {
        AF_INET => Some(IPV4_ADDRESS_BYTES),
        AF_INET6 => Some(IPV6_ADDRESS_BYTES),
        _ => None,
    }
}

pub(crate) fn decode_internet(bytes: &[u8]) -> Result<SocketAddr, u32> {
    let family: [u8; 2] = bytes.get(..2).ok_or(EINVAL)?.try_into().unwrap();
    match i32::from(u16::from_le_bytes(family)) {
        AF_INET => decode_ipv4(bytes).map(SocketAddr::V4),
        AF_INET6 => decode_ipv6(bytes).map(SocketAddr::V6),
        _ => Err(EAFNOSUPPORT),
    }
}

pub(crate) fn with_internet_bytes<T>(address: SocketAddr, access: impl FnOnce(&[u8]) -> T) -> T {
    match address {
        SocketAddr::V4(address) => access(&encode_ipv4(address)),
        SocketAddr::V6(address) => access(&encode_ipv6(address)),
    }
}

#[cfg(target_arch = "dcpu32")]
#[derive(Clone, Copy)]
pub(crate) enum DatagramAddress {
    Unix(UnixAddress),
    Netlink(crate::netlink::Address),
    Internet(SocketAddr),
}

#[cfg(target_arch = "dcpu32")]
impl DatagramAddress {
    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, u32> {
        match bytes.get(..2).map(|family| u16::from_le_bytes([family[0], family[1]]) as i32) {
            Some(AF_INET | AF_INET6) => decode_internet(bytes).map(Self::Internet),
            Some(crate::netlink::AF_NETLINK) => crate::netlink::Address::decode(bytes).map(Self::Netlink),
            Some(AF_UNIX) => UnixAddress::decode(bytes).map(Self::Unix),
            _ => Err(EAFNOSUPPORT),
        }
    }

    pub(crate) fn with_bytes<T>(self, access: impl FnOnce(&[u8]) -> T) -> T {
        match self {
            Self::Unix(address) => access(address.bytes()),
            Self::Netlink(address) => access(&address.bytes()),
            Self::Internet(address) => with_internet_bytes(address, access),
        }
    }

    fn unix(self) -> Result<UnixAddress, u32> {
        match self {
            Self::Unix(address) => Ok(address),
            _ => Err(EAFNOSUPPORT),
        }
    }

    fn ipv4(self) -> Result<core::net::SocketAddrV4, u32> {
        match self {
            Self::Internet(SocketAddr::V4(address)) => Ok(address),
            _ => Err(EAFNOSUPPORT),
        }
    }

    fn ipv6(self) -> Result<SocketAddrV6, u32> {
        match self {
            Self::Internet(SocketAddr::V6(address)) => Ok(address),
            _ => Err(EAFNOSUPPORT),
        }
    }
}

pub const SOCK_STREAM: i32 = 1;
pub const SOCK_DGRAM: i32 = 2;
pub const SOCK_SEQPACKET: i32 = 5;
pub const SOCK_NONBLOCK: i32 = O_NONBLOCK as i32;
pub const SOCK_CLOEXEC: i32 = O_CLOEXEC as i32;
pub const SOCK_CLOFORK: i32 = O_CLOFORK as i32;
pub(crate) const SOCKET_FLAGS: u32 = O_CLOEXEC | O_CLOFORK | O_NONBLOCK;
pub const SHUT_RD: i32 = 0;
pub const SHUT_WR: i32 = 1;
pub const SHUT_RDWR: i32 = 2;
pub const MSG_OOB: i32 = 0x0001;
pub const MSG_PEEK: i32 = 0x0002;
pub const MSG_CTRUNC: i32 = 0x0008;
pub const MSG_TRUNC: i32 = 0x0020;
pub const MSG_DONTWAIT: i32 = 0x0040;
pub const MSG_EOR: i32 = 0x0080;
pub const MSG_WAITALL: i32 = 0x0100;
pub const MSG_NOSIGNAL: i32 = 0x4000;
pub const MSG_CMSG_CLOFORK: i32 = 0x2000_0000;
pub const MSG_CMSG_CLOEXEC: i32 = 0x4000_0000;

pub const SOL_SOCKET: i32 = 1;
pub const SCM_RIGHTS: i32 = 1;
pub const SCM_MAX_FD: usize = 32;
pub const SO_ATTACH_BPF:i32=50;
pub const SO_DETACH_BPF:i32=27;
pub const SO_REUSEADDR: i32 = 2;
pub const SO_TYPE: i32 = 3;
pub const SO_ERROR: i32 = 4;
pub const SO_BROADCAST: i32 = 6;
pub const SO_SNDBUF: i32 = 7;
pub const SO_RCVBUF: i32 = 8;
pub const SO_RCVTIMEO: i32 = 20;
pub const SO_SNDTIMEO: i32 = 21;
pub const SO_ACCEPTCONN: i32 = 30;
pub const SOMAXCONN: usize = 8;
pub const UNIX_PATH_MAX: usize = 108;
pub(crate) const ADDRESS_BYTES: usize = 2 + UNIX_PATH_MAX;
pub(crate) const DATAGRAM_PREFIX: usize = 1 + ADDRESS_BYTES;
pub(crate) const DATAGRAM_METADATA_MAX: usize = DATAGRAM_PREFIX + SCM_MAX_FD * core::mem::size_of::<i32>();
// Leave space for the largest address or control prefix in one grant copy.
pub const DATAGRAM_MAX: usize = dcpu32_os_abi::IO_BUFFER_MAX - SCM_MAX_FD * core::mem::size_of::<i32>();
const _: () = assert!(DATAGRAM_MAX + DATAGRAM_PREFIX <= dcpu32_os_abi::IO_BUFFER_MAX);
pub(crate) const MAX_SOCKET_TIMEOUT: u64 = i64::MAX as u64;

pub(crate) fn timeout_deadline(timeout: u64, clock: fn() -> Result<u64, u32>) -> Result<Option<u64>, u32> {
    if timeout == 0 { Ok(None) } else { Ok(Some(clock()?.saturating_add(timeout).min(MAX_SOCKET_TIMEOUT))) }
}

/// A pathname, a length-delimited abstract name, or an unnamed Unix socket.
#[derive(Clone, Copy)]
pub struct UnixAddress {
    bytes: [u8; ADDRESS_BYTES],
    len: u8,
}

impl UnixAddress {
    pub(crate) const UNNAMED: Self = {
        let mut bytes = [0; ADDRESS_BYTES];
        bytes[0] = AF_UNIX as u8;
        Self { bytes, len: 2 }
    };

    pub fn new(path: &[u8]) -> Result<Self, u32> {
        if path.len() >= UNIX_PATH_MAX {
            return Err(crate::ENAMETOOLONG);
        }
        if path.is_empty() || path.contains(&0) {
            return Err(EINVAL);
        }
        let mut address = Self::UNNAMED;
        address.bytes[2..2 + path.len()].copy_from_slice(path);
        address.len = (3 + path.len()) as u8;
        Ok(address)
    }

    pub fn path(&self) -> Option<&[u8]> {
        let len = usize::from(self.len);
        (len > 2 && self.bytes[2] != 0).then(|| &self.bytes[2..len - 1])
    }

    pub fn abstract_name(&self) -> Option<&[u8]> {
        (self.len > 2 && self.bytes[2] == 0).then(|| &self.bytes[3..usize::from(self.len)])
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        &self.bytes[..usize::from(self.len)]
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, u32> {
        if !(2..=ADDRESS_BYTES).contains(&bytes.len()) {
            return Err(EINVAL);
        }
        if u16::from_le_bytes([bytes[0], bytes[1]]) != AF_UNIX as u16 {
            return Err(EAFNOSUPPORT);
        }
        if bytes.len() == 2 {
            return Ok(Self::UNNAMED);
        }
        if bytes[2] == 0 {
            let mut address = Self::UNNAMED;
            address.bytes[..bytes.len()].copy_from_slice(bytes);
            address.len = bytes.len() as u8;
            return Ok(address);
        }
        let end = bytes[2..].iter().position(|&byte| byte == 0).ok_or(EINVAL)?;
        Self::new(&bytes[2..2 + end])
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SocketKind {
    Stream,
    Datagram,
    SeqPacket,
}

impl SocketKind {
    pub(crate) fn number(self) -> i32 {
        match self {
            Self::Stream => SOCK_STREAM,
            Self::Datagram => SOCK_DGRAM,
            Self::SeqPacket => SOCK_SEQPACKET,
        }
    }
}

pub(crate) fn socket_type(domain: i32, kind: i32, protocol: i32) -> Result<(SocketKind, u32), u32> {
    if domain != AF_UNIX {
        return Err(EAFNOSUPPORT);
    }
    if protocol != 0 {
        return Err(EPROTONOSUPPORT);
    }
    socket_kind(kind)
}

pub(crate) fn socket_kind(kind: i32) -> Result<(SocketKind, u32), u32> {
    let kind = kind as u32;
    let mode = match (kind & !SOCKET_FLAGS) as i32 {
        SOCK_STREAM => SocketKind::Stream,
        SOCK_DGRAM => SocketKind::Datagram,
        SOCK_SEQPACKET => SocketKind::SeqPacket,
        _ => return Err(EPROTOTYPE),
    };
    Ok((mode, kind & SOCKET_FLAGS))
}

#[cfg(target_arch = "dcpu32")]
pub fn socket(domain: i32, kind: i32, protocol: i32) -> Result<i32, u32> {
    call([SOCKET, domain as u32, kind as u32, protocol as u32]).map(|fd| fd as i32)
}

#[cfg(target_arch = "dcpu32")]
pub fn bind(fd: i32, address: &UnixAddress) -> Result<(), u32> {
    bind_raw(fd, address.bytes())
}

#[cfg(target_arch = "dcpu32")]
pub fn bind_ipv4(fd: i32, address: core::net::SocketAddrV4) -> Result<(), u32> {
    bind_raw(fd, &encode_ipv4(address))
}

#[cfg(target_arch = "dcpu32")]
pub fn bind_ipv6(fd: i32, address: SocketAddrV6) -> Result<(), u32> {
    bind_raw(fd, &encode_ipv6(address))
}

#[cfg(target_arch = "dcpu32")]
pub(crate) fn bind_raw(fd: i32, bytes: &[u8]) -> Result<(), u32> {
    call_read_buffer(SOCKET_BIND, fd as u32, bytes).map(|_| ())
}

#[cfg(target_arch = "dcpu32")]
pub fn getsockname(fd: i32) -> Result<UnixAddress, u32> {
    socket_address(fd, SOCKET_NAME)
}

#[cfg(target_arch = "dcpu32")]
pub fn getpeername(fd: i32) -> Result<UnixAddress, u32> {
    socket_address(fd, SOCKET_PEER)
}

#[cfg(target_arch = "dcpu32")]
fn socket_address(fd: i32, op: u32) -> Result<UnixAddress, u32> {
    let mut bytes = [0; ADDRESS_BYTES];
    let length = socket_address_raw(fd, op == SOCKET_PEER, &mut bytes)?;
    UnixAddress::decode(&bytes[..length])
}

#[cfg(target_arch = "dcpu32")]
pub fn getsockname_ipv4(fd: i32) -> Result<core::net::SocketAddrV4, u32> {
    let mut bytes = [0; ADDRESS_BYTES];
    let length = socket_address_raw(fd, false, &mut bytes)?;
    decode_ipv4(&bytes[..length])
}

#[cfg(target_arch = "dcpu32")]
pub fn getpeername_ipv4(fd: i32) -> Result<core::net::SocketAddrV4, u32> {
    let mut bytes = [0; ADDRESS_BYTES];
    let length = socket_address_raw(fd, true, &mut bytes)?;
    decode_ipv4(&bytes[..length])
}

#[cfg(target_arch = "dcpu32")]
pub fn getsockname_ipv6(fd: i32) -> Result<SocketAddrV6, u32> {
    socket_address_ipv6(fd, false)
}

#[cfg(target_arch = "dcpu32")]
pub fn getpeername_ipv6(fd: i32) -> Result<SocketAddrV6, u32> {
    socket_address_ipv6(fd, true)
}

#[cfg(target_arch = "dcpu32")]
fn socket_address_ipv6(fd: i32, peer: bool) -> Result<SocketAddrV6, u32> {
    let mut bytes = [0; ADDRESS_BYTES];
    let length = socket_address_raw(fd, peer, &mut bytes)?;
    decode_ipv6(&bytes[..length])
}

#[cfg(target_arch = "dcpu32")]
pub(crate) fn socket_address_raw(fd: i32, peer: bool, bytes: &mut [u8; ADDRESS_BYTES]) -> Result<usize, u32> {
    let op = if peer { SOCKET_PEER } else { SOCKET_NAME };
    let length = unsafe { call_buffer(op, fd, bytes.as_mut_ptr(), bytes.len()) }?;
    if length <= bytes.len() { Ok(length) } else { Err(EIO) }
}

#[cfg(target_arch = "dcpu32")]
pub fn listen(fd: i32, backlog: i32) -> Result<(), u32> {
    call([SOCKET_LISTEN, fd as u32, backlog as u32, 0]).map(|_| ())
}

#[cfg(target_arch = "dcpu32")]
pub fn connect(fd: i32, address: &UnixAddress) -> Result<(), u32> {
    connect_raw(fd, address.bytes())
}

#[cfg(target_arch = "dcpu32")]
pub fn connect_ipv4(fd: i32, address: core::net::SocketAddrV4) -> Result<(), u32> {
    connect_raw(fd, &encode_ipv4(address))
}

#[cfg(target_arch = "dcpu32")]
pub fn connect_ipv6(fd: i32, address: SocketAddrV6) -> Result<(), u32> {
    connect_raw(fd, &encode_ipv6(address))
}

#[cfg(target_arch = "dcpu32")]
pub(crate) fn connect_raw(fd: i32, address: &[u8]) -> Result<(), u32> {
    pthread_testcancel();
    connect_request(fd, address)
}

#[cfg(target_arch = "dcpu32")]
pub(crate) fn connect_request(fd: i32, address: &[u8]) -> Result<(), u32> {
    match call_read_buffer(SOCKET_CONNECT | CANCELLABLE_IO, fd as u32, address) {
        Err(RESTART_DEFERRED) => restart_deferred(|| call([SOCKET_CONNECT_WAIT | CANCELLABLE_IO, fd as u32, 0, 0]))
            .map(|_| ()),
        result => result.map(|_| ()),
    }
}

/// Clear the selected peer of a datagram socket.
#[cfg(target_arch = "dcpu32")]
pub fn disconnect_datagram(fd: i32) -> Result<(), u32> {
    call([SOCKET_DISCONNECT, fd as u32, 0, 0]).map(|_| ())
}

/// Local sockets have no out-of-band marks. SO_TYPE validates the descriptor
/// without consuming input or clearing a pending socket error.
#[cfg(target_arch = "dcpu32")]
pub fn sockatmark(fd: i32) -> Result<bool, u32> {
    match getsockopt(fd, SOL_SOCKET, SO_TYPE) {
        Ok(_) => Ok(false),
        Err(crate::ENOTSOCK) => Err(crate::ENOTTY),
        Err(error) => Err(error),
    }
}

/// Read an integer socket option. `SO_ERROR` also clears the pending error.
#[cfg(target_arch = "dcpu32")]
pub fn getsockopt(fd: i32, level: i32, option: i32) -> Result<i32, u32> {
    if level == SOL_SOCKET && matches!(option, SO_RCVTIMEO | SO_SNDTIMEO) {
        return Err(EINVAL);
    }
    call([SOCKET_GETOPT, fd as u32, level as u32, option as u32]).map(|value| value as i32)
}

/// Set an integer socket option on the shared socket description.
#[cfg(target_arch = "dcpu32")]
pub fn setsockopt(fd: i32, level: i32, option: i32, value: i32) -> Result<(), u32> {
    let level = u16::try_from(level).map_err(|_| ENOPROTOOPT)?;
    call([SOCKET_SETOPT | (u32::from(level) << 16), fd as u32, option as u32, value as u32]).map(|_| ())
}

/// Join an IPv4 multicast group on the interface with this local address.
/// The unspecified address selects the default interface.
#[cfg(target_arch = "dcpu32")]
pub fn join_ipv4_group(fd: i32, group: core::net::Ipv4Addr, interface: core::net::Ipv4Addr) -> Result<(), u32> {
    set_ipv4_membership(fd, IP_ADD_MEMBERSHIP, group, interface)
}

/// Leave an IPv4 multicast group previously joined by this socket.
#[cfg(target_arch = "dcpu32")]
pub fn leave_ipv4_group(fd: i32, group: core::net::Ipv4Addr, interface: core::net::Ipv4Addr) -> Result<(), u32> {
    set_ipv4_membership(fd, IP_DROP_MEMBERSHIP, group, interface)
}

#[cfg(target_arch = "dcpu32")]
pub(crate) fn set_ipv4_membership(
    fd: i32, option: i32, group: core::net::Ipv4Addr, interface: core::net::Ipv4Addr,
) -> Result<(), u32> {
    use crate::protocol::{IPV4_MEMBERSHIP_BYTES, SOCKET_IPV4_MEMBERSHIP};
    let mut request = [0; IPV4_MEMBERSHIP_BYTES];
    request[..4].copy_from_slice(&group.octets());
    request[4..].copy_from_slice(&interface.octets());
    call_read_buffer(SOCKET_IPV4_MEMBERSHIP | ((option as u32) << 16), fd as u32, &request).map(|_| ())
}

/// Join an IPv6 multicast group on the given interface, or the default interface for index zero.
#[cfg(target_arch = "dcpu32")]
pub fn join_ipv6_group(fd: i32, address: Ipv6Addr, interface: u32) -> Result<(), u32> {
    set_ipv6_membership(fd, IPV6_JOIN_GROUP, address, interface)
}

/// Leave an IPv6 multicast group previously joined by this socket.
#[cfg(target_arch = "dcpu32")]
pub fn leave_ipv6_group(fd: i32, address: Ipv6Addr, interface: u32) -> Result<(), u32> {
    set_ipv6_membership(fd, IPV6_LEAVE_GROUP, address, interface)
}

#[cfg(target_arch = "dcpu32")]
pub(crate) fn set_ipv6_membership(fd: i32, option: i32, address: Ipv6Addr, interface: u32) -> Result<(), u32> {
    use crate::protocol::{IPV6_MEMBERSHIP_BYTES, SOCKET_IPV6_MEMBERSHIP};
    let mut request = [0; IPV6_MEMBERSHIP_BYTES];
    request[..16].copy_from_slice(&address.octets());
    request[16..].copy_from_slice(&interface.to_le_bytes());
    call_read_buffer(SOCKET_IPV6_MEMBERSHIP | ((option as u32) << 16), fd as u32, &request).map(|_| ())
}

/// Read a socket I/O timeout. Zero means no timeout.
#[cfg(target_arch = "dcpu32")]
pub fn getsockopt_timeval(fd: i32, level: i32, option: i32) -> Result<Timeval, u32> {
    if level != SOL_SOCKET || !matches!(option, SO_RCVTIMEO | SO_SNDTIMEO) {
        return Err(ENOPROTOOPT);
    }
    let [_, lo, hi, _] = call_words([SOCKET_GETOPT, fd as u32, level as u32, option as u32])?;
    let micros = u64::from(lo) | (u64::from(hi) << 32);
    Ok(Timeval { tv_sec: (micros / 1_000_000) as i64, tv_usec: (micros % 1_000_000) as i32 })
}

/// Set a timeout on the shared socket description.
#[cfg(target_arch = "dcpu32")]
pub fn setsockopt_timeval(fd: i32, level: i32, option: i32, time: Timeval) -> Result<(), u32> {
    if level != SOL_SOCKET || !matches!(option, SO_RCVTIMEO | SO_SNDTIMEO) {
        return Err(ENOPROTOOPT);
    }
    if time.tv_sec < 0 {
        return Err(EINVAL);
    }
    if !(0..1_000_000).contains(&time.tv_usec) {
        return Err(EDOM);
    }
    let micros = (time.tv_sec as u64).checked_mul(1_000_000)
        .and_then(|seconds| seconds.checked_add(time.tv_usec as u64))
        .filter(|&value| value <= MAX_SOCKET_TIMEOUT).ok_or(EDOM)?;
    call([SOCKET_SET_TIMEOUT | ((option as u32) << 16), fd as u32, micros as u32, (micros >> 32) as u32])
        .map(|_| ())
}

#[cfg(target_arch = "dcpu32")]
fn receive_deadline(fd: i32) -> Result<Option<u64>, u32> {
    let [_, lo, hi, _] = call_words([SOCKET_RECV_DEADLINE, fd as u32, 0, 0])?;
    let deadline = u64::from(lo) | (u64::from(hi) << 32);
    Ok((deadline != 0).then_some(deadline))
}

#[cfg(target_arch = "dcpu32")]
fn nonblocking_flag(flags: i32) -> i32 {
    if flags & MSG_DONTWAIT != 0 { SOCKET_DONTWAIT } else { 0 }
}

#[cfg(target_arch = "dcpu32")]
fn full_length_flag(flags: i32) -> i32 {
    if flags & MSG_TRUNC != 0 { SOCKET_RECV_FULL_LENGTH } else { 0 }
}

/// Send one packet. The destination selects a datagram peer and is ignored for a sequenced socket.
#[cfg(target_arch = "dcpu32")]
pub fn sendto(fd: i32, bytes: &[u8], flags: i32, address: &UnixAddress) -> Result<usize, u32> {
    pthread_testcancel();
    sendto_request(fd, bytes, flags, DatagramAddress::Unix(*address))
}

#[cfg(target_arch = "dcpu32")]
pub(crate) fn sendto_request(
    fd: i32, bytes: &[u8], flags: i32, address: DatagramAddress,
) -> Result<usize, u32> {
    if matches!(address, DatagramAddress::Unix(_)) && bytes.len() > DATAGRAM_MAX {
        return Err(EMSGSIZE);
    }
    let payload = IoVec { iov_base: bytes.as_ptr().cast_mut().cast(), iov_len: bytes.len() };
    address.with_bytes(|destination| unsafe { sendmsg_to_raw(fd, &payload, 1, flags, &[], destination) })
}

/// Receive one packet and its source pathname if the sender was bound.
#[cfg(target_arch = "dcpu32")]
pub fn recvfrom(fd: i32, bytes: &mut [u8], flags: i32) -> Result<(usize, Option<UnixAddress>), u32> {
    pthread_testcancel();
    let (count, source) = unsafe { recvfrom_into(fd, bytes.as_mut_ptr(), bytes.len(), flags) }?;
    Ok((count, source.map(DatagramAddress::unix).transpose()?))
}

/// Send one IPv4 UDP datagram.
#[cfg(target_arch = "dcpu32")]
pub fn sendto_ipv4(fd: i32, bytes: &[u8], flags: i32, address: core::net::SocketAddrV4) -> Result<usize, u32> {
    sendmsg_to_ipv4(fd, &[bytes], flags, address)
}

/// Receive one IPv4 UDP datagram and its source.
#[cfg(target_arch = "dcpu32")]
pub fn recvfrom_ipv4(fd: i32, bytes: &mut [u8], flags: i32) -> Result<(usize, core::net::SocketAddrV4), u32> {
    pthread_testcancel();
    let (count, source) = unsafe { recvfrom_into(fd, bytes.as_mut_ptr(), bytes.len(), flags) }?;
    Ok((count, source.ok_or(ENOTCONN)?.ipv4()?))
}

#[cfg(target_arch = "dcpu32")]
pub fn sendto_ipv6(fd: i32, bytes: &[u8], flags: i32, address: SocketAddrV6) -> Result<usize, u32> {
    sendmsg_to_ipv6(fd, &[bytes], flags, address)
}

#[cfg(target_arch = "dcpu32")]
pub fn recvfrom_ipv6(fd: i32, bytes: &mut [u8], flags: i32) -> Result<(usize, SocketAddrV6), u32> {
    pthread_testcancel();
    let (count, source) = unsafe { recvfrom_into(fd, bytes.as_mut_ptr(), bytes.len(), flags) }?;
    Ok((count, source.ok_or(ENOTCONN)?.ipv6()?))
}

#[cfg(target_arch = "dcpu32")]
pub(crate) unsafe fn recvfrom_into(
    fd: i32, bytes: *mut u8, len: usize, flags: i32,
) -> Result<(usize, Option<DatagramAddress>), u32> {
    let payload = IoVec { iov_base: bytes.cast(), iov_len: len.min(DATAGRAM_MAX) };
    unsafe { recvmsg_from_raw(fd, &payload, 1, flags, &mut []) }.map(|(result, source)| (result.bytes, source))
}

#[cfg(target_arch = "dcpu32")]
pub fn accept(fd: i32) -> Result<(i32, UnixAddress), u32> {
    accept4(fd, 0)
}

/// Accept a stream and set its socket flags before publishing the descriptor.
#[cfg(target_arch = "dcpu32")]
pub fn accept4(fd: i32, flags: i32) -> Result<(i32, UnixAddress), u32> {
    accept_address(fd, flags, UnixAddress::decode)
}

#[cfg(target_arch = "dcpu32")]
pub fn accept4_ipv4(fd: i32, flags: i32) -> Result<(i32, core::net::SocketAddrV4), u32> {
    accept_address(fd, flags, decode_ipv4)
}

#[cfg(target_arch = "dcpu32")]
pub fn accept4_ipv6(fd: i32, flags: i32) -> Result<(i32, SocketAddrV6), u32> {
    accept_address(fd, flags, decode_ipv6)
}

#[cfg(target_arch = "dcpu32")]
fn accept_address<A>(fd: i32, flags: i32, decode: fn(&[u8]) -> Result<A, u32>) -> Result<(i32, A), u32> {
    pthread_testcancel();
    let mut bytes = [0; ADDRESS_BYTES];
    let (accepted, count) = unsafe { accept_raw(fd, flags, bytes.as_mut_ptr(), bytes.len()) }?;
    match decode(&bytes[..count]) {
        Ok(address) => Ok((accepted, address)),
        Err(errno) => {
            let _ = crate::close(accepted);
            Err(errno)
        }
    }
}

#[cfg(target_arch = "dcpu32")]
pub(crate) unsafe fn accept_raw(
    fd: i32, flags: i32, address: *mut u8, capacity: usize,
) -> Result<(i32, usize), u32> {
    let flags = flags as u32;
    if flags & !SOCKET_FLAGS != 0 {
        return Err(EINVAL);
    }
    let operation = SOCKET_ACCEPT | CANCELLABLE_IO | (flags << SOCKET_ACCEPT_FLAGS_SHIFT);
    let [_, accepted, count, _] = restart_deferred(|| unsafe {
        call_buffer_words(operation, fd, address, capacity.min(ADDRESS_BYTES))
    })?;
    if count as usize > ADDRESS_BYTES {
        let _ = crate::close(accepted as i32);
        return Err(EIO);
    }
    Ok((accepted as i32, count as usize))
}

#[cfg(target_arch = "dcpu32")]
pub fn socketpair(domain: i32, kind: i32, protocol: i32) -> Result<(i32, i32), u32> {
    let [_, first, second, _] = call_words([SOCKETPAIR, domain as u32, kind as u32, protocol as u32])?;
    Ok((first as i32, second as i32))
}

#[cfg(target_arch = "dcpu32")]
pub fn shutdown(fd: i32, how: i32) -> Result<(), u32> {
    call([SHUTDOWN, fd as u32, how as u32, 0]).map(|_| ())
}

/// Send bytes on a connected socket. Packet sockets send one complete record.
#[cfg(target_arch = "dcpu32")]
pub fn send(fd: i32, bytes: &[u8], flags: i32) -> Result<usize, u32> {
    pthread_testcancel();
    send_request(fd, bytes, flags)
}

#[cfg(target_arch = "dcpu32")]
pub(crate) fn send_request(fd: i32, bytes: &[u8], flags: i32) -> Result<usize, u32> {
    if flags & !(MSG_NOSIGNAL | MSG_DONTWAIT | MSG_EOR) != 0 {
        return Err(EOPNOTSUPP);
    }
    let capped = if bytes.len() > IO_BUFFER_MAX { SOCKET_SEND_CAPPED } else { 0 };
    let eor = if flags & MSG_EOR != 0 { SOCKET_SEND_EOR } else { 0 };
    let operation = SOCKET_SEND | CANCELLABLE_IO | (((flags & MSG_NOSIGNAL | nonblocking_flag(flags) | capped | eor) as u32) << 16);
    if bytes.is_empty() {
        return call([operation, fd as u32, 0, 0]).map(|count| count as usize);
    }
    let bytes = &bytes[..bytes.len().min(IO_BUFFER_MAX)];
    let count = restart_deferred(|| call_read_buffer(operation, fd as u32, bytes))?;
    if count > bytes.len() { Err(EIO) } else { Ok(count) }
}

/// Receive available bytes, optionally peeking or waiting for the requested length.
#[cfg(target_arch = "dcpu32")]
pub fn recv(fd: i32, bytes: &mut [u8], flags: i32) -> Result<usize, u32> {
    pthread_testcancel();
    unsafe { recv_into(fd, bytes.as_mut_ptr(), bytes.len(), flags) }
}

/// The buffer must be writable for len bytes, which may be uninitialized.
#[cfg(target_arch = "dcpu32")]
pub(crate) unsafe fn recv_into(
    fd: i32, buffer: *mut u8, len: usize, flags: i32,
) -> Result<usize, u32> {
    if flags & !(MSG_PEEK | MSG_WAITALL | MSG_DONTWAIT | MSG_TRUNC) != 0 {
        return Err(EOPNOTSUPP);
    }
    if len > isize::MAX as usize {
        return Err(EINVAL);
    }
    let peek = flags & MSG_PEEK;
    if len != 0 && flags & MSG_WAITALL != 0 && peek == 0 {
        let vector = IoVec { iov_base: buffer.cast(), iov_len: len };
        return unsafe { recvmsg_raw(fd, &vector, 1, flags, &mut []) }.map(|result| result.bytes);
    }
    let operation = SOCKET_RECV | CANCELLABLE_IO | (((peek | nonblocking_flag(flags) | full_length_flag(flags)) as u32) << 16);
    if len == 0 {
        return call([operation, fd as u32, 0, 0]).map(|count| (count & !READ_PIPE) as usize);
    }
    let size = len.min(IO_BUFFER_MAX);
    let count = restart_deferred(|| unsafe { call_buffer(operation, fd, buffer, size) })?;
    let count = count & !(READ_PIPE as usize);
    let limit = if flags & MSG_TRUNC != 0 { DATAGRAM_MAX } else { size };
    if count > limit { Err(EIO) } else { Ok(count) }
}
