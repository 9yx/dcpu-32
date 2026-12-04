//! Shared archive member contract and input format detection.
use super::{cpio, stream, tar};
use alloc::vec::Vec;
use dcpu32_user::stat::{S_IFBLK, S_IFCHR, Timespec};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    File,
    Directory,
    Symlink,
    Hardlink,
    Fifo,
    // The archive number can be wider than the guest dev_t.
    Character(Option<u32>),
    Block(Option<u32>),
    Unsupported,
}

impl Kind {
    pub fn device(self) -> Option<(u32, Option<u32>)> {
        match self {
            Self::Character(number) => Some((S_IFCHR, number)),
            Self::Block(number) => Some((S_IFBLK, number)),
            _ => None,
        }
    }

    pub fn tracks_links(self) -> bool {
        matches!(self, Self::File | Self::Symlink | Self::Fifo) || self.device().is_some()
    }
}

#[derive(Clone)]
pub(super) struct Member {
    pub name: Vec<u8>,
    pub target: Vec<u8>,
    pub kind: Kind,
    pub size: u64,
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
    pub mtime: Timespec,
    pub atime: Option<Timespec>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Format {
    Ustar,
    Pax,
    Cpio,
}

pub(super) enum Reader<'a> {
    Tar(tar::Reader<'a>),
    Cpio(cpio::Reader),
}

impl<'a> Reader<'a> {
    pub fn new(fd: i32, fields: &'a tar::HeaderFields) -> Result<Self, u32> {
        let mut first = [0; cpio::HEADER_SIZE];
        let count = stream::read_some(fd, &mut first)?;
        if count == 0 {
            return Ok(Self::Tar(tar::Reader::new(fd, None, fields)));
        }
        stream::exact(fd, &mut first[count..])?;
        Ok(
            if first.starts_with(&cpio::MAGIC)
                && first[6..].iter().all(|&b| matches!(b, b'0'..=b'7'))
            {
                Self::Cpio(cpio::Reader::new(fd, first))
            } else {
                Self::Tar(tar::Reader::new(fd, Some(first), fields))
            },
        )
    }

    pub fn header(&mut self) -> Result<Option<Member>, u32> {
        match self {
            Self::Tar(reader) => reader.header(),
            Self::Cpio(reader) => reader.header(),
        }
    }

    pub fn payload(&mut self, size: u64, output: Option<i32>) -> Result<(), u32> {
        match self {
            Self::Tar(reader) => reader.payload(size, output),
            Self::Cpio(reader) => reader.payload(size, output),
        }
    }

    pub fn link_data(&self, member: &Member) -> bool {
        matches!(self, Self::Tar(_)) && (member.size != 0 || self.extended(b"size").is_some())
    }

    pub fn keyword<'m>(&'m self, member: &'m Member, key: &[u8]) -> Option<&'m [u8]> {
        match self {
            Self::Tar(reader) => reader.keyword(key),
            Self::Cpio(_) if key == b"c_name" => Some(&member.name),
            Self::Cpio(reader) => reader.keyword(key),
        }
    }

    pub fn removed(&self, key: &[u8]) -> bool {
        matches!(self, Self::Tar(reader) if reader.removed(key))
    }

    pub fn extended(&self, key: &[u8]) -> Option<&[u8]> {
        match self {
            Self::Tar(reader) => reader.value(key),
            Self::Cpio(_) => None,
        }
    }

    pub fn group(&self) -> Option<u64> {
        match self {
            Self::Cpio(reader) => reader.group,
            Self::Tar(_) => None,
        }
    }
}
