use core::net::{Ipv4Addr, Ipv6Addr};

use dcpu32_user::{EAFNOSUPPORT, EINVAL, ENOPROTOOPT};
use smoltcp::wire::{IpAddress, IpEndpoint, IpVersion};

#[derive(Clone, Copy)]
pub(crate) struct Family {
    pub version: IpVersion,
    v6only: bool,
}

impl Family {
    pub fn new(version: IpVersion) -> Self {
        Self { version, v6only: true }
    }

    pub fn dual_stack(self) -> bool {
        self.version == IpVersion::Ipv6 && !self.v6only
    }

    pub fn v6only(&mut self, value: Option<bool>, bound: bool) -> Result<bool, u32> {
        if self.version != IpVersion::Ipv6 {
            return Err(ENOPROTOOPT);
        }
        if let Some(value) = value {
            if bound && value != self.v6only {
                return Err(EINVAL);
            }
            self.v6only = value;
        }
        Ok(self.v6only)
    }

    pub fn native_address(self, address: IpAddress) -> Result<IpAddress, u32> {
        if address.version() != self.version {
            return Err(EAFNOSUPPORT);
        }
        if let IpAddress::Ipv6(address) = address {
            if let Some(mapped) = address.to_ipv4_mapped() {
                return if self.dual_stack() { Ok(mapped.into()) } else { Err(EAFNOSUPPORT) };
            }
        }
        Ok(address)
    }

    pub fn wire_endpoint(self, mut endpoint: IpEndpoint) -> IpEndpoint {
        if self.version == IpVersion::Ipv6 {
            if let IpAddress::Ipv4(address) = endpoint.addr {
                endpoint.addr = address.to_ipv6_mapped().into();
            }
        }
        endpoint
    }

    pub fn binds(self, address: Option<IpAddress>, version: IpVersion) -> bool {
        address.map_or(version == self.version || self.dual_stack(), |ip| ip.version() == version)
    }

    pub fn overlaps(self, address: Option<IpAddress>, other: Self, other_address: Option<IpAddress>) -> bool {
        (address == other_address || address.is_none_or(|ip| ip.is_unspecified())
            || other_address.is_none_or(|ip| ip.is_unspecified()))
            && [IpVersion::Ipv4, IpVersion::Ipv6].into_iter().any(|version| {
                self.binds(address, version) && other.binds(other_address, version)
            })
    }
}

pub(crate) fn wildcard(version: IpVersion) -> IpAddress {
    match version {
        IpVersion::Ipv4 => Ipv4Addr::UNSPECIFIED.into(),
        IpVersion::Ipv6 => Ipv6Addr::UNSPECIFIED.into(),
    }
}
