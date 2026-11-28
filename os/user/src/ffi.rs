//! DCPU32 ILP32 C ABI. Rust clients can use the slice-based safe wrappers.

use core::ffi::{c_int, c_void};
use core::ptr;
use core::slice;

use crate::{getpid as client_getpid, write as client_write, EINVAL};

const EFAULT: c_int = 14;

// Each address space currently has one thread. A multithreaded process will
// need a thread-local cell behind the same public errno macro.
static mut ERRNO: c_int = 0;

#[no_mangle]
pub extern "C" fn __dcpu_errno_location() -> *mut c_int {
    ptr::addr_of_mut!(ERRNO)
}

fn failure(errno: c_int) -> isize {
    // Sole thread in this process; no reference to ERRNO is kept across IPC.
    unsafe { __dcpu_errno_location().write(errno) };
    -1
}

/// # Safety
/// For a nonzero length, buf must identify that many readable bytes in a
/// single allocation that remains valid throughout the call. Null is accepted
/// for length zero. Each request copies its bytes into the IPC registers.
#[no_mangle]
pub unsafe extern "C" fn write(fd: c_int, buf: *const c_void, len: usize) -> isize {
    if len > isize::MAX as usize {
        return failure(EINVAL as c_int);
    }
    let bytes = if len == 0 {
        &[]
    } else if buf.is_null() {
        return failure(EFAULT);
    } else {
        unsafe { slice::from_raw_parts(buf.cast(), len) }
    };
    match client_write(fd, bytes) {
        Ok(done) => done as isize,
        Err(errno) => failure(errno as c_int),
    }
}

/// # Safety
/// A nonzero length requires writable storage for the requested bytes.
#[no_mangle]
pub unsafe extern "C" fn read(fd: c_int, buf: *mut c_void, len: usize) -> isize {
    if len > isize::MAX as usize {
        return failure(EINVAL as c_int);
    }
    if len != 0 && buf.is_null() {
        return failure(EFAULT);
    }
    // C permits an uninitialized destination. Copy only the initialized result.
    let mut bytes = [0; crate::protocol::INLINE];
    let size = len.min(bytes.len());
    match crate::read(fd, &mut bytes[..size]) {
        Ok(done) => {
            if done != 0 {
                unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), buf.cast(), done) };
            }
            done as isize
        }
        Err(errno) => failure(errno as c_int),
    }
}

#[no_mangle]
pub extern "C" fn getpid() -> c_int {
    match client_getpid() {
        Ok(pid) => pid as c_int,
        Err(errno) => failure(errno as c_int) as c_int,
    }
}

#[no_mangle]
pub extern "C" fn close(fd: c_int) -> c_int {
    match crate::close(fd) {
        Ok(()) => 0,
        Err(errno) => failure(errno as c_int) as c_int,
    }
}

#[no_mangle]
pub extern "C" fn dup(fd: c_int) -> c_int {
    crate::dup(fd).unwrap_or_else(|errno| failure(errno as c_int) as c_int)
}

#[no_mangle]
pub extern "C" fn dup2(fd: c_int, target: c_int) -> c_int {
    crate::dup2(fd, target).unwrap_or_else(|errno| failure(errno as c_int) as c_int)
}

/// # Safety
/// `attrs` points to writable, aligned storage for a `Termios`.
#[no_mangle]
pub unsafe extern "C" fn tcgetattr(fd: c_int, attrs: *mut crate::termios::Termios) -> c_int {
    if attrs.is_null() {
        return failure(EFAULT) as c_int;
    }
    match crate::tcgetattr(fd) {
        Ok(value) => {
            unsafe { attrs.write(value) };
            0
        }
        Err(errno) => failure(errno as c_int) as c_int,
    }
}

/// # Safety
/// `attrs` points to an initialized, aligned `Termios`.
#[no_mangle]
pub unsafe extern "C" fn tcsetattr(
    fd: c_int,
    action: c_int,
    attrs: *const crate::termios::Termios,
) -> c_int {
    if attrs.is_null() {
        return failure(EFAULT) as c_int;
    }
    match crate::tcsetattr(fd, action as u32, unsafe { &*attrs }) {
        Ok(()) => 0,
        Err(errno) => failure(errno as c_int) as c_int,
    }
}
