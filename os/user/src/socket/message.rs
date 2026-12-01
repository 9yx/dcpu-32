//! Scatter/gather data on connected stream sockets.
use core::slice;

use dcpu32_os_abi::{CALL_READ_VECTOR, CALL_WRITE_VECTOR, IO_BUFFER_MAX};

use super::{MSG_NOSIGNAL, MSG_PEEK, MSG_WAITALL};
use crate::{
    client::restart_deferred,
    protocol::{SOCKET_RECV, SOCKET_SEND, SOCKET_VECTOR},
    transport::call_vector,
    uio::{after_prefix, with_read_vectors, with_write_vectors, IoVec, IOV_MAX},
    EINVAL, EIO, EMSGSIZE, EOPNOTSUPP,
};

const EFAULT: u32 = 14;

/// Send bytes from successive buffers as one stream request.
pub fn sendmsg(fd: i32, buffers: &[&[u8]], flags: i32) -> Result<usize, u32> {
    with_write_vectors(buffers, |vectors| unsafe {
        sendmsg_raw(fd, vectors.as_ptr(), vectors.len() as i32, flags)
    }).ok_or(EMSGSIZE)?
}

/// Receive bytes into successive buffers, optionally using `MSG_PEEK` or `MSG_WAITALL`.
pub fn recvmsg(fd: i32, buffers: &mut [&mut [u8]], flags: i32) -> Result<usize, u32> {
    with_read_vectors(buffers, |vectors| unsafe {
        recvmsg_raw(fd, vectors.as_ptr(), vectors.len() as i32, flags)
    }).ok_or(EMSGSIZE)?
}

fn validate_vectors(vectors: *const IoVec, count: i32) -> Result<u32, u32> {
    if !(1..=IOV_MAX as i32).contains(&count) {
        return Err(EMSGSIZE);
    }
    if vectors.is_null() {
        return Err(EFAULT);
    }
    Ok(count as u32)
}

fn submit(grant: u32, operation: u32, fd: i32, vectors: *const IoVec, count: u32) -> Result<usize, u32> {
    let words = restart_deferred(|| call_vector(grant, operation, fd, vectors as u32, count))?;
    let count = words[1] as usize;
    if count > IO_BUFFER_MAX { Err(EIO) } else { Ok(count) }
}

/// The vector table and its nonempty sources must be valid until the call returns.
pub(crate) unsafe fn sendmsg_raw(
    fd: i32, vectors: *const IoVec, count: i32, flags: i32,
) -> Result<usize, u32> {
    let count = validate_vectors(vectors, count)?;
    if flags & !MSG_NOSIGNAL != 0 {
        return Err(EOPNOTSUPP);
    }
    let operation = SOCKET_SEND | SOCKET_VECTOR | ((flags as u32) << 16);
    submit(CALL_READ_VECTOR, operation, fd, vectors, count)
}

/// The vector table and its nonempty destinations must be valid until the call returns.
pub(crate) unsafe fn recvmsg_raw(
    fd: i32, vectors: *const IoVec, count: i32, flags: i32,
) -> Result<usize, u32> {
    let count = validate_vectors(vectors, count)?;
    if flags & !(MSG_PEEK | MSG_WAITALL) != 0 {
        return Err(EOPNOTSUPP);
    }
    let peek = flags & MSG_PEEK;
    let operation = SOCKET_RECV | SOCKET_VECTOR | ((peek as u32) << 16);
    let receive = |vectors, count| submit(CALL_WRITE_VECTOR, operation, fd, vectors, count);
    if flags & MSG_WAITALL == 0 || peek != 0 {
        return receive(vectors, count);
    }

    let mut entries = [IoVec::EMPTY; IOV_MAX];
    let mut remaining = &mut entries[..count as usize];
    remaining.copy_from_slice(unsafe { slice::from_raw_parts(vectors, count as usize) });
    let total = remaining.iter().try_fold(0usize, |sum, entry| sum.checked_add(entry.iov_len))
        .filter(|&sum| sum <= isize::MAX as usize).ok_or(EINVAL)?;
    let mut done = 0;
    loop {
        let received = match receive(remaining.as_ptr(), remaining.len() as u32) {
            Ok(n) if n <= total - done => n,
            Ok(_) => return Err(EIO),
            Err(_) if done != 0 => return Ok(done),
            Err(errno) => return Err(errno),
        };
        done += received;
        if received == 0 || done == total {
            return Ok(done);
        }
        remaining = after_prefix(remaining, received);
    }
}
