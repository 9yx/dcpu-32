//! Allocation entry points for the single-threaded C runtime.
use core::{ffi::{c_int, c_void}, mem::size_of, ptr};

use crate::{allocator::{allocate, release, resize, ALIGN}, EINVAL, ENOMEM};

fn result(address: *mut u8) -> *mut c_void {
    if address.is_null() {
        super::failure(ENOMEM as c_int);
    }
    address.cast()
}

#[no_mangle]
pub extern "C" fn malloc(size: usize) -> *mut c_void {
    result(allocate(size, ALIGN))
}

#[no_mangle]
pub extern "C" fn calloc(count: usize, size: usize) -> *mut c_void {
    let Some(bytes) = count.checked_mul(size) else {
        return result(ptr::null_mut());
    };
    let address = allocate(bytes, ALIGN);
    if !address.is_null() {
        unsafe { address.write_bytes(0, bytes) };
    }
    result(address)
}

#[no_mangle]
pub unsafe extern "C" fn free(address: *mut c_void) {
    unsafe { release(address.cast()) };
}

#[no_mangle]
pub unsafe extern "C" fn realloc(address: *mut c_void, size: usize) -> *mut c_void {
    result(unsafe { resize(address.cast(), size, ALIGN) })
}

#[no_mangle]
pub unsafe extern "C" fn reallocarray(address: *mut c_void, count: usize, size: usize) -> *mut c_void {
    let Some(bytes) = count.checked_mul(size) else {
        return result(ptr::null_mut());
    };
    unsafe { realloc(address, bytes) }
}

#[no_mangle]
pub extern "C" fn aligned_alloc(alignment: usize, size: usize) -> *mut c_void {
    if !alignment.is_power_of_two() || size % alignment != 0 {
        super::failure(EINVAL as c_int);
        return ptr::null_mut();
    }
    result(allocate(size, alignment))
}

#[no_mangle]
pub unsafe extern "C" fn posix_memalign(out: *mut *mut c_void, alignment: usize, size: usize) -> c_int {
    if out.is_null() || !alignment.is_power_of_two() || alignment < size_of::<*mut c_void>() {
        return EINVAL as c_int;
    }
    let address = allocate(size, alignment);
    if address.is_null() {
        return ENOMEM as c_int;
    }
    unsafe { out.write(address.cast()) };
    0
}

/// Reserve enough for an extending C buffer. A failed resize leaves it owned
/// by the caller, and may be retried with the exact requirement.
pub(super) unsafe fn grow_buffer(address: *mut u8, needed: usize) -> Result<(*mut u8, usize), u32> {
    let generous = needed.max(128).checked_next_power_of_two().unwrap_or(needed);
    let grown = unsafe { resize(address, generous, ALIGN) };
    if !grown.is_null() {
        return Ok((grown, generous));
    }
    if generous != needed {
        let exact = unsafe { resize(address, needed, ALIGN) };
        if !exact.is_null() {
            return Ok((exact, needed));
        }
    }
    Err(ENOMEM)
}
