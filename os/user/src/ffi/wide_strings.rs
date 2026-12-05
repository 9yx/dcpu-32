//! Element-based wide string and memory operations for the C ABI.

use core::{cmp::Ordering, ffi::c_int, mem::size_of, ptr};

use super::{
    locale::Locale,
    malloc,
    multibyte::Wchar,
    wctype::{lower_in, width},
};
use crate::ENOMEM;

#[no_mangle]
pub unsafe extern "C" fn wcsnlen(string: *const Wchar, limit: usize) -> usize {
    for index in 0..limit {
        if unsafe { string.add(index).read() } == 0 {
            return index;
        }
    }
    limit
}

#[no_mangle]
pub unsafe extern "C" fn wcslen(string: *const Wchar) -> usize {
    unsafe { wcsnlen(string, usize::MAX) }
}

#[no_mangle]
pub unsafe extern "C" fn wmemcpy(dst: *mut Wchar, src: *const Wchar, count: usize) -> *mut Wchar {
    if count != 0 {
        unsafe { ptr::copy_nonoverlapping(src, dst, count) };
    }
    dst
}

#[no_mangle]
pub unsafe extern "C" fn wmemmove(dst: *mut Wchar, src: *const Wchar, count: usize) -> *mut Wchar {
    if count != 0 {
        unsafe { ptr::copy(src, dst, count) };
    }
    dst
}

#[no_mangle]
pub unsafe extern "C" fn wmemset(dst: *mut Wchar, value: Wchar, count: usize) -> *mut Wchar {
    for index in 0..count {
        unsafe { dst.add(index).write(value) };
    }
    dst
}

#[no_mangle]
pub unsafe extern "C" fn wcpcpy(dst: *mut Wchar, src: *const Wchar) -> *mut Wchar {
    unsafe {
        let len = wcslen(src);
        wmemcpy(dst, src, len + 1);
        dst.add(len)
    }
}

#[no_mangle]
pub unsafe extern "C" fn wcscpy(dst: *mut Wchar, src: *const Wchar) -> *mut Wchar {
    unsafe { wcpcpy(dst, src) };
    dst
}

#[no_mangle]
pub unsafe extern "C" fn wcpncpy(dst: *mut Wchar, src: *const Wchar, count: usize) -> *mut Wchar {
    if count == 0 {
        return dst;
    }
    unsafe {
        let len = wcsnlen(src, count);
        wmemcpy(dst, src, len);
        let end = dst.add(len);
        end.write_bytes(0, count - len);
        end
    }
}

#[no_mangle]
pub unsafe extern "C" fn wcsncpy(dst: *mut Wchar, src: *const Wchar, count: usize) -> *mut Wchar {
    unsafe { wcpncpy(dst, src, count) };
    dst
}

#[no_mangle]
pub unsafe extern "C" fn wcscat(dst: *mut Wchar, src: *const Wchar) -> *mut Wchar {
    unsafe { wcpcpy(dst.add(wcslen(dst)), src) };
    dst
}

#[no_mangle]
pub unsafe extern "C" fn wcsncat(dst: *mut Wchar, src: *const Wchar, count: usize) -> *mut Wchar {
    unsafe {
        let end = dst.add(wcslen(dst));
        let len = wcsnlen(src, count);
        wmemcpy(end, src, len);
        end.add(len).write(0);
    }
    dst
}

#[no_mangle]
pub unsafe extern "C" fn wcslcpy(dst: *mut Wchar, src: *const Wchar, capacity: usize) -> usize {
    let len = unsafe { wcslen(src) };
    if capacity != 0 {
        let count = len.min(capacity - 1);
        unsafe {
            wmemcpy(dst, src, count);
            dst.add(count).write(0);
        }
    }
    len
}

#[no_mangle]
pub unsafe extern "C" fn wcslcat(dst: *mut Wchar, src: *const Wchar, capacity: usize) -> usize {
    let used = unsafe { wcsnlen(dst, capacity) };
    let added = if used == capacity {
        unsafe { wcslen(src) }
    } else {
        unsafe { wcslcpy(dst.add(used), src, capacity - used) }
    };
    used + added
}

