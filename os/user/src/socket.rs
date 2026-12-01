//! Local stream sockets and Unix pathname addresses.
use crate::{
    EAFNOSUPPORT, EINVAL, EPROTONOSUPPORT, EPROTOTYPE, O_CLOEXEC, O_CLOFORK, O_NONBLOCK,
};
#[cfg(target_arch = "dcpu32")]
mod message;
#[cfg(target_arch = "dcpu32")]
pub use message::{recvmsg, recvmsg_with_rights, sendmsg, sendmsg_with_rights, ReceivedMessage};
#[cfg(target_arch = "dcpu32")]
pub(crate) use message::{recvmsg_raw, sendmsg_raw};
#[cfg(target_arch = "dcpu32")]
use crate::{
    client::restart_deferred,
    protocol::{
        READ_PIPE, SHUTDOWN, SOCKET, SOCKETPAIR, SOCKET_ACCEPT, SOCKET_BIND, SOCKET_CONNECT,
        SOCKET_ACCEPT_FLAGS_SHIFT, SOCKET_CONNECT_WAIT, SOCKET_GETOPT, SOCKET_LISTEN, SOCKET_NAME,
        SOCKET_PEER, SOCKET_RECV, SOCKET_SEND,
    },
    transport::{call, call_buffer, call_buffer_words, call_read_buffer, call_words},
    EIO, EOPNOTSUPP,
};
#[cfg(target_arch = "dcpu32")]
use dcpu32_os_abi::{signal::RESTART_DEFERRED, IO_BUFFER_MAX};

pub const AF_UNIX: i32 = 1;
pub const AF_LOCAL: i32 = AF_UNIX;
pub const SOCK_STREAM: i32 = 1;
pub const SOCK_DGRAM: i32 = 2;
pub const SOCK_SEQPACKET: i32 = 5;
pub const SOCK_NONBLOCK: i32 = O_NONBLOCK as i32;
pub const SOCK_CLOEXEC: i32 = O_CLOEXEC as i32;
pub const SOCK_CLOFORK: i32 = O_CLOFORK as i32;
pub(crate) const SOCKET_FLAGS: u32 = O_CLOEXEC | O_CLOFORK | O_NONBLOCK;
pub const SHUT_RD: i32 = 0;
pub const SHUT_WR: i32 = 1;
pub const SHUT_RDWR: i32 = 2;
pub const MSG_OOB: i32 = 0x0001;
pub const MSG_PEEK: i32 = 0x0002;
pub const MSG_CTRUNC: i32 = 0x0008;
pub const MSG_EOR: i32 = 0x0080;
pub const MSG_WAITALL: i32 = 0x0100;
pub const MSG_NOSIGNAL: i32 = 0x4000;
pub const MSG_CMSG_CLOFORK: i32 = 0x2000_0000;
pub const MSG_CMSG_CLOEXEC: i32 = 0x4000_0000;

pub const SOL_SOCKET: i32 = 1;
pub const SCM_RIGHTS: i32 = 1;
pub const SCM_MAX_FD: usize = 32;
pub const SO_TYPE: i32 = 3;
pub const SO_ERROR: i32 = 4;
pub const SO_SNDBUF: i32 = 7;
pub const SO_RCVBUF: i32 = 8;
pub const SO_ACCEPTCONN: i32 = 30;
pub const SOMAXCONN: usize = 8;
pub const UNIX_PATH_MAX: usize = 108;
pub(crate) const ADDRESS_BYTES: usize = 2 + UNIX_PATH_MAX;

/// A Unix pathname address, or the family alone for an unnamed socket.
#[derive(Clone, Copy)]
pub struct UnixAddress {
    bytes: [u8; ADDRESS_BYTES],
    len: u8,
}

impl UnixAddress {
    pub(crate) const UNNAMED: Self = {
        let mut bytes = [0; ADDRESS_BYTES];
        bytes[0] = AF_UNIX as u8;
        Self { bytes, len: 2 }
    };

    pub fn new(path: &[u8]) -> Result<Self, u32> {
        if path.len() >= UNIX_PATH_MAX {
            return Err(crate::ENAMETOOLONG);
        }
        if path.is_empty() || path.contains(&0) {
            return Err(EINVAL);
        }
        let mut address = Self::UNNAMED;
        address.bytes[2..2 + path.len()].copy_from_slice(path);
        address.len = (3 + path.len()) as u8;
        Ok(address)
    }

