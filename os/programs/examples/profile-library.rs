#![no_std]
#![no_main]

use dcpu32_programs::startup::Startup;
use dcpu32_user::ffi;

dcpu32_programs::entry!(run);

#[no_mangle]
#[inline(never)]
pub extern "C" fn profile_library_caller(call: extern "C" fn(u32) -> u32, seed: u32) -> u32 {
    call(seed).wrapping_add(1)
}

fn run(_: &Startup<'_>) -> i32 {
    unsafe {
        let handle = ffi::dlopen(c"/libhot.so".as_ptr(), 2);
        if handle.is_null() { return 1; }
        let symbol = ffi::dlsym(handle, c"profile_library_leaf".as_ptr());
        if symbol.is_null() { return 2; }
        let call = core::mem::transmute::<_, extern "C" fn(u32) -> u32>(symbol);
        core::hint::black_box(profile_library_caller(call, 17));
        if ffi::dlclose(handle) != 0 { return 3; }
    }
    37
}
