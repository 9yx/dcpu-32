//! Per-process pathname transfer. Lookup consumes the staged path, so a
//! retry starts with a new pathname.
use crate::{
    archive::{Archive, BlockDevice, File},
    protocol::PATH_MAX,
    EINVAL, ENAMETOOLONG, ENOENT, ENOTDIR, EROFS, O_CLOEXEC, O_CLOFORK, O_DIRECTORY, O_NONBLOCK,
    O_RDONLY, O_RDWR, O_WRONLY,
};

pub(crate) struct Pathname {
    data: [u8; PATH_MAX - 1],
    size: usize,
    received: usize,
    pub(crate) flags: u32,
    pub(crate) metadata: bool,
}

impl Pathname {
    pub(crate) const fn new() -> Self {
        Self { data: [0; PATH_MAX - 1], size: 0, received: 0, flags: 0, metadata: false }
    }

    pub(crate) fn begin(&mut self, size: usize, flags: u32, metadata: bool) -> Result<u32, u32> {
        self.size = 0;
        self.received = 0;
        if size == 0 {
            return Err(ENOENT);
        }
        if size > self.data.len() {
            return Err(ENAMETOOLONG);
        }
        match flags & !(O_CLOEXEC | O_CLOFORK | O_DIRECTORY | O_NONBLOCK) {
            O_RDONLY => (),
            O_WRONLY | O_RDWR => return Err(EROFS),
            _ => return Err(EINVAL),
        }
        self.flags = flags;
        self.metadata = metadata;
        self.size = size;
        Ok(0)
    }

    pub(crate) fn append(&mut self, offset: usize, bytes: &[u8]) -> Result<bool, u32> {
        let end = self.received + bytes.len();
        if offset != self.received || bytes.is_empty() || end > self.size || bytes.contains(&0) {
            self.size = 0;
            return Err(EINVAL);
        }
        self.data[offset..end].copy_from_slice(bytes);
        self.received = end;
        Ok(end == self.size)
    }

    pub(crate) fn take<D: BlockDevice>(&mut self, archive: &mut Archive<D>) -> Result<File, u32> {
        let size = core::mem::take(&mut self.size);
        if size == 0 || self.received != size {
            return Err(EINVAL);
        }
        lookup(archive, &self.data[..size])
    }
}

fn lookup<D: BlockDevice>(archive: &mut Archive<D>, path: &[u8]) -> Result<File, u32> {
    let mut normalized = [0; PATH_MAX - 1];
    let mut size = 0;
    let mut parts = path.split(|&byte| byte == b'/').filter(|part| !part.is_empty()).peekable();
    while let Some(part) = parts.next() {
        match part {
            b"." => continue,
            b".." => {
                size = normalized[..size].iter().rposition(|&byte| byte == b'/').unwrap_or(0);
                continue;
            }
            _ => (),
        }
        if size != 0 {
            normalized[size] = b'/';
            size += 1;
        }
        normalized[size..size + part.len()].copy_from_slice(part);
        size += part.len();
        let entry = archive.entry(&normalized[..size])?;
        let last = parts.peek().is_none();
        if (!last || path.ends_with(b"/")) && !entry.is_directory() {
            return Err(ENOTDIR);
        }
        if last {
            return Ok(entry);
        }
    }
    if size == 0 { Ok(File::ROOT) } else { archive.entry(&normalized[..size]) }
}
