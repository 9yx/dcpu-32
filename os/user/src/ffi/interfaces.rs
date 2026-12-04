//! POSIX interface enumeration through the guest network service.

use core::{ffi::{c_char, c_uint, CStr}, mem::size_of, net::IpAddr, ptr};

use crate::{hosts, socket::network_interface, ENOBUFS, ENXIO};

pub(super) fn numeric_address(text: &[u8]) -> Result<Option<(IpAddr, u32)>, u32> {
    if let Some(address) = hosts::numeric(text) {
        return Ok(Some(address));
    }
    let Some(percent) = text.iter().position(|&byte| byte == b'%') else { return Ok(None); };
    let (IpAddr::V6(address), 0) = hosts::numeric(&text[..percent]).ok_or(ENXIO)? else {
        return Err(ENXIO);
    };
    if !address.is_unicast_link_local() {
        return Err(ENXIO);
    }
    let interface = network_interface()?.filter(|info| info.name() == &text[percent + 1..]).ok_or(ENXIO)?;
    Ok(Some((address.into(), interface.index())))
}

#[repr(C)]
pub struct InterfaceNameIndex {
    index: c_uint,
    name: *mut c_char,
}

#[no_mangle]
pub extern "C" fn if_nameindex() -> *mut InterfaceNameIndex {
    let interface = match network_interface() {
        Ok(interface) => interface,
        Err(error) => {
            super::failure(error as i32);
            return ptr::null_mut();
        }
    };
    let entries = if interface.is_some() { 2 } else { 1 };
    let name = interface.as_ref().map_or(&b""[..], |info| info.name());
    let list = super::malloc(entries * size_of::<InterfaceNameIndex>() + name.len() + 1).cast::<InterfaceNameIndex>();
    if list.is_null() {
        super::failure(ENOBUFS as i32);
        return list;
    }
    unsafe {
        if let Some(interface) = interface {
            let storage = list.add(entries).cast::<c_char>();
            write_name(name, storage);
            list.write(InterfaceNameIndex { index: interface.index(), name: storage });
        }
        list.add(entries - 1).write(InterfaceNameIndex { index: 0, name: ptr::null_mut() });
    }
    list
}

/// # Safety
/// list must be null or a live array returned by if_nameindex.
#[no_mangle]
pub unsafe extern "C" fn if_freenameindex(list: *mut InterfaceNameIndex) {
    unsafe { super::free(list.cast()) };
}

/// # Safety
/// name must point to a writable IF_NAMESIZE-byte array.
#[no_mangle]
pub unsafe extern "C" fn if_indextoname(index: c_uint, name: *mut c_char) -> *mut c_char {
    if name.is_null() {
        super::failure(super::EFAULT);
        return ptr::null_mut();
    }
    match network_interface() {
        Ok(Some(info)) if info.index() == index => {
            unsafe { write_name(info.name(), name) };
            name
        }
        result => {
            super::failure(result.err().unwrap_or(ENXIO) as i32);
            ptr::null_mut()
        }
    }
}

/// # Safety
/// name must be readable through the trailing NUL.
#[no_mangle]
pub unsafe extern "C" fn if_nametoindex(name: *const c_char) -> c_uint {
    if name.is_null() {
        super::failure(super::EFAULT);
        return 0;
    }
    let name = unsafe { CStr::from_ptr(name) }.to_bytes();
    match network_interface() {
        Ok(Some(info)) if info.name() == name => info.index(),
        result => {
            super::failure(result.err().unwrap_or(ENXIO) as i32);
            0
        }
    }
}

unsafe fn write_name(name: &[u8], output: *mut c_char) {
    unsafe {
        ptr::copy_nonoverlapping(name.as_ptr(), output.cast(), name.len());
        output.add(name.len()).write(0);
    }
}
