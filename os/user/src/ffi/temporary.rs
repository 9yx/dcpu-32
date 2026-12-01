use super::{bounded_string, failure};
use core::{ffi::{c_char, c_int}, ptr, slice};

unsafe fn template_bytes<'a>(template: *mut c_char) -> Result<&'a mut [u8], u32> {
    let len = unsafe { bounded_string(template, crate::PATH_MAX, crate::ENAMETOOLONG)? }.len();
    Ok(unsafe { slice::from_raw_parts_mut(template.cast::<u8>(), len) })
}

/// # Safety
/// `template` must point to a writable NUL-terminated pathname.
#[no_mangle]
pub unsafe extern "C" fn mkstemp(template: *mut c_char) -> c_int {
    unsafe { mkostemp(template, 0) }
}

/// # Safety
/// `template` must point to a writable NUL-terminated pathname.
#[no_mangle]
pub unsafe extern "C" fn mkostemp(template: *mut c_char, flags: c_int) -> c_int {
    unsafe { template_bytes(template) }
        .and_then(|path| crate::temporary::mkostemp(path, flags as u32))
        .unwrap_or_else(|error| failure(error as c_int) as c_int)
}

/// # Safety
/// `template` must point to a writable NUL-terminated pathname.
#[no_mangle]
pub unsafe extern "C" fn mkdtemp(template: *mut c_char) -> *mut c_char {
    match unsafe { template_bytes(template) }.and_then(crate::temporary::mkdtemp) {
        Ok(()) => template,
        Err(error) => {
            failure(error as c_int);
            ptr::null_mut()
        }
    }
}
