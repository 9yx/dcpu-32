//! Access to the C process's current environment vector.
use core::{
    ffi::{c_char, CStr},
    ptr,
};

/// The C startup entry initializes this from the startup block.
#[allow(non_upper_case_globals)]
#[no_mangle]
pub static mut environ: *mut *mut c_char = ptr::null_mut();

pub(super) unsafe fn inherited_environment() -> *const *const c_char {
    const EMPTY_ENV: &[*const c_char] = &[ptr::null()];
    let current = unsafe { environ };
    if current.is_null() {
        EMPTY_ENV.as_ptr()
    } else {
        current.cast()
    }
}

unsafe fn value<'a>(name: &[u8]) -> Option<&'a [u8]> {
    let mut entries = unsafe { inherited_environment() };
    loop {
        let entry = unsafe { entries.read() };
        if entry.is_null() {
            return None;
        }
        let bytes = unsafe { CStr::from_ptr(entry) }.to_bytes();
        if let Some(found) = bytes.strip_prefix(name).and_then(|suffix| suffix.strip_prefix(b"=")) {
            return Some(found);
        }
        entries = unsafe { entries.add(1) };
    }
}

pub(crate) unsafe fn caller_path<'a>() -> Option<&'a [u8]> {
    unsafe { value(b"PATH") }
}

/// # Safety
/// The name and the current environment contain readable C strings. The
/// result borrows the environment and the caller must not modify its bytes.
#[no_mangle]
pub unsafe extern "C" fn getenv(name: *const c_char) -> *mut c_char {
    if name.is_null() {
        return ptr::null_mut();
    }
    let name = unsafe { CStr::from_ptr(name) }.to_bytes();
    if name.is_empty() || name.contains(&b'=') {
        return ptr::null_mut();
    }
    unsafe { value(name) }.map_or(ptr::null_mut(), |found| found.as_ptr().cast_mut().cast())
}
