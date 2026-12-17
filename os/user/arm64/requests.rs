//! Compact POSIX requests used by the two EL0 bootstrap tasks.
use crate::protocol::{
    CLOSE, GETDENTS_WIDE, OPEN_BEGIN, OPEN_CHUNK, READ, UNLINK_BEGIN, UNLINK_PATH, WRITE,
};
use crate::{
    protocol::{Message, TCSETATTR},
    termios::{Termios, ECHO, TCSANOW},
};
pub const READ_KEY: Message = [READ | 8 << 16, 0, 0, 0];
pub const READ_MORE: Message = [READ | 7 << 16, 0, 0, 0];

pub fn no_echo() -> Message {
    let mut term = Termios::INITIAL;
    term.c_lflag &= !ECHO;
    let (flags, chars) = term.encode();
    [TCSETATTR | TCSANOW << 16, 0, flags, chars]
}

pub fn write(chunk: &[u8]) -> Message {
    inline(WRITE, 1, chunk)
}

pub fn path(
    buf: &[u8],
    flags: Option<u32>,
    call: impl Fn(Message) -> Result<Message, u32>,
) -> Result<u32, u32> {
    let len = buf.len();
    let (begin, chunk) = match flags {
        Some(_) => (OPEN_BEGIN, OPEN_CHUNK),
        None => (UNLINK_BEGIN, UNLINK_PATH),
    };
    call([
        begin | (len as u32) << 16,
        flags.unwrap_or(0),
        if flags.is_some() { 0o600 } else { 0 },
        0,
    ])?;
    let mut result = 0;
    for (i, bytes) in buf.chunks(8).enumerate() {
        result = call(inline(chunk, (i * 8) as u32, bytes))?[1];
    }
    Ok(result)
}
pub fn close(fd: u32) -> Message {
    [CLOSE, fd, 0, 0]
}
pub fn read_fd(fd: u32) -> Message {
    [READ | 8 << 16, fd, 0, 0]
}
pub fn read_count(count: u32) -> Result<usize, u32> {
    use crate::protocol::{READ_PIPE, READ_REGULAR};
    match count & !(READ_REGULAR | READ_PIPE) {
        n @ 0..=8 => Ok(n as usize),
        _ => Err(crate::EIO),
    }
}
pub fn write_fd(fd: u32, part: &[u8]) -> Message {
    inline(WRITE, fd, part)
}
pub fn entry(fd: u32) -> Message {
    [
        GETDENTS_WIDE,
        fd,
        0,
        core::mem::size_of::<crate::dirent::DirEntry>() as u32,
    ]
}

fn inline(op: u32, arg: u32, chunk: &[u8]) -> Message {
    let mut bytes = [0; 8];
    bytes[..chunk.len()].copy_from_slice(chunk);
    [
        op | (chunk.len() as u32) << 16,
        arg,
        u32::from_le_bytes(bytes[..4].try_into().unwrap()),
        u32::from_le_bytes(bytes[4..].try_into().unwrap()),
    ]
}

/// Truncated HMAC for a single USB console challenge.
pub fn proof(key: &[u8; 32], challenge: &[u8; 16]) -> [u8; 16] {
    use hmac::{Hmac, Mac};
    let mut mac = Hmac::<sha2::Sha256>::new_from_slice(key).unwrap();
    mac.update(b"DC32-USB-v2");
    mac.update(challenge);
    mac.finalize().into_bytes()[..16].try_into().unwrap()
}
