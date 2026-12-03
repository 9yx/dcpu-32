//! POSIX interface enumeration for the guest's current socket families.

use core::{ffi::{c_char, c_uint}, mem::size_of, ptr};

use crate::{ENOBUFS, ENXIO};

#[repr(C)]
pub struct InterfaceNameIndex {
    index: c_uint,
    name: *mut c_char,
}

#[no_mangle]
pub extern "C" fn if_nameindex() -> *mut InterfaceNameIndex {
    let list = super::malloc(size_of::<InterfaceNameIndex>()).cast::<InterfaceNameIndex>();
    if list.is_null() {
        super::failure(ENOBUFS as i32);
    } else {
        // AF_UNIX sockets do not create an interface, including loopback.
        unsafe { list.write(InterfaceNameIndex { index: 0, name: ptr::null_mut() }) };
    }
    list
}

/// # Safety
/// list must be null or a live array returned by if_nameindex.
#[no_mangle]
pub unsafe extern "C" fn if_freenameindex(list: *mut InterfaceNameIndex) {
    unsafe { super::free(list.cast()) };
}

#[no_mangle]
pub extern "C" fn if_indextoname(_index: c_uint, _name: *mut c_char) -> *mut c_char {
    super::failure(ENXIO as i32);
    ptr::null_mut()
}

#[no_mangle]
pub extern "C" fn if_nametoindex(_name: *const c_char) -> c_uint {
    super::failure(ENXIO as i32);
    0
}
