//! C `msghdr` layout for the local stream socket calls.
use core::{ffi::{c_int, c_uint, c_void}, ptr};

use crate::{socket::{recvmsg_raw, sendmsg_raw}, uio::IoVec, EOPNOTSUPP};

use super::{failure, EFAULT};

#[repr(C)]
pub struct MsgHdr {
    pub msg_name: *mut c_void,
    pub msg_namelen: c_uint,
    pub msg_iov: *mut IoVec,
    pub msg_iovlen: c_int,
    pub msg_control: *mut c_void,
    pub msg_controllen: c_uint,
    pub msg_flags: c_int,
}

const _: () = assert!(core::mem::size_of::<MsgHdr>() == 28);

/// # Safety
/// The message, its vector table, and all nonempty sources must be readable.
#[no_mangle]
pub unsafe extern "C" fn sendmsg(fd: c_int, message: *const MsgHdr, flags: c_int) -> isize {
    if message.is_null() {
        return failure(EFAULT);
    }
    let (vectors, count, control_len) = unsafe {
        (
            ptr::addr_of!((*message).msg_iov).read(),
            ptr::addr_of!((*message).msg_iovlen).read(),
            ptr::addr_of!((*message).msg_controllen).read(),
        )
    };
    if control_len != 0 {
        return failure(EOPNOTSUPP as c_int);
    }
    match unsafe { sendmsg_raw(fd, vectors, count, flags) } {
        Ok(count) => count as isize,
        Err(errno) => failure(errno as c_int),
    }
}

/// # Safety
/// The message is readable and writable. The vector table is readable and its
/// nonempty destinations are writable.
#[no_mangle]
pub unsafe extern "C" fn recvmsg(fd: c_int, message: *mut MsgHdr, flags: c_int) -> isize {
    if message.is_null() {
        return failure(EFAULT);
    }
    let (vectors, count) = unsafe {
        (
            ptr::addr_of!((*message).msg_iov).read(),
            ptr::addr_of!((*message).msg_iovlen).read(),
        )
    };
    match unsafe { recvmsg_raw(fd, vectors, count, flags) } {
        Ok(count) => {
            // Connected streams carry payload only and have no message flags.
            unsafe {
                ptr::addr_of_mut!((*message).msg_controllen).write(0);
                ptr::addr_of_mut!((*message).msg_flags).write(0);
            }
            count as isize
        }
        Err(errno) => failure(errno as c_int),
    }
}
