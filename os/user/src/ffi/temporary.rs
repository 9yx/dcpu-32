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

/// # Safety
/// A non-null buffer must be writable for at least `L_TMPNAM` bytes. Calls
/// using the library-owned result must be serialized.
#[no_mangle]
pub unsafe extern "C" fn tmpnam(buffer: *mut c_char) -> *mut c_char {
    use crate::temporary::L_TMPNAM;

    static mut NAME: [u8; L_TMPNAM] = [0; L_TMPNAM];
    let path = match crate::temporary::unused_path() {
        Ok(path) => path,
        Err(error) => {
            failure(error as c_int);
            return ptr::null_mut();
        }
    };
    let output = if buffer.is_null() { ptr::addr_of_mut!(NAME).cast() } else { buffer };
    unsafe { ptr::copy_nonoverlapping(path.as_ptr(), output.cast::<u8>(), path.len()) };
    output
}
