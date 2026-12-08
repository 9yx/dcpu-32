//! C `msghdr` layout for local socket messages.
use core::{ffi::{c_int, c_uint, c_void}, ptr, slice};

use crate::{
    socket::{getsockopt, recvmsg_from_raw, recvmsg_raw, sendmsg_raw, sendmsg_to_raw,
        SCM_MAX_FD, SCM_RIGHTS, SOCK_DGRAM, SOCK_SEQPACKET, SOL_SOCKET, SO_TYPE},
    uio::IoVec, EINVAL, EOPNOTSUPP,
};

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
const CONTROL_HEADER: usize = 12;

fn control_rights(mut control: &[u8], rights: &mut [i32; SCM_MAX_FD]) -> Result<usize, u32> {
    let mut count = 0;
    while !control.is_empty() {
        let header = control.get(..CONTROL_HEADER).ok_or(EINVAL)?;
        let length = u32::from_ne_bytes(header[..4].try_into().unwrap()) as usize;
        let level = i32::from_ne_bytes(header[4..8].try_into().unwrap());
        let kind = i32::from_ne_bytes(header[8..].try_into().unwrap());
        let data = control.get(CONTROL_HEADER..length).ok_or(EINVAL)?;
        if level != SOL_SOCKET || kind != SCM_RIGHTS {
            return Err(EOPNOTSUPP);
        }
        if data.len() % 4 != 0 || data.len() / 4 > rights.len() - count {
            return Err(EINVAL);
        }
        for bytes in data.chunks_exact(4) {
            rights[count] = i32::from_ne_bytes(bytes.try_into().unwrap());
            count += 1;
        }
        control = &control[length..];
    }
    Ok(count)
}

/// # Safety
/// The message, its vector table, and all nonempty sources and control data must be readable.
/// An address supplied to a datagram socket must also be readable.
#[no_mangle]
pub unsafe extern "C" fn sendmsg(fd: c_int, message: *const MsgHdr, flags: c_int) -> isize {
    crate::pthread::cancellation::pthread_testcancel();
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
    let mut rights = [0; SCM_MAX_FD];
    let mut rights_count = 0;
    if control_len != 0 {
        if control_len > isize::MAX as u32 {
            return failure(EINVAL as c_int);
        }
        let control = unsafe { ptr::addr_of!((*message).msg_control).read() };
        if control.is_null() {
            return failure(EFAULT);
        }
        rights_count = match control_rights(unsafe { slice::from_raw_parts(control.cast(), control_len as usize) }, &mut rights) {
            Ok(count) => count,
            Err(errno) => return failure(errno as c_int),
        };
    }
    // Connected stream callers may leave the name fields unused.
    let rights = &rights[..rights_count];
    let address = if matches!(getsockopt(fd, SOL_SOCKET, SO_TYPE), Ok(SOCK_DGRAM | crate::netlink::SOCK_RAW)) {
        let name = unsafe { ptr::addr_of!((*message).msg_name).read() };
        if name.is_null() { None } else {
            let length = unsafe { ptr::addr_of!((*message).msg_namelen).read() };
            if length == 0 { None } else {
                match unsafe { super::datagram_address(name, length) } {
                    Ok(address) => Some(address),
                    Err(errno) => return failure(errno as c_int),
                }
            }
        }
    } else { None };
    let result = if let Some(address) = address {
        address.with_bytes(|bytes| unsafe { sendmsg_to_raw(fd, vectors, count, flags, rights, bytes) })
    } else {
        unsafe { sendmsg_raw(fd, vectors, count, flags, rights) }
    };
    match result {
        Ok(count) => count as isize,
        Err(errno) => failure(errno as c_int),
    }
}

/// # Safety
/// The message is readable and writable. The vector table is readable and its
/// nonempty destinations, supplied control buffer, and datagram name buffer are writable.
#[no_mangle]
pub unsafe extern "C" fn recvmsg(fd: c_int, message: *mut MsgHdr, flags: c_int) -> isize {
    crate::pthread::cancellation::pthread_testcancel();
    if message.is_null() {
        return failure(EFAULT);
    }
    let (vectors, count, control_len) = unsafe {
        (
            ptr::addr_of!((*message).msg_iov).read(),
            ptr::addr_of!((*message).msg_iovlen).read(),
            ptr::addr_of!((*message).msg_controllen).read() as usize,
        )
    };
    let control = if control_len >= CONTROL_HEADER + 4 {
        unsafe { ptr::addr_of!((*message).msg_control).read() }.cast::<u8>()
    } else {
        ptr::null_mut()
    };
    let capacity = if control.is_null() { 0 } else { ((control_len - CONTROL_HEADER) / 4).min(SCM_MAX_FD) };
    let mut rights = [0; SCM_MAX_FD];
    let name = if matches!(getsockopt(fd, SOL_SOCKET, SO_TYPE), Ok(SOCK_DGRAM | SOCK_SEQPACKET | crate::netlink::SOCK_RAW)) {
        unsafe { ptr::addr_of!((*message).msg_name).read() }
    } else { ptr::null_mut() };
    let output = if name.is_null() {
        unsafe { recvmsg_raw(fd, vectors, count, flags, &mut rights[..capacity]) }.map(|result| (result, None))
    } else {
        unsafe { recvmsg_from_raw(fd, vectors, count, flags, &mut rights[..capacity]) }
    };
    match output {
        Ok((result, source)) => {
            let mut used = 0;
            if result.descriptors != 0 {
                used = CONTROL_HEADER + result.descriptors * 4;
                unsafe {
                    ptr::write_unaligned(control.cast::<u32>(), used as u32);
                    ptr::write_unaligned(control.add(4).cast::<i32>(), SOL_SOCKET);
                    ptr::write_unaligned(control.add(8).cast::<i32>(), SCM_RIGHTS);
                    ptr::copy_nonoverlapping(rights.as_ptr().cast::<u8>(), control.add(CONTROL_HEADER), used - CONTROL_HEADER);
                }
            }
            unsafe {
                if !name.is_null() {
                    let length = ptr::addr_of_mut!((*message).msg_namelen);
                    if let Some(source) = source {
                        super::output_datagram_address(name, length, source);
                    } else {
                        length.write(0);
                    }
                }
                ptr::addr_of_mut!((*message).msg_controllen).write(used as u32);
                ptr::addr_of_mut!((*message).msg_flags).write(result.flags);
            }
            result.bytes as isize
        }
        Err(errno) => failure(errno as c_int),
    }
}