#[no_mangle]
pub unsafe extern "C" fn wcsdup(src: *const Wchar) -> *mut Wchar {
    let count = unsafe { wcslen(src) } + 1;
    let Some(bytes) = count.checked_mul(size_of::<Wchar>()) else {
        super::failure(ENOMEM as c_int);
        return ptr::null_mut();
    };
    let dst = malloc(bytes).cast::<Wchar>();
    if !dst.is_null() {
        unsafe { wmemcpy(dst, src, count) };
    }
    dst
}

unsafe fn compare(
    left: *const Wchar, right: *const Wchar, limit: usize, string: bool,
    map: impl Fn(Wchar) -> Wchar,
) -> c_int {
    for index in 0..limit {
        let left = map(unsafe { left.add(index).read() });
        let right = map(unsafe { right.add(index).read() });
        match left.cmp(&right) {
            Ordering::Less => return -1,
            Ordering::Greater => return 1,
            Ordering::Equal if string && left == 0 => break,
            Ordering::Equal => {}
        }
    }
    0
}

#[no_mangle]
pub unsafe extern "C" fn wmemcmp(left: *const Wchar, right: *const Wchar, count: usize) -> c_int {
    unsafe { compare(left, right, count, false, |wc| wc) }
}

#[no_mangle]
pub unsafe extern "C" fn wcsncmp(left: *const Wchar, right: *const Wchar, limit: usize) -> c_int {
    unsafe { compare(left, right, limit, true, |wc| wc) }
}

#[no_mangle]
pub unsafe extern "C" fn wcscmp(left: *const Wchar, right: *const Wchar) -> c_int {
    unsafe { wcsncmp(left, right, usize::MAX) }
}

#[no_mangle]
pub unsafe extern "C" fn wcsncasecmp(left: *const Wchar, right: *const Wchar, limit: usize) -> c_int {
    let utf8 = super::locale::uses_utf8();
    unsafe { compare(left, right, limit, true, |wc| lower_in(wc as u32, utf8) as Wchar) }
}

#[no_mangle]
pub unsafe extern "C" fn wcscasecmp(left: *const Wchar, right: *const Wchar) -> c_int {
    unsafe { wcsncasecmp(left, right, usize::MAX) }
}

#[no_mangle]
pub unsafe extern "C" fn wcscasecmp_l(left: *const Wchar, right: *const Wchar, locale: *mut Locale) -> c_int {
    unsafe { wcsncasecmp_l(left, right, usize::MAX, locale) }
}

#[no_mangle]
pub unsafe extern "C" fn wcsncasecmp_l(
    left: *const Wchar, right: *const Wchar, limit: usize, locale: *mut Locale,
) -> c_int {
    let utf8 = unsafe { super::locale::locale_uses_utf8(locale) };
    unsafe { compare(left, right, limit, true, |wc| lower_in(wc as u32, utf8) as Wchar) }
}

#[no_mangle]
pub unsafe extern "C" fn wcscoll(left: *const Wchar, right: *const Wchar) -> c_int {
    unsafe { wcscmp(left, right) }
}

#[no_mangle]
pub unsafe extern "C" fn wcscoll_l(left: *const Wchar, right: *const Wchar, _locale: *mut Locale) -> c_int {
    unsafe { wcscoll(left, right) }
}

#[no_mangle]
pub unsafe extern "C" fn wcsxfrm(dst: *mut Wchar, src: *const Wchar, count: usize) -> usize {
    let len = unsafe { wcslen(src) };
    if len < count {
        unsafe { wmemcpy(dst, src, len + 1) };
    }
    len
}

#[no_mangle]
pub unsafe extern "C" fn wcsxfrm_l(
    dst: *mut Wchar, src: *const Wchar, count: usize, _locale: *mut Locale,
) -> usize {
    unsafe { wcsxfrm(dst, src, count) }
}

