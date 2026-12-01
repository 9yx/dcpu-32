//! Scatter/gather data on connected stream sockets.
use core::slice;

use dcpu32_os_abi::{CALL_READ_VECTOR, CALL_WRITE_VECTOR, IO_BUFFER_MAX, PREFIXED_VECTOR};

use super::{
    full_length_flag, nonblocking_flag, receive_deadline, DATAGRAM_MAX, MSG_CMSG_CLOEXEC,
    MSG_CMSG_CLOFORK, MSG_CTRUNC, MSG_DONTWAIT, MSG_NOSIGNAL, MSG_PEEK, MSG_TRUNC, MSG_WAITALL, SCM_MAX_FD,
};
use crate::{
    client::restart_deferred,
    protocol::{
        SOCKET_RECORD, SOCKET_RECV, SOCKET_RECV_UNTIMED, SOCKET_RECV_UNTIL, SOCKET_RIGHTS_CLOEXEC, SOCKET_RIGHTS_CLOFORK,
        SOCKET_RIGHTS_SHIFT, SOCKET_SEND, SOCKET_VECTOR,
    },
    transport::call_vector,
    uio::{after_prefix, call_vector_at, with_read_vectors, with_write_vectors, IoVec, IOV_MAX},
    Message, EINVAL, EIO, EMSGSIZE, EOPNOTSUPP,
};

const EFAULT: u32 = 14;

/// Send bytes from successive buffers as one stream request.
pub fn sendmsg(fd: i32, buffers: &[&[u8]], flags: i32) -> Result<usize, u32> {
    sendmsg_with_rights(fd, buffers, &[], flags)
}

/// Send bytes and open file descriptions through a local stream.
pub fn sendmsg_with_rights(fd: i32, buffers: &[&[u8]], rights: &[i32], flags: i32) -> Result<usize, u32> {
    with_write_vectors(buffers, |vectors| unsafe {
        sendmsg_raw(fd, vectors.as_ptr(), vectors.len() as i32, flags, rights)
    }).ok_or(EMSGSIZE)?
}

