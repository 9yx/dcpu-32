//! Shared buffer and result handling for C account database lookups.
use core::{ffi::{c_char, c_int, CStr}, mem::MaybeUninit, ptr, slice};

use crate::{accounts::{Cursor, Key}, allocator::release, EINVAL, ENOMEM, ERANGE};

pub(super) unsafe fn name_key<'a>(name: *const c_char) -> Result<Key<'a>, u32> {
    if name.is_null() {
        return Err(EINVAL);
    }
    Ok(Key::Login(unsafe { CStr::from_ptr(name) }.to_bytes()))
}

pub(super) unsafe fn output<'a>(buffer: *mut c_char, size: usize) -> Result<&'a mut [MaybeUninit<u8>], u32> {
    if size == 0 {
        return Ok(&mut []);
    }
    if buffer.is_null() || size > isize::MAX as usize {
        return Err(EINVAL);
    }
    Ok(unsafe { slice::from_raw_parts_mut(buffer.cast(), size) })
}

pub(super) unsafe fn lookup_r<T>(
    record: *mut T, result: *mut *mut T, lookup: impl FnOnce() -> Result<Option<T>, u32>,
) -> c_int {
    if result.is_null() {
        return EINVAL as c_int;
    }
    unsafe { result.write(ptr::null_mut()) };
    if record.is_null() {
        return EINVAL as c_int;
    }
    match lookup() {
        Ok(Some(entry)) => {
            unsafe {
                record.write(entry);
                result.write(record);
            }
            0
        }
        Ok(None) => 0,
        Err(error) => error as c_int,
    }
}

pub(super) unsafe fn lookup_owned<T>(
    key: Result<Key<'_>, u32>,
    record: *mut MaybeUninit<T>, previous: *mut *mut u8,
    mut lookup: impl FnMut(Key<'_>, *mut c_char, usize) -> Result<Option<T>, u32>,
) -> *mut T {
    let key = match key {
        Ok(key) => key,
        Err(error) => {
            super::failure(error as c_int);
            return ptr::null_mut();
        }
    };
    unsafe { read_owned(record, previous, |buffer, size| lookup(key, buffer, size)) }
}

pub(super) unsafe fn next_owned<T>(
    cursor: &mut Cursor, record: *mut MaybeUninit<T>, previous: *mut *mut u8,
    mut scan: impl FnMut(i32, i64, *mut c_char, usize) -> Result<Option<(T, i64)>, u32>,
) -> *mut T {
    if cursor.at_end() {
        return ptr::null_mut();
    }
    unsafe {
        read_owned(record, previous, |buffer, size| cursor.next(|fd, offset| {
            scan(fd, offset, buffer, size)
        }))
    }
}

unsafe fn read_owned<T>(
    record: *mut MaybeUninit<T>, previous: *mut *mut u8,
    mut lookup: impl FnMut(*mut c_char, usize) -> Result<Option<T>, u32>,
) -> *mut T {
    // A lookup name can point into the previous result. Keep it alive until
    // the replacement record and all of its pointers are ready.
    let mut buffer = ptr::null_mut();
    let mut needed = 128;
    let found = loop {
        let (grown, size) = match unsafe { super::allocation::grow_buffer(buffer, needed) } {
            Ok(value) => value,
            Err(error) => break Err(error),
        };
        buffer = grown;
        match lookup(buffer.cast(), size) {
            Err(ERANGE) if size < isize::MAX as usize => needed = size + 1,
            Err(ERANGE) => break Err(ENOMEM),
            result => break result,
        }
    };
    if let Ok(Some(entry)) = found {
        unsafe {
            release(previous.read());
            previous.write(buffer);
            record.write(MaybeUninit::new(entry));
        }
        return record.cast();
    }
    unsafe { release(buffer) };
    if let Err(error) = found {
        super::failure(error as c_int);
    }
    ptr::null_mut()
}
