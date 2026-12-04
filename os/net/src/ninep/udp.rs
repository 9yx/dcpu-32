//! 9P nodes and record encoding for the UDP socket pool.

use core::net::{Ipv4Addr, SocketAddrV4};

use dcpu32_user::{
    dirent::{DT_CHR, DT_DIR, DT_REG},
    ninep::{DirectoryEntry, Qid},
    poll::{POLLIN, POLLOUT, POLLRDNORM},
    EINVAL, EMSGSIZE, ENOENT, ENOTDIR,
};

use super::{decimal, DEVICE, ENDPOINT_BYTES};
use crate::udp::Sessions;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum UdpNode {
    Directory,
    Clone,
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
            Self::Directory | Self::Clone => None,
        }
    }

    pub(super) fn kind(self) -> u8 {
        match self {
            Self::Directory | Self::Session(_) => DT_DIR,
            Self::Data(_) => DT_CHR,
            _ => DT_REG,
        }
    }

    pub(super) fn qid(self) -> Qid {
        let path = match self {
            Self::Directory => 0,
            Self::Clone => 1,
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
            (Self::Directory, b"clone") => Ok(Self::Clone),
            (Self::Directory, name) => {
                let id = super::parse_id(name)?;
                sessions.exists(id).then_some(Self::Session(id)).ok_or(ENOENT)
            }
            (Self::Session(id), name) if sessions.exists(id) => match name {
                b".." => Ok(Self::Directory),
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
            Self::Directory => {
                if offset == 0 && !entry(Self::Clone, 1, b"clone") {
                    return Ok(());
                }
                let mut cookie = offset.max(1);
                while let Some(id) = sessions.ids().filter(|&id| u64::from(id) + 1 > cookie).min() {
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

pub(super) fn encode_endpoint(socket: SocketAddrV4, output: &mut [u8]) {
    output[..4].copy_from_slice(&socket.ip().octets());
    output[4..ENDPOINT_BYTES].copy_from_slice(&socket.port().to_be_bytes());
}

pub(super) fn split_record(input: &[u8]) -> Result<(SocketAddrV4, &[u8]), u32> {
    let (prefix, bytes) = input.split_at_checked(ENDPOINT_BYTES).ok_or(EINVAL)?;
    let address = Ipv4Addr::new(prefix[0], prefix[1], prefix[2], prefix[3]);
    let port = u16::from_be_bytes([prefix[4], prefix[5]]);
    Ok((SocketAddrV4::new(address, port), bytes))
}

pub(super) fn write_record(socket: SocketAddrV4, bytes: &[u8], output: &mut [u8]) -> Result<usize, u32> {
    let size = ENDPOINT_BYTES + bytes.len();
    let output = output.get_mut(..size).ok_or(EMSGSIZE)?;
    encode_endpoint(socket, output);
    output[ENDPOINT_BYTES..].copy_from_slice(bytes);
    Ok(size)
}

pub(super) fn events(read: bool, write: bool) -> [u8; 2] {
    ((if read { POLLIN | POLLRDNORM } else { 0 }) | (if write { POLLOUT } else { 0 })).to_le_bytes()
}
