//! Output port for Internet socket descriptions owned by the POSIX service.
use core::net::{Ipv4Addr, Ipv6Addr, SocketAddr};

mod datagram;
pub(super) use datagram::DatagramRequest;

use crate::{
    pipe::End, protocol::*, socket::{MSG_NOSIGNAL, MSG_PEEK, SCM_MAX_FD},
    EINVAL, EOPNOTSUPP,
};
use dcpu32_os_abi::IO_BUFFER_MAX;

// Leave space for the 9P header and fid, offset, and count within the negotiated 1536-byte frame.
pub(crate) const STREAM_BYTES: usize = 1024;

#[derive(Clone, Copy)]
pub(super) enum StreamRequest {
    Receive { count: usize, inline: bool, peek: bool, prefix: usize },
    Send { count: usize, inline: bool, no_signal: bool },
}

impl StreamRequest {
    pub(super) fn handles(op: u32) -> bool {
        matches!(op, READ | WRITE | READ_BUFFER | WRITE_FILE_BUFFER | READ_VECTOR | WRITE_VECTOR | SOCKET_RECV | SOCKET_SEND)
    }

    pub(super) fn parse([header, _, _, length]: Message) -> Result<(Self, bool), u32> {
        let op = header & 0xffff;
        let vector = matches!(op, SOCKET_RECV | SOCKET_SEND) && header & SOCKET_VECTOR != 0;
        let header = if vector { header & !SOCKET_VECTOR } else { header };
        let flags = (header >> 16) as i32;
        let mut dont_wait = false;
        let mut peek = false;
        let mut no_signal = false;
        let mut prefix = 0;
        let inline = matches!(op, READ | WRITE);
        let count = if inline {
            let count = flags as usize;
            if count > INLINE {
                return Err(EINVAL);
            }
            count
        } else {
            let allowed = match op {
                SOCKET_RECV => MSG_PEEK | SOCKET_DONTWAIT | if vector {
                    SOCKET_RIGHTS_MASK | SOCKET_RIGHTS_CLOEXEC | SOCKET_RIGHTS_CLOFORK
                        | SOCKET_RECV_UNTIL | SOCKET_RECV_UNTIMED
                } else { 0 },
                SOCKET_SEND => MSG_NOSIGNAL | SOCKET_DONTWAIT | SOCKET_SEND_CAPPED
                    | if vector { SOCKET_RIGHTS_MASK } else { 0 },
                WRITE_FILE_BUFFER => SOCKET_SEND_CAPPED,
                _ => 0,
            };
            if flags & !allowed != 0 {
                return Err(EOPNOTSUPP);
            }
            dont_wait = flags & SOCKET_DONTWAIT != 0;
            peek = flags & MSG_PEEK != 0;
            no_signal = flags & MSG_NOSIGNAL != 0;
            let count = length as usize;
            if vector {
                let rights = ((flags & SOCKET_RIGHTS_MASK) >> SOCKET_RIGHTS_SHIFT) as usize;
                if rights > SCM_MAX_FD || count < rights * 4 {
                    return Err(EINVAL);
                }
                if op == SOCKET_SEND && rights != 0 {
                    return Err(EOPNOTSUPP);
                }
                prefix = rights * 4;
            } else if count > IO_BUFFER_MAX && !matches!(op, READ_VECTOR | WRITE_VECTOR) {
                return Err(EINVAL);
            }
            (count - prefix).min(STREAM_BYTES)
        };
        let request = if matches!(op, WRITE | WRITE_FILE_BUFFER | WRITE_VECTOR | SOCKET_SEND) {
            Self::Send { count, inline, no_signal }
        } else {
            Self::Receive { count, inline, peek, prefix }
        };
        Ok((request, dont_wait))
    }

    pub(super) fn end(self) -> End {
        match self {
            Self::Receive { .. } => End::Read,
            Self::Send { .. } => End::Write,
        }
    }

