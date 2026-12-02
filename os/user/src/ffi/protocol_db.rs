//! Non-reentrant C protocol database over the guest file namespace.
use core::{ffi::{c_char, c_int, CStr}, mem::{size_of, MaybeUninit}, ptr, slice};

use crate::{accounts::Cursor, pread, protocols, EINVAL, EOVERFLOW, ERANGE};
use super::account;

#[repr(C)]
pub struct Protoent {
    p_name: *mut c_char,
    p_aliases: *mut *mut c_char,
    p_proto: c_int,
}

static mut CURSOR: Cursor = Cursor::new(b"/etc/protocols");
static mut STAY_OPEN: bool = false;
static mut RECORD: MaybeUninit<Protoent> = MaybeUninit::uninit();
static mut BUFFER: *mut u8 = ptr::null_mut();

enum Query<'a> { Next, Name(&'a [u8]), Number(c_int) }

// The text and the aligned, NULL-terminated alias vector share the owned buffer.
unsafe fn parse(storage: *mut c_char, used: usize, capacity: usize, query: &Query<'_>) -> Result<Option<Protoent>, u32> {
    let address = storage.cast::<u8>();
    let line = unsafe { slice::from_raw_parts_mut(address, used) };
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
    let width = size_of::<*mut c_char>();
    let vector = (used + 1).next_multiple_of(width);
    let count = protocols::words(entry.aliases).count();
    if vector > capacity || count + 1 > (capacity - vector) / width { return Err(ERANGE); }
    unsafe {
        let aliases = address.add(vector).cast::<*mut c_char>();
        for (index, alias) in protocols::words(entry.aliases).enumerate() {
            aliases.add(index).write(address.add(alias.as_ptr() as usize - base).cast());
        }
        aliases.add(count).write(ptr::null_mut());
        for b in &mut line[..end] {
            if b.is_ascii_whitespace() { *b = 0; }
        }
        address.add(end).write(0);
        Ok(Some(Protoent { p_name: address.add(offset).cast(), p_aliases: aliases, p_proto: proto }))
    }
}

unsafe fn scan(fd: i32, start: i64, storage: *mut c_char, size: usize, query: &Query<'_>)
    -> Result<Option<(Protoent, i64)>, u32>
{
    let mut pos = start;
    let mut used = 0;
    let mut block = [0; 512];
    loop {
        let count = pread(fd, &mut block, pos)?;
        for &b in &block[..count] {
            pos = pos.checked_add(1).ok_or(EOVERFLOW)?;
            if b != b'\n' {
                if used + 1 >= size { return Err(ERANGE); }
                unsafe { storage.add(used).write(b as c_char) };
                used += 1;
            } else {
                if let Some(record) = unsafe { parse(storage, used, size, query) }? {
                    return Ok(Some((record, pos - start)));
                }
                used = 0;
            }
        }
        if count == 0 {
            return Ok(unsafe { parse(storage, used, size, query) }?.map(|record| (record, pos - start)));
        }
    }
}

unsafe fn read(query: Query<'_>) -> *mut Protoent {
    let cursor = unsafe { &mut *(&raw mut CURSOR) };
    let lookup = !matches!(query, Query::Next);
    if lookup {
        if let Err(e) = cursor.rewind() {
            super::failure(e as c_int);
            return ptr::null_mut();
        }
    }
    let result = unsafe { account::next_owned(cursor, &raw mut RECORD, &raw mut BUFFER,
        |fd, pos, storage, size| scan(fd, pos, storage, size, &query)) };
    if lookup && !unsafe { STAY_OPEN } { let _ = cursor.end(); }
    result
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
    unsafe {
        STAY_OPEN = stayopen != 0;
        super::status_result((&mut *(&raw mut CURSOR)).rewind());
    }
}

/// # Safety
/// Serialize calls using the shared database state.
#[no_mangle]
pub unsafe extern "C" fn endprotoent() {
    unsafe {
        STAY_OPEN = false;
        super::status_result((&mut *(&raw mut CURSOR)).end());
    }
}
