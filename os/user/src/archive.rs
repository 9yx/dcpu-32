//! Read-only POSIX ustar archive on a 512-byte sector block device.
//!
//! Hard links share the data and metadata of their target header.
use crate::{
    config::VolumeLimit,
    credentials::FileAccess,
    dirent::{DirEntry, DIRENT_BYTES, DT_DIR, DT_LNK, DT_REG},
    stat::{Stat, Timespec, S_IFDIR, S_IFLNK, S_IFMT, S_IFREG},
    EINVAL, EIO, EISDIR, ENAMETOOLONG, ENOENT, ENOTDIR, ENOTSUP, EOVERFLOW,
};

pub(crate) const SECTOR: usize = 512;
pub(crate) const NAME_MAX: usize = 100;
const DEVICE: u32 = 1;
const PREFIX_MAX: usize = 155;
pub(crate) const MEMBER_PATH_MAX: usize = PREFIX_MAX + 1 + NAME_MAX;
const MAGIC: &[u8; 6] = b"ustar\0";
const VERSION: &[u8; 2] = b"00";
const TYPE_REGULAR: u8 = b'0';
const TYPE_REGULAR_OLD: u8 = 0;
const TYPE_HARD_LINK: u8 = b'1';
const TYPE_SYMLINK: u8 = b'2';
const TYPE_DIRECTORY: u8 = b'5';
const LINK_NAME_BYTES: usize = 100;
const LINK_NAME: core::ops::Range<usize> = 157..157 + LINK_NAME_BYTES;

pub(crate) fn path_limit(limit: VolumeLimit, sectors: u64) -> u32 {
    match limit {
        VolumeLimit::NameBytes => NAME_MAX as u32,
        VolumeLimit::Links => sectors.clamp(1, i32::MAX as u64) as u32,
        VolumeLimit::CreateSymlinks => 0,
        VolumeLimit::SymlinkBytes => LINK_NAME_BYTES as u32,
        // The reader accepts a full field of octal digits and one sign bit is needed.
        VolumeLimit::FileSizeBits => (SIZE_LEN * 3 + 1) as u32,
        VolumeLimit::TimestampResolution => 1_000_000_000,
        VolumeLimit::AllocationBytes => SECTOR as u32,
    }
}
const CHECKSUM_OFFSET: usize = 148;
const CHECKSUM_LEN: usize = 8;
const SIZE_OFFSET: usize = 124;
const SIZE_LEN: usize = 12;
const TYPE_OFFSET: usize = 156;

pub use crate::block::BlockDevice;

/// A device with no sectors. Named members are absent.
pub struct NoDisk;

impl BlockDevice for NoDisk {
    fn capacity(&self) -> u64 {
        0
    }

    fn read_sector(&mut self, _lba: u64, _block: &mut [u8; 512]) -> Result<(), u32> {
        Err(EIO)
    }
}

/// A named entry inside the archive.
#[derive(Clone, Copy, Debug)]
pub(crate) struct File {
    start: u64,
    pub(crate) size: u64,
    pub(crate) access: FileAccess,
    mtime: i64,
}

impl File {
    pub(crate) const ROOT: Self = Self {
        start: 0, size: 0, access: FileAccess::root(S_IFDIR | 0o555), mtime: 0,
    };

    pub(crate) fn is_directory(self) -> bool {
        self.access.mode & S_IFMT == S_IFDIR
    }

    pub(crate) fn is_root(self) -> bool {
        self.start == 0
    }

    pub(crate) fn is_symlink(self) -> bool {
        self.access.mode & S_IFMT == S_IFLNK
    }

    pub(crate) fn regular(self) -> Result<Self, u32> {
        if self.is_directory() {
            Err(EISDIR)
        } else if self.is_symlink() {
            Err(EINVAL)
        } else {
            Ok(self)
        }
    }

    pub(crate) fn stat(self) -> Stat {
        let mut result = Stat::device(DEVICE, self.inode(), self.access.mode);
        let time = Timespec::seconds(self.mtime);
        result.st_uid = self.access.uid;
        result.st_gid = self.access.gid;
        result.st_size = self.size as i64;
        result.st_blksize = SECTOR as i32;
        if !self.is_symlink() {
            result.st_blocks = self.size.div_ceil(SECTOR as u64) as i64;
        }
        result.st_atim = time;
        result.st_mtim = time;
        result.st_ctim = time;
        result
    }

    pub(crate) fn inode(self) -> u64 {
        self.start + 1
    }
}

/// Read-only view of a ustar archive.
pub(crate) struct Archive<D: BlockDevice> {
    device: D,
    cache: SectorCache,
    cached: Option<u64>,
    // The disk is immutable. Cache counts once without capping visible links.
    links: Option<LinkCounts>,
}

#[derive(Clone, Copy, Default)]
struct LinkCount {
    start: u64,
    count: u32,
}

#[derive(Default)]
struct LinkCounts {
    groups: [LinkCount; 32],
    overflow: bool,
}

impl LinkCounts {
    fn record(&mut self, start: u64) -> Result<(), u32> {
        if let Some(group) = self.groups.iter_mut().find(|group| group.start == start || group.start == 0) {
            group.start = start;
            group.count = group.count.checked_add(1).ok_or(EOVERFLOW)?;
        } else {
            self.overflow = true;
        }
        Ok(())
    }
}

#[repr(align(4))]
struct SectorCache([u8; SECTOR]);

