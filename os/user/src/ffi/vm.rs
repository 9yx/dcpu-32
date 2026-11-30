//! POSIX virtual-memory signatures for the guest C ABI.
use core::ffi::{c_int, c_void};

#[no_mangle]
pub unsafe extern "C" fn mmap(
    address: *mut c_void, length: usize, protection: c_int, flags: c_int, fd: c_int, offset: i64,
) -> *mut c_void {
    match unsafe { crate::vm::mmap(address.cast(), length, protection as u32, flags as u32, fd, offset) } {
        Ok(address) => address.cast(),
        Err(errno) => super::failure(errno as c_int) as *mut c_void,
    }
}

#[no_mangle]
pub unsafe extern "C" fn munmap(address: *mut c_void, length: usize) -> c_int {
    unsafe { crate::vm::munmap(address.cast(), length) }
        .map_or_else(|error| super::failure(error as c_int) as c_int, |()| 0)
}

#[no_mangle]
pub unsafe extern "C" fn mprotect(address: *mut c_void, length: usize, protection: c_int) -> c_int {
    unsafe { crate::vm::mprotect(address.cast(), length, protection as u32) }
        .map_or_else(|error| super::failure(error as c_int) as c_int, |()| 0)
}

#[no_mangle]
pub extern "C" fn msync(address: *mut c_void, length: usize, flags: c_int) -> c_int {
    crate::vm::msync(address.cast(), length, flags as u32)
        .map_or_else(|error| super::failure(error as c_int) as c_int, |()| 0)
}
