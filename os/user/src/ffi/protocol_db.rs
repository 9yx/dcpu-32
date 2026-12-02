//! Non-reentrant C protocol database over the guest file namespace.
use core::{ffi::{c_char, c_int, CStr}, ptr};

use crate::{protocols, EINVAL};
use super::netdb::{numbered, Database, Query};

#[repr(C)]
pub struct Protoent {
    p_name: *mut c_char,
    p_aliases: *mut *mut c_char,
    p_proto: c_int,
}

static mut DATABASE: Database<Protoent> = Database::new(b"/etc/protocols");

unsafe fn read(query: Query<'_, c_int>) -> *mut Protoent {
    unsafe { (&mut *(&raw mut DATABASE)).read(!matches!(query, Query::Next),
        |storage, used, size| Ok(numbered(storage, used, size, &query, protocols::parse)?
            .map(|(p_name, p_aliases, p_proto)| Protoent { p_name, p_aliases, p_proto }))) }
}

/// # Safety
/// Serialize access to this family of non-reentrant database functions.
#[no_mangle]
pub unsafe extern "C" fn getprotoent() -> *mut Protoent { unsafe { read(Query::Next) } }

/// # Safety
/// name must be a C string. Serialize calls using the shared database state.
#[no_mangle]
pub unsafe extern "C" fn getprotobyname(name: *const c_char) -> *mut Protoent {
    if name.is_null() { super::failure(EINVAL as c_int); return ptr::null_mut(); }
    unsafe { read(Query::Name(CStr::from_ptr(name).to_bytes())) }
}

/// # Safety
/// Serialize calls using the shared database state.
#[no_mangle]
pub unsafe extern "C" fn getprotobynumber(number: c_int) -> *mut Protoent {
    unsafe { read(Query::Number(number)) }
}

/// # Safety
/// Serialize calls using the shared database state.
#[no_mangle]
pub unsafe extern "C" fn setprotoent(stayopen: c_int) {
    unsafe { (&mut *(&raw mut DATABASE)).reset(stayopen) };
}

/// # Safety
/// Serialize calls using the shared database state.
#[no_mangle]
pub unsafe extern "C" fn endprotoent() {
    unsafe { (&mut *(&raw mut DATABASE)).end() };
}
