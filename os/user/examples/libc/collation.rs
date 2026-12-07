//! POSIX C ABI adapter for the guest collation engine.
extern crate alloc;

use alloc::string::String;
use core::{
    cmp::Ordering,
    ffi::{c_char, c_int, CStr},
    mem::MaybeUninit,
    ptr, slice,
};
use dcpu32_collation::UnicodeCollator;
use dcpu32_user::dirent::DirEntry;
use dcpu32_user::ffi::{
    collation_profile, glob_with_compare, strcmp, wcscmp, wcslen, CollationProfile, GlobErrorCallback, GlobResult,
    Locale, Wchar,
};
use dcpu32_user::locale_data::collation::UnicodeOrder;

fn unicode_collator(order: UnicodeOrder) -> UnicodeCollator {
    match order {
        UnicodeOrder::Root => UnicodeCollator::root(),
        UnicodeOrder::Russian => UnicodeCollator::new(),
    }
}

fn compare_bytes(profile: &CollationProfile) -> impl FnMut(&[u8], &[u8]) -> Ordering + '_ {
    let mut unicode = None;
    move |left, right| match profile {
        CollationProfile::Byte => left.cmp(right),
        CollationProfile::Installed(record) => record.compare_bytes(left, right),
        CollationProfile::Unicode(order, codeset) => {
            let collator = unicode.get_or_insert_with(|| unicode_collator(*order));
            collator.compare(
                codeset.collation_utf8(left, &mut String::new()),
                codeset.collation_utf8(right, &mut String::new()),
            )
        }
    }
}

#[no_mangle]
unsafe extern "C" fn glob(
    pattern: *const c_char, flags: c_int, callback: Option<GlobErrorCallback>, result: *mut GlobResult,
) -> c_int {
    let profile = unsafe { collation_profile(ptr::null_mut()) };
    unsafe { glob_with_compare(pattern, flags, callback, result, compare_bytes(profile)) }
}

#[no_mangle]
unsafe extern "C" fn strcoll(left: *const c_char, right: *const c_char) -> c_int {
    unsafe { strcoll_l(left, right, ptr::null_mut()) }
}

#[no_mangle]
unsafe extern "C" fn alphasort(left: *mut *const DirEntry, right: *mut *const DirEntry) -> c_int {
    unsafe { strcoll(ptr::addr_of!((**left).d_name).cast(), ptr::addr_of!((**right).d_name).cast()) }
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
    compare_bytes(profile)(left, right) as c_int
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