pub(crate) enum DirectoryVisit {
    Continue,
    StopBefore,
    StopAfter,
}

impl<D: BlockDevice> Archive<D> {
    pub(crate) const fn new(device: D) -> Self {
        Self {
            device,
            cache: SectorCache([0; SECTOR]),
            cached: None,
            links: None,
        }
    }

    pub(crate) fn statvfs(&self) -> crate::statvfs::StatVfs {
        crate::statvfs::StatVfs {
            f_bsize: SECTOR as u32,
            f_frsize: SECTOR as u32,
            f_blocks: self.device.capacity(),
            f_fsid: DEVICE,
            f_flag: crate::statvfs::ST_RDONLY,
            f_namemax: NAME_MAX as u32,
            ..Default::default()
        }
    }

    /// Finds a regular file by its exact flat path.
    #[cfg(test)]
    pub(crate) fn lookup(&mut self, path: &[u8]) -> Result<File, u32> {
        self.entry(path)?.regular()
    }

    pub(crate) fn entry(&mut self, path: &[u8]) -> Result<File, u32> {
        if path.rsplit(|&byte| byte == b'/').next().is_some_and(|name| name.len() > NAME_MAX) {
            return Err(ENAMETOOLONG);
        }
        let (lba, header) = self.find_before(path, self.device.capacity())?;
        let (lba, header) = self.resolve_link(lba, header)?;
        let block = self.sector(lba)?;
        let (kind, size) = match header.typeflag {
            TYPE_DIRECTORY => (S_IFDIR, 0),
            TYPE_REGULAR | TYPE_REGULAR_OLD => (S_IFREG, header.size),
            TYPE_SYMLINK => (S_IFLNK, trim_nul(&block[LINK_NAME]).len() as u64),
            _ => return Err(ENOTSUP),
        };
        Ok(File {
            start: lba + 1,
            size,
            access: FileAccess {
                mode: kind | header.mode,
                uid: optional_octal(&block[108..116])? as u32,
                gid: optional_octal(&block[116..124])? as u32,
            },
            mtime: optional_octal(&block[136..148])? as i64,
        })
    }

    fn header_at(&mut self, lba: u64) -> Result<Option<(Header, u64)>, u32> {
        let block = self.sector(lba)?;
        if block.iter().all(|&byte| byte == 0) {
            return Ok(None);
        }
        let header = Header::parse(block)?;
        let next = header.next_lba(lba)?;
        if next > self.device.capacity() {
            return Err(EIO);
        }
        Ok(Some((header, next)))
    }

    fn find_before(&mut self, path: &[u8], end: u64) -> Result<(u64, Header), u32> {
        let mut lba = 0;
        while lba < end {
            let Some((header, next)) = self.header_at(lba)? else { break };
            if header.matches(path) {
                return Ok((lba, header));
            }
            lba = next;
        }
        Err(ENOENT)
    }

    fn resolve_link(&mut self, mut lba: u64, mut header: Header) -> Result<(u64, Header), u32> {
        let alias = header.typeflag == TYPE_HARD_LINK;
        while header.typeflag == TYPE_HARD_LINK {
            let target: [u8; LINK_NAME_BYTES] = self.sector(lba)?[LINK_NAME].try_into().unwrap();
            let target = archive_path(trim_nul(&target));
            if target.is_empty() {
                return Err(ENOENT);
            }
            // Only earlier members can be targets. This also rules out cycles.
            (lba, header) = self.find_before(target, lba)?;
        }
        if alias && !matches!(header.typeflag, TYPE_REGULAR | TYPE_REGULAR_OLD | TYPE_SYMLINK) {
            return Err(ENOTSUP);
        }
        Ok((lba, header))
    }

    fn visit_links(&mut self, mut visit: impl FnMut(u64) -> Result<(), u32>) -> Result<(), u32> {
        let mut lba = 0;
        while lba < self.device.capacity() {
            let Some((header, next)) = self.header_at(lba)? else { break };
            if header.typeflag == TYPE_HARD_LINK {
                match self.resolve_link(lba, header) {
                    Ok((target, _)) => visit(target + 1)?,
                    Err(ENOENT | ENOTSUP) => (),
                    Err(error) => return Err(error),
                }
            }
            lba = next;
        }
        Ok(())
    }

    pub(crate) fn link_count(&mut self, file: File) -> Result<u32, u32> {
        if file.is_directory() {
            return Ok(1);
        }
        let start = file.start;
        if self.links.is_none() {
            let mut counts = LinkCounts::default();
            self.visit_links(|target| counts.record(target))?;
            self.links = Some(counts);
        }
        let counts = self.links.as_ref().unwrap();
        let aliases = match counts.groups.iter().find(|group| group.start == start) {
            Some(group) => group.count,
            None if counts.overflow => {
                let mut count = 0u32;
                self.visit_links(|target| {
                    if target == start {
                        count = count.checked_add(1).ok_or(EOVERFLOW)?;
                    }
                    Ok(())
                })?;
                count
            }
            None => 0,
        };
        aliases.checked_add(1).ok_or(EOVERFLOW)
    }

    pub(crate) fn read_link(&mut self, file: File, output: &mut [u8]) -> Result<usize, u32> {
        if !file.is_symlink() {
            return Err(EINVAL);
        }
        let block = self.sector(file.start - 1)?;
        let target = trim_nul(&block[LINK_NAME]);
        let count = target.len().min(output.len());
        output[..count].copy_from_slice(&target[..count]);
        Ok(count)
    }

