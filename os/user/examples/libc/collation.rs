//! POSIX C ABI adapter for the guest collation engine.
use core::{
    ffi::{c_char, c_int, CStr},
    mem::MaybeUninit,
    ptr, slice,
};
use dcpu32_collation::Russian;
use dcpu32_user::ffi::{strcmp, uses_russian_collation, wcscmp, wcslen, Locale, Wchar};

#[no_mangle]
unsafe extern "C" fn strcoll(left: *const c_char, right: *const c_char) -> c_int {
    unsafe { strcoll_l(left, right, ptr::null_mut()) }
}

#[no_mangle]
unsafe extern "C" fn strcoll_l(
    left: *const c_char, right: *const c_char, locale: *mut Locale,
) -> c_int {
    if unsafe { uses_russian_collation(locale) } {
        let left = unsafe { CStr::from_ptr(left) }.to_bytes();
        let right = unsafe { CStr::from_ptr(right) }.to_bytes();
        Russian::new().compare(left, right) as c_int
    } else {
        unsafe { strcmp(left, right) }
    }
}

#[no_mangle]
unsafe extern "C" fn strxfrm(dst: *mut c_char, src: *const c_char, capacity: usize) -> usize {
    unsafe { strxfrm_l(dst, src, capacity, ptr::null_mut()) }
}

#[no_mangle]
unsafe extern "C" fn strxfrm_l(
    dst: *mut c_char, src: *const c_char, capacity: usize, locale: *mut Locale,
) -> usize {
    let src = unsafe { CStr::from_ptr(src) };
    if unsafe { uses_russian_collation(locale) } {
        Russian::new().key(src.to_bytes(), unsafe { destination(dst.cast::<u8>(), capacity) })
    } else {
        let len = src.to_bytes().len();
        if len < capacity {
            unsafe { ptr::copy_nonoverlapping(src.as_ptr(), dst, len + 1) };
        }
        len
    }
}

#[no_mangle]
unsafe extern "C" fn wcscoll(left: *const Wchar, right: *const Wchar) -> c_int {
    unsafe { wcscoll_l(left, right, ptr::null_mut()) }
}

#[no_mangle]
unsafe extern "C" fn wcscoll_l(
    left: *const Wchar, right: *const Wchar, locale: *mut Locale,
) -> c_int {
    if unsafe { uses_russian_collation(locale) } {
        let left = unsafe { slice::from_raw_parts(left, wcslen(left)) };
        let right = unsafe { slice::from_raw_parts(right, wcslen(right)) };
        Russian::new().compare_wide(left, right) as c_int
    } else {
        unsafe { wcscmp(left, right) }
    }
}

#[no_mangle]
unsafe extern "C" fn wcsxfrm(dst: *mut Wchar, src: *const Wchar, count: usize) -> usize {
    unsafe { wcsxfrm_l(dst, src, count, ptr::null_mut()) }
}

#[no_mangle]
unsafe extern "C" fn wcsxfrm_l(
    dst: *mut Wchar, src: *const Wchar, count: usize, locale: *mut Locale,
) -> usize {
    let len = unsafe { wcslen(src) };
    if unsafe { uses_russian_collation(locale) } {
        let src = unsafe { slice::from_raw_parts(src, len) };
        Russian::new().wide_key(src, unsafe { destination(dst, count) })
    } else {
        if len < count {
            unsafe { ptr::copy_nonoverlapping(src, dst, len + 1) };
        }
        len
    }
}

unsafe fn destination<'a, T>(address: *mut T, count: usize) -> &'a mut [MaybeUninit<T>] {
    if count == 0 {
        &mut []
    } else {
        unsafe { slice::from_raw_parts_mut(address.cast(), count) }
    }
}