#[no_mangle]
pub unsafe extern "C" fn wmemchr(data: *const Wchar, value: Wchar, count: usize) -> *mut Wchar {
    for index in 0..count {
        let address = unsafe { data.add(index) };
        if unsafe { address.read() } == value {
            return address.cast_mut();
        }
    }
    ptr::null_mut()
}

#[no_mangle]
pub unsafe extern "C" fn wcschr(mut string: *const Wchar, value: Wchar) -> *mut Wchar {
    loop {
        let wc = unsafe { string.read() };
        if wc == value {
            return string.cast_mut();
        }
        if wc == 0 {
            return ptr::null_mut();
        }
        string = unsafe { string.add(1) };
    }
}

#[no_mangle]
pub unsafe extern "C" fn wcsrchr(mut string: *const Wchar, value: Wchar) -> *mut Wchar {
    let mut found = ptr::null_mut();
    loop {
        let wc = unsafe { string.read() };
        if wc == value {
            found = string.cast_mut();
        }
        if wc == 0 {
            return found;
        }
        string = unsafe { string.add(1) };
    }
}

unsafe fn span(string: *const Wchar, set: *const Wchar, accept: bool) -> usize {
    let mut len = 0;
    loop {
        let wc = unsafe { string.add(len).read() };
        if wc == 0 {
            return len;
        }
        let in_set = !unsafe { wcschr(set, wc) }.is_null();
        if in_set != accept {
            return len;
        }
        len += 1;
    }
}

#[no_mangle]
pub unsafe extern "C" fn wcsspn(string: *const Wchar, set: *const Wchar) -> usize {
    unsafe { span(string, set, true) }
}

#[no_mangle]
pub unsafe extern "C" fn wcscspn(string: *const Wchar, set: *const Wchar) -> usize {
    unsafe { span(string, set, false) }
}

#[no_mangle]
pub unsafe extern "C" fn wcspbrk(string: *const Wchar, set: *const Wchar) -> *mut Wchar {
    let end = unsafe { string.add(wcscspn(string, set)) };
    if unsafe { end.read() } == 0 {
        ptr::null_mut()
    } else {
        end.cast_mut()
    }
}

#[no_mangle]
pub unsafe extern "C" fn wcsstr(mut haystack: *const Wchar, needle: *const Wchar) -> *mut Wchar {
    let len = unsafe { wcslen(needle) };
    if len == 0 {
        return haystack.cast_mut();
    }
    while unsafe { haystack.read() } != 0 {
        if unsafe { wcsncmp(haystack, needle, len) } == 0 {
            return haystack.cast_mut();
        }
        haystack = unsafe { haystack.add(1) };
    }
    ptr::null_mut()
}

#[no_mangle]
pub unsafe extern "C" fn wcstok(
    string: *mut Wchar, delimiters: *const Wchar, saved: *mut *mut Wchar,
) -> *mut Wchar {
    let cursor = if string.is_null() { unsafe { saved.read() } } else { string };
    if cursor.is_null() {
        return ptr::null_mut();
    }
    unsafe {
        let start = cursor.add(wcsspn(cursor, delimiters));
        if start.read() == 0 {
            saved.write(ptr::null_mut());
            return ptr::null_mut();
        }
        let end = start.add(wcscspn(start, delimiters));
        if end.read() == 0 {
            saved.write(ptr::null_mut());
        } else {
            end.write(0);
            saved.write(end.add(1));
        }
        start
    }
}

#[no_mangle]
pub extern "C" fn wcwidth(wc: Wchar) -> c_int {
    width(wc as u32, wc as u32 >= 128 && super::locale::uses_utf8())
}

#[no_mangle]
pub unsafe extern "C" fn wcswidth(string: *const Wchar, limit: usize) -> c_int {
    let utf8 = super::locale::uses_utf8();
    let mut columns: c_int = 0;
    for index in 0..limit {
        let wc = unsafe { string.add(index).read() };
        if wc == 0 {
            break;
        }
        let count = width(wc as u32, utf8);
        if count < 0 {
            return -1;
        }
        let Some(total) = columns.checked_add(count) else {
            super::failure(crate::EOVERFLOW as c_int);
            return -1;
        };
        columns = total;
    }
    columns
}
