//! POSIX portable ASCII (odc) cpio records. Fields and payloads have no padding.
use super::{
    archive::{Kind, Member},
    create::Identity,
    stream::{self, Writer},
    tar::octal,
};
use alloc::{collections::BTreeMap, vec, vec::Vec};
use dcpu32_user::{
    EINVAL, ENOMEM, EOVERFLOW, PATH_MAX,
    stat::{S_IFBLK, S_IFCHR, S_IFDIR, S_IFIFO, S_IFLNK, S_IFMT, S_IFREG, Timespec},
};

pub(super) const MAGIC: [u8; 6] = *b"070707";
pub(super) const HEADER_SIZE: usize = 76;
const TRAILER: &[u8] = b"TRAILER!!!";
const FIELD_MASK: u64 = (1 << 18) - 1;

pub(super) struct Reader {
    fd: i32,
    first: Option<[u8; HEADER_SIZE]>,
    pub offset: u64,
    pub group: Option<u64>,
    pub max_id: u64,
    last_header: [u8; HEADER_SIZE],
}

impl Reader {
    pub fn new(fd: i32, first: [u8; HEADER_SIZE]) -> Self {
        Self {
            fd,
            first: Some(first),
            offset: 0,
            group: None,
            max_id: 0,
            last_header: [0; HEADER_SIZE],
        }
    }

    pub fn header(&mut self) -> Result<Option<Member>, u32> {
        let header = if let Some(first) = self.first.take() {
            first
        } else {
            let mut header = [0; HEADER_SIZE];
            stream::exact(self.fd, &mut header)?;
            header
        };
        if header[..6] != MAGIC {
            return Err(EINVAL);
        }
        let number = |start, end| octal(&header[start..end]);
        let id = (number(6, 12)? << 18) | number(12, 18)?;
        let mode = number(18, 24)? as u32;
        let size = number(65, 76)?;
        let name_size = number(59, 65)? as usize;
        // The six-octal-digit field bounds this allocation independently of PATH_MAX.
        if name_size < 2 {
            return Err(EOVERFLOW);
        }
        let mut name = vec![0; name_size];
        stream::exact(self.fd, &mut name)?;
        if name.pop() != Some(0) || name.contains(&0) {
            return Err(EINVAL);
        }
        if name == TRAILER {
            return if size == 0 { Ok(None) } else { Err(EINVAL) };
        }
        let kind = match mode & S_IFMT {
            S_IFREG => Kind::File,
            S_IFDIR => Kind::Directory,
            S_IFLNK => Kind::Symlink,
            S_IFIFO => Kind::Fifo,
            S_IFCHR => Kind::Character(Some(number(42, 48)? as u32)),
            S_IFBLK => Kind::Block(Some(number(42, 48)? as u32)),
            _ => Kind::Unsupported,
        };
        let mut member = Member {
            name,
            target: Vec::new(),
            kind,
            size,
            mode: mode & 0o7777,
            uid: number(24, 30)? as u32,
            gid: number(30, 36)? as u32,
            mtime: Timespec::new(number(48, 59)? as i64, 0),
            atime: None,
        };
        let links = number(36, 42)?;
        self.group = (kind.tracks_links() && links > 1).then_some(id);
        self.max_id = self.max_id.max(id);
        self.advance((HEADER_SIZE + name_size) as u64)?;
        if kind == Kind::Symlink {
            if size >= PATH_MAX as u64 {
                return Err(EOVERFLOW);
            }
            member.target.resize(size as usize, 0);
            stream::exact(self.fd, &mut member.target)?;
            self.advance(size)?;
            member.size = 0;
        } else if (matches!(kind, Kind::Directory | Kind::Fifo) || kind.device().is_some()) && size != 0 {
            return Err(EINVAL);
        }
        self.last_header = header;
        Ok(Some(member))
    }

    pub fn keyword(&self, key: &[u8]) -> Option<&[u8]> {
        let range = match key {
            b"c_magic" => 0..6,
            b"c_dev" => 6..12,
            b"c_ino" => 12..18,
            b"c_mode" => 18..24,
            b"c_uid" => 24..30,
            b"c_gid" => 30..36,
            b"c_nlink" => 36..42,
            b"c_rdev" => 42..48,
            b"c_mtime" => 48..59,
            b"c_namesize" => 59..65,
            b"c_filesize" => 65..76,
            _ => return None,
        };
        Some(&self.last_header[range])
    }

