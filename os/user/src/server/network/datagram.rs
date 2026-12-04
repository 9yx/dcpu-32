//! POSIX datagram requests backed by a checked IPC vector grant.

use core::net::SocketAddr;

use crate::{
    pipe::End, protocol::*,
    socket::{decode_internet, udp_payload_limit, with_internet_bytes, DATAGRAM_PREFIX, IPV4_UDP_PAYLOAD_MAX,
        MSG_NOSIGNAL, MSG_PEEK, MSG_TRUNC, SCM_MAX_FD},
    EINVAL, EMSGSIZE, EOPNOTSUPP,
};

use super::NetworkPort;

#[derive(Clone, Copy)]
pub(in crate::server) enum DatagramRequest {
    Send { peer: SocketAddr, count: usize },
    Receive { count: usize, inline: bool, peek: bool, full: bool, source: bool, prefix: usize, vector: bool, consume_empty: bool },
}

impl DatagramRequest {
    pub(in crate::server) fn prepare(
        [header, _, low, length]: Message, staged: &mut [u8], mut copy: impl FnMut(&mut [u8]) -> Result<(), u32>,
        default_peer: impl FnOnce() -> Result<SocketAddr, u32>,
    ) -> Result<(Self, bool), u32> {
        let op = header & 0xffff;
        let vector = header & SOCKET_VECTOR != 0;
        let flags = ((header & !SOCKET_VECTOR) >> 16) as i32;
        let nonblocking = flags & SOCKET_DONTWAIT != 0;
        let aggregate = length as usize;
        let rights = if vector { ((flags & SOCKET_RIGHTS_MASK) >> SOCKET_RIGHTS_SHIFT) as usize } else { 0 };
        let request = match op {
            SOCKET_SENDTO => {
                if !vector || flags & !(SOCKET_DONTWAIT | MSG_NOSIGNAL | SOCKET_RIGHTS_MASK) != 0 || rights != 0 {
                    return Err(EOPNOTSUPP);
                }
                let count = aggregate.checked_sub(DATAGRAM_PREFIX).ok_or(EINVAL)?;
                if count > IPV4_UDP_PAYLOAD_MAX {
                    return Err(EMSGSIZE);
                }
                let mut address = [0; DATAGRAM_PREFIX];
                copy(&mut address)?;
                let peer = decode_internet(address.get(1..1 + address[0] as usize).ok_or(EINVAL)?)?;
                if count > udp_payload_limit(peer) { return Err(EMSGSIZE); }
                if count != 0 {
                    copy(&mut staged[..count])?;
                }
                Self::Send { peer, count }
            }
            WRITE if !vector && (0..=INLINE as i32).contains(&flags) => {
                let count = flags as usize;
                let bytes = [low.to_le_bytes(), length.to_le_bytes()];
                staged[..count].copy_from_slice(&bytes.as_flattened()[..count]);
                Self::Send { peer: default_peer()?, count }
            }
            SOCKET_SEND | WRITE_FILE_BUFFER | WRITE_VECTOR => {
                let allowed = match op {
                    SOCKET_SEND => MSG_NOSIGNAL | SOCKET_DONTWAIT | SOCKET_SEND_CAPPED
                        | if vector { SOCKET_RIGHTS_MASK } else { 0 },
                    WRITE_FILE_BUFFER => SOCKET_SEND_CAPPED,
                    _ => 0,
                };
                if flags & !allowed != 0 || rights != 0 || (op != SOCKET_SEND && vector) {
                    return Err(EOPNOTSUPP);
                }
                if aggregate > IPV4_UDP_PAYLOAD_MAX {
                    return Err(EMSGSIZE);
                }
                let peer = default_peer()?;
                if aggregate > udp_payload_limit(peer) { return Err(EMSGSIZE); }
                if aggregate != 0 {
                    copy(&mut staged[..aggregate])?;
                }
                Self::Send { peer, count: aggregate }
            }
            READ if !vector && (0..=INLINE as i32).contains(&flags) => {
                Self::Receive { count: flags as usize, inline: true, peek: false, full: false, source: false, prefix: 0, vector: false, consume_empty: false }
            }
            READ_BUFFER | READ_VECTOR if header == op => {
                Self::Receive { count: aggregate, inline: false, peek: false, full: false, source: false, prefix: 0, vector: false, consume_empty: false }
            }
            SOCKET_RECV | SOCKET_RECVFROM => {
                let allowed = MSG_PEEK | SOCKET_DONTWAIT | SOCKET_RECV_FULL_LENGTH
                    | if vector { SOCKET_RIGHTS_MASK | SOCKET_RIGHTS_CLOEXEC | SOCKET_RIGHTS_CLOFORK
                        | SOCKET_RECV_UNTIL | SOCKET_RECV_UNTIMED } else { 0 };
                if flags & !allowed != 0 || (op == SOCKET_RECVFROM && !vector) {
                    return Err(EOPNOTSUPP);
                }
                if rights > SCM_MAX_FD {
                    return Err(EINVAL);
                }
                let source = op == SOCKET_RECVFROM;
                let prefix = if source { DATAGRAM_PREFIX } else { 0 } + rights * 4;
                let count = aggregate.checked_sub(prefix).ok_or(EINVAL)?;
                Self::Receive {
                    count, inline: false, peek: flags & MSG_PEEK != 0, full: flags & SOCKET_RECV_FULL_LENGTH != 0,
                    source, prefix, vector, consume_empty: true,
                }
            }
            _ => return Err(EINVAL),
        };
        Ok((request, nonblocking))
    }

