use core::ffi::{c_char, c_int};

use crate::{stat::Stat, walk::{self, Location, Visit}, EACCES, EINVAL, ENAMETOOLONG, PATH_MAX};

use super::{__dcpu_errno_location, bounded_string, failure};

type Callback = unsafe extern "C" fn(*const c_char, *const Stat, c_int, *mut Location) -> c_int;
type LegacyCallback = unsafe extern "C" fn(*const c_char, *const Stat, c_int) -> c_int;

/// # Safety
/// `path` must point to a readable C string. The callback's borrowed path
/// and stat data are valid for the duration of each invocation.
#[no_mangle]
pub unsafe extern "C" fn ftw(path: *const c_char, callback: Option<LegacyCallback>, fd_limit: c_int) -> c_int {
    let Some(callback) = callback.filter(|_| fd_limit > 0) else {
        return failure(EINVAL as c_int) as c_int;
    };
    let result = unsafe { bounded_string(path, PATH_MAX, ENAMETOOLONG) }.and_then(|path| {
        walk::walk_with_limit(path, 0, fd_limit as usize, |path, stat, visit, _| {
            let visit = if visit == Visit::Dangling { Visit::Symlink } else { visit };
            unsafe { callback(path.as_ptr(), stat, visit as c_int) }
        })
    });
    result.unwrap_or_else(|error| failure(error as c_int) as c_int)
}

/// # Safety
/// `path` must point to a readable C string. The callback's borrowed path,
/// stat data and location are valid for the duration of each invocation.
#[no_mangle]
pub unsafe extern "C" fn nftw(path: *const c_char, callback: Option<Callback>, fd_limit: c_int, flags: c_int) -> c_int {
    let Some(callback) = callback.filter(|_| fd_limit > 0) else {
        return failure(EINVAL as c_int) as c_int;
    };
    let result = unsafe { bounded_string(path, PATH_MAX, ENAMETOOLONG) }.and_then(|path| {
        walk::walk_with_limit(path, flags as u32, fd_limit as usize, |path, stat, visit, mut position| unsafe {
            let errno = __dcpu_errno_location();
            let initial = if matches!(visit, Visit::Unreadable | Visit::NoStat) { EACCES as c_int } else { 0 };
            let previous = errno.replace(initial);
            let status = callback(path.as_ptr(), stat, visit as c_int, &mut position);
            if errno.read() == initial {
                errno.write(if status == -1 { EACCES as c_int } else { previous });
            }
            status
        })
    });
    result.unwrap_or_else(|error| failure(error as c_int) as c_int)
}
