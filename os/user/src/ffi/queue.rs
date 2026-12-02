//! POSIX intrusive queues. The caller owns the links and the element storage.

use core::{ffi::c_void, ptr};

#[repr(C)]
struct Links {
    next: *mut Links,
    previous: *mut Links,
}

/// # Safety
/// Each non-null pointer must point to a properly aligned element whose first
/// two fields match `Links`. The element must be detached, and the links
/// traversed and updated in the predecessor's list must be valid.
#[no_mangle]
pub unsafe extern "C" fn insque(element: *mut c_void, predecessor: *mut c_void) {
    let element = element.cast::<Links>();
    let previous = predecessor.cast::<Links>();
    unsafe {
        if previous.is_null() {
            element.write(Links {
                next: ptr::null_mut(),
                previous,
            });
            return;
        }
        let next = (*previous).next;
        element.write(Links { next, previous });
        (*previous).next = element;
        if !next.is_null() {
            (*next).previous = element;
        }
    }
}

/// # Safety
/// The element must be in a valid doubly linked list with the layout
/// required by [insque]. Its neighboring links must be writable.
#[no_mangle]
pub unsafe extern "C" fn remque(element: *mut c_void) {
    let element = element.cast::<Links>();
    unsafe {
        let Links { next, previous } = element.read();
        if !previous.is_null() {
            (*previous).next = next;
        }
        if !next.is_null() {
            (*next).previous = previous;
        }
    }
}
