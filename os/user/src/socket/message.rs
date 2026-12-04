//! Scatter/gather data and ancillary rights on sockets.
use core::slice;

use dcpu32_os_abi::{CALL_READ_VECTOR, CALL_WRITE_VECTOR, IO_BUFFER_MAX, PREFIXED_VECTOR};

use super::{
    with_internet_bytes, full_length_flag, nonblocking_flag, receive_deadline, DatagramAddress, UnixAddress,
    ADDRESS_BYTES, DATAGRAM_MAX, DATAGRAM_METADATA_MAX,
    DATAGRAM_PREFIX, MSG_CMSG_CLOEXEC,
    MSG_CMSG_CLOFORK, MSG_CTRUNC, MSG_DONTWAIT, MSG_EOR, MSG_NOSIGNAL, MSG_PEEK, MSG_TRUNC, MSG_WAITALL, SCM_MAX_FD,
};
use crate::{
    client::restart_deferred,
    protocol::{
        CANCELLABLE_IO,
        SOCKET_RECORD, SOCKET_RECV, SOCKET_RECV_UNTIMED, SOCKET_RECV_UNTIL, SOCKET_RIGHTS_CLOEXEC, SOCKET_RIGHTS_CLOFORK,
        SOCKET_RECVFROM, SOCKET_RIGHTS_SHIFT, SOCKET_SEND, SOCKET_SENDTO, SOCKET_SEND_EOR, SOCKET_VECTOR,
    },
    transport::call_vector,
    uio::{after_prefix, call_vector_at, with_read_vectors, with_write_vectors, IoVec, IOV_MAX},
    Message, EINVAL, EIO, EMSGSIZE, ENOTCONN, EOPNOTSUPP,
};

const EFAULT: u32 = 14;

/// Send bytes from successive buffers to the connected peer.
pub fn sendmsg(fd: i32, buffers: &[&[u8]], flags: i32) -> Result<usize, u32> {
    sendmsg_with_rights(fd, buffers, &[], flags)
}

/// Send bytes and open file descriptions to the connected peer.
pub fn sendmsg_with_rights(fd: i32, buffers: &[&[u8]], rights: &[i32], flags: i32) -> Result<usize, u32> {
    with_write_vectors(buffers, |vectors| unsafe {
        sendmsg_raw(fd, vectors.as_ptr(), vectors.len() as i32, flags, rights)
    }).ok_or(EMSGSIZE)?
}

/// Send one packet with optional descriptors. Sequenced sockets use the connected peer.
pub fn sendmsg_to(
    fd: i32, buffers: &[&[u8]], rights: &[i32], flags: i32, address: &UnixAddress,
) -> Result<usize, u32> {
    with_write_vectors(buffers, |vectors| unsafe {
        sendmsg_to_raw(fd, vectors.as_ptr(), vectors.len() as i32, flags, rights, address.bytes())
    }).ok_or(EMSGSIZE)?
}

/// Send one IPv4 UDP datagram from successive buffers.
pub fn sendmsg_to_ipv4(
    fd: i32, buffers: &[&[u8]], flags: i32, address: core::net::SocketAddrV4,
) -> Result<usize, u32> {
    sendmsg_to_internet(fd, buffers, flags, address.into())
}

pub fn sendmsg_to_ipv6(
    fd: i32, buffers: &[&[u8]], flags: i32, address: core::net::SocketAddrV6,
) -> Result<usize, u32> {
    sendmsg_to_internet(fd, buffers, flags, address.into())
}

pub fn sendmsg_netlink(fd:i32, buffers:&[&[u8]],flags:i32,address:crate::netlink::Address)->Result<usize,u32>{
    with_write_vectors(buffers, |vectors| unsafe { sendmsg_to_raw(fd,vectors.as_ptr(),vectors.len() as i32,flags,&[],&address.bytes()) }).ok_or(EMSGSIZE)?
}

