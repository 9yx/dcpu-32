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

use crate::{sysmem, EINVAL, EIO, O_RDWR};
use dcpu32_os_abi::vm::{SharedMapRequest, SharedMapping, PROT_READ, PROT_WRITE};

// A single blocked sender, with no arbitrary client pointers in the service.
static mut INPUT: [u8; sysmem::CREATE_BYTES] = [0; sysmem::CREATE_BYTES];

pub fn copy_input(pid: u32, dst: &mut [u8]) -> Result<(), u32> {
    if pid != 1 || dst.len() > sysmem::CREATE_BYTES {
        return Err(EINVAL);
    }
    unsafe { dst.copy_from_slice(&(&*(&raw const INPUT))[..dst.len()]) };
    Ok(())
}

pub fn borrow(pid: u32, owner: u32, m: SharedMapping, writable: bool) -> Result<u32, u32> {
    // The tablet currently has a shared identity map. Only return the entire
    // writable grant from our own /dev server, never a requested address.
    if pid != 1
        || owner != 2
        || !writable
        || m.staging == 0
        || m.staging % 4096 != 0
        || m.bytes == 0
        || m.bytes % 4096 != 0
        || m.staging.checked_add(m.bytes).is_none()
        || m.request != mapping(m.bytes)
    {
        return Err(EINVAL);
    }
    Ok(m.staging)
}

fn mapping(length: u32) -> SharedMapRequest {
    SharedMapRequest {
        address: 0,
        length,
        protection: PROT_READ | PROT_WRITE,
        flags: 0,
        offset: 0,
    }
}

/// One boot-lifetime mapping. The POSIX mapping lease pins the pages after close.
pub fn panel_buffer(
    constraints: sysmem::Constraints,
    call: fn(Message) -> Result<Message, u32>,
) -> Result<(u32, sysmem::Layout), u32> {
    let control = path(sysmem::CONTROL, Some(O_RDWR), call)?;
    let result = (|| {
        let create = sysmem::create_request(constraints, 0);
        unsafe { (&raw mut INPUT).write(create) };
        if call([
            crate::protocol::WRITE_FILE_BUFFER,
            control,
            0,
            create.len() as u32,
        ])?[1]
            != create.len() as u32
        {
            return Err(EIO);
        }
        let mut info = [0; sysmem::INFO_BYTES];
        let mut at = 0;
        while at < info.len() {
            let [_, n, a, b] = call(read_fd(control))?;
            let n = read_count(n)?;
            if n == 0 || n > info.len() - at {
                return Err(EIO);
            }
            info[at..at + n]
                .copy_from_slice(&(u64::from(a) | u64::from(b) << 32).to_le_bytes()[..n]);
            at += n;
        }
        let (id, layout) = sysmem::decode_info(&info, 0)?;
        if layout != constraints.negotiate(constraints)? {
            return Err(EIO);
        }
        let mut name = [0; sysmem::BUFFERS.len() + 11];
        let start = sysmem::buffer_path(id, &mut name);
        let fd = path(&name[start..], Some(O_RDWR), call)?;
        let bytes = mapping(layout.bytes).to_bytes();
        unsafe { (&mut *(&raw mut INPUT))[..bytes.len()].copy_from_slice(&bytes) };
        let mapped = call([crate::protocol::MAP_SHARED_FILE, fd, 0, bytes.len() as u32]);
        let _ = call(close(fd));
        Ok((mapped?[1], layout))
    })();
    let _ = call(close(control));
    result
}
