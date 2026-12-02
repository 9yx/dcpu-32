//! Non-reentrant C service database over the guest file namespace.
use core::{ffi::{c_char, c_int, CStr}, ptr, slice};
use crate::{protocols::words, services, EINVAL};
use super::netdb::Database;

#[repr(C)]
pub struct Servent {
    s_name: *mut c_char,
    s_aliases: *mut *mut c_char,
    s_port: c_int,
    s_proto: *mut c_char,
}

static mut DATABASE: Database<Servent> = Database::new(b"/etc/services");

enum Query<'a> { Next, Name(&'a [u8]), Port(c_int) }

unsafe fn read(query: Query<'_>, proto: *const c_char) -> *mut Servent {
    let protocol = if proto.is_null() { None } else { Some(unsafe { CStr::from_ptr(proto) }.to_bytes()) };
    let database = unsafe { &mut *(&raw mut DATABASE) };
    unsafe { database.read(!matches!(query, Query::Next), |storage, used, size| {
        let address = storage.cast::<u8>();
        let line = slice::from_raw_parts(address, used);
        let end = line.iter().position(|&b| b == b'#').unwrap_or(used);
        let Some(entry) = services::parse(&line[..end]) else { return Ok(None); };
        let port = i32::from(entry.port.to_be());
        if protocol.is_some_and(|p| p != entry.protocol) { return Ok(None); }
        match query {
            Query::Port(n) if port != n => return Ok(None),
            Query::Name(q) if entry.name != q && !words(entry.aliases).any(|a| a == q) => return Ok(None),
            _ => {}
        }
        let offset = |field: &[u8]| field.as_ptr() as usize - address as usize;
        let name = address.add(offset(entry.name)).cast();
        let proto = address.add(offset(entry.protocol)).cast();
        let aliases = super::netdb::pack(address, used, size, end, offset(entry.aliases))?;
        Ok(Some(Servent { s_name: name, s_aliases: aliases, s_port: port, s_proto: proto }))
    }) }
}

#[no_mangle]
pub unsafe extern "C" fn getservent() -> *mut Servent { unsafe { read(Query::Next, ptr::null()) } }

#[no_mangle]
pub unsafe extern "C" fn getservbyname(name: *const c_char, proto: *const c_char) -> *mut Servent {
    if name.is_null() { super::failure(EINVAL as c_int); return ptr::null_mut(); }
    unsafe { read(Query::Name(CStr::from_ptr(name).to_bytes()), proto) }
}

#[no_mangle]
pub unsafe extern "C" fn getservbyport(port: c_int, proto: *const c_char) -> *mut Servent {
    unsafe { read(Query::Port(port), proto) }
}

#[no_mangle]
pub unsafe extern "C" fn setservent(stayopen: c_int) {
    unsafe { (&mut *(&raw mut DATABASE)).reset(stayopen) };
}

#[no_mangle]
pub unsafe extern "C" fn endservent() { unsafe { (&mut *(&raw mut DATABASE)).end() }; }
