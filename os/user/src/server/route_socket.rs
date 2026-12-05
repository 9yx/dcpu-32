//! Route socket I/O. All replies use the regular datagram receive and poll paths.
use super::*;
use crate::{
    netlink::{Address, ROUTE_BYTES},
    socket::{DATAGRAM_PREFIX, MSG_NOSIGNAL},
};

impl<D: BlockDevice> Server<'_, D> {
    pub(super) fn route_socket_request(
        &mut self,
        caller: u32,
        pid: u32,
        slot: usize,
        index: usize,
        request: Message,
    ) -> Result<u32, u32> {
        let [header, _, lo, hi] = request;
        let op = header & 0xffff;
        let group = self.files.socket(index).network_group;
        let (bound, _) = self.files.socket(index).netlink.ok_or(EINVAL)?;
        match op {
            SOCKET_NAME | SOCKET_PEER => {
                let bytes = Address {
                    port: if op == SOCKET_PEER { 0 } else { bound },
                    groups: 0,
                }
                .bytes();
                let n = (hi as usize).min(bytes.len());
                if n != 0 {
                    (self.copy_caller)(caller, &bytes[..n])?;
                }
                return Ok(bytes.len() as u32);
            }
            SOCKET_BIND | SOCKET_CONNECT => {
                if hi != 12 {
                    return Err(EINVAL);
                }
                let mut bytes = [0; 12];
                (self.copy_input)(caller, &mut bytes)?;
                let dest = Address::decode(&bytes)?;
                if dest.groups != 0 {
                    return Err(crate::EOPNOTSUPP);
                }
                if op == SOCKET_BIND {
                    self.files.netlink_bind(index, dest.port, pid)?;
                } else if dest.port != 0 {
                    return Err(crate::ECONNREFUSED);
                } else if bound == 0 {
                    self.files.netlink_bind(index, 0, pid)?;
                }
                return Ok(0);
            }
            _ => (),
        }
        let count = if op == SOCKET_SENDTO {
            let flags = ((header & !SOCKET_VECTOR) >> 16) as i32;
            if header & SOCKET_VECTOR == 0 || flags & !(MSG_NOSIGNAL | SOCKET_DONTWAIT) != 0 {
                return Err(crate::EOPNOTSUPP);
            }
            let mut prefix = [0; DATAGRAM_PREFIX];
            (self.copy_input)(caller, &mut prefix)?;
            let dest = Address::decode(prefix[1..].get(..usize::from(prefix[0])).ok_or(EINVAL)?)?;
            if dest.groups != 0 || dest.port != 0 {
                return Err(crate::ECONNREFUSED);
            }
            (hi as usize).checked_sub(DATAGRAM_PREFIX).ok_or(EINVAL)?
        } else if op == WRITE {
            (header >> 16) as usize
        } else {
            if op == SOCKET_SEND {
                let flags = ((header & !SOCKET_VECTOR) >> 16) as i32;
                if flags & !(MSG_NOSIGNAL | SOCKET_DONTWAIT | SOCKET_SEND_CAPPED) != 0 {
                    return Err(crate::EOPNOTSUPP);
                }
            }
            hi as usize
        };
        if !(16..=ROUTE_BYTES - 32).contains(&count) {
            return Err(if count < 16 { EINVAL } else { crate::EMSGSIZE });
        }
        let mut frame = [0; ROUTE_BYTES];
        if op == WRITE {
            // Inline calls carry at most eight bytes, less than a netlink header.
            let _ = lo;
            return Err(EINVAL);
        }
        (self.copy_input)(caller, &mut frame[8..8 + count])?;
        let kind = u16::from_le_bytes(frame[12..14].try_into().unwrap());
        let admin = if matches!(
            kind,
            crate::netlink::RTM_GETLINK
                | crate::netlink::RTM_GETADDR
                | crate::netlink::RTM_GETROUTE
        ) {
            false
        } else {
            (self.capability_check)(
                caller,
                dcpu32_os_abi::capability::NET_ADMIN,
                self.processes[slot].credentials.user.effective,
            )
        };
        let port = if bound == 0 {
            self.files.netlink_bind(index, 0, pid)?
        } else {
            bound
        };
        frame[..4].copy_from_slice(&u32::from(admin).to_le_bytes());
        frame[4..8].copy_from_slice(&port.to_le_bytes());
        let packet = self.files.packet_id(index).ok_or(EIO)?;
        self.files.can_reply_netlink(packet)?;
        let reply = self.scratch.get_mut(..ROUTE_BYTES).ok_or(crate::ENOMEM)?;
        let n = self
            .network
            .as_mut()
            .ok_or(crate::ENODEV)?
            .route_in_namespace(group, &frame[..8 + count], reply)?;
        if n != 0 {
            self.files
                .send_packet(
                    packet,
                    packet,
                    reply.get(..n).ok_or(EIO)?,
                    true,
                    false,
                    None,
                )
                .ok_or(EIO)??;
        }
        Ok(count as u32)
    }
}
