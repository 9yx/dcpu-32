//! Byte-oriented C string functions and C-locale comparisons.
use core::{
    ffi::{c_char, c_int, c_long, c_longlong, c_void},
    ptr, slice,
    sync::atomic::{AtomicPtr, Ordering::Relaxed},
};

use super::locale::Locale;

mod errors;
pub use errors::{perror, psiginfo, psignal, strerror, strerror_l, strerror_r, strsignal};

unsafe fn length(string: *const u8, limit: usize) -> usize {
    let mut count = 0;
    while count < limit && unsafe { string.add(count).read() } != 0 {
        count += 1;
    }
    count
}

unsafe fn compare(
    left: *const c_char, right: *const c_char, limit: usize, fold: impl Fn(u8) -> u8,
) -> c_int {
    for offset in 0..limit {
        let a = fold(unsafe { left.cast::<u8>().add(offset).read() });
        let b = fold(unsafe { right.cast::<u8>().add(offset).read() });
        if a != b || a == 0 {
            return c_int::from(a) - c_int::from(b);
        }
    }
    0
}

#[no_mangle]
pub unsafe extern "C" fn strlen(string: *const c_char) -> usize {
    unsafe { length(string.cast(), usize::MAX) }
}

#[no_mangle]
pub unsafe extern "C" fn strnlen(string: *const c_char, limit: usize) -> usize {
    unsafe { length(string.cast(), limit) }
}

#[no_mangle]
pub unsafe extern "C" fn strcmp(left: *const c_char, right: *const c_char) -> c_int {
    unsafe { compare(left, right, usize::MAX, |byte| byte) }
}

#[no_mangle]
pub unsafe extern "C" fn strncmp(left: *const c_char, right: *const c_char, limit: usize) -> c_int {
    unsafe { compare(left, right, limit, |byte| byte) }
}

#[no_mangle]
pub unsafe extern "C" fn strcasecmp(left: *const c_char, right: *const c_char) -> c_int {
    unsafe { compare(left, right, usize::MAX, |byte| byte.to_ascii_lowercase()) }
}

#[no_mangle]
pub unsafe extern "C" fn strncasecmp(left: *const c_char, right: *const c_char, limit: usize) -> c_int {
    unsafe { compare(left, right, limit, |byte| byte.to_ascii_lowercase()) }
}

/// # Safety
/// Both strings must be readable through their terminating NUL.
#[no_mangle]
pub unsafe extern "C" fn strcasecmp_l(
    left: *const c_char, right: *const c_char, _locale: *mut Locale,
) -> c_int {
    unsafe { strcasecmp(left, right) }
}

/// # Safety
/// Both strings must be readable through the lesser of the limit and NUL.
#[no_mangle]
pub unsafe extern "C" fn strncasecmp_l(
    left: *const c_char, right: *const c_char, limit: usize, _locale: *mut Locale,
) -> c_int {
    unsafe { strncasecmp(left, right, limit) }
}

#[no_mangle]
pub extern "C" fn ffs(value: c_int) -> c_int {
    if value == 0 { 0 } else { value.trailing_zeros() as c_int + 1 }
}

#[no_mangle]
pub extern "C" fn ffsl(value: c_long) -> c_int {
    ffs(value)
}

#[no_mangle]
pub extern "C" fn ffsll(value: c_longlong) -> c_int {
    if value == 0 { 0 } else { value.trailing_zeros() as c_int + 1 }
}

