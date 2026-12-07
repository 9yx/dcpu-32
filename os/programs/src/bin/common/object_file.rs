//! Read a regular guest file through the POSIX client.
use alloc::vec::Vec;
use dcpu32_user::{
    EINTR, EINVAL, ENOMEM, O_NONBLOCK, O_RDONLY, close, fstat, open, read,
    stat::{S_IFMT, S_IFREG, Stat},
};

pub(super) fn load(path: &[u8]) -> Result<(Vec<u8>, Stat), u32> {
    let fd = open(path, O_RDONLY | O_NONBLOCK)?;
    let result = read_fd(fd);
    let closed = close(fd);
    result.and_then(|data| closed.map(|()| data))
}

pub(super) fn read_fd(fd: i32) -> Result<(Vec<u8>, Stat), u32> {
    let info = fstat(fd)?;
    if info.st_mode & S_IFMT != S_IFREG { return Err(EINVAL); }
    let mut bytes = Vec::new();
    let mut block = [0; 8192];
    loop {
        match read(fd, &mut block) {
            Ok(0) => return Ok((bytes, info)),
            Ok(count) => {
                bytes.try_reserve(count).map_err(|_| ENOMEM)?;
                bytes.extend_from_slice(&block[..count]);
            }
            Err(EINTR) => {}
            Err(error) => return Err(error),
        }
    }
}
