//! C process termination for the guest's single-threaded address spaces.
use core::{ffi::c_int, ptr};
use crate::config::ATEXIT_MAX;

type Handler = unsafe extern "C" fn();
static mut HANDLERS: [Option<Handler>; ATEXIT_MAX] = [None; ATEXIT_MAX];
static mut COUNT: usize = 0;

/// # Safety
/// A non-null callback must remain callable until normal process termination.
#[no_mangle]
pub unsafe extern "C" fn atexit(handler: Option<Handler>) -> c_int {
    unsafe {
        let count = COUNT;
        if handler.is_none() || count == ATEXIT_MAX {
            return -1;
        }
        ptr::addr_of_mut!(HANDLERS).cast::<Option<Handler>>().add(count).write(handler);
        COUNT = count + 1;
    }
    0
}

#[no_mangle]
pub extern "C" fn exit(status: c_int) -> ! {
    loop {
        // Remove the registration before invoking it. The callback can
        // register another handler, which becomes the next one to run.
        let handler = unsafe {
            if COUNT == 0 {
                break;
            }
            COUNT -= 1;
            ptr::addr_of!(HANDLERS).cast::<Option<Handler>>().add(COUNT).read()
        };
        if let Some(handler) = handler {
            unsafe { handler() };
        }
    }
    super::stdio::flush_at_exit();
    _Exit(status)
}

#[allow(non_snake_case)]
#[no_mangle]
pub extern "C" fn _Exit(status: c_int) -> ! {
    crate::exit(status)
}