    pub fn payload(&mut self, size: u64, output: Option<i32>) -> Result<(), u32> {
        stream::copy(self.fd, output, size)?;
        self.advance(size)
    }

    pub fn payload_prefix(&mut self, size: u64, limit: u64) -> Result<Vec<u8>, u32> {
        let mut bytes = Vec::new();
        let wanted = size.min(limit);
        if wanted > isize::MAX as u64 {
            return Err(EOVERFLOW);
        }
        let mut left = wanted;
        let mut block = [0; 8192];
        while left > 0 {
            let count = left.min(block.len() as u64) as usize;
            stream::exact(self.fd, &mut block[..count])?;
            bytes.try_reserve(count).map_err(|_| ENOMEM)?;
            bytes.extend_from_slice(&block[..count]);
            left -= count as u64;
        }
        stream::copy(self.fd, None, size - wanted)?;
        self.advance(size)?;
        Ok(bytes)
    }

    fn advance(&mut self, size: u64) -> Result<(), u32> {
        self.offset = self.offset.checked_add(size).ok_or(EOVERFLOW)?;
        Ok(())
    }
}

pub(super) struct Encoder {
    serial: u64,
    groups: BTreeMap<Identity, u64>,
}

impl Encoder {
    pub fn new(serial: u64) -> Self {
        Self {
            serial,
            groups: BTreeMap::new(),
        }
    }

    pub fn write(
        &mut self,
        writer: &mut Writer,
        member: &Member,
        source: Option<i32>,
        identity: Identity,
        links: u32,
    ) -> Result<(), u32> {
        if member.name == TRAILER {
            return Err(EINVAL);
        }
        let kind = match member.kind {
            Kind::File => S_IFREG,
            Kind::Directory => S_IFDIR,
            Kind::Symlink => S_IFLNK,
            Kind::Fifo => S_IFIFO,
            kind => kind.device().ok_or(EINVAL)?.0,
        };
        let grouped = member.kind.tracks_links() && links > 1;
        let id = if let Some(&known) = self.groups.get(&identity) {
            known
        } else {
            self.serial = self.serial.checked_add(1).ok_or(EOVERFLOW)?;
            if grouped {
                self.groups.insert(identity, self.serial);
            }
            self.serial
        };
        let size = if member.kind == Kind::Symlink {
            member.target.len() as u64
        } else {
            member.size
        };
        let device = member.kind.device()
            .map(|(_, number)| number.ok_or(EOVERFLOW))
            .transpose()?.unwrap_or(0);
        header(
            writer,
            &member.name,
            [
                id >> 18,
                id & FIELD_MASK,
                u64::from(kind | member.mode),
                u64::from(member.uid),
                u64::from(member.gid),
                if grouped { u64::from(links) } else { 1 },
                u64::from(device),
                u64::try_from(member.mtime.tv_sec).map_err(|_| EOVERFLOW)?,
                member.name.len() as u64 + 1,
                size,
            ],
        )?;
        if member.kind == Kind::Symlink {
            writer.bytes(&member.target)?;
        } else if size != 0 {
            writer.payload(source.ok_or(EINVAL)?, size)?;
        }
        Ok(())
    }
}

pub(super) fn finish(mut writer: Writer) -> Result<(), u32> {
    header(
        &mut writer,
        TRAILER,
        [0, 0, 0, 0, 0, 1, 0, 0, TRAILER.len() as u64 + 1, 0],
    )?;
    writer.finish()
}

fn header(writer: &mut Writer, name: &[u8], values: [u64; 10]) -> Result<(), u32> {
    let mut header = [b'0'; HEADER_SIZE];
    header[..6].copy_from_slice(&MAGIC);
    let mut position = 6;
    for (index, value) in values.into_iter().enumerate() {
        let width = if matches!(index, 7 | 9) { 11 } else { 6 };
        if value >> (width * 3) != 0 {
            return Err(EOVERFLOW);
        }
        let mut digits = value;
        for byte in header[position..position + width].iter_mut().rev() {
            *byte += (digits & 7) as u8;
            digits >>= 3;
        }
        position += width;
    }
    writer.bytes(&header)?;
    writer.bytes(name)?;
    writer.bytes(b"\0")
}
