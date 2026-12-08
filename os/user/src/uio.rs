//! POSIX scatter/gather I/O over the guest IPC buffer grant.

use core::{ffi::c_void, ptr};

use dcpu32_os_abi::{
    CALL_READ_VECTOR, CALL_WRITE_VECTOR, IO_VECTOR_MAX, POSITIONED_VECTOR, POSITIONED_VECTOR_BYTES,
};

use crate::{
    client::{restart_deferred, write_cancel_flag},
    protocol::{CANCELLABLE_IO, INLINE, PREAD_VECTOR, PWRITE_VECTOR, READ_VECTOR, WRITE_VECTOR, WRITE_VECTOR_MORE},
    transport::{call_vector, invoke},
    Message, EINVAL, EIO, ENOTSUP,
};

pub const IOV_MAX: usize = IO_VECTOR_MAX;

/// The ILP32 layout used by `<sys/uio.h>` and the IPC grant.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct IoVec {
    pub iov_base: *mut c_void,
    pub iov_len: usize,
}

impl IoVec {
    pub(crate) const EMPTY: Self = Self { iov_base: ptr::null_mut(), iov_len: 0 };
}

const _: () = {
    assert!(core::mem::size_of::<IoVec>() == 8);
    assert!(core::mem::offset_of!(IoVec, iov_len) == 4);
};

pub fn readv(fd: i32, buffers: &mut [&mut [u8]]) -> Result<usize, u32> {
    read_buffers(fd, buffers, None)
}

pub fn preadv(fd: i32, buffers: &mut [&mut [u8]], offset: i64) -> Result<usize, u32> {
    read_buffers(fd, buffers, Some(offset))
}

fn read_buffers(fd: i32, buffers: &mut [&mut [u8]], offset: Option<i64>) -> Result<usize, u32> {
    with_read_vectors(buffers, |vectors| unsafe {
        let count = vectors.len() as i32;
        match offset {
            Some(offset) => positioned_raw(fd, vectors.as_ptr(), count, offset, false),
            None => read_raw(fd, vectors.as_ptr(), count),
        }
    }).ok_or(EINVAL)?
}

pub(crate) fn with_read_vectors<T>(
    buffers: &mut [&mut [u8]], call: impl FnOnce(&[IoVec]) -> T,
) -> Option<T> {
    let mut entries = [IoVec::EMPTY; IOV_MAX];
    let vectors = entries.get_mut(..buffers.len())?;
    for (vector, buffer) in vectors.iter_mut().zip(buffers) {
        *vector = IoVec { iov_base: buffer.as_mut_ptr().cast(), iov_len: buffer.len() };
    }
    Some(call(vectors))
}

pub fn writev(fd: i32, buffers: &[&[u8]]) -> Result<usize, u32> {
    write_buffers(fd, buffers, None)
}

pub fn pwritev(fd: i32, buffers: &[&[u8]], offset: i64) -> Result<usize, u32> {
    write_buffers(fd, buffers, Some(offset))
}

fn write_buffers(fd: i32, buffers: &[&[u8]], offset: Option<i64>) -> Result<usize, u32> {
    with_write_vectors(buffers, |vectors| unsafe {
        let count = vectors.len() as i32;
        match offset {
            Some(offset) => positioned_raw(fd, vectors.as_ptr(), count, offset, true),
            None => write_raw(fd, vectors.as_ptr(), count),
        }
    }).ok_or(EINVAL)?
}

pub(crate) fn with_write_vectors<T>(
    buffers: &[&[u8]], call: impl FnOnce(&[IoVec]) -> T,
) -> Option<T> {
    let mut entries = [IoVec::EMPTY; IOV_MAX];
    let vectors = entries.get_mut(..buffers.len())?;
    for (vector, buffer) in vectors.iter_mut().zip(buffers) {
        *vector = IoVec { iov_base: buffer.as_ptr().cast_mut().cast(), iov_len: buffer.len() };
    }
    Some(call(vectors))
}

fn vector_count(count: i32) -> Result<u32, u32> {
    if (1..=IOV_MAX as i32).contains(&count) { Ok(count as u32) } else { Err(EINVAL) }
}

/// The vector table and its nonempty buffers must be valid until the call returns.
pub(crate) unsafe fn positioned_raw(
    fd: i32, vectors: *const IoVec, count: i32, offset: i64, writing: bool,
) -> Result<usize, u32> {
    crate::pthread::cancellation::pthread_testcancel();
    let count = vector_count(count)?;
    if offset < 0 {
        return Err(EINVAL);
    }
    let (grant, operation) = if writing {
        (CALL_READ_VECTOR, PWRITE_VECTOR)
    } else {
        (CALL_WRITE_VECTOR, PREAD_VECTOR)
    };
    let words = call_vector_at(grant, operation, fd, vectors as u32, count, offset as u64)?;
    Ok(words[1] as usize)
}

pub(crate) fn call_vector_at(
    grant: u32, operation: u32, fd: i32, table: u32, count: u32, offset: u64,
) -> Result<Message, u32> {
    let mut prefix = [0; POSITIONED_VECTOR_BYTES];
    prefix[..8].copy_from_slice(&offset.to_le_bytes());
    prefix[8..].copy_from_slice(&table.to_le_bytes());
    restart_deferred(|| call_vector(grant, operation, fd, prefix.as_ptr() as u32, count | POSITIONED_VECTOR))
}