    /// Reads from `offset`, returning the number of bytes read. Bytes read
    /// before a device error are reported in the returned length.
    pub(crate) fn read(&mut self, file: File, offset: u64, buf: &mut [u8]) -> Result<usize, u32> {
        file.regular()?;
        let length = file.size.saturating_sub(offset).min(buf.len() as u64) as usize;
        let mut position = offset;
        let mut done = 0usize;
        let mut try_batch = true;
        while done < length {
            let sector = file.start + position / SECTOR as u64;
            let in_sector = (position % SECTOR as u64) as usize;
            if try_batch && in_sector == 0 && self.cached != Some(sector) {
                let sectors = ((length - done) / SECTOR).min(crate::block::BATCH_SECTORS);
                if sectors >= 2 {
                    let bytes = sectors * SECTOR;
                    let (blocks, _) = buf[done..done + bytes].as_chunks_mut::<SECTOR>();
                    match self.device.read_sectors_direct(sector, blocks) {
                        Some(Ok(())) => {
                            done += bytes;
                            position += bytes as u64;
                            continue;
                        }
                        // A sector-at-a-time retry reports the readable prefix.
                        _ => try_batch = false,
                    }
                }
            }
            let count = (SECTOR - in_sector).min(length - done);
            let output = &mut buf[done..done + count];
            // Keep the last sector cached for a follow-up read. Interior
            // whole sectors can go straight to an aligned output buffer.
            let direct = if count == SECTOR && done + count < length
                && self.cached != Some(sector) && output.as_ptr().cast::<u32>().is_aligned()
            {
                self.device.read_sector_direct(sector, output.try_into().unwrap())
            } else {
                None
            };
            let result = direct.unwrap_or_else(|| {
                self.sector(sector).map(|block| output.copy_from_slice(&block[in_sector..in_sector + count]))
            });
            match result {
                Ok(()) => (),
                Err(_) if done != 0 => return Ok(done),
                Err(errno) => return Err(errno),
            }
            done += count;
            position += count as u64;
        }
        Ok(done)
    }

    pub(crate) fn directory_end(&self) -> u64 {
        self.device.capacity().saturating_add(2)
    }

    /// Cookies 0 and 1 identify "." and ".."; later cookies are header
    /// sector numbers plus two. The caller commits the cookie on delivery.
    pub(crate) fn read_dir(
        &mut self, dir: File, cookie: u64, output: &mut [u8], include: impl Fn(&[u8]) -> bool,
    ) -> Result<(usize, u64), u32> {
        let mut written = 0;
        let next = self.visit_directory(dir, cookie, |inode, _, kind, name| {
            if !include(name) {
                return DirectoryVisit::Continue;
            }
            let Some(entry) = output.get_mut(written..written + DIRENT_BYTES) else {
                return DirectoryVisit::StopBefore;
            };
            DirEntry::encode(entry, inode, kind, name);
            written += DIRENT_BYTES;
            if output.len() - written < DIRENT_BYTES {
                DirectoryVisit::StopAfter
            } else {
                DirectoryVisit::Continue
            }
        })?;
        Ok((written, next))
    }

    pub(crate) fn visit_directory(
        &mut self, dir: File, mut cookie: u64,
        mut visit: impl FnMut(u64, u64, u8, &[u8]) -> DirectoryVisit,
    ) -> Result<u64, u32> {
        let capacity = self.device.capacity();
        let end = capacity.checked_add(2).ok_or(EIO)?;
        if cookie > end {
            return Err(ENOENT);
        }
        if cookie == end {
            return Ok(end);
        }
        let mut directory = [0; MEMBER_PATH_MAX];
        let directory = self.directory_path(dir, &mut directory)?;
        let mut member = [0; MEMBER_PATH_MAX];
        while cookie < end {
            let before = cookie;
            let (inode, kind, name): (_, _, &[u8]) = match cookie {
                0 => {
                    cookie = 1;
                    (dir.inode(), DT_DIR, b".")
                }
                1 => {
                    let parent = match directory.iter().rposition(|&byte| byte == b'/') {
                        Some(split) => self.entry(&directory[..split])?,
                        None => File::ROOT,
                    };
                    cookie = 2;
                    (parent.inode(), DT_DIR, b"..")
                }
                _ => {
                    let lba = cookie - 2;
                    let Some((header, next)) = self.header_at(lba)? else {
                        cookie = end;
                        break;
                    };
                    cookie = next + 2;
                    let path = header.path(&mut member);
                    let name = if directory.is_empty() {
                        path
                    } else {
                        let Some(name) = path.strip_prefix(directory).and_then(|p| p.strip_prefix(b"/")) else {
                            continue;
                        };
                        name
                    };
                    if name.is_empty() || name == b"." || name == b".." || name.contains(&b'/') {
                        continue;
                    }
                    let (target, header) = match self.resolve_link(lba, header) {
                        Ok(target) => target,
                        Err(ENOENT | ENOTSUP) => continue,
                        Err(error) => return Err(error),
                    };
                    let kind = match header.typeflag {
                        TYPE_DIRECTORY => DT_DIR,
                        TYPE_SYMLINK => DT_LNK,
                        TYPE_REGULAR | TYPE_REGULAR_OLD => DT_REG,
                        _ => continue,
                    };
                    (target + 2, kind, name)
                }
            };
            match visit(inode, cookie, kind, name) {
                DirectoryVisit::Continue => (),
                DirectoryVisit::StopBefore => return Ok(before),
                DirectoryVisit::StopAfter => return Ok(cookie),
            }
        }
        Ok(cookie)
    }