    pub(super) fn execute(
        self, network: &mut dyn NetworkPort, handle: u8, staged: &mut [u8],
        mut copy: impl FnMut(&[u8]) -> Result<(), u32>,
    ) -> Message {
        match self {
            Self::Receive { count: 0, .. } => [0; 4],
            Self::Receive { count, inline, peek, prefix } => {
                let mut bytes = [0; INLINE];
                let result = network.receive(handle, count, peek, &mut |data| {
                    if inline {
                        bytes[..data.len()].copy_from_slice(data);
                        Ok(())
                    } else if prefix == 0 {
                        copy(data)
                    } else {
                        // Advance over the private descriptor output span with the same checked copy.
                        staged[..prefix].fill(0);
                        staged[prefix..prefix + data.len()].copy_from_slice(data);
                        copy(&staged[..prefix + data.len()])
                    }
                });
                match result {
                    Ok(count) => super::read_reply(count as u32, bytes),
                    Err(errno) => [errno, 0, 0, 0],
                }
            }
            Self::Send { count, no_signal, .. } => match network.send(handle, &staged[..count]) {
                Ok(count) => [0, count as u32, 0, 0],
                Err(errno) => [errno, 0, if no_signal { NO_SIGPIPE } else { 0 }, 0],
            },
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum InternetSocket {
    Tcp4,
    Tcp6,
    Udp4,
    Udp6,
}

impl InternetSocket {
    pub(crate) fn ipv6(self) -> bool {
        matches!(self, Self::Tcp6 | Self::Udp6)
    }

    pub(crate) fn datagram(self) -> bool {
        matches!(self, Self::Udp4 | Self::Udp6)
    }
}

pub enum MulticastGroup {
    V4 { group: Ipv4Addr, interface: Ipv4Addr },
    V6 { group: Ipv6Addr, index: u32 },
}

pub trait NetworkPort {
    fn select_namespace(&mut self, _group: usize) {}
    fn namespace_in_use(&self, _group: usize) -> bool { false }
    fn reset_namespace(&mut self, _group: usize) {}
    fn release_namespace(&mut self, _group: usize) {}
    fn route_in_namespace(&mut self, _group: usize, request: &[u8], reply: &mut [u8]) -> Result<usize, u32> {
        self.route(request, reply)
    }
    fn route(&mut self, _request: &[u8], _reply: &mut [u8]) -> Result<usize,u32> { Err(crate::ENODEV) }
    fn interface(&mut self) -> Result<Option<crate::socket::InterfaceInfo>, u32>;
    /// Returns a handle in the range 0..32 until the last descriptor releases it.
    fn open(&mut self, kind: InternetSocket) -> Result<u8, u32>;
    fn kind(&self, handle: u8) -> Result<InternetSocket, u32>;
    fn close(&mut self, handle: u8);
    fn accept(
        &mut self, listener: u8, deliver_peer: &mut dyn FnMut(SocketAddr) -> Result<(), u32>,
    ) -> Result<u8, u32>;
    fn receive(
        &mut self, handle: u8, count: usize, peek: bool,
        deliver: &mut dyn FnMut(&[u8]) -> Result<(), u32>,
    ) -> Result<usize, u32>;
    fn send(&mut self, handle: u8, bytes: &[u8]) -> Result<usize, u32>;
    fn datagram_send_ready(&mut self, handle: u8, peer: SocketAddr, count: usize) -> Result<(), u32>;
    fn send_datagram(&mut self, handle: u8, peer: SocketAddr, bytes: &[u8]) -> Result<(), u32>;
    /// Returns successfully without delivering a record once the read side reaches EOF.
    fn receive_datagram(
        &mut self, handle: u8, peek: bool, deliver: &mut dyn FnMut(SocketAddr, &[u8]) -> Result<(), u32>,
    ) -> Result<(), u32>;
    fn connect(&mut self, handle: u8, address: SocketAddr) -> Result<(), u32>;
    fn disconnect_datagram(&mut self, handle: u8) -> Result<(), u32>;
    fn connect_status(&mut self, handle: u8) -> Result<u32, u32>;
    fn socket_error(&mut self, handle: u8) -> Result<u32, u32>;
    fn tcp_nodelay(&mut self, handle: u8, value: Option<bool>) -> Result<bool, u32>;
    fn v6only(&mut self, handle: u8, value: Option<bool>) -> Result<bool, u32>;
    fn udp_broadcast(&mut self, handle: u8, value: Option<bool>) -> Result<bool, u32>;
    fn multicast_membership(&mut self, handle: u8, group: MulticastGroup, join: bool) -> Result<(), u32>;
    fn reuseaddr(&mut self, handle: u8, value: Option<bool>) -> Result<bool, u32>;
    fn events(&mut self, handle: u8) -> Result<i16, u32>;
    fn shutdown(&mut self, handle: u8, receive: bool, send: bool) -> Result<(), u32>;
    fn bind(&mut self, handle: u8, address: SocketAddr) -> Result<(), u32>;
    fn listen(&mut self, handle: u8, backlog: i32) -> Result<(), u32>;
    fn endpoint(&mut self, handle: u8, peer: bool) -> Result<SocketAddr, u32>;
}
