//! C enumeration of individual records in the guest hosts database.
use core::{ffi::{c_char, c_int}, mem::size_of, net::IpAddr, ptr, slice};
use super::{inet::{AF_INET, AF_INET6}, netdb::{pack, Database}};
use crate::{hosts, ERANGE};

#[repr(C)]
pub struct Hostent {
    h_name: *mut c_char,
    h_aliases: *mut *mut c_char,
    h_addrtype: c_int,
    h_length: c_int,
    h_addr_list: *mut *mut c_char,
}

static mut DATABASE: Database<Hostent> = Database::new(b"/etc/hosts");

unsafe fn parse(storage: *mut c_char, used: usize, capacity: usize) -> Result<Option<Hostent>, u32> {
    let base = storage.cast::<u8>();
    let line = unsafe { slice::from_raw_parts(base, used) };
    let end = line.iter().position(|&b| b == b'#').unwrap_or(used);
    let Some((ip, name, _)) = hosts::record(&line[..end]) else { return Ok(None); };
    let name_offset = name.as_ptr() as usize - base as usize;
    let aliases_start = name_offset + name.len();
    let (family, length) = if ip.is_ipv4() { (AF_INET, 4) } else { (AF_INET6, 16) };

    // The aligned tail holds two address pointers followed by the network bytes.
    // pack uses the remaining prefix for names and the alias pointer vector.
    let width = size_of::<*mut c_char>();
    let tail = (capacity & !(width - 1)).checked_sub(2 * width + (length as usize).next_multiple_of(width)).ok_or(ERANGE)?;
    let aliases = unsafe { pack(base, used, tail, end, aliases_start) }?;
    unsafe {
        let list = base.add(tail).cast::<*mut c_char>();
        let bytes = list.add(2).cast::<u8>();
        match ip {
            IpAddr::V4(v4) => bytes.cast::<[u8; 4]>().write(v4.octets()),
            IpAddr::V6(v6) => bytes.cast::<[u8; 16]>().write(v6.octets()),
        }
        list.write(bytes.cast());
        list.add(1).write(ptr::null_mut());
        Ok(Some(Hostent { h_name: storage.add(name_offset), h_aliases: aliases,
            h_addrtype: family, h_length: length as c_int, h_addr_list: list }))
    }
}

/// # Safety
/// Serialize calls to the non-reentrant hosts enumeration functions.
#[no_mangle]
pub unsafe extern "C" fn gethostent() -> *mut Hostent {
    unsafe { (&mut *(&raw mut DATABASE)).read(false, |storage, used, size| parse(storage, used, size)) }
}

#[no_mangle]
pub unsafe extern "C" fn sethostent(stayopen: c_int) {
    unsafe { (&mut *(&raw mut DATABASE)).reset(stayopen) };
}

#[no_mangle]
pub unsafe extern "C" fn endhostent() { unsafe { (&mut *(&raw mut DATABASE)).end() }; }
