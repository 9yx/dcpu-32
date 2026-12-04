use super::{bounded_string, failure, EFAULT};
use crate::linux_file::{self, Statx, AT_EMPTY_PATH};
use core::ffi::{c_char, c_int};

#[no_mangle]
pub unsafe extern "C" fn statx(
    fd: c_int,
    path: *const c_char,
    flags: u32,
    mask: u32,
    out: *mut Statx,
) -> c_int {
    if out.is_null() {
        return failure(EFAULT) as c_int;
    }
    let path = if path.is_null() && flags & AT_EMPTY_PATH != 0 {
        Ok(&[][..])
    } else {
        unsafe { bounded_string(path, crate::PATH_MAX, crate::ENAMETOOLONG) }
    };
    match path.and_then(|path| linux_file::statx(fd, path, flags, mask)) {
        Ok(value) => {
            unsafe { out.write(value) };
            0
        }
        Err(errno) => failure(errno as c_int) as c_int,
    }
}

#[no_mangle]
pub extern "C" fn close_range(first: u32, last: u32, flags: u32) -> c_int {
    linux_file::close_range(first, last, flags).map_or_else(|e| failure(e as c_int) as c_int, |_| 0)
}

#[no_mangle]
pub unsafe extern "C" fn sendfile(
    out: c_int,
    input: c_int,
    offset: *mut i64,
    size: usize,
) -> isize {
    let mut position = unsafe { offset.as_ref().copied() };
    match linux_file::sendfile(out, input, position.as_mut(), size) {
        Ok(n) => {
            if let Some(p) = position {
                unsafe { offset.write(p) };
            }
            n as isize
        }
        Err(e) => failure(e as c_int),
    }
}

#[no_mangle]
pub unsafe extern "C" fn splice(
    input: c_int,
    offset: *mut i64,
    out: c_int,
    out_offset: *mut i64,
    size: usize,
    flags: u32,
) -> isize {
    let mut a = unsafe { offset.as_ref().copied() };
    let mut b = unsafe { out_offset.as_ref().copied() };
    match linux_file::splice(input, a.as_mut(), out, b.as_mut(), size, flags) {
        Ok(n) => {
            if let Some(p) = a {
                unsafe { offset.write(p) };
            }
            if let Some(p) = b {
                unsafe { out_offset.write(p) };
            }
            n as isize
        }
        Err(e) => failure(e as c_int),
    }
}

#[no_mangle]
pub unsafe extern "C" fn memfd_create(name: *const c_char, flags: u32) -> c_int {
    unsafe { bounded_string(name, crate::memfd::NAME_MAX + 1, crate::EINVAL) }
        .and_then(|name| crate::memfd::memfd_create(name, flags))
        .unwrap_or_else(|errno| failure(errno as c_int) as c_int)
}
