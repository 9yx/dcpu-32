//! POSIX scatter/gather I/O over the guest IPC buffer grant.

use core::{ffi::c_void, ptr};

use dcpu32_os_abi::{CALL_READ_VECTOR, CALL_WRITE_VECTOR, IO_VECTOR_MAX};

use crate::{
    client::restart_deferred,
    protocol::{INLINE, READ_VECTOR, WRITE_VECTOR, WRITE_VECTOR_MORE},
    transport::call_vector,
    EINVAL, EIO, ENOTSUP,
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
    const EMPTY: Self = Self { iov_base: ptr::null_mut(), iov_len: 0 };
}

const _: () = {
    assert!(core::mem::size_of::<IoVec>() == 8);
    assert!(core::mem::offset_of!(IoVec, iov_len) == 4);
};

pub fn readv(fd: i32, buffers: &mut [&mut [u8]]) -> Result<usize, u32> {
    let mut entries = [IoVec::EMPTY; IOV_MAX];
    let vectors = entries.get_mut(..buffers.len()).ok_or(EINVAL)?;
    for (vector, buffer) in vectors.iter_mut().zip(buffers) {
        *vector = IoVec { iov_base: buffer.as_mut_ptr().cast(), iov_len: buffer.len() };
    }
    unsafe { read_raw(fd, vectors.as_ptr(), vectors.len() as i32) }
}

pub fn writev(fd: i32, buffers: &[&[u8]]) -> Result<usize, u32> {
    let mut entries = [IoVec::EMPTY; IOV_MAX];
    let vectors = entries.get_mut(..buffers.len()).ok_or(EINVAL)?;
    for (vector, buffer) in vectors.iter_mut().zip(buffers) {
        *vector = IoVec { iov_base: buffer.as_ptr().cast_mut().cast(), iov_len: buffer.len() };
    }
    unsafe { write_raw(fd, vectors.as_ptr(), vectors.len() as i32) }
}

/// The vector table and its nonempty destinations must be valid for the call.
pub(crate) unsafe fn read_raw(fd: i32, vectors: *const IoVec, count: i32) -> Result<usize, u32> {
    let reply = restart_deferred(|| {
        call_vector(CALL_WRITE_VECTOR, READ_VECTOR, fd, vectors as u32, count as u32)
    });
    match reply {
        Ok(words) => Ok(words[1] as usize),
        // The terminal sends its scalar reply inline. Read once so later
        // vectors cannot turn a short terminal read into a new wait.
        Err(ENOTSUP) => unsafe { read_inline(fd, vectors, count as usize) },
        Err(errno) => Err(errno),
    }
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
    let submit = |address: *const IoVec, count: u32| {
        restart_deferred(|| call_vector(CALL_READ_VECTOR, WRITE_VECTOR, fd, address as u32, count))
    };
    let [_, first, more, _] = submit(vectors, count as u32)?;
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
        while let Some(entry) = remaining.first_mut() {
            if sent < entry.iov_len {
                entry.iov_len -= sent;
                entry.iov_base = entry.iov_base.cast::<u8>().wrapping_add(sent).cast();
                break;
            }
            sent -= entry.iov_len;
            remaining = &mut remaining[1..];
        }
        if remaining.is_empty() {
            return Ok(done);
        }
        match submit(remaining.as_ptr(), remaining.len() as u32) {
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