    pub fn path(&self) -> Option<&[u8]> {
        let len = usize::from(self.len);
        (len > 2).then(|| &self.bytes[2..len - 1])
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        &self.bytes[..usize::from(self.len)]
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, u32> {
        if !(2..=ADDRESS_BYTES).contains(&bytes.len()) {
            return Err(EINVAL);
        }
        if u16::from_le_bytes([bytes[0], bytes[1]]) != AF_UNIX as u16 {
            return Err(EAFNOSUPPORT);
        }
        if bytes.len() == 2 {
            return Ok(Self::UNNAMED);
        }
        let end = bytes[2..].iter().position(|&byte| byte == 0).ok_or(EINVAL)?;
        Self::new(&bytes[2..2 + end])
    }
}

pub(crate) fn stream_flags(domain: i32, kind: i32, protocol: i32) -> Result<u32, u32> {
    if domain != AF_UNIX {
        return Err(EAFNOSUPPORT);
    }
    if protocol != 0 {
        return Err(EPROTONOSUPPORT);
    }
    if kind as u32 & !SOCKET_FLAGS != SOCK_STREAM as u32 {
        return Err(EPROTOTYPE);
    }
    Ok(kind as u32 & SOCKET_FLAGS)
}

#[cfg(target_arch = "dcpu32")]
pub fn socket(domain: i32, kind: i32, protocol: i32) -> Result<i32, u32> {
    call([SOCKET, domain as u32, kind as u32, protocol as u32]).map(|fd| fd as i32)
}

#[cfg(target_arch = "dcpu32")]
pub fn bind(fd: i32, address: &UnixAddress) -> Result<(), u32> {
    call_read_buffer(SOCKET_BIND, fd as u32, address.bytes()).map(|_| ())
}

#[cfg(target_arch = "dcpu32")]
pub fn getsockname(fd: i32) -> Result<UnixAddress, u32> {
    socket_address(fd, SOCKET_NAME)
}

#[cfg(target_arch = "dcpu32")]
pub fn getpeername(fd: i32) -> Result<UnixAddress, u32> {
    socket_address(fd, SOCKET_PEER)
}

#[cfg(target_arch = "dcpu32")]
fn socket_address(fd: i32, op: u32) -> Result<UnixAddress, u32> {
    let mut bytes = [0; ADDRESS_BYTES];
    let count = unsafe { call_buffer(op, fd, bytes.as_mut_ptr(), bytes.len()) }?;
    UnixAddress::decode(bytes.get(..count).ok_or(EIO)?)
}

#[cfg(target_arch = "dcpu32")]
pub fn listen(fd: i32, backlog: i32) -> Result<(), u32> {
    call([SOCKET_LISTEN, fd as u32, backlog as u32, 0]).map(|_| ())
}

#[cfg(target_arch = "dcpu32")]
pub fn connect(fd: i32, address: &UnixAddress) -> Result<(), u32> {
    match call_read_buffer(SOCKET_CONNECT, fd as u32, address.bytes()) {
        Err(RESTART_DEFERRED) => restart_deferred(|| call([SOCKET_CONNECT_WAIT, fd as u32, 0, 0]))
            .map(|_| ()),
        result => result.map(|_| ()),
    }
}

/// Read an integer socket option. `SO_ERROR` also clears the pending error.
#[cfg(target_arch = "dcpu32")]
pub fn getsockopt(fd: i32, level: i32, option: i32) -> Result<i32, u32> {
    call([SOCKET_GETOPT, fd as u32, level as u32, option as u32]).map(|value| value as i32)
}

#[cfg(target_arch = "dcpu32")]
pub fn accept(fd: i32) -> Result<(i32, UnixAddress), u32> {
    accept4(fd, 0)
}

/// Accept a stream and set its socket flags before publishing the descriptor.
#[cfg(target_arch = "dcpu32")]
pub fn accept4(fd: i32, flags: i32) -> Result<(i32, UnixAddress), u32> {
    let flags = flags as u32;
    if flags & !SOCKET_FLAGS != 0 {
        return Err(EINVAL);
    }
    let operation = SOCKET_ACCEPT | (flags << SOCKET_ACCEPT_FLAGS_SHIFT);
    let mut bytes = [0; ADDRESS_BYTES];
    let [_, accepted, count, _] = restart_deferred(|| unsafe {
        call_buffer_words(operation, fd, bytes.as_mut_ptr(), bytes.len())
    })?;
    match bytes.get(..count as usize).ok_or(EIO).and_then(UnixAddress::decode) {
        Ok(address) => Ok((accepted as i32, address)),
        Err(errno) => {
            let _ = crate::close(accepted as i32);
            Err(errno)
        }
    }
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
            call_buffer_words(operation, fd, buffer.add(done), size)
        });
        let (count, control) = match result {
            Ok([_, word, _, status]) => ((word & !READ_PIPE) as usize, status != 0),
            Err(_) if done != 0 => return Ok(done),
            Err(errno) => return Err(errno),
        };
        if count > size {
            return Err(EIO);
        }
        done += count;
        if !wait_all || count == 0 || done == len || control {
            return Ok(done);
        }
    }
}
