//! Anonymous connected stream sockets in the local POSIX service.
use crate::{
    EAFNOSUPPORT, EPROTONOSUPPORT, EPROTOTYPE, O_CLOEXEC, O_CLOFORK, O_NONBLOCK,
};
#[cfg(target_arch = "dcpu32")]
use crate::{
    client::restart_deferred,
    protocol::{READ_PIPE, SHUTDOWN, SOCKETPAIR, SOCKET_RECV, SOCKET_SEND},
    transport::{call, call_buffer, call_read_buffer, call_words},
    EINVAL, EIO, EOPNOTSUPP,
};
#[cfg(target_arch = "dcpu32")]
use dcpu32_os_abi::IO_BUFFER_MAX;

pub const AF_UNIX: i32 = 1;
pub const AF_LOCAL: i32 = AF_UNIX;
pub const SOCK_STREAM: i32 = 1;
pub const SOCK_DGRAM: i32 = 2;
pub const SOCK_SEQPACKET: i32 = 5;
pub const SOCK_NONBLOCK: i32 = O_NONBLOCK as i32;
pub const SOCK_CLOEXEC: i32 = O_CLOEXEC as i32;
pub const SOCK_CLOFORK: i32 = O_CLOFORK as i32;
pub const SHUT_RD: i32 = 0;
pub const SHUT_WR: i32 = 1;
pub const SHUT_RDWR: i32 = 2;
pub const MSG_OOB: i32 = 0x0001;
pub const MSG_PEEK: i32 = 0x0002;
pub const MSG_EOR: i32 = 0x0080;
pub const MSG_WAITALL: i32 = 0x0100;
pub const MSG_NOSIGNAL: i32 = 0x4000;

pub(crate) fn pair_flags(domain: i32, kind: i32, protocol: i32) -> Result<u32, u32> {
    if domain != AF_UNIX {
        return Err(EAFNOSUPPORT);
    }
    if protocol != 0 {
        return Err(EPROTONOSUPPORT);
    }
    let flags = O_CLOEXEC | O_CLOFORK | O_NONBLOCK;
    if kind as u32 & !flags != SOCK_STREAM as u32 {
        return Err(EPROTOTYPE);
    }
    Ok(kind as u32 & flags)
}

#[cfg(target_arch = "dcpu32")]
pub fn socketpair(domain: i32, kind: i32, protocol: i32) -> Result<(i32, i32), u32> {
    let [_, first, second, _] = call_words([SOCKETPAIR, domain as u32, kind as u32, protocol as u32])?;
    Ok((first as i32, second as i32))
}

#[cfg(target_arch = "dcpu32")]
pub fn shutdown(fd: i32, how: i32) -> Result<(), u32> {
    call([SHUTDOWN, fd as u32, how as u32, 0]).map(|_| ())
}

/// Send a prefix of the bytes on a connected stream.
#[cfg(target_arch = "dcpu32")]
pub fn send(fd: i32, bytes: &[u8], flags: i32) -> Result<usize, u32> {
    if flags & !MSG_NOSIGNAL != 0 {
        return Err(EOPNOTSUPP);
    }
    let operation = SOCKET_SEND | ((flags as u32) << 16);
    if bytes.is_empty() {
        return call([operation, fd as u32, 0, 0]).map(|count| count as usize);
    }
    let bytes = &bytes[..bytes.len().min(IO_BUFFER_MAX)];
    let count = restart_deferred(|| call_read_buffer(operation, fd as u32, bytes))?;
    if count > bytes.len() { Err(EIO) } else { Ok(count) }
}

/// Receive available bytes, optionally peeking or waiting for the requested length.
#[cfg(target_arch = "dcpu32")]
pub fn recv(fd: i32, bytes: &mut [u8], flags: i32) -> Result<usize, u32> {
    unsafe { recv_into(fd, bytes.as_mut_ptr(), bytes.len(), flags) }
}

/// The buffer must be writable for len bytes, which may be uninitialized.
#[cfg(target_arch = "dcpu32")]
pub(crate) unsafe fn recv_into(
    fd: i32, buffer: *mut u8, len: usize, flags: i32,
) -> Result<usize, u32> {
    if flags & !(MSG_PEEK | MSG_WAITALL) != 0 {
        return Err(EOPNOTSUPP);
    }
    if len > isize::MAX as usize {
        return Err(EINVAL);
    }
    let peek = flags & MSG_PEEK;
    let wait_all = flags & MSG_WAITALL != 0 && peek == 0;
    let operation = SOCKET_RECV | ((peek as u32) << 16);
    if len == 0 {
        return call([operation, fd as u32, 0, 0]).map(|count| count as usize);
    }
    let mut done = 0;
    loop {
        let size = (len - done).min(IO_BUFFER_MAX);
        let result = restart_deferred(|| unsafe {
            call_buffer(operation, fd, buffer.add(done), size)
        });
        let count = match result {
            Ok(word) => word & !(READ_PIPE as usize),
            Err(_) if done != 0 => return Ok(done),
            Err(errno) => return Err(errno),
        };
        if count > size {
            return Err(EIO);
        }
        done += count;
        if !wait_all || count == 0 || done == len {
            return Ok(done);
        }
    }
}
