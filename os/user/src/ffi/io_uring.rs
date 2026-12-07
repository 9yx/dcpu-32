use crate::{io_uring as ring, EFAULT, EINVAL, EOPNOTSUPP};
use core::ffi::c_void;
fn finish(v: Result<i32, u32>) -> i32 {
    v.unwrap_or_else(|e| super::failure(e as i32) as i32)
}
#[no_mangle]
pub unsafe extern "C" fn io_uring_setup(entries: u32, p: *mut ring::Params) -> i32 {
    if p.is_null() {
        return finish(Err(EFAULT));
    }
    let mut params = unsafe { p.read_unaligned() };
    finish(ring::setup(entries, &mut params).map(|fd| {
        unsafe { p.write_unaligned(params) };
        fd
    }))
}
#[no_mangle]
pub unsafe extern "C" fn io_uring_enter(
    fd: i32,
    submit: u32,
    min: u32,
    flags: u32,
    mask: *const u32,
    size: usize,
) -> i32 {
    let mask = if mask.is_null() {
        None
    } else if size == 4 {
        Some(unsafe { mask.read_unaligned() })
    } else {
        return finish(Err(EINVAL));
    };
    finish(unsafe { ring::enter(fd, submit, min, flags, mask) }.map(|n| n as i32))
}
#[no_mangle]
pub unsafe extern "C" fn io_uring_register(fd: i32, op: u32, arg: *mut c_void, n: u32) -> i32 {
    if op == 3 {
        return if !arg.is_null() || n != 0 {
            finish(Err(EINVAL))
        } else {
            finish(ring::unregister_files(fd).map(|_| 0))
        };
    }
    if op == 2 {
        if n as usize > crate::descriptors::OPEN_MAX {
            return finish(Err(crate::EMFILE));
        }
        if n == 0 {
            return finish(Err(EINVAL));
        }
        if arg.is_null() {
            return finish(Err(EFAULT));
        }
        let files = unsafe { core::slice::from_raw_parts(arg.cast::<i32>(), n as usize) };
        return finish(ring::register_files(fd, files).map(|_| 0));
    }
    if op != 8 {
        return finish(Err(EOPNOTSUPP));
    }
    if n > 256 {
        return finish(Err(EINVAL));
    }
    if arg.is_null() {
        return finish(Err(EFAULT));
    }
    let buf = unsafe { core::slice::from_raw_parts_mut(arg.cast(), 16 + n as usize * 8) };
    finish(ring::probe(fd, buf, n).map(|()| 0))
}
