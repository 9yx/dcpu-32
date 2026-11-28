//! Per-process pathname transfer. The last chunk consumes the
//! request, so a retry always starts with a new pathname.
use crate::{
    archive::{Archive, BlockDevice, File},
    protocol::PATH_MAX,
    EINVAL, EISDIR, ENAMETOOLONG, ENOENT, ENOTDIR, EROFS, O_CLOEXEC, O_CLOFORK, O_NONBLOCK,
    O_RDONLY, O_RDWR, O_WRONLY,
};

pub(crate) struct Pathname {
    data: [u8; PATH_MAX - 1],
    size: usize,
    received: usize,
    pub(crate) flags: u32,
}

impl Pathname {
    pub(crate) const fn new() -> Self {
        Self { data: [0; PATH_MAX - 1], size: 0, received: 0, flags: 0 }
    }

    pub(crate) fn begin(&mut self, size: usize, flags: u32) -> Result<u32, u32> {
        self.size = 0;
        self.received = 0;
        if size == 0 {
            return Err(ENOENT);
        }
        if size > self.data.len() {
            return Err(ENAMETOOLONG);
        }
        match flags & !(O_CLOEXEC | O_CLOFORK | O_NONBLOCK) {
            O_RDONLY => (),
            O_WRONLY | O_RDWR => return Err(EROFS),
            _ => return Err(EINVAL),
        }
        self.flags = flags;
        self.size = size;
        Ok(0)
    }

    pub(crate) fn append<D: BlockDevice>(
        &mut self,
        offset: usize,
        bytes: &[u8],
        archive: &mut Archive<D>,
    ) -> Result<Option<File>, u32> {
        let end = self.received + bytes.len();
        if offset != self.received || bytes.is_empty() || end > self.size || bytes.contains(&0) {
            self.size = 0;
            return Err(EINVAL);
        }
        self.data[offset..end].copy_from_slice(bytes);
        self.received = end;
        if end != self.size {
            return Ok(None);
        }
        self.size = 0;
        lookup(archive, &self.data[..end]).map(Some)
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
        let result = archive.lookup(&normalized[..size]);
        if parts.peek().is_none() && path.last() != Some(&b'/') {
            return result;
        }
        match result {
            Err(EISDIR) => (),
            Ok(_) => return Err(ENOTDIR),
            Err(errno) => return Err(errno),
        }
    }
    Err(EISDIR)
}
