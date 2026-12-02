use core::{ffi::{c_int, c_long, c_void}, ptr, slice};

use super::{failure, status_result, EFAULT};
use crate::{sysv_message::{self, QueueStatus, MESSAGE_BYTES_MAX}, EINVAL};

#[no_mangle]
pub extern "C" fn msgget(key: c_int, flags: c_int) -> c_int {
    sysv_message::msgget(key, flags as u32).unwrap_or_else(|errno| failure(errno as c_int) as c_int)
}

#[no_mangle]
pub unsafe extern "C" fn msgsnd(id: c_int, message: *const c_void, size: usize, flags: c_int) -> c_int {
    if message.is_null() {
        return failure(EFAULT) as c_int;
    }
    if size > MESSAGE_BYTES_MAX {
        return failure(EINVAL as c_int) as c_int;
    }
    let kind = unsafe { message.cast::<c_long>().read_unaligned() };
    let bytes = unsafe { slice::from_raw_parts(message.cast::<c_long>().add(1).cast(), size) };
    status_result(sysv_message::msgsnd(id, kind as i32, bytes, flags as u32))
}

#[no_mangle]
pub unsafe extern "C" fn msgrcv(
    id: c_int, message: *mut c_void, size: usize, kind: c_long, flags: c_int,
) -> isize {
    if message.is_null() {
        return failure(EFAULT);
    }
    let result = sysv_message::receive(id, kind as i32, size, flags as u32, |kind, bytes| unsafe {
        let output = message.cast::<c_long>();
        output.write_unaligned(kind as c_long);
        ptr::copy_nonoverlapping(bytes.as_ptr(), output.add(1).cast(), bytes.len());
    });
    result.map_or_else(|errno| failure(errno as c_int), |(_, count)| count as isize)
}

#[no_mangle]
pub unsafe extern "C" fn msgctl(id: c_int, command: c_int, buffer: *mut QueueStatus) -> c_int {
    let result = match command {
        0 => sysv_message::remove(id),
        1 | 2 if buffer.is_null() => Err(EFAULT as u32),
        1 => unsafe {
            sysv_message::set(
                id,
                ptr::addr_of!((*buffer).permissions.owner).read_unaligned(),
                ptr::addr_of!((*buffer).permissions.group).read_unaligned(),
                ptr::addr_of!((*buffer).permissions.mode).read_unaligned(),
                ptr::addr_of!((*buffer).byte_limit).read_unaligned(),
            )
        },
        2 => sysv_message::status(id).map(|status| unsafe { buffer.write_unaligned(status) }),
        _ => Err(EINVAL),
    };
    status_result(result)
}
