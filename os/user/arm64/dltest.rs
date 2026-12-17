//! Exercise the C ABI from a separately linked application, after entry.
#![no_std]
#![no_main]
use dcpu32_programs::{io::write_all, startup::Startup};
use dcpu32_user::ffi::{dlclose, dlerror, dlopen, dlsym};

dcpu32_programs::entry!(run; allocator);

const NOW: i32 = 2;
fn run(_: &Startup<'_>) -> i32 {
    let code = unsafe { exercise() };
    if code == 0 {
        let _ = write_all(1, b"dlopen TLS 41->43 OK\n");
    }
    code
}
unsafe fn exercise() -> i32 {
    if !dlopen(c"libmissing.so".as_ptr(), NOW).is_null()
        || dlerror().is_null()
        || !dlerror().is_null()
    {
        return 1;
    }
    let tls = dlopen(c"/data/lib/libtls.so".as_ptr(), NOW);
    if tls.is_null() || dlopen(c"libtls.so".as_ptr(), NOW) != tls || dlclose(tls) != 0 {
        return 2;
    }
    let func = dlsym(tls, c"dcpu_increment".as_ptr());
    let counter = dlsym(tls, c"dcpu_counter".as_ptr()).cast::<u64>();
    if func.is_null() || counter.is_null() || counter.read() != 41 {
        return 3;
    }
    let increment: unsafe extern "C" fn() -> u64 = core::mem::transmute(func);
    if increment() != 42 || counter.read() != 42 {
        return 4;
    }
    let crc = dlopen(c"libcrc.so".as_ptr(), NOW);
    if crc.is_null() || dlsym(crc, c"dcpu_crc_table".as_ptr()).is_null() {
        return 5;
    }
    if !dlsym(tls, c"dcpu_crc_step".as_ptr()).is_null() || dlerror().is_null() {
        return 6;
    }
    if increment() != 43 || counter.read() != 43 {
        return 7;
    }
    if dlclose(crc) != 0 || dlclose(tls) != 0 || dlclose(tls) != -1 {
        return 8;
    }
    if !dlsym(tls, c"dcpu_increment".as_ptr()).is_null() || dlerror().is_null() {
        return 9;
    }
    0
}