    pub(crate) fn directory_path<'a>(
        &mut self, dir: File, output: &'a mut [u8; MEMBER_PATH_MAX],
    ) -> Result<&'a [u8], u32> {
        if !dir.is_directory() {
            return Err(ENOTDIR);
        }
        if dir.start == 0 {
            Ok(&output[..0])
        } else {
            Ok(Header::parse(self.sector(dir.start - 1)?)?.path(output))
        }
    }

    fn sector(&mut self, lba: u64) -> Result<&[u8; SECTOR], u32> {
        if self.cached != Some(lba) {
            self.cached = None;
            self.device.read_sector(lba, &mut self.cache.0)?;
            self.cached = Some(lba);
        }
        Ok(&self.cache.0)
    }
}

struct Header {
    name: [u8; NAME_MAX],
    prefix: [u8; PREFIX_MAX],
    size: u64,
    typeflag: u8,
    mode: u32,
}

impl Header {
    fn parse(block: &[u8; SECTOR]) -> Result<Self, u32> {
        if &block[257..263] != MAGIC || &block[263..265] != VERSION {
            return Err(EIO);
        }
        if !checksum_matches(block) {
            return Err(EIO);
        }
        let size = parse_octal(&block[SIZE_OFFSET..SIZE_OFFSET + SIZE_LEN])?;
        if block[TYPE_OFFSET] == TYPE_HARD_LINK && size != 0 {
            return Err(EIO);
        }
        let mut name = [0u8; NAME_MAX];
        name.copy_from_slice(&block[..NAME_MAX]);
        let mut prefix = [0u8; PREFIX_MAX];
        prefix.copy_from_slice(&block[345..345 + PREFIX_MAX]);
        Ok(Self {
            name,
            prefix,
            size,
            typeflag: block[TYPE_OFFSET],
            mode: parse_octal(&block[100..108])? as u32 & 0o7777,
        })
    }

    fn matches(&self, path: &[u8]) -> bool {
        let (prefix, name) = self.parts();
        if prefix.is_empty() {
            path == name
        } else {
            prefix.len() + 1 + name.len() == path.len()
                && path.starts_with(prefix)
                && path[prefix.len()] == b'/'
                && &path[prefix.len() + 1..] == name
        }
    }

    fn parts(&self) -> (&[u8], &[u8]) {
        let mut name = trim_nul(&self.name);
        if self.typeflag == TYPE_DIRECTORY {
            name = name.strip_suffix(b"/").unwrap_or(name);
        }
        let prefix = archive_path(trim_nul(&self.prefix));
        if prefix.is_empty() {
            name = archive_path(name);
        }
        (prefix, name)
    }

    fn path<'a>(&self, output: &'a mut [u8; MEMBER_PATH_MAX]) -> &'a [u8] {
        let (prefix, name) = self.parts();
        let start = if prefix.is_empty() {
            0
        } else {
            output[..prefix.len()].copy_from_slice(prefix);
            output[prefix.len()] = b'/';
            prefix.len() + 1
        };
        let end = start + name.len();
        output[start..end].copy_from_slice(name);
        &output[..end]
    }

    fn next_lba(&self, lba: u64) -> Result<u64, u32> {
        let blocks = self.size.div_ceil(SECTOR as u64);
        lba.checked_add(1 + blocks).ok_or(EIO)
    }
}

fn archive_path(mut path: &[u8]) -> &[u8] {
    while let Some(rest) = path.strip_prefix(b"./") {
        path = rest;
    }
    path
}

fn trim_nul(field: &[u8]) -> &[u8] {
    let end = field.iter().position(|&byte| byte == 0).unwrap_or(field.len());
    &field[..end]
}

fn optional_octal(field: &[u8]) -> Result<u64, u32> {
    if field.iter().all(|&byte| byte == 0 || byte == b' ') { Ok(0) } else { parse_octal(field) }
}

fn checksum_matches(block: &[u8; SECTOR]) -> bool {
    let Ok(stored) = parse_octal(&block[CHECKSUM_OFFSET..CHECKSUM_OFFSET + CHECKSUM_LEN]) else {
        return false;
    };
    let sum: u64 = block
        .iter()
        .enumerate()
        .map(|(index, &byte)| {
            if (CHECKSUM_OFFSET..CHECKSUM_OFFSET + CHECKSUM_LEN).contains(&index) {
                u64::from(b' ')
            } else {
                u64::from(byte)
            }
        })
        .sum();
    sum == stored
}

