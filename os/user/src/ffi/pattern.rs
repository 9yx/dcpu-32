use core::ffi::{c_char, c_int, CStr};

/// # Safety
/// Both pointers must identify readable NUL-terminated byte strings.
#[no_mangle]
pub unsafe extern "C" fn fnmatch(pattern: *const c_char, string: *const c_char, flags: c_int) -> c_int {
    let pattern = unsafe { CStr::from_ptr(pattern) }.to_bytes();
    let string = unsafe { CStr::from_ptr(string) }.to_bytes();
    if crate::pattern::fnmatch(pattern, string, flags as u32) {
        0
    } else {
        crate::pattern::FNM_NOMATCH
    }
}
