//! C adapters for lexical pathname components.

use core::ffi::{c_char, CStr};

use crate::path_component::{last_component, parent_component};

unsafe fn component(
    path: *mut c_char,
    select: fn(&[u8]) -> Option<&[u8]>,
) -> *mut c_char {
    if path.is_null() {
        return c".".as_ptr().cast_mut();
    }

    let bytes = unsafe { CStr::from_ptr(path) }.to_bytes();
    let (start, length) = if let Some(selected) = select(bytes) {
        // The helper always returns a subslice of the original path.
        let start = unsafe { selected.as_ptr().offset_from(bytes.as_ptr()) as usize };
        (start, selected.len())
    } else if bytes.starts_with(b"/") {
        (0, 1)
    } else {
        return c".".as_ptr().cast_mut();
    };

    let end = start + length;
    if end < bytes.len() {
        unsafe { path.add(end).write(0) };
    }
    unsafe { path.add(start) }
}

/// # Safety
/// A non-null path must point to a readable NUL-terminated string in writable storage.
#[no_mangle]
pub unsafe extern "C" fn basename(path: *mut c_char) -> *mut c_char {
    unsafe { component(path, last_component) }
}

/// # Safety
/// A non-null path must point to a readable NUL-terminated string in writable storage.
#[no_mangle]
pub unsafe extern "C" fn dirname(path: *mut c_char) -> *mut c_char {
    unsafe { component(path, parent_component) }
}
