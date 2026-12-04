#![no_std]

//! Adapters connecting the guest network stack to DCPU-32 Ethernet hardware.

#[cfg(target_arch = "dcpu32")]
pub mod ethernet;
pub mod ninep;
mod tcp;
mod udp;

fn wildcard(version: smoltcp::wire::IpVersion) -> smoltcp::wire::IpAddress {
    use core::net::{Ipv4Addr, Ipv6Addr};
    use smoltcp::wire::IpVersion;
    match version {
        IpVersion::Ipv4 => Ipv4Addr::UNSPECIFIED.into(),
        IpVersion::Ipv6 => Ipv6Addr::UNSPECIFIED.into(),
    }
}
