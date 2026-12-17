//! Single-command POSIX dynamic loading via PID 1's authenticated loader.
use crate::console_requests::{self as port, DL_CLOSE, DL_OPEN, DL_SYM};
use core::ffi::{c_char, c_int, c_void, CStr};
use core::ptr;
static mut ERROR: Option<&'static CStr> = None;
fn request(op: u32, arg: usize, key: &[u8]) -> Option<usize> {
    let value = u32::try_from(arg)
        .ok()
        .and_then(|n| port::transfer(op, n, key, &mut []).ok());
    if value.is_none() {
        unsafe {
            ERROR = Some(match op {
                DL_OPEN => c"cannot load shared library or dependency",
                DL_SYM => c"unknown symbol or library handle",
                _ => c"invalid library handle",
            })
        }
    }
    value
}
unsafe fn bytes<'a>(s: *const c_char) -> &'a [u8] {
    if s.is_null() {
        &[]
    } else {
        unsafe { CStr::from_ptr(s) }.to_bytes()
    }
}
#[no_mangle]
pub unsafe extern "C" fn dlopen(file: *const c_char, mode: c_int) -> *mut c_void {
    request(DL_OPEN, mode as usize, unsafe { bytes(file) }).unwrap_or(0) as *mut c_void
}
#[no_mangle]
pub unsafe extern "C" fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void {
    request(DL_SYM, handle as usize, unsafe { bytes(name) }).unwrap_or(0) as *mut c_void
}
#[no_mangle]
pub extern "C" fn dlclose(handle: *mut c_void) -> c_int {
    request(DL_CLOSE, handle as usize, &[]).map_or(-1, |_| 0)
}
#[no_mangle]
pub extern "C" fn dlerror() -> *mut c_char {
    unsafe { (&mut *(&raw mut ERROR)).take() }.map_or(ptr::null_mut(), |s| s.as_ptr().cast_mut())
}
