//! 9P nodes and record encoding for the UDP socket pool.

use core::net::{Ipv4Addr, Ipv6Addr};

use dcpu32_user::{
    dirent::{DT_CHR, DT_DIR, DT_REG},
    ninep::{DirectoryEntry, Qid},
    poll::{POLLIN, POLLOUT, POLLRDNORM},
    EINVAL, EMSGSIZE, ENOENT, ENOTDIR,
};
use smoltcp::wire::{IpAddress, IpEndpoint, IpVersion};

use super::{decimal, DEVICE};
use crate::udp::Sessions;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum UdpNode {
    Directory(IpVersion),
    Clone(IpVersion),
    Session(u32),
    Control(u32),
    Data(u32),
    Local(u32),
    Remote(u32),
    Events(u32),
}

impl UdpNode {
    pub(super) fn id(self) -> Option<u32> {
        match self {
            Self::Session(id) | Self::Control(id) | Self::Data(id) | Self::Local(id) | Self::Remote(id) | Self::Events(id) => Some(id),
            Self::Directory(_) | Self::Clone(_) => None,
        }
    }

    pub(super) fn kind(self) -> u8 {
        match self {
            Self::Directory(_) | Self::Session(_) => DT_DIR,
            Self::Data(_) => DT_CHR,
            _ => DT_REG,
        }
    }

    pub(super) fn qid(self) -> Qid {
        let path = match self {
            Self::Directory(IpVersion::Ipv4) => 0,
            Self::Clone(IpVersion::Ipv4) => 1,
            Self::Directory(IpVersion::Ipv6) => 2,
            Self::Clone(IpVersion::Ipv6) => 3,
            Self::Session(id) => u64::from(id) * 8,
            Self::Control(id) => u64::from(id) * 8 + 1,
            Self::Data(id) => u64::from(id) * 8 + 2,
            Self::Local(id) => u64::from(id) * 8 + 3,
            Self::Events(id) => u64::from(id) * 8 + 4,
            Self::Remote(id) => u64::from(id) * 8 + 5,
        };
        Qid::from_dirent(self.kind(), (1 << 61) | (u64::from(DEVICE) << 32) | path)
    }

    pub(super) fn walk(self, sessions: &Sessions, name: &[u8]) -> Result<Self, u32> {
        match (self, name) {
            (Self::Directory(version), b"clone") => Ok(Self::Clone(version)),
            (Self::Directory(version), name) => {
                let id = super::parse_id(name)?;
                (sessions.version(id) == Ok(version)).then_some(Self::Session(id)).ok_or(ENOENT)
            }
            (Self::Session(id), name) if sessions.exists(id) => match name {
                b".." => sessions.version(id).map(Self::Directory),
                b"ctl" => Ok(Self::Control(id)),
                b"data" => Ok(Self::Data(id)),
                b"local" => Ok(Self::Local(id)),
                b"remote" => Ok(Self::Remote(id)),
                b"events" => Ok(Self::Events(id)),
                _ => Err(ENOENT),
            },
            (Self::Session(_), _) => Err(ENOENT),
            _ => Err(ENOTDIR),
        }
    }

    pub(super) fn visit(
        self, sessions: &Sessions, offset: u64, mut visit: impl FnMut(DirectoryEntry<'_>) -> bool,
    ) -> Result<(), u32> {
        let mut entry = |node: Self, next, name: &[u8]| {
            visit(DirectoryEntry { qid: node.qid(), next, kind: node.kind(), name })
        };
        match self {
            Self::Directory(version) => {
                if offset == 0 && !entry(Self::Clone(version), 1, b"clone") {
                    return Ok(());
                }
                let mut cookie = offset.max(1);
                while let Some(id) = sessions.ids(version).filter(|&id| u64::from(id) + 1 > cookie).min() {
                    let mut digits = [0; 10];
                    let start = decimal(id, &mut digits);
                    cookie = u64::from(id) + 1;
                    if !entry(Self::Session(id), cookie, &digits[start..]) {
                        break;
                    }
                }
            }
            Self::Session(id) if sessions.exists(id) => {
                for (index, (file, name)) in [
                    (Self::Control(id), b"ctl".as_slice()),
                    (Self::Data(id), b"data"),
                    (Self::Local(id), b"local"),
                    (Self::Events(id), b"events"),
                    (Self::Remote(id), b"remote"),
                ].into_iter().enumerate() {
                    let next = index as u64 + 1;
                    if next > offset && !entry(file, next, name) {
                        break;
                    }
                }
            }
            Self::Session(_) => return Err(ENOENT),
            _ => return Err(ENOTDIR),
        }
        Ok(())
    }
}

pub(super) const fn endpoint_size(version: IpVersion) -> usize {
    match version {
        IpVersion::Ipv4 => 6,
        IpVersion::Ipv6 => 18,
    }
}

pub(super) fn encode_endpoint(socket: IpEndpoint, output: &mut [u8]) {
    let end = endpoint_size(socket.addr.version());
    match socket.addr {
        IpAddress::Ipv4(address) => output[..4].copy_from_slice(&address.octets()),
        IpAddress::Ipv6(address) => output[..16].copy_from_slice(&address.octets()),
    }
    output[end - 2..end].copy_from_slice(&socket.port.to_be_bytes());
}

pub(super) fn split_record(version: IpVersion, input: &[u8]) -> Result<(IpEndpoint, &[u8]), u32> {
    let end = endpoint_size(version);
    let (prefix, bytes) = input.split_at_checked(end).ok_or(EINVAL)?;
    let address = match version {
        IpVersion::Ipv4 => Ipv4Addr::from(<[u8; 4]>::try_from(&prefix[..4]).unwrap()).into(),
        IpVersion::Ipv6 => Ipv6Addr::from(<[u8; 16]>::try_from(&prefix[..16]).unwrap()).into(),
    };
    let port = u16::from_be_bytes([prefix[end - 2], prefix[end - 1]]);
    Ok((IpEndpoint::new(address, port), bytes))
}

pub(super) fn write_record(socket: IpEndpoint, bytes: &[u8], output: &mut [u8]) -> Result<usize, u32> {
    let prefix = endpoint_size(socket.addr.version());
    let size = prefix + bytes.len();
    let output = output.get_mut(..size).ok_or(EMSGSIZE)?;
    encode_endpoint(socket, output);
    output[prefix..].copy_from_slice(bytes);
    Ok(size)
}

pub(super) fn events(read: bool, write: bool) -> [u8; 2] {
    ((if read { POLLIN | POLLRDNORM } else { 0 }) | (if write { POLLOUT } else { 0 })).to_le_bytes()
}
