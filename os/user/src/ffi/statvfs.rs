use super::{bounded_string, failure, EFAULT};
use crate::{statvfs::StatVfs, ENAMETOOLONG, PATH_MAX};
use core::ffi::{c_char, c_int};

/// # Safety
/// A non-null path is a readable C string and output points to a writable StatVfs.
#[no_mangle]
pub unsafe extern "C" fn statvfs(path: *const c_char, output: *mut StatVfs) -> c_int {
    if output.is_null() {
        return failure(EFAULT) as c_int;
    }
    let result = unsafe { bounded_string(path, PATH_MAX, ENAMETOOLONG) }.and_then(crate::statvfs);
    unsafe { finish(output, result) }
}

/// # Safety
/// A non-null output points to a writable StatVfs.
#[no_mangle]
pub unsafe extern "C" fn fstatvfs(fd: c_int, output: *mut StatVfs) -> c_int {
    if output.is_null() {
        return failure(EFAULT) as c_int;
    }
    unsafe { finish(output, crate::fstatvfs(fd)) }
}

unsafe fn finish(output: *mut StatVfs, result: Result<StatVfs, u32>) -> c_int {
    match result {
        Ok(value) => {
            unsafe { output.write(value) };
            0
        }
        Err(error) => failure(error as c_int) as c_int,
    }
}
