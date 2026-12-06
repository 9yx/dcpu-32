//! POSIX virtual-memory signatures for the guest C ABI.
use core::ffi::{c_char, c_int, c_uint, c_void};

#[repr(C)]
pub struct PosixTypedMemInfo {
    pub posix_tmi_length: usize,
}

/// # Safety
/// Each non-null output points to a separate writable value.
#[no_mangle]
pub unsafe extern "C" fn posix_mem_offset(
    address: *const c_void, length: usize, offset: *mut i64, contiguous: *mut usize, fd: *mut c_int,
) -> c_int {
    if offset.is_null() || contiguous.is_null() || fd.is_null() {
        return crate::EFAULT as c_int;
    }
    match crate::vm::posix_mem_offset(address.cast(), length) {
        Ok((pool_offset, bytes, descriptor)) => {
            unsafe {
                offset.write(pool_offset);
                contiguous.write(bytes);
                fd.write(descriptor);
            }
            0
        }
        Err(error) => error as c_int,
    }
}

/// # Safety
/// `name` points to a readable NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn posix_typed_mem_open(name: *const c_char, oflag: c_int, tflag: c_int) -> c_int {
    unsafe { super::bounded_string(name, crate::PATH_MAX, crate::ENAMETOOLONG) }
        .and_then(|name| crate::vm::posix_typed_mem_open(name, oflag as u32, tflag as u32))
        .unwrap_or_else(|error| super::failure(error as c_int) as c_int)
}

/// # Safety
/// `info` is null or points to a writable structure.
#[no_mangle]
pub unsafe extern "C" fn posix_typed_mem_get_info(fd: c_int, info: *mut PosixTypedMemInfo) -> c_int {
    if info.is_null() {
        return crate::EFAULT as c_int;
    }
    match crate::vm::posix_typed_mem_get_info(fd) {
        Ok(length) => {
            unsafe { info.write(PosixTypedMemInfo { posix_tmi_length: length }); }
            0
        }
        Err(error) => error as c_int,
    }
}

/// # Safety
/// `name` points to a readable NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn shm_open(name: *const c_char, flags: c_int, mode: c_uint) -> c_int {
    unsafe { super::bounded_string(name, crate::tmpfs::NAME_BYTES + 2, crate::ENAMETOOLONG) }
        .and_then(|name| crate::shm_open(name, flags as u32, mode))
        .unwrap_or_else(|error| super::failure(error as c_int) as c_int)
}

/// # Safety
/// `name` points to a readable NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn shm_unlink(name: *const c_char) -> c_int {
    unsafe { super::bounded_string(name, crate::tmpfs::NAME_BYTES + 2, crate::ENAMETOOLONG) }
        .and_then(crate::shm_unlink)
        .map_or_else(|error| super::failure(error as c_int) as c_int, |()| 0)
}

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

#[no_mangle]
pub extern "C" fn posix_madvise(address: *mut c_void, length: usize, advice: c_int) -> c_int {
    crate::vm::posix_madvise(address.cast(), length, advice as u32)
        .map_or_else(|error| error as c_int, |()| 0)
}

#[no_mangle]
pub extern "C" fn mlock(address: *const c_void, length: usize) -> c_int {
    crate::vm::mlock(address.cast(), length)
        .map_or_else(|error| super::failure(error as c_int) as c_int, |()| 0)
}

#[no_mangle]
pub extern "C" fn munlock(address: *const c_void, length: usize) -> c_int {
    crate::vm::munlock(address.cast(), length)
        .map_or_else(|error| super::failure(error as c_int) as c_int, |()| 0)
}

#[no_mangle]
pub extern "C" fn mlockall(flags: c_int) -> c_int {
    crate::vm::mlockall(flags as u32)
        .map_or_else(|error| super::failure(error as c_int) as c_int, |()| 0)
}

#[no_mangle]
pub extern "C" fn munlockall() -> c_int {
    crate::vm::munlockall()
        .map_or_else(|error| super::failure(error as c_int) as c_int, |()| 0)
}