/// Receive bytes into successive buffers, optionally using `MSG_PEEK` or `MSG_WAITALL`.
pub fn recvmsg(fd: i32, buffers: &mut [&mut [u8]], flags: i32) -> Result<usize, u32> {
    recvmsg_with_rights(fd, buffers, &mut [], flags).map(|result| result.bytes)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ReceivedMessage {
    pub bytes: usize,
    pub descriptors: usize,
    pub flags: i32,
}

/// Receive bytes and install descriptors in the first `result.descriptors` output slots.
pub fn recvmsg_with_rights(
    fd: i32, buffers: &mut [&mut [u8]], rights: &mut [i32], flags: i32,
) -> Result<ReceivedMessage, u32> {
    with_read_vectors(buffers, |vectors| unsafe {
        recvmsg_raw(fd, vectors.as_ptr(), vectors.len() as i32, flags, rights)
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

unsafe fn submit(
    grant: u32, operation: u32, fd: i32, vectors: *const IoVec, count: u32, prefix: IoVec, deadline: Option<u64>,
) -> Result<Message, u32> {
    let invoke = |table: *const IoVec, window| {
        if let Some(deadline) = deadline {
            call_vector_at(grant, operation, fd, table as u32, window, deadline)
        } else {
            restart_deferred(|| call_vector(grant, operation, fd, table as u32, window))
        }
    };
    if prefix.iov_len == 0 {
        return invoke(vectors, count);
    }
    let mut entries = [IoVec::EMPTY; IOV_MAX + 1];
    entries[0] = prefix;
    entries[1..=count as usize].copy_from_slice(unsafe { slice::from_raw_parts(vectors, count as usize) });
    invoke(entries.as_ptr(), PREFIXED_VECTOR | count)
}

/// The vector table and its nonempty sources must be valid until the call returns.
pub(crate) unsafe fn sendmsg_raw(
    fd: i32, vectors: *const IoVec, count: i32, flags: i32, rights: &[i32],
) -> Result<usize, u32> {
    let count = validate_vectors(vectors, count)?;
    if flags & !(MSG_NOSIGNAL | MSG_DONTWAIT) != 0 {
        return Err(EOPNOTSUPP);
    }
    if rights.len() > SCM_MAX_FD {
        return Err(EINVAL);
    }
    let flags = ((flags & MSG_NOSIGNAL | nonblocking_flag(flags)) as u32) | ((rights.len() as u32) << SOCKET_RIGHTS_SHIFT);
    let operation = SOCKET_SEND | SOCKET_VECTOR | (flags << 16);
    let prefix = IoVec { iov_base: rights.as_ptr().cast_mut().cast(), iov_len: core::mem::size_of_val(rights) };
    let words = unsafe { submit(CALL_READ_VECTOR, operation, fd, vectors, count, prefix, None) }?;
    let written = words[1] as usize;
    if written > IO_BUFFER_MAX - prefix.iov_len { Err(EIO) } else { Ok(written) }
}

/// The vector table and its nonempty destinations must be valid until the call returns.
pub(crate) unsafe fn recvmsg_raw(
    fd: i32, vectors: *const IoVec, count: i32, flags: i32, rights: &mut [i32],
) -> Result<ReceivedMessage, u32> {
    let count = validate_vectors(vectors, count)?;
    if flags & !(MSG_PEEK | MSG_WAITALL | MSG_DONTWAIT | MSG_CMSG_CLOEXEC | MSG_CMSG_CLOFORK | MSG_TRUNC) != 0 {
        return Err(EOPNOTSUPP);
    }
    let peek = flags & MSG_PEEK;
    let wait_all = flags & MSG_WAITALL != 0 && peek == 0;
    let (deadline, wait_flag) = if wait_all && flags & MSG_DONTWAIT == 0 {
        match receive_deadline(fd)? {
            Some(deadline) => (Some(deadline), SOCKET_RECV_UNTIL),
            None => (None, SOCKET_RECV_UNTIMED),
        }
    } else {
        (None, 0)
    };
    let capacity = rights.len().min(SCM_MAX_FD);
    let mut received_rights = [0; SCM_MAX_FD];
    let socket_flags = ((peek | nonblocking_flag(flags) | full_length_flag(flags) | wait_flag) as u32)
        | ((capacity as u32) << SOCKET_RIGHTS_SHIFT)
        | u32::from(flags & MSG_CMSG_CLOEXEC != 0) * SOCKET_RIGHTS_CLOEXEC as u32
        | u32::from(flags & MSG_CMSG_CLOFORK != 0) * SOCKET_RIGHTS_CLOFORK as u32;
    let operation = SOCKET_RECV | SOCKET_VECTOR | (socket_flags << 16);
    let mut receive = |vectors, count| {
        let prefix = IoVec { iov_base: received_rights.as_mut_ptr().cast(), iov_len: capacity * 4 };
        let [_, bytes, descriptors, status] = unsafe { submit(CALL_WRITE_VECTOR, operation, fd, vectors, count, prefix, deadline) }?;
        let record = status & SOCKET_RECORD != 0;
        let (bytes, descriptors, flags) = (bytes as usize, descriptors as usize, (status & !SOCKET_RECORD) as i32);
        let max_bytes = if record { DATAGRAM_MAX } else { IO_BUFFER_MAX - prefix.iov_len };
        if bytes > max_bytes || descriptors > capacity || flags & !(MSG_CTRUNC | MSG_TRUNC) != 0 {
            return Err(EIO);
        }
        rights[..descriptors].copy_from_slice(&received_rights[..descriptors]);
        Ok((ReceivedMessage { bytes, descriptors, flags }, record))
    };
    if !wait_all {
        return receive(vectors, count).map(|(result, _)| result);
    }

    let mut entries = [IoVec::EMPTY; IOV_MAX];
    let mut remaining = &mut entries[..count as usize];
    remaining.copy_from_slice(unsafe { slice::from_raw_parts(vectors, count as usize) });
    let total = remaining.iter().try_fold(0usize, |sum, entry| sum.checked_add(entry.iov_len))
        .filter(|&sum| sum <= isize::MAX as usize).ok_or(EINVAL)?;
    let mut done = 0;
    loop {
        let mut received = match receive(remaining.as_ptr(), remaining.len() as u32) {
            Ok((result, true)) => return Ok(result),
            Ok((result, false)) if result.bytes <= total - done => result,
            Ok(_) => return Err(EIO),
            Err(_) if done != 0 => return Ok(ReceivedMessage { bytes: done, descriptors: 0, flags: 0 }),
            Err(errno) => return Err(errno),
        };
        done += received.bytes;
        if received.bytes == 0 || done == total || received.descriptors != 0 || received.flags != 0 {
            received.bytes = done;
            return Ok(received);
        }
        remaining = after_prefix(remaining, received.bytes);
    }
}
