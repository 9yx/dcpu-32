use super::alloc::vec::Vec;

use dcpu32_user::{
    close, dirent::{DirEntry, DT_FORCE_TYPE}, fstat, open, read, read_dir,
    stat::{S_IFMT, S_IFREG}, EFBIG, EINVAL, EINTR, EIO, ENOMEM, O_CLOEXEC, O_DIRECTORY,
    O_NOFOLLOW, O_NONBLOCK, O_RDONLY,
};

pub fn entries() -> Result<Vec<DirEntry>, u32> {
    let fd = open(b".", O_RDONLY | O_DIRECTORY | O_CLOEXEC)?;
    let result = (|| {
        let mut entries: Vec<DirEntry> = Vec::new();
        let mut batch = [DirEntry::EMPTY; 4];
        loop {
            let count = read_dir(fd, &mut batch, DT_FORCE_TYPE)?;
            if count == 0 { break; }
            entries.try_reserve(count).map_err(|_| ENOMEM)?;
            entries.extend(batch[..count].iter().filter(|entry| !matches!(entry.name(), b"." | b"..")).copied());
        }
        entries.sort_unstable_by(|a, b| a.name().cmp(b.name()));
        Ok(entries)
    })();
    let closed = close(fd);
    result.and_then(|entries| closed.map(|()| entries))
}

pub fn regular_file(path: &[u8], limit: usize) -> Result<Vec<u8>, u32> {
    let fd = open(path, O_RDONLY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC)?;
    let result = (|| {
        let info = fstat(fd)?;
        if info.st_mode & S_IFMT != S_IFREG { return Err(EINVAL); }
        let size = usize::try_from(info.st_size).map_err(|_| EFBIG)?;
        if size > limit { return Err(EFBIG); }
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(size).map_err(|_| ENOMEM)?;
        bytes.resize(size, 0);
        let mut offset = 0;
        while offset < size {
            match read(fd, &mut bytes[offset..]) {
                Ok(0) => return Err(EIO),
                Ok(count) => offset += count,
                Err(EINTR) => (),
                Err(error) => return Err(error),
            }
        }
        let mut extra = [0];
        loop {
            match read(fd, &mut extra) {
                Ok(0) => return Ok(bytes),
                Ok(_) => return Err(EFBIG),
                Err(EINTR) => (),
                Err(error) => return Err(error),
            }
        }
    })();
    let closed = close(fd);
    result.and_then(|bytes| closed.map(|()| bytes))
}
