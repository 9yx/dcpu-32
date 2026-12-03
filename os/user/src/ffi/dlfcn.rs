//! POSIX C entry points for the guest dynamic loader.

use core::{ffi::{c_char, c_int, c_void, CStr}, ptr};
use crate::dynamic::{
    registry::{with_registry, Failure},
    Error,
};

#[repr(C)]
pub struct DlInfo {
    pub dli_fname: *const c_char,
    pub dli_fbase: *mut c_void,
    pub dli_sname: *const c_char,
    pub dli_saddr: *mut c_void,
}

#[no_mangle]
pub unsafe extern "C" fn dlopen(file: *const c_char, mode: c_int) -> *mut c_void {
    let path = (!file.is_null()).then(|| unsafe { CStr::from_ptr(file).to_bytes() });
    with_registry(|registry| registry.open(path, mode)).unwrap_or(0) as *mut c_void
}

#[no_mangle]
pub unsafe extern "C" fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void {
    with_registry(|registry| {
        if name.is_null() { return Err(Failure::InvalidName); }
        registry.symbol(handle as usize, unsafe { CStr::from_ptr(name).to_bytes() })
    }).unwrap_or(0) as *mut c_void
}

#[no_mangle]
pub extern "C" fn dlclose(handle: *mut c_void) -> c_int {
    with_registry(|registry| registry.close(handle as usize)).map_or(-1, |_| 0)
}

#[no_mangle]
pub unsafe extern "C" fn dladdr(address: *const c_void, result: *mut DlInfo) -> c_int {
    if result.is_null() { return 0; }
    with_registry(|registry| {
        let description = registry.address(address as u32)?;
        unsafe {
            result.write(DlInfo {
                dli_fname: description.path.cast(),
                dli_fbase: description.base as *mut c_void,
                dli_sname: description.name.cast(),
                dli_saddr: description.address as *mut c_void,
            });
        }
        Ok(())
    }).map_or(0, |_| 1)
}

#[no_mangle]
pub extern "C" fn dlerror() -> *mut c_char {
    let error = with_registry(|registry| Ok(registry.take_error())).ok().flatten();
    let message = match error {
        None => return ptr::null_mut(),
        Some(Failure::InvalidMode) => c"Invalid dynamic loader mode",
        Some(Failure::InvalidHandle) => c"Invalid or closed dynamic loader handle",
        Some(Failure::InvalidName) => c"Invalid name",
        Some(Failure::NotFound) => c"No matching dynamic symbol or object",
        Some(Failure::Full) => c"Dynamic loader resources exhausted",
        Some(Failure::Module(Error::UndefinedSymbol)) => c"Unresolved dynamic symbol",
        Some(Failure::Module(Error::Unsupported)) => c"Unsupported shared object feature",
        Some(Failure::Module(Error::InvalidImage)) => c"Invalid DCPU32 shared object",
        Some(Failure::Module(Error::System(error))) => match error {
            crate::ENOENT => c"Shared object file not found",
            crate::EACCES => c"Access denied loading shared object",
            crate::ENOMEM => c"Not enough memory to load shared object",
            _ => c"Cannot read or map shared object",
        },
    };
    message.as_ptr().cast_mut()
}
