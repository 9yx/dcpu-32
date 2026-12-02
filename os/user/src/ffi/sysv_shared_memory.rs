use core::{ffi::{c_int, c_void}, ptr};

use super::{failure, status_result, EFAULT};
use crate::{sysv_shared_memory::{self as service, SharedMemoryStatus}, EINVAL};

#[no_mangle]
pub extern "C" fn shmget(key: c_int, size: usize, flags: c_int) -> c_int {
    service::shmget(key, size, flags as u32).unwrap_or_else(|errno| failure(errno as c_int) as c_int)
}

#[no_mangle]
pub extern "C" fn shmat(id: c_int, address: *const c_void, flags: c_int) -> *mut c_void {
    service::shmat(id, address.cast(), flags as u32)
        .map_or_else(|errno| failure(errno as c_int) as *mut c_void, |address| address.cast())
}

#[no_mangle]
pub unsafe extern "C" fn shmdt(address: *const c_void) -> c_int {
    status_result(unsafe { service::shmdt(address.cast()) })
}

#[no_mangle]
pub unsafe extern "C" fn shmctl(id: c_int, command: c_int, buffer: *mut SharedMemoryStatus) -> c_int {
    let result = match command {
        0 => service::remove(id),
        1 | 2 if buffer.is_null() => Err(EFAULT as u32),
        1 => unsafe {
            service::set_permissions(
                id,
                ptr::addr_of!((*buffer).permissions.owner).read_unaligned(),
                ptr::addr_of!((*buffer).permissions.group).read_unaligned(),
                ptr::addr_of!((*buffer).permissions.mode).read_unaligned(),
            )
        },
        2 => service::status(id).map(|status| unsafe { buffer.write_unaligned(status) }),
        _ => Err(EINVAL),
    };
    status_result(result)
}
