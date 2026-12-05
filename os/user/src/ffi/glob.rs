//! ILP32 glob result ownership and libc flags.

use core::{
    alloc::Layout,
    ffi::{c_char, c_int, CStr},
    ptr, slice,
};

use crate::{
    allocator::{allocate, release, ALIGN},
    locale_data::collation::CollationRecord,
    glob::{self as expansion, Error, GLOB_ERR, GLOB_MARK, GLOB_NOESCAPE},
    EINVAL,
};

use super::{allocation::grow_buffer, failure};

const GLOB_NOSORT: c_int = 4;
const GLOB_DOOFFS: c_int = 8;
const GLOB_NOCHECK: c_int = 16;
const GLOB_APPEND: c_int = 32;
const GLOB_NOSPACE: c_int = 1;
const GLOB_ABORTED: c_int = 2;
const GLOB_NOMATCH: c_int = 3;
const FLAGS: c_int = GLOB_APPEND | GLOB_DOOFFS | GLOB_ERR | GLOB_MARK | GLOB_NOCHECK
    | GLOB_NOESCAPE | GLOB_NOSORT;

type Callback = unsafe extern "C" fn(*const c_char, c_int) -> c_int;

#[repr(C)]
pub struct GlobResult {
    gl_pathc: usize,
    gl_pathv: *mut *mut c_char,
    gl_offs: usize,
}

struct Paths<'a> {
    result: &'a mut GlobResult,
    capacity: usize,
}

impl Paths<'_> {
    fn push(&mut self, path: &[u8], mark: bool) -> Result<(), Error> {
        let result = &mut *self.result;
        let index = result.gl_offs.checked_add(result.gl_pathc).ok_or(Error::NoSpace)?;
        let needed = index.checked_add(2)
            .and_then(|len| Layout::array::<*mut c_char>(len).ok())
            .ok_or(Error::NoSpace)?
            .size();
        if needed > self.capacity {
            let first = result.gl_pathv.is_null();
            let (memory, capacity) = unsafe { grow_buffer(result.gl_pathv.cast(), needed) }
                .map_err(|_| Error::NoSpace)?;
            result.gl_pathv = memory.cast();
            self.capacity = capacity;
            if first {
                for slot in 0..=index {
                    unsafe { result.gl_pathv.add(slot).write(ptr::null_mut()) };
                }
            }
        }

        let bytes = path.len().checked_add(1 + usize::from(mark)).ok_or(Error::NoSpace)?;
        let string = allocate(bytes, ALIGN);
        if string.is_null() {
            return Err(Error::NoSpace);
        }
        unsafe {
            string.copy_from_nonoverlapping(path.as_ptr(), path.len());
            if mark {
                string.add(path.len()).write(b'/');
            }
            string.add(bytes - 1).write(0);
            result.gl_pathv.add(index).write(string.cast());
            result.gl_pathv.add(index + 1).write(ptr::null_mut());
        }
        result.gl_pathc += 1;
        Ok(())
    }

    fn sort_new(&mut self, previous: usize, collation: Option<CollationRecord<'_>>) {
        let count = self.result.gl_pathc - previous;
        if count > 1 {
            let first = self.result.gl_offs + previous;
            let paths = unsafe { slice::from_raw_parts_mut(self.result.gl_pathv.add(first), count) };
            paths.sort_unstable_by(|&left, &right| unsafe {
                let left = CStr::from_ptr(left).to_bytes();
                let right = CStr::from_ptr(right).to_bytes();
                collation.map_or_else(|| left.cmp(right), |record| record.compare_bytes(left, right))
            });
        }
    }
}

/// # Safety
/// The pattern must be a readable C string and result must be writable. With
/// GLOB_DOOFFS initialize gl_offs. With GLOB_APPEND pass the previous result
/// using the same GLOB_DOOFFS setting. The callback may only borrow its path.
#[no_mangle]
pub unsafe extern "C" fn glob(
    pattern: *const c_char, flags: c_int, callback: Option<Callback>, result: *mut GlobResult,
) -> c_int {
    if result.is_null() {
        failure(EINVAL as c_int);
        return GLOB_ABORTED;
    }
    if flags & GLOB_APPEND == 0 {
        let offs = if flags & GLOB_DOOFFS != 0 {
            unsafe { ptr::addr_of!((*result).gl_offs).read() }
        } else {
            0
        };
        unsafe { result.write(GlobResult { gl_pathc: 0, gl_pathv: ptr::null_mut(), gl_offs: offs }) };
    }
    if pattern.is_null() || flags & !FLAGS != 0 {
        failure(EINVAL as c_int);
        return GLOB_ABORTED;
    }
    let pattern = unsafe { CStr::from_ptr(pattern) }.to_bytes();
    let result = unsafe { &mut *result };
    let previous = result.gl_pathc;
    // Earlier calls may have reserved more than their initialized prefix.
    let capacity = if result.gl_pathv.is_null() {
        0
    } else {
        (result.gl_offs + previous + 1) * size_of::<*mut c_char>()
    };
    let mut paths = Paths { result, capacity };
    let collation = super::pattern::installed_collation();
    let status = expansion::expand(
        pattern,
        flags,
        collation,
        |path, errno| callback.is_some_and(|call| unsafe { call(path.as_ptr(), errno as c_int) != 0 }),
        |path, mark| paths.push(path, mark),
    );
    if flags & GLOB_NOSORT == 0 {
        paths.sort_new(previous, collation);
    }
    match status {
        Ok(()) if paths.result.gl_pathc != previous => 0,
        Ok(()) if flags & GLOB_NOCHECK != 0 => {
            paths.push(pattern, false).map_or(GLOB_NOSPACE, |()| 0)
        }
        Ok(()) => GLOB_NOMATCH,
        Err(Error::NoSpace) => GLOB_NOSPACE,
        Err(Error::Aborted) => GLOB_ABORTED,
    }
}

/// # Safety
/// Pass the result of a previous glob call, with all fields and pathname
/// entries restored to their original values.
#[no_mangle]
pub unsafe extern "C" fn globfree(result: *mut GlobResult) {
    let Some(result) = (unsafe { result.as_mut() }) else { return; };
    if !result.gl_pathv.is_null() {
        for index in 0..result.gl_pathc {
            unsafe { release(result.gl_pathv.add(result.gl_offs + index).read().cast()) };
        }
        unsafe { release(result.gl_pathv.cast()) };
    }
    result.gl_pathc = 0;
    result.gl_pathv = ptr::null_mut();
}
