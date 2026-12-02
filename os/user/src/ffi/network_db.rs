//! C database access to named IPv4 networks in the guest namespace.
use core::{ffi::{c_char, c_int, CStr}, ptr};
use super::{inet::AF_INET, netdb::{numbered, Database, Query}};
use crate::{networks, EINVAL};

#[repr(C)]
pub struct Netent {
    n_name: *mut c_char,
    n_aliases: *mut *mut c_char,
    n_addrtype: c_int,
    n_net: u32,
}

static mut DATABASE: Database<Netent> = Database::new(b"/etc/networks");

unsafe fn read(query: Query<'_, u32>) -> *mut Netent {
    unsafe { (&mut *(&raw mut DATABASE)).read(!matches!(query, Query::Next), |storage, used, size| {
        Ok(numbered(storage, used, size, &query, networks::parse)?
            .map(|(n_name, n_aliases, n_net)| Netent { n_name, n_aliases, n_addrtype: AF_INET, n_net }))
    }) }
}

#[no_mangle]
pub unsafe extern "C" fn getnetent() -> *mut Netent { unsafe { read(Query::Next) } }

#[no_mangle]
pub unsafe extern "C" fn getnetbyname(name: *const c_char) -> *mut Netent {
    if name.is_null() { super::failure(EINVAL as c_int); return ptr::null_mut(); }
    unsafe { read(Query::Name(CStr::from_ptr(name).to_bytes())) }
}

#[no_mangle]
pub unsafe extern "C" fn getnetbyaddr(number: u32, family: c_int) -> *mut Netent {
    if family != AF_INET { return ptr::null_mut(); }
    unsafe { read(Query::Number(number)) }
}

#[no_mangle]
pub unsafe extern "C" fn setnetent(stayopen: c_int) {
    unsafe { (&mut *(&raw mut DATABASE)).reset(stayopen) };
}

#[no_mangle]
pub unsafe extern "C" fn endnetent() { unsafe { (&mut *(&raw mut DATABASE)).end() }; }
