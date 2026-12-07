//! Linux route-netlink address and message constants.
pub const AF_NETLINK: i32 = 16;
pub const NETLINK_ROUTE: i32 = 0;
pub const SOCK_RAW: i32 = 3;
pub const ROUTE_BYTES: usize = 1400;
pub const NLM_F_REQUEST: u16 = 1;
pub const NLM_F_MULTI: u16 = 2;
pub const NLM_F_ACK: u16 = 4;
pub const NLM_F_DUMP: u16 = 0x300;
pub const NLMSG_ERROR: u16 = 2;
pub const NLMSG_DONE: u16 = 3;
pub const RTM_NEWLINK: u16 = 16;
pub const RTM_GETLINK: u16 = 18;
pub const RTM_NEWADDR: u16 = 20;
pub const RTM_DELADDR: u16 = 21;
pub const RTM_GETADDR: u16 = 22;
pub const RTM_NEWROUTE: u16 = 24;
pub const RTM_DELROUTE: u16 = 25;
pub const RTM_GETROUTE: u16 = 26;
pub const SOL_NETLINK: i32 = 270;
pub const NETLINK_ADD_MEMBERSHIP: i32 = 1;
pub const NETLINK_DROP_MEMBERSHIP: i32 = 2;
pub const RTMGRP_LINK: u32 = 1;
pub const RTMGRP_IPV4_IFADDR: u32 = 0x10;
pub const RTMGRP_IPV4_ROUTE: u32 = 0x40;
pub const RTMGRP_IPV6_IFADDR: u32 = 0x100;
pub const RTMGRP_IPV6_ROUTE: u32 = 0x400;
pub const ROUTE_GROUPS: u32 =
    RTMGRP_LINK | RTMGRP_IPV4_IFADDR | RTMGRP_IPV4_ROUTE | RTMGRP_IPV6_IFADDR | RTMGRP_IPV6_ROUTE;

/// Private broker request flag and reply prefix: unicast length and event group.
pub const ROUTE_NOTIFY: u32 = 2;
pub const ROUTE_REPLY_PREFIX: usize = 8;

#[derive(Clone, Copy)]
pub struct Address {
    pub port: u32,
    pub groups: u32,
}
impl Address {
    pub const KERNEL: Self = Self { port: 0, groups: 0 };
    pub fn bytes(self) -> [u8; 12] {
        let mut b = [0; 12];
        b[..2].copy_from_slice(&(AF_NETLINK as u16).to_le_bytes());
        b[4..8].copy_from_slice(&self.port.to_le_bytes());
        b[8..].copy_from_slice(&self.groups.to_le_bytes());
        b
    }
    pub fn decode(b: &[u8]) -> Result<Self, u32> {
        if b.len() != 12 || b[..2] != (AF_NETLINK as u16).to_le_bytes() {
            return Err(crate::EINVAL);
        }
        Ok(Self {
            port: u32::from_le_bytes(b[4..8].try_into().unwrap()),
            groups: u32::from_le_bytes(b[8..12].try_into().unwrap()),
        })
    }
}
