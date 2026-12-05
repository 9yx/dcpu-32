//! POSIX C ABI adapter for the guest collation engine.
extern crate alloc;

use alloc::string::String;
use core::{
    ffi::{c_char, c_int, CStr},
    mem::MaybeUninit,
    ptr, slice,
};
use dcpu32_collation::UnicodeCollator;
use dcpu32_user::ffi::{collation_profile, strcmp, wcscmp, wcslen, CollationProfile, Locale, Wchar};
use dcpu32_user::locale_data::collation::UnicodeOrder;

fn unicode_collator(order: UnicodeOrder) -> UnicodeCollator {
    match order {
        UnicodeOrder::Root => UnicodeCollator::root(),
        UnicodeOrder::Russian => UnicodeCollator::new(),
    }
}

#[no_mangle]
unsafe extern "C" fn strcoll(left: *const c_char, right: *const c_char) -> c_int {
    unsafe { strcoll_l(left, right, ptr::null_mut()) }
}

#[no_mangle]
unsafe extern "C" fn strcoll_l(
    left: *const c_char, right: *const c_char, locale: *mut Locale,
) -> c_int {
    let profile = unsafe { collation_profile(locale) };
    if matches!(profile, CollationProfile::Byte) {
        return unsafe { strcmp(left, right) };
    }
    let left = unsafe { CStr::from_ptr(left) }.to_bytes();
    let right = unsafe { CStr::from_ptr(right) }.to_bytes();
    (match profile {
        CollationProfile::Installed(record) => record.compare_bytes(left, right),
        CollationProfile::Unicode(order, codeset) => {
            unicode_collator(*order).compare(codeset.collation_utf8(left, &mut String::new()),
                                   codeset.collation_utf8(right, &mut String::new()))
        }
        CollationProfile::Byte => unreachable!(),
    }) as c_int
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
    match unsafe { collation_profile(locale) } {
        CollationProfile::Installed(record) => {
            record.byte_key(src.to_bytes(), unsafe { destination(dst.cast::<u8>(), capacity) })
        }
        CollationProfile::Unicode(order, codeset) => {
            unicode_collator(*order).key(codeset.collation_utf8(src.to_bytes(), &mut String::new()),
                               unsafe { destination(dst.cast::<u8>(), capacity) })
        }
        CollationProfile::Byte => {
            let len = src.to_bytes().len();
            if len < capacity {
                unsafe { ptr::copy_nonoverlapping(src.as_ptr(), dst, len + 1) };
            }
            len
        }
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
    let profile = unsafe { collation_profile(locale) };
    if matches!(profile, CollationProfile::Byte) {
        return unsafe { wcscmp(left, right) };
    }
    let left = unsafe { slice::from_raw_parts(left, wcslen(left)) };
    let right = unsafe { slice::from_raw_parts(right, wcslen(right)) };
    (match profile {
        CollationProfile::Installed(record) => record.compare_wide(left, right),
        CollationProfile::Unicode(order, _) => unicode_collator(*order).compare_wide(left, right),
        CollationProfile::Byte => unreachable!(),
    }) as c_int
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
    match unsafe { collation_profile(locale) } {
        CollationProfile::Installed(record) => record.wide_key(
            unsafe { slice::from_raw_parts(src, len) }, unsafe { destination(dst, count) },
        ),
        CollationProfile::Unicode(order, _) => unicode_collator(*order).wide_key(
            unsafe { slice::from_raw_parts(src, len) }, unsafe { destination(dst, count) },
        ),
        CollationProfile::Byte => {
            if len < count {
                unsafe { ptr::copy_nonoverlapping(src, dst, len + 1) };
            }
            len
        }
    }
}

unsafe fn destination<'a, T>(address: *mut T, count: usize) -> &'a mut [MaybeUninit<T>] {
    if count == 0 {
        &mut []
    } else {
        unsafe { slice::from_raw_parts_mut(address.cast(), count) }
    }
}