/// Parses a NUL- or space-terminated octal field.
fn parse_octal(field: &[u8]) -> Result<u64, u32> {
    // Base-256 sizes are an extension outside the ustar format.
    if field.first().is_some_and(|byte| byte & 0x80 != 0) {
        return Err(ENOTSUP);
    }
    let mut value = 0u64;
    let mut digits = 0usize;
    let mut terminated = false;
    for &byte in field {
        match byte {
            b'0'..=b'7' if !terminated => {
                value = value
                    .checked_mul(8)
                    .and_then(|v| v.checked_add(u64::from(byte - b'0')))
                    .ok_or(EIO)?;
                digits += 1;
            }
            b' ' | 0 => {
                if digits > 0 {
                    terminated = true;
                } else {
                    break;
                }
            }
            _ => return Err(EIO),
        }
    }
    if terminated && field.last().is_some_and(|&byte| byte != 0 && byte != b' ') {
        return Err(EIO);
    }
    if digits == 0 {
        return Err(EIO);
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Memory {
        sectors: [u8; 8 * SECTOR],
        capacity: u64,
    }

    impl BlockDevice for Memory {
        fn capacity(&self) -> u64 {
            self.capacity
        }

        fn read_sector(&mut self, lba: u64, block: &mut [u8; 512]) -> Result<(), u32> {
            if lba >= self.capacity {
                return Err(EIO);
            }
            let start = lba as usize * SECTOR;
            block.copy_from_slice(&self.sectors[start..start + SECTOR]);
            Ok(())
        }
    }

    fn header(name: &[u8], prefix: &[u8], size: usize, typeflag: u8) -> [u8; SECTOR] {
        header_mode(name, prefix, size, typeflag, b"0000644\0")
    }

    fn header_mode(name: &[u8], prefix: &[u8], size: usize, typeflag: u8, mode: &[u8; 8]) -> [u8; SECTOR] {
        let mut block = [0u8; SECTOR];
        block[..name.len()].copy_from_slice(name);
        block[345..345 + prefix.len()].copy_from_slice(prefix);
        block[100..108].copy_from_slice(mode);
        let size_field = format_octal(size as u64, SIZE_LEN);
        block[SIZE_OFFSET..SIZE_OFFSET + SIZE_LEN].copy_from_slice(&size_field);
        block[257..263].copy_from_slice(MAGIC);
        block[263..265].copy_from_slice(VERSION);
        block[TYPE_OFFSET] = typeflag;
        block[CHECKSUM_OFFSET..CHECKSUM_OFFSET + CHECKSUM_LEN].copy_from_slice(b"        ");
        let sum: u64 = block.iter().map(|&b| u64::from(b)).sum();
        let field = format_octal(sum, CHECKSUM_LEN - 2);
        block[CHECKSUM_OFFSET..CHECKSUM_OFFSET + CHECKSUM_LEN - 2].copy_from_slice(&field[..CHECKSUM_LEN - 2]);
        block[CHECKSUM_OFFSET + CHECKSUM_LEN - 2] = 0;
        block[CHECKSUM_OFFSET + CHECKSUM_LEN - 1] = b' ';
        block
    }

    fn format_octal(value: u64, width: usize) -> [u8; SIZE_LEN] {
        let mut field = [0u8; SIZE_LEN];
        for index in (0..width).rev() {
            field[index] = b'0' + (value >> ((width - 1 - index) * 3) & 7) as u8;
        }
        field
    }

    fn image() -> Memory {
        let mut device = Memory {
            sectors: [0; 8 * SECTOR],
            capacity: 8,
        };
        device.sectors[..SECTOR].copy_from_slice(&header(b"hello.txt", b"", 700, TYPE_REGULAR));
        for index in 0..700 {
            device.sectors[SECTOR + index] = index as u8;
        }
        device.sectors[3 * SECTOR..4 * SECTOR].copy_from_slice(&header(b"./dir/", b"", 0, TYPE_DIRECTORY));
        device.sectors[4 * SECTOR..5 * SECTOR].copy_from_slice(&header(b"nested", b"dir", 3, TYPE_REGULAR));
        device.sectors[5 * SECTOR..5 * SECTOR + 3].copy_from_slice(b"abc");
        device.sectors[6 * SECTOR..7 * SECTOR].copy_from_slice(&header(b"link", b"", 0, b'2'));
        device
    }

    #[test]
    fn ninep_session_serves_archive_and_enforces_fid_lifetime() {
        use crate::ninep::{ArchiveExport, HandleError, Session, Tree};
        use crate::{EACCES, EBADF};

        fn exchange<T: Tree>(
            session: &mut Session<T>, kind: u8, tag: u16, fields: &[&[u8]],
        ) -> [u8; 128] {
            let mut input = [0; 128];
            let mut end = 7;
            for field in fields {
                input[end..end + field.len()].copy_from_slice(field);
                end += field.len();
            }
            input[..4].copy_from_slice(&(end as u32).to_le_bytes());
            input[4] = kind;
            input[5..7].copy_from_slice(&tag.to_le_bytes());
            let mut output = [0; 128];
            let len = session.handle(&input[..end], &mut output).unwrap();
            assert_eq!(u32::from_le_bytes(output[..4].try_into().unwrap()) as usize, len);
            assert_eq!(&output[5..7], &tag.to_le_bytes());
            output
        }

        let mut disk = image();
        disk.sectors[3 * SECTOR..4 * SECTOR]
            .copy_from_slice(&header_mode(b"dir/", b"", 0, TYPE_DIRECTORY, b"0000700\0"));
        let mut session = Session::new(ArchiveExport::new(disk, 1000, 1000, &[]), 128);
        let version: &[&[u8]] = &[&256u32.to_le_bytes(), b"\x08\0", b"9P2000.L"];
        assert_eq!(
            &exchange(&mut session, 100, 65535, version)[..21],
            b"\x15\0\0\0\x65\xff\xff\x80\0\0\0\x08\x009P2000.L",
        );

        let root = 10u32.to_le_bytes();
        let file = 11u32.to_le_bytes();
        let nofid = u32::MAX.to_le_bytes();
        let attach = exchange(&mut session, 104, 1, &[&root, &nofid, b"\0\0\0\0", &[0; 4]]);
        assert_eq!(attach[4], 7);
        assert_eq!(&attach[7..11], &EACCES.to_le_bytes());
        let uid = 1000u32.to_le_bytes();
        let attach = exchange(&mut session, 104, 2, &[&root, &nofid, b"\0\0\0\0", &uid]);
        assert_eq!(&attach[4..20], b"\x69\x02\0\x80\0\0\0\0\x01\0\0\0\0\0\0\0");

        let partial = exchange(
            &mut session, 110, 3, &[&root, &file, b"\x02\0\x03\x00dir\x06\x00nested"],
        );
        assert_eq!((partial[4], partial[7], partial[9]), (111, 1, 0x80));
        let no_file = exchange(&mut session, 12, 4, &[&file, &[0; 4]]);
        assert_eq!(no_file[4], 7);
        assert_eq!(&no_file[7..11], &EBADF.to_le_bytes());

        let walk = exchange(&mut session, 110, 5, &[&root, &file, b"\x01\0\x09\x00hello.txt"]);
        assert_eq!((walk[4], walk[7], walk[9]), (111, 1, 0));
        let read_fields: &[&[u8]] = &[&file, &511u64.to_le_bytes(), &200u32.to_le_bytes()];
        let unopened = exchange(&mut session, 116, 6, read_fields);
        assert_eq!((unopened[4], unopened[7]), (7, EBADF as u8));
        let open = exchange(&mut session, 12, 7, &[&file, &[0; 4]]);
        assert_eq!(&open[7..20], &walk[9..22]);
        let read = exchange(&mut session, 116, 8, read_fields);
        assert_eq!(read[4], 117);
        assert_eq!(&read[7..15], b"\x75\0\0\0\xff\0\x01\x02");
        assert_eq!(
            &exchange(&mut session, 120, 9, &[&file])[..7], b"\x07\0\0\0\x79\x09\0",
        );
        assert_eq!(exchange(&mut session, 116, 10, read_fields)[4], 7);

        let opened = exchange(&mut session, 12, 21, &[&root, &[0; 4]]);
        assert_eq!(opened[4], 13);
        // The reply fits "." but is one byte short of fitting ".." as well.
        let page = exchange(&mut session, 40, 22, &[&root, &[0; 8], &50u32.to_le_bytes()]);
        assert_eq!(&page[..11], b"\x24\0\0\0\x29\x16\0\x19\0\0\0");
        assert_eq!(&page[24..36], b"\x01\0\0\0\0\0\0\0\x04\x01\0.");
        let next = exchange(&mut session, 40, 23, &[&root, &page[24..32], &50u32.to_le_bytes()]);
        assert_eq!(&next[..11], b"\x25\0\0\0\x29\x17\0\x1a\0\0\0");
        assert_eq!(&next[24..37], b"\x02\0\0\0\0\0\0\0\x04\x02\0..");
        let too_short = exchange(&mut session, 40, 24, &[&root, &[0; 8], &24u32.to_le_bytes()]);
        assert_eq!((too_short[4], too_short[7]), (7, crate::EOVERFLOW as u8));

        let mut output = [0; 128];
        assert_eq!(
            session.handle(b"\x08\0\0\0\x78\x0a\0", &mut output),
            Err(HandleError::InvalidFrame),
        );
        let unknown = exchange(&mut session, 100, 65535, &[&64u32.to_le_bytes(), b"\x06\0", b"9P2000"]);
        assert_eq!(&unknown[7..20], b"\x40\0\0\0\x07\0unknown");
        assert_eq!(exchange(&mut session, 120, 11, &[&root])[4], 7);
        assert_eq!(exchange(&mut session, 100, 65535, version)[4], 101);
        assert_eq!(exchange(&mut session, 120, 12, &[&root])[7], EBADF as u8);
        assert_eq!(&exchange(&mut session, 108, 13, &[&8u16.to_le_bytes()])[..7], b"\x07\0\0\0\x6d\x0d\0");
    }

    #[test]
    fn lookup_and_spans() {
        let mut archive = Archive::new(image());
        let file = archive.lookup(b"hello.txt").unwrap();
        assert_eq!(file.size, 700);
        let mut buf = [0u8; 700];
        assert_eq!(archive.read(file, 0, &mut buf), Ok(700));
        for (index, byte) in buf.iter().enumerate() {
            assert_eq!(*byte, index as u8);
        }
        let mut part = [0u8; 10];
        assert_eq!(archive.read(file, 505, &mut part), Ok(10));
        assert_eq!(part[0], 505u32 as u8);
        assert_eq!(archive.read(file, 700, &mut part), Ok(0));
        assert_eq!(archive.lookup(b"missing").err(), Some(ENOENT));
        assert_eq!(archive.lookup(b"dir").err(), Some(EISDIR));
        let link = archive.entry(b"link").unwrap();
        assert!(link.is_symlink());
        assert_eq!(archive.read_link(link, &mut [0; 1]), Ok(0));
        assert_eq!(archive.lookup(b"dir/nested").unwrap().size, 3);
        let mut nested = [0u8; 3];
        let nested_file = archive.lookup(b"dir/nested").unwrap();
        assert_eq!(archive.read(nested_file, 0, &mut nested), Ok(3));
        assert_eq!(&nested, b"abc");
    }

    #[test]
    fn fork_shares_open_descriptions_but_not_descriptors_or_pathnames() {
        use crate::{protocol::*, server::Server, EBADF, EINVAL, SEEK_CUR};

        let mut server = Server::with_disk(image(), |pid, _| match pid {
            1 => Ok(3),
            3 => Ok(4),
            // Model a kernel reusing slot 3 after the old child has left.
            4 => Ok(3 + dcpu32_os_abi::MAX_TASKS as u32),
            _ => Err(11),
        });
        let mut call = |pid, message| server.dispatch(pid, message, |_| panic!(), |_| panic!());
        let path = [
            [OPEN_BEGIN | 9 << 16, 0, 0, 0],
            [OPEN_CHUNK | 8 << 16, 0, u32::from_le_bytes(*b"hell"), u32::from_le_bytes(*b"o.tx")],
            [OPEN_CHUNK | 1 << 16, 8, u32::from(b't'), 0],
        ];
        for message in path {
            assert_eq!(call(1, message)[0], 0);
        }
        assert_eq!(call(1, [DUP, 3, 0, 0]), [0, 4, 0, 0]);
        assert_eq!(call(1, path[0])[0], 0);
        assert_eq!(call(1, [FORK, 0, 0, 0]), [0, 3, 0, 0]);
        assert_eq!(call(3, path[1])[0], EINVAL);
        assert_eq!(call(1, path[1])[0], 0);
        assert_eq!(call(1, path[2]), [0, 5, 0, 0]);

        assert_eq!(call(3, [READ | 2 << 16, 3, 0, 0])[2], 0x0100);
        assert_eq!(call(3, [CLOSE, 3, 0, 0])[0], 0);
        assert_eq!(call(3, [READ | 1 << 16, 3, 0, 0])[0], EBADF);
        assert_eq!(call(1, [LSEEK | SEEK_CUR << 16, 3, 0, 0])[1], 2);
        assert_eq!(call(1, [READ | 1 << 16, 3, 0, 0])[2], 2);
        assert_eq!(call(3, [READ | 1 << 16, 4, 0, 0])[2], 3);
        assert_eq!(call(1, [READ | 1 << 16, 5, 0, 0])[2], 0);

        assert_eq!(call(3, [FORK, 0, 0, 0])[1], 4);
        assert_eq!(call(4, [CLOSE, 4, 0, 0])[0], 0);
        let child = call(4, [FORK, 0, 0, 0])[1];
        assert_eq!(child, 3 + dcpu32_os_abi::MAX_TASKS as u32);
        assert_eq!(call(child, [READ | 1 << 16, 4, 0, 0])[0], EBADF);
        assert_eq!(call(3, [GETPID, 0, 0, 0])[0], EINVAL);
        assert_eq!(call(1, [READ | 1 << 16, 3, 0, 0])[2], 4);
    }

    #[test]
    fn exec_commits_only_marked_descriptors_after_kernel_acceptance() {
        use crate::{protocol::*, server::Server, EACCES, EBADF, EINVAL, ENOEXEC, O_CLOEXEC};
        let mut disk = image();
        disk.sectors[4 * SECTOR..5 * SECTOR].copy_from_slice(&header_mode(
            b"program", b"", 3, TYPE_REGULAR, b"0000100\0",
        ));
        let mut buffer = [0; 3];
        let mut server = Server::with_process_ops(disk, |_, _| Ok(3), |caller, image, args| {
            assert_eq!(caller, 1);
            assert_eq!(image, b"abc");
            if args == b"\x01\0\0\0x\0" { Ok(()) } else { Err(ENOEXEC) }
        }, &mut buffer);
        let mut call = |pid, msg| server.dispatch(pid, msg, |_| panic!(), |_| panic!());
        let fid = [OPEN_BEGIN | 7 << 16, O_CLOEXEC, 0, 0];
        let path = [OPEN_CHUNK | 7 << 16, 0, u32::from_le_bytes(*b"prog"), u32::from_le_bytes(*b"ram\0")];
        assert_eq!(call(1, fid)[0], 0);
        assert_eq!(call(1, path)[1], 3);
        assert_eq!(call(1, [DUP2, 3, 3, 0])[1], 3);
        assert_eq!(call(1, [DUP, 3, 0, 0])[1], 4);
        assert_eq!(call(1, [FORK, 0, 0, 0])[1], 3);
        let begin = [EXEC_BEGIN | 7 << 16, 6, 0, 0];
        let name = [EXEC_PATH | 7 << 16, 0, path[2], path[3]];
        let args = [EXEC_ARGS | 6 << 16, 0, 1, u32::from(b'x')];

        // Non-executable files fail even if their contents fit the ELF buffer.
        assert_eq!(call(1, [EXEC_BEGIN | 9 << 16, 4, 0, 0])[0], 0);
        assert_eq!(call(1, [EXEC_PATH | 8 << 16, 0, u32::from_le_bytes(*b"hell"), u32::from_le_bytes(*b"o.tx")])[0], 0);
        assert_eq!(call(1, [EXEC_PATH | 1 << 16, 8, u32::from(b't'), 0])[0], EACCES);
        assert_eq!(call(1, args)[0], EINVAL);
        for msg in [begin, name] { assert_eq!(call(1, msg)[0], 0); }
        // A second PID cannot append to the original transfer.
        assert_eq!(call(3, args)[0], EINVAL);
        assert_eq!(call(1, [args[0], 0, 1, u32::from(b'y')])[0], ENOEXEC);
        assert_eq!(call(1, [READ | 1 << 16, 3, 0, 0])[2], u32::from(b'a'));

        for msg in [begin, name, args] { assert_eq!(call(1, msg)[0], 0); }
        assert_eq!(call(1, [READ, 3, 0, 0])[0], EBADF);
        assert_eq!(call(1, [READ | 1 << 16, 4, 0, 0])[2], u32::from(b'b'));
        assert_eq!(call(3, [READ | 1 << 16, 3, 0, 0])[2], u32::from(b'c'));
        assert_eq!(call(1, args)[0], EINVAL);
    }

    #[test]
    fn read_after_device_error_returns_prefix() {
        struct Failing {
            inner: Memory,
        }

        impl BlockDevice for Failing {
            fn capacity(&self) -> u64 {
                self.inner.capacity()
            }

            fn read_sector(&mut self, lba: u64, block: &mut [u8; 512]) -> Result<(), u32> {
                if lba == 2 {
                    block.fill(0xee);
                    return Err(EIO);
                }
                self.inner.read_sector(lba, block)
            }
        }

        let mut archive = Archive::new(Failing { inner: image() });
        let file = archive.lookup(b"hello.txt").unwrap();
        let mut buf = [0u8; 700];
        assert_eq!(archive.read(file, 0, &mut buf), Ok(512));
        assert_eq!(&buf[512..], &[0; 188]);
        assert_eq!(archive.read(file, 500, &mut buf), Ok(12));
        let mut first = [0u8; 600];
        assert_eq!(archive.read(file, 0, &mut first), Ok(512));
        assert_eq!(first[0], 0);
        assert_eq!(first[511], 255);
    }

    #[test]
    fn aligned_interior_sectors_skip_the_cache_and_preserve_unread_bytes() {
        struct Device {
            inner: Memory,
            direct_reads: usize,
            batch_reads: usize,
            fail: bool,
        }

        impl BlockDevice for Device {
            fn capacity(&self) -> u64 {
                self.inner.capacity()
            }

            fn read_sector(&mut self, lba: u64, block: &mut [u8; SECTOR]) -> Result<(), u32> {
                self.inner.read_sector(lba, block)
            }

            fn read_sector_direct(&mut self, lba: u64, block: &mut [u8; SECTOR]) -> Option<Result<(), u32>> {
                self.direct_reads += 1;
                Some(if self.fail && lba == 3 { Err(EIO) } else { self.read_sector(lba, block) })
            }

            fn read_sectors_direct(&mut self, lba: u64, blocks: &mut [[u8; SECTOR]]) -> Option<Result<(), u32>> {
                self.batch_reads += 1;
                if self.fail {
                    return Some(Err(EIO));
                }
                for (i, block) in blocks.iter_mut().enumerate() {
                    self.inner.read_sector(lba + i as u64, block).unwrap();
                }
                Some(Ok(()))
            }
        }

        #[repr(align(4))]
        struct Aligned([u8; 4 * SECTOR]);

        let mut disk = image();
        disk.sectors[..SECTOR].copy_from_slice(&header(b"data", b"", 4 * SECTOR, TYPE_REGULAR));
        for lba in 1..=4 {
            disk.sectors[lba * SECTOR..(lba + 1) * SECTOR].fill(lba as u8);
        }
        let mut archive = Archive::new(Device { inner: disk, direct_reads: 0, batch_reads: 0, fail: true });
        let file = archive.lookup(b"data").unwrap();
        assert_eq!(archive.read(file, 1, &mut [0; 1]), Ok(1));
        let mut output = Aligned([0xee; 4 * SECTOR]);
        assert_eq!(archive.read(file, 0, &mut output.0), Ok(2 * SECTOR));
        assert_eq!(archive.device.direct_reads, 2);
        assert_eq!(archive.device.batch_reads, 1);
        assert_eq!(archive.cached, Some(1));
        assert_eq!(&output.0[..SECTOR], &[1; SECTOR]);
        assert_eq!(&output.0[SECTOR..2 * SECTOR], &[2; SECTOR]);
        assert_eq!(&output.0[2 * SECTOR..], &[0xee; 2 * SECTOR]);

        archive.device.fail = false;
        assert_eq!(archive.read(file, (2 * SECTOR) as u64, &mut output.0[..2 * SECTOR]), Ok(2 * SECTOR));
        assert_eq!(archive.device.direct_reads, 2);
        assert_eq!(archive.device.batch_reads, 2);
        assert_eq!(archive.cached, Some(1));
        assert_eq!(&output.0[..SECTOR], &[3; SECTOR]);
        assert_eq!(&output.0[SECTOR..2 * SECTOR], &[4; SECTOR]);
    }

    #[test]
    fn rejects_bad_checksum_and_magic() {
        let mut device = image();
        device.sectors[0] ^= 1;
        assert_eq!(Archive::new(device).lookup(b"hello.txt").err(), Some(EIO));
        let mut device = image();
        device.sectors[257] = b'x';
        assert_eq!(Archive::new(device).lookup(b"hello.txt").err(), Some(EIO));
    }

    #[test]
    fn rejects_a_member_extending_past_the_device() {
        let mut device = image();
        device.capacity = 2;
        assert_eq!(Archive::new(device).lookup(b"hello.txt").err(), Some(EIO));
    }

    #[test]
    fn empty_device_is_missing() {
        assert_eq!(Archive::new(NoDisk).lookup(b"x").err(), Some(ENOENT));
    }
}
