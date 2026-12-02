//! Login identity for the initial console session.

use crate::{
    config::LOGIN_NAME_MAX,
    stat::{S_IFMT, S_IFREG},
    close, ctermid, fstat, getsid, open, read, ENOENT, ENOTTY, ENXIO, ERANGE, O_NOFOLLOW,
    O_NONBLOCK, O_RDONLY,
};

const BOOT_CONSOLE_SESSION: i32 = 1;
const RECORD: &[u8] = b"/etc/console-login";

pub(crate) fn read_name(buffer: &mut [u8; LOGIN_NAME_MAX + 1]) -> Result<&[u8], u32> {
    ctermid().map_err(|error| if error == ENOTTY { ENXIO } else { error })?;
    if getsid(0)? != BOOT_CONSOLE_SESSION {
        return Err(ENOENT);
    }

    let fd = open(RECORD, O_RDONLY | O_NOFOLLOW | O_NONBLOCK)?;
    let result = (|| {
        let info = fstat(fd)?;
        if info.st_mode & S_IFMT != S_IFREG || info.st_uid != 0 || info.st_mode & 0o022 != 0 {
            return Err(ENOENT);
        }
        let mut length = 0;
        while length < buffer.len() {
            let count = read(fd, &mut buffer[length..])?;
            if count == 0 {
                break;
            }
            length += count;
        }
        Ok(length)
    })();
    let closed = close(fd);
    let length = result?;
    closed?;

    let record = &buffer[..length];
    let name = record.strip_suffix(b"\n").unwrap_or(record);
    if name.is_empty()
        || name.len() >= LOGIN_NAME_MAX
        || !name
            .iter()
            .all(|&byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
    {
        return Err(ENOENT);
    }
    Ok(name)
}

/// Read the terminal login name and append NUL in the caller's buffer.
pub fn getlogin(output: &mut [u8]) -> Result<&[u8], u32> {
    let mut buffer = [0; LOGIN_NAME_MAX + 1];
    let name = read_name(&mut buffer)?;
    if output.len() <= name.len() {
        return Err(ERANGE);
    }
    output[..name.len()].copy_from_slice(name);
    output[name.len()] = 0;
    Ok(&output[..name.len()])
}
