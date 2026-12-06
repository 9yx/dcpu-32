//! Read a named zone through the guest POSIX namespace.

use super::TimeZone;
use crate::{
    close, fstat, open, read, stat::{S_IFMT, S_IFREG},
    EFBIG, EINTR, EINVAL, ENAMETOOLONG, O_CLOEXEC, O_NONBLOCK, O_RDONLY, PATH_MAX,
};

/// Load a TZif file from /usr/share/zoneinfo. The result borrows the caller's
/// buffer. This buffer must be large enough for the complete file.
pub fn load_named_zone<'a>(name: &[u8], buffer: &'a mut [u8]) -> Result<TimeZone<'a>, u32> {
    const PREFIX: &[u8] = b"/usr/share/zoneinfo/";
    if name.split(|&byte| byte == b'/').any(|part| {
        part.is_empty() || matches!(part, b"." | b"..")
            || !part.iter().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'+'))
    }) {
        return Err(EINVAL);
    }
    let mut path = [0; PATH_MAX];
    let end = PREFIX.len().checked_add(name.len()).filter(|&end| end <= path.len()).ok_or(ENAMETOOLONG)?;
    path[..PREFIX.len()].copy_from_slice(PREFIX);
    path[PREFIX.len()..end].copy_from_slice(name);
    let fd = open(&path[..end], O_RDONLY | O_NONBLOCK | O_CLOEXEC)?;
    let result = read_zone_file(fd, buffer);
    let closed = close(fd);
    let len = result?;
    closed?;
    TimeZone::from_tzif(&buffer[..len]).ok_or(EINVAL)
}

fn read_zone_file(fd: i32, buffer: &mut [u8]) -> Result<usize, u32> {
    if fstat(fd)?.st_mode & S_IFMT != S_IFREG {
        return Err(EINVAL);
    }
    let mut length = 0;
    let mut excess = [0];
    loop {
        let remaining = &mut buffer[length..];
        let output = if remaining.is_empty() { &mut excess[..] } else { remaining };
        match read(fd, output) {
            Ok(0) => return Ok(length),
            Ok(_) if length == buffer.len() => return Err(EFBIG),
            Ok(count) => length += count,
            Err(EINTR) => (),
            Err(error) => return Err(error),
        }
    }
}
