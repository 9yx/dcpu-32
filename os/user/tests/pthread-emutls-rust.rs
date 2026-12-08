#![no_std]
#![feature(thread_local)]

use core::cell::Cell;

#[thread_local]
static VALUE: Cell<i32> = Cell::new(73);

#[no_mangle]
pub extern "C" fn rust_tls_value() -> *mut i32 {
    VALUE.as_ptr()
}