    pub(in crate::server) fn end(self) -> End {
        match self {
            Self::Send { .. } => End::Write,
            Self::Receive { .. } => End::Read,
        }
    }

    pub(in crate::server) fn execute(
        self, network: &mut dyn NetworkPort, handle: u8, staged: &mut [u8],
        mut copy: impl FnMut(&[u8]) -> Result<(), u32>,
    ) -> Message {
        match self {
            Self::Send { peer, count } => match network.send_datagram(handle, peer, &staged[..count]) {
                Ok(()) => [0, count as u32, 0, 0],
                Err(crate::EPIPE) => [crate::EPIPE, 0, NO_SIGPIPE, 0],
                Err(errno) => [errno, 0, 0, 0],
            },
            Self::Receive { count: 0, consume_empty: false, .. } => [0; 4],
            Self::Receive { count, inline, peek, full, source, prefix, vector, .. } => {
                let mut reply = [0, 0, 0, if vector { SOCKET_RECORD } else { 0 }];
                let result = network.receive_datagram(handle, peek, &mut |peer, packet| {
                    let bytes = &packet[..packet.len().min(count)];
                    let reported = if full { packet.len() } else { bytes.len() } as u32;
                    if inline {
                        let mut output = [0; INLINE];
                        output[..bytes.len()].copy_from_slice(bytes);
                        reply = super::super::read_reply(reported, output);
                    } else {
                        if prefix != 0 {
                            staged[..prefix].fill(0);
                            if source {
                                with_internet_bytes(peer, |address| {
                                    staged[0] = address.len() as u8;
                                    staged[1..1 + address.len()].copy_from_slice(address);
                                });
                            }
                            staged[prefix..prefix + bytes.len()].copy_from_slice(bytes);
                            copy(&staged[..prefix + bytes.len()])?;
                        } else if !bytes.is_empty() {
                            copy(bytes)?;
                        }
                        let truncated = if bytes.len() < packet.len() { MSG_TRUNC as u32 } else { 0 };
                        reply = [0, reported, 0, if vector { SOCKET_RECORD | truncated } else { 0 }];
                    }
                    Ok(())
                });
                match result {
                    Ok(()) => reply,
                    Err(errno) => [errno, 0, 0, 0],
                }
            }
        }
    }
}