/// Read the offset of an authenticated, positioned vector request.
pub fn caller_vector_offset(caller: u32, to_client: bool) -> Result<i64, u32> {
    let reply = invoke(dcpu32_os_abi::CALLER_VECTOR_OFFSET, caller, [u32::from(to_client), 0, 0, 0]);
    if reply.status != 0 {
        return Err(reply.words[0]);
    }
    Ok((u64::from(reply.words[0]) | (u64::from(reply.words[1]) << 32)) as i64)
}

/// The vector table and its nonempty destinations must be valid for the call.
pub(crate) unsafe fn read_raw(fd: i32, vectors: *const IoVec, count: i32) -> Result<usize, u32> {
    crate::pthread::cancellation::pthread_testcancel();
    let result = unsafe { read_raw_with_cancellation(fd, vectors, count, CANCELLABLE_IO) };
    match crate::pthread::cancellation::checkpoint_io(result) {
        // Older servers send canonical reads inline. Read once so later
        // vectors cannot turn a short terminal read into a new wait.
        Err(ENOTSUP) => unsafe { read_inline(fd, vectors, count as usize) },
        result => result,
    }
}

/// The vector table and its nonempty destinations must be valid for the call.
pub(crate) unsafe fn read_raw_with_cancellation(
    fd: i32, vectors: *const IoVec, count: i32, cancel_flag: u32,
) -> Result<usize, u32> {
    let count = vector_count(count)?;
    let words = restart_deferred(|| {
        crate::transport::call_posix_deferred(
            CALL_WRITE_VECTOR, [READ_VECTOR | cancel_flag, fd as u32, vectors as u32, count],
        )
    })?;
    Ok(words[1] as usize)
}

unsafe fn read_inline(fd: i32, vectors: *const IoVec, count: usize) -> Result<usize, u32> {
    let entries = unsafe { core::slice::from_raw_parts(vectors, count) };
    let capacity = entries.iter().map(|entry| entry.iov_len.min(INLINE)).sum::<usize>().min(INLINE);
    let mut bytes = [0; INLINE];
    let received = crate::read(fd, &mut bytes[..capacity])?;
    let mut remaining = &bytes[..received];
    for entry in entries {
        if remaining.is_empty() {
            break;
        }
        let count = remaining.len().min(entry.iov_len);
        if count != 0 {
            unsafe { ptr::copy_nonoverlapping(remaining.as_ptr(), entry.iov_base.cast::<u8>(), count) };
            remaining = &remaining[count..];
        }
    }
    Ok(received)
}

/// The vector table and its nonempty sources must be valid for the call.
pub(crate) unsafe fn write_raw(fd: i32, vectors: *const IoVec, count: i32) -> Result<usize, u32> {
    crate::pthread::cancellation::pthread_testcancel();
    crate::pthread::cancellation::checkpoint_io(unsafe {
        write_raw_with_cancellation(fd, vectors, count, CANCELLABLE_IO)
    })
}

/// The vector table and its nonempty sources must be valid for the call.
pub(crate) unsafe fn write_raw_with_cancellation(
    fd: i32, vectors: *const IoVec, count: i32, cancel_flag: u32,
) -> Result<usize, u32> {
    let count = vector_count(count)?;
    let submit = |address: *const IoVec, count: u32, written: usize| {
        let operation = WRITE_VECTOR | write_cancel_flag(cancel_flag, written);
        restart_deferred(|| crate::transport::call_posix_deferred(
            CALL_READ_VECTOR, [operation, fd as u32, address as u32, count],
        ))
    };
    let [_, first, more, _] = submit(vectors, count, 0)?;
    if more != WRITE_VECTOR_MORE {
        return Ok(first as usize);
    }
    if first == 0 {
        return Err(EIO);
    }

    // Only large blocking pipes continue in another request. Each submitted
    // grant already transfers a prefix, so later errors return that count.
    let mut entries = [IoVec::EMPTY; IOV_MAX];
    let mut remaining = entries.get_mut(..count as usize).ok_or(EIO)?;
    remaining.copy_from_slice(unsafe { core::slice::from_raw_parts(vectors, count as usize) });
    let mut done = first as usize;
    let mut sent = done;
    loop {
        remaining = after_prefix(remaining, sent);
        if remaining.is_empty() {
            return Ok(done);
        }
        match submit(remaining.as_ptr(), remaining.len() as u32, done) {
            Ok([_, count, more, _]) if count != 0 => {
                sent = count as usize;
                done += sent;
                if more != WRITE_VECTOR_MORE {
                    return Ok(done);
                }
            }
            _ => return Ok(done),
        }
    }
}

pub(crate) fn after_prefix(mut entries: &mut [IoVec], mut count: usize) -> &mut [IoVec] {
    while let Some(entry) = entries.first_mut() {
        if count < entry.iov_len {
            entry.iov_len -= count;
            entry.iov_base = entry.iov_base.cast::<u8>().wrapping_add(count).cast();
            break;
        }
        count -= entry.iov_len;
        entries = &mut entries[1..];
    }
    entries
}