pub(crate) fn sendmsg_to_internet(
    fd: i32, buffers: &[&[u8]], flags: i32, address: core::net::SocketAddr,
) -> Result<usize, u32> {
    with_write_vectors(buffers, |vectors| unsafe {
        with_internet_bytes(address, |bytes| sendmsg_to_raw(fd, vectors.as_ptr(), vectors.len() as i32, flags, &[], bytes))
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

/// Receive one packet with its source pathname and optional descriptors.
pub fn recvmsg_from(
    fd: i32, buffers: &mut [&mut [u8]], rights: &mut [i32], flags: i32,
) -> Result<(ReceivedMessage, Option<UnixAddress>), u32> {
    let (result, source) = with_read_vectors(buffers, |vectors| unsafe {
        recvmsg_from_raw(fd, vectors.as_ptr(), vectors.len() as i32, flags, rights)
    }).ok_or(EMSGSIZE)??;
    Ok((result, source.map(DatagramAddress::unix).transpose()?))
}

/// Receive one IPv4 UDP datagram into successive buffers and return its source.
pub fn recvmsg_from_ipv4(
    fd: i32, buffers: &mut [&mut [u8]], flags: i32,
) -> Result<(ReceivedMessage, core::net::SocketAddrV4), u32> {
    let (result, source) = recvmsg_from_internet(fd, buffers, flags)?;
    Ok((result, source.ipv4()?))
}

pub fn recvmsg_from_ipv6(
    fd: i32, buffers: &mut [&mut [u8]], flags: i32,
) -> Result<(ReceivedMessage, core::net::SocketAddrV6), u32> {
    let (result, source) = recvmsg_from_internet(fd, buffers, flags)?;
    Ok((result, source.ipv6()?))
}

fn recvmsg_from_internet(
    fd: i32, buffers: &mut [&mut [u8]], flags: i32,
) -> Result<(ReceivedMessage, DatagramAddress), u32> {
    let (result, source) = with_read_vectors(buffers, |vectors| unsafe {
        recvmsg_from_raw(fd, vectors.as_ptr(), vectors.len() as i32, flags, &mut [])
    }).ok_or(EMSGSIZE)??;
    Ok((result, source.ok_or(ENOTCONN)?))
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
    crate::pthread::cancellation::pthread_testcancel();
    let count = validate_vectors(vectors, count)?;
    let operation = send_operation(SOCKET_SEND, flags, rights.len())?;
    let prefix = IoVec { iov_base: rights.as_ptr().cast_mut().cast(), iov_len: core::mem::size_of_val(rights) };
    let words = unsafe { submit(CALL_READ_VECTOR, operation, fd, vectors, count, prefix, None) }?;
    let written = words[1] as usize;
    if written > IO_BUFFER_MAX - prefix.iov_len { Err(EIO) } else { Ok(written) }
}

/// The vector table and its nonempty sources must be valid until the call returns.
pub(crate) unsafe fn sendmsg_to_raw(
    fd: i32, vectors: *const IoVec, count: i32, flags: i32, rights: &[i32], address: &[u8],
) -> Result<usize, u32> {
    crate::pthread::cancellation::pthread_testcancel();
    let count = validate_vectors(vectors, count)?;
    let operation = send_operation(SOCKET_SENDTO, flags, rights.len())?;
    let mut metadata = [0; DATAGRAM_METADATA_MAX];
    if address.len() > ADDRESS_BYTES {
        return Err(EINVAL);
    }
    metadata[0] = address.len() as u8;
    metadata[1..1 + address.len()].copy_from_slice(address);
    let len = DATAGRAM_PREFIX + core::mem::size_of_val(rights);
    for (bytes, fd) in metadata[DATAGRAM_PREFIX..len].chunks_exact_mut(4).zip(rights) {
        bytes.copy_from_slice(&fd.to_le_bytes());
    }
    let prefix = IoVec { iov_base: metadata.as_mut_ptr().cast(), iov_len: len };
    let [_, written, _, _] = unsafe { submit(CALL_READ_VECTOR, operation, fd, vectors, count, prefix, None) }?;
    let written = written as usize;
    if written > DATAGRAM_MAX { Err(EIO) } else { Ok(written) }
}

fn send_operation(operation: u32, flags: i32, count: usize) -> Result<u32, u32> {
    if flags & !(MSG_NOSIGNAL | MSG_DONTWAIT | MSG_EOR) != 0 {
        return Err(EOPNOTSUPP);
    }
    if count > SCM_MAX_FD {
        return Err(EINVAL);
    }
    let eor = if flags & MSG_EOR != 0 { SOCKET_SEND_EOR } else { 0 };
    let flags = ((flags & MSG_NOSIGNAL | nonblocking_flag(flags) | eor) as u32) | ((count as u32) << SOCKET_RIGHTS_SHIFT);
    Ok(operation | CANCELLABLE_IO | SOCKET_VECTOR | (flags << 16))
}

const RECEIVE_FLAGS: i32 = MSG_PEEK | MSG_WAITALL | MSG_DONTWAIT | MSG_CMSG_CLOEXEC | MSG_CMSG_CLOFORK | MSG_TRUNC;

fn receive_operation(operation: u32, flags: i32, capacity: usize, wait_flag: i32) -> u32 {
    let flags = ((flags & MSG_PEEK | nonblocking_flag(flags) | full_length_flag(flags) | wait_flag) as u32)
        | ((capacity as u32) << SOCKET_RIGHTS_SHIFT)
        | u32::from(flags & MSG_CMSG_CLOEXEC != 0) * SOCKET_RIGHTS_CLOEXEC as u32
        | u32::from(flags & MSG_CMSG_CLOFORK != 0) * SOCKET_RIGHTS_CLOFORK as u32;
    operation | CANCELLABLE_IO | SOCKET_VECTOR | (flags << 16)
}

fn received_message(words: Message, capacity: usize, prefix: usize) -> Result<(ReceivedMessage, bool), u32> {
    let [_, bytes, descriptors, status] = words;
    let record = status & SOCKET_RECORD != 0;
    let (bytes, descriptors, flags) = (bytes as usize, descriptors as usize, (status & !SOCKET_RECORD) as i32);
    let max_bytes = if record { DATAGRAM_MAX } else { IO_BUFFER_MAX.saturating_sub(prefix) };
    if bytes > max_bytes || descriptors > capacity || flags & !(MSG_CTRUNC | MSG_TRUNC | MSG_EOR) != 0 {
        return Err(EIO);
    }
    Ok((ReceivedMessage { bytes, descriptors, flags }, record))
}

/// The vector table and its nonempty destinations must be valid until the call returns.
pub(crate) unsafe fn recvmsg_from_raw(
    fd: i32, vectors: *const IoVec, count: i32, flags: i32, rights: &mut [i32],
) -> Result<(ReceivedMessage, Option<DatagramAddress>), u32> {
    crate::pthread::cancellation::pthread_testcancel();
    let count = validate_vectors(vectors, count)?;
    if flags & !RECEIVE_FLAGS != 0 {
        return Err(EOPNOTSUPP);
    }
    let capacity = rights.len().min(SCM_MAX_FD);
    let operation = receive_operation(SOCKET_RECVFROM, flags, capacity, 0);
    let mut metadata = [0; DATAGRAM_METADATA_MAX];
    let prefix = IoVec { iov_base: metadata.as_mut_ptr().cast(), iov_len: DATAGRAM_PREFIX + capacity * 4 };
    let words = unsafe { submit(CALL_WRITE_VECTOR, operation, fd, vectors, count, prefix, None) }?;
    let (result, record) = received_message(words, capacity, prefix.iov_len)?;
    if !record {
        return Err(EIO);
    }
    let source = if metadata[0] == 0 { None } else {
        Some(DatagramAddress::decode(metadata[1..DATAGRAM_PREFIX].get(..metadata[0] as usize).ok_or(EIO)?)?)
    };
    for (fd, bytes) in rights[..result.descriptors].iter_mut().zip(metadata[DATAGRAM_PREFIX..].chunks_exact(4)) {
        *fd = i32::from_le_bytes(bytes.try_into().unwrap());
    }
    Ok((result, source))
}

/// The vector table and its nonempty destinations must be valid until the call returns.
pub(crate) unsafe fn recvmsg_raw(
    fd: i32, vectors: *const IoVec, count: i32, flags: i32, rights: &mut [i32],
) -> Result<ReceivedMessage, u32> {
    crate::pthread::cancellation::pthread_testcancel();
    let count = validate_vectors(vectors, count)?;
    if flags & !RECEIVE_FLAGS != 0 {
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
    let operation = receive_operation(SOCKET_RECV, flags, capacity, wait_flag);
    let mut receive = |vectors, count| {
        let prefix = IoVec { iov_base: received_rights.as_mut_ptr().cast(), iov_len: capacity * 4 };
        let words = unsafe { submit(CALL_WRITE_VECTOR, operation, fd, vectors, count, prefix, deadline) }?;
        let (result, record) = received_message(words, capacity, prefix.iov_len)?;
        rights[..result.descriptors].copy_from_slice(&received_rights[..result.descriptors]);
        Ok((result, record))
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
