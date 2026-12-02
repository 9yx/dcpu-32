//! C cleanup records live in their matching push/pop lexical scope.
use core::{ffi::{c_int, c_void}, ptr};

#[repr(C)]
pub struct Record {
    previous: *mut Record,
    routine: unsafe extern "C" fn(*mut c_void),
    argument: *mut c_void,
}

fn head() -> *mut *mut Record {
    // errno.s returns the thread control block base, including for legacy launch.
    unsafe { super::__dcpu_errno_location().add(1).cast() }
}

/// The C macro supplies exclusive storage valid until pop or explicit thread exit.
#[no_mangle]
pub unsafe extern "C" fn __dcpu_cleanup_push(
    record: *mut Record, routine: unsafe extern "C" fn(*mut c_void), argument: *mut c_void,
) {
    let head = head();
    unsafe {
        record.write(Record { previous: head.read(), routine, argument });
        head.write(record);
    }
}

#[no_mangle]
pub unsafe extern "C" fn __dcpu_cleanup_pop(execute: c_int) {
    let head = head();
    unsafe {
        let Record { previous, routine, argument } = ptr::read(head.read());
        head.write(previous);
        if execute != 0 { routine(argument); }
    }
}

pub(crate) fn for_each_argument(routine: unsafe extern "C" fn(*mut c_void), mut visit: impl FnMut(*mut c_void)) {
    let mut record = unsafe { head().read() };
    while !record.is_null() {
        unsafe {
            if core::ptr::fn_addr_eq((*record).routine, routine) { visit((*record).argument); }
            record = (*record).previous;
        }
    }
}

pub(crate) fn run() {
    while !unsafe { head().read() }.is_null() {
        unsafe { __dcpu_cleanup_pop(1); }
    }
}
