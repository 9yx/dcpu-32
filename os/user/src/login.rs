//! Login identity associated with the caller's controlling terminal.

use crate::{
    client::open_internal as open,
    config::LOGIN_NAME_MAX,
    stat::{S_IFMT, S_IFREG},
    utmpx::database::Database,
    close, ctermid, fstat, getsid, read, tcgetsid, ttyname, ENODEV, ENOENT, ENOTTY, ENXIO,
    ERANGE, O_CLOEXEC, O_CLOFORK, O_NOCTTY, O_NOFOLLOW, O_NONBLOCK, O_RDONLY, TTY_NAME_MAX,
};

const BOOT_CONSOLE_SESSION: i32 = 1;
const RECORD: &[u8] = b"/etc/console-login";

pub(crate) fn read_name(buffer: &mut [u8; LOGIN_NAME_MAX + 1]) -> Result<&[u8], u32> {
    let terminal = ctermid().map_err(no_terminal)?;
    if getsid(0)? != BOOT_CONSOLE_SESSION {
        return read_session_name(terminal.to_bytes(), buffer);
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
    checked_name(record.strip_suffix(b"\n").unwrap_or(record))
}

fn read_session_name<'a>(terminal: &[u8], buffer: &'a mut [u8]) -> Result<&'a [u8], u32> {
    let fd = open(terminal, O_RDONLY | O_NOCTTY | O_CLOEXEC | O_CLOFORK).map_err(no_terminal)?;
    let result = (|| {
        let session = tcgetsid(fd).map_err(no_terminal)?;
        let mut path = [0; TTY_NAME_MAX];
        let path = ttyname(fd, &mut path).map_err(no_terminal)?;
        let (_, record) = Database::open(false)?
            .find(0, |entry| entry.matches_session(session, path.to_bytes()))?
            .ok_or(ENOENT)?;
        let name = checked_name(record.login_name())?;
        // The last master may have closed while the accounting file was read.
        if tcgetsid(fd).map_err(no_terminal)? != session {
            return Err(ENXIO);
        }
        buffer[..name.len()].copy_from_slice(name);
        Ok(name.len())
    })();
    let closed = close(fd);
    let length = result?;
    closed?;
    Ok(&buffer[..length])
}

fn no_terminal(error: u32) -> u32 {
    if matches!(error, ENOTTY | ENODEV) { ENXIO } else { error }
}

fn checked_name(name: &[u8]) -> Result<&[u8], u32> {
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