/// # Safety
/// For a count of at least two, the complete byte pairs must be readable in
/// the source and writable in the destination. The ranges must not overlap.
#[no_mangle]
pub unsafe extern "C" fn swab(src: *const c_void, dst: *mut c_void, count: isize) {
    if count < 2 {
        return;
    }
    let src = src.cast::<u8>();
    let dst = dst.cast::<u8>();
    let count = (count as usize) & !1;
    for offset in (0..count).step_by(2) {
        unsafe {
            dst.add(offset).write(src.add(offset + 1).read());
            dst.add(offset + 1).write(src.add(offset).read());
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn strcoll(left: *const c_char, right: *const c_char) -> c_int {
    unsafe { strcmp(left, right) }
}

#[no_mangle]
pub unsafe extern "C" fn strxfrm(dst: *mut c_char, src: *const c_char, capacity: usize) -> usize {
    let len = unsafe { strlen(src) };
    if len < capacity {
        unsafe { ptr::copy_nonoverlapping(src, dst, len + 1) };
    }
    len
}

/// # Safety
/// Both strings must be readable through their terminating NUL.
#[no_mangle]
pub unsafe extern "C" fn strcoll_l(
    left: *const c_char, right: *const c_char, _locale: *mut Locale,
) -> c_int {
    unsafe { strcoll(left, right) }
}

/// # Safety
/// Source must be readable through NUL. For nonzero capacity, destination
/// must be writable for that size and separate from the source.
#[no_mangle]
pub unsafe extern "C" fn strxfrm_l(
    dst: *mut c_char, src: *const c_char, capacity: usize, _locale: *mut Locale,
) -> usize {
    unsafe { strxfrm(dst, src, capacity) }
}

#[no_mangle]
pub unsafe extern "C" fn stpcpy(dst: *mut c_char, src: *const c_char) -> *mut c_char {
    unsafe { copy_string(dst, src) }
}

unsafe fn copy_string(dst: *mut c_char, src: *const c_char) -> *mut c_char {
    let len = unsafe { strlen(src) };
    unsafe {
        ptr::copy_nonoverlapping(src, dst, len + 1);
        dst.add(len)
    }
}

#[no_mangle]
pub unsafe extern "C" fn strcpy(dst: *mut c_char, src: *const c_char) -> *mut c_char {
    unsafe { copy_string(dst, src) };
    dst
}

#[no_mangle]
pub unsafe extern "C" fn stpncpy(dst: *mut c_char, src: *const c_char, count: usize) -> *mut c_char {
    unsafe { copy_padded(dst, src, count) }
}

unsafe fn copy_padded(dst: *mut c_char, src: *const c_char, count: usize) -> *mut c_char {
    if count == 0 {
        return dst;
    }
    let len = unsafe { strnlen(src, count) };
    unsafe {
        ptr::copy_nonoverlapping(src, dst, len);
        let end = dst.add(len);
        end.write_bytes(0, count - len);
        end
    }
}

#[no_mangle]
pub unsafe extern "C" fn strncpy(dst: *mut c_char, src: *const c_char, count: usize) -> *mut c_char {
    unsafe { copy_padded(dst, src, count) };
    dst
}

#[no_mangle]
pub unsafe extern "C" fn strcat(dst: *mut c_char, src: *const c_char) -> *mut c_char {
    unsafe { copy_string(dst.add(strlen(dst)), src) };
    dst
}

#[no_mangle]
pub unsafe extern "C" fn strncat(dst: *mut c_char, src: *const c_char, limit: usize) -> *mut c_char {
    unsafe {
        let end = dst.add(strlen(dst));
        let len = strnlen(src, limit);
        if len != 0 {
            ptr::copy_nonoverlapping(src, end, len);
        }
        end.add(len).write(0);
    }
    dst
}

#[no_mangle]
pub unsafe extern "C" fn strlcpy(dst: *mut c_char, src: *const c_char, capacity: usize) -> usize {
    let len = unsafe { strlen(src) };
    if capacity != 0 {
        let count = len.min(capacity - 1);
        unsafe {
            ptr::copy_nonoverlapping(src, dst, count);
            dst.add(count).write(0);
        }
    }
    len
}

#[no_mangle]
pub unsafe extern "C" fn strlcat(dst: *mut c_char, src: *const c_char, capacity: usize) -> usize {
    let used = unsafe { strnlen(dst, capacity) };
    let available = capacity - used;
    let added = if available == 0 {
        unsafe { strlen(src) }
    } else {
        unsafe { strlcpy(dst.add(used), src, available) }
    };
    used + added
}

#[no_mangle]
pub unsafe extern "C" fn memchr(data: *const c_void, byte: c_int, len: usize) -> *mut c_void {
    let data = data.cast::<u8>();
    for index in 0..len {
        let address = unsafe { data.add(index) };
        if unsafe { address.read() } == byte as u8 {
            return address.cast_mut().cast();
        }
    }
    ptr::null_mut()
}

#[no_mangle]
pub unsafe extern "C" fn memccpy(
    dst: *mut c_void, src: *const c_void, byte: c_int, len: usize,
) -> *mut c_void {
    let dst = dst.cast::<u8>();
    let src = src.cast::<u8>();
    for index in 0..len {
        let copied = unsafe { src.add(index).read() };
        unsafe { dst.add(index).write(copied) };
        if copied == byte as u8 {
            return unsafe { dst.add(index + 1) }.cast();
        }
    }
    ptr::null_mut()
}

#[no_mangle]
pub unsafe extern "C" fn memmem(
    haystack: *const c_void, len: usize, needle: *const c_void, needle_len: usize,
) -> *mut c_void {
    if needle_len == 0 {
        return haystack.cast_mut();
    }
    if needle_len > len {
        return ptr::null_mut();
    }
    let haystack = unsafe { slice::from_raw_parts(haystack.cast::<u8>(), len) };
    let needle = unsafe { slice::from_raw_parts(needle.cast::<u8>(), needle_len) };
    haystack.windows(needle_len).find(|window| *window == needle)
        .map_or(ptr::null_mut(), |window| window.as_ptr().cast_mut().cast())
}

#[no_mangle]
pub unsafe extern "C" fn strstr(haystack: *const c_char, needle: *const c_char) -> *mut c_char {
    let needle_len = unsafe { strlen(needle) };
    if needle_len == 0 {
        return haystack.cast_mut();
    }
    unsafe { memmem(haystack.cast(), strlen(haystack), needle.cast(), needle_len) }.cast()
}

#[no_mangle]
pub unsafe extern "C" fn strchr(string: *const c_char, byte: c_int) -> *mut c_char {
    let mut cursor = string.cast::<u8>();
    loop {
        let value = unsafe { cursor.read() };
        if value == byte as u8 {
            return cursor.cast_mut().cast();
        }
        if value == 0 {
            return ptr::null_mut();
        }
        cursor = unsafe { cursor.add(1) };
    }
}

#[no_mangle]
pub unsafe extern "C" fn strrchr(string: *const c_char, byte: c_int) -> *mut c_char {
    let mut cursor = string.cast::<u8>();
    let mut found = ptr::null_mut();
    loop {
        let value = unsafe { cursor.read() };
        if value == byte as u8 {
            found = cursor.cast_mut().cast();
        }
        if value == 0 {
            return found;
        }
        cursor = unsafe { cursor.add(1) };
    }
}

struct Bytes([u32; 8]);

impl Bytes {
    unsafe fn from_string(mut cursor: *const u8) -> Self {
        let mut bytes = Self([0; 8]);
        loop {
            let byte = unsafe { cursor.read() } as usize;
            if byte == 0 {
                return bytes;
            }
            bytes.0[byte >> 5] |= 1 << (byte & 31);
            cursor = unsafe { cursor.add(1) };
        }
    }

    fn contains(&self, byte: u8) -> bool {
        self.0[usize::from(byte) >> 5] & (1 << (byte & 31)) != 0
    }

    unsafe fn span(&self, string: *const c_char, within: bool) -> usize {
        let mut count = 0;
        loop {
            let byte = unsafe { string.cast::<u8>().add(count).read() };
            if byte == 0 || self.contains(byte) != within {
                return count;
            }
            count += 1;
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn strspn(string: *const c_char, accept: *const c_char) -> usize {
    unsafe { Bytes::from_string(accept.cast()).span(string, true) }
}

#[no_mangle]
pub unsafe extern "C" fn strcspn(string: *const c_char, reject: *const c_char) -> usize {
    unsafe { Bytes::from_string(reject.cast()).span(string, false) }
}

#[no_mangle]
pub unsafe extern "C" fn strpbrk(string: *const c_char, accept: *const c_char) -> *mut c_char {
    let match_at = unsafe { string.add(strcspn(string, accept)) };
    if unsafe { match_at.read() } == 0 { ptr::null_mut() } else { match_at.cast_mut() }
}

unsafe fn token(
    mut cursor: *mut c_char, delimiters: *const c_char,
) -> (*mut c_char, *mut c_char) {
    if cursor.is_null() {
        return (ptr::null_mut(), cursor);
    }
    let bytes = unsafe { Bytes::from_string(delimiters.cast()) };
    cursor = unsafe { cursor.add(bytes.span(cursor, true)) };
    if unsafe { cursor.read() } == 0 {
        return (ptr::null_mut(), cursor);
    }
    let end = unsafe { cursor.add(bytes.span(cursor, false)) };
    let next = if unsafe { end.read() } == 0 {
        end
    } else {
        unsafe { end.write(0) };
        unsafe { end.add(1) }
    };
    (cursor, next)
}

static TOKEN: AtomicPtr<c_char> = AtomicPtr::new(ptr::null_mut());

#[no_mangle]
pub unsafe extern "C" fn strtok(string: *mut c_char, delimiters: *const c_char) -> *mut c_char {
    let start = if string.is_null() { TOKEN.load(Relaxed) } else { string };
    let (result, next) = unsafe { token(start, delimiters) };
    TOKEN.store(next, Relaxed);
    result
}

#[no_mangle]
pub unsafe extern "C" fn strtok_r(
    string: *mut c_char, delimiters: *const c_char, saved: *mut *mut c_char,
) -> *mut c_char {
    let start = if string.is_null() { unsafe { saved.read() } } else { string };
    let (result, next) = unsafe { token(start, delimiters) };
    unsafe { saved.write(next) };
    result
}

#[no_mangle]
pub unsafe extern "C" fn strdup(src: *const c_char) -> *mut c_char {
    unsafe { duplicate(src, usize::MAX) }
}

#[no_mangle]
pub unsafe extern "C" fn strndup(src: *const c_char, limit: usize) -> *mut c_char {
    unsafe { duplicate(src, limit) }
}

unsafe fn duplicate(src: *const c_char, limit: usize) -> *mut c_char {
    let len = unsafe { strnlen(src, limit) };
    let output = super::malloc(len + 1).cast::<c_char>();
    if !output.is_null() {
        unsafe {
            if len != 0 {
                ptr::copy_nonoverlapping(src, output, len);
            }
            output.add(len).write(0);
        }
    }
    output
}
