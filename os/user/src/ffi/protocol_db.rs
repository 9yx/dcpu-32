//! Non-reentrant C protocol database over the guest file namespace.
use core::{ffi::{c_char, c_int, CStr}, ptr, slice};

use crate::{protocols, EINVAL};
use super::netdb::Database;

#[repr(C)]
pub struct Protoent {
    p_name: *mut c_char,
    p_aliases: *mut *mut c_char,
    p_proto: c_int,
}

static mut DATABASE: Database<Protoent> = Database::new(b"/etc/protocols");

enum Query<'a> { Next, Name(&'a [u8]), Number(c_int) }

// The text and the aligned, NULL-terminated alias vector share the owned buffer.
unsafe fn parse(storage: *mut c_char, used: usize, capacity: usize, query: &Query<'_>) -> Result<Option<Protoent>, u32> {
    let address = storage.cast::<u8>();
    let line = unsafe { slice::from_raw_parts(address, used) };
    let end = line.iter().position(|&b| b == b'#').unwrap_or(line.len());
    let Some(entry) = protocols::parse(&line[..end]) else { return Ok(None) };
    let base = address as usize;
    let offset = entry.name.as_ptr() as usize - base;
    let proto = entry.number;
    match query {
        Query::Number(n) if *n != proto => return Ok(None),
        Query::Name(q) if *q != entry.name && !protocols::words(entry.aliases).any(|a| a == *q) => return Ok(None),
        _ => {}
    }
    let alias_start = entry.aliases.as_ptr() as usize - base;
    let aliases = unsafe { super::netdb::pack(address, used, capacity, end, alias_start) }?;
    Ok(Some(Protoent { p_name: unsafe { address.add(offset).cast() }, p_aliases: aliases, p_proto: proto }))
}

unsafe fn read(query: Query<'_>) -> *mut Protoent {
    unsafe { (&mut *(&raw mut DATABASE)).read(!matches!(query, Query::Next),
        |storage, used, size| parse(storage, used, size, &query)) }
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
