//! Anonymous connected stream sockets in the local POSIX service.
use crate::{
    EAFNOSUPPORT, EPROTONOSUPPORT, EPROTOTYPE, O_CLOEXEC, O_CLOFORK, O_NONBLOCK,
};
#[cfg(target_arch = "dcpu32")]
use crate::{protocol::{SHUTDOWN, SOCKETPAIR}, transport::{call, call_words}};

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
