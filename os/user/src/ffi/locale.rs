//! POSIX C locale and locale object adapter.

use core::ffi::{c_char, c_int, CStr};
use core::ptr;

use crate::{EINVAL, ENOENT};

pub const LC_CTYPE: c_int = 0;
pub const LC_NUMERIC: c_int = 1;
pub const LC_TIME: c_int = 2;
pub const LC_COLLATE: c_int = 3;
pub const LC_MONETARY: c_int = 4;
pub const LC_MESSAGES: c_int = 5;
pub const LC_ALL: c_int = 6;
pub const LC_CTYPE_MASK: c_int = 1 << LC_CTYPE;
pub const LC_NUMERIC_MASK: c_int = 1 << LC_NUMERIC;
pub const LC_TIME_MASK: c_int = 1 << LC_TIME;
pub const LC_COLLATE_MASK: c_int = 1 << LC_COLLATE;
pub const LC_MONETARY_MASK: c_int = 1 << LC_MONETARY;
pub const LC_MESSAGES_MASK: c_int = 1 << LC_MESSAGES;
pub const LC_ALL_MASK: c_int = (1 << LC_ALL) - 1;

#[repr(C)]
pub struct Locale {
    reserved: u8,
}

pub const LC_GLOBAL_LOCALE: *mut Locale = ptr::without_provenance_mut(usize::MAX);

const POSIX_NAME: &CStr = c"C";
const EMPTY: *mut c_char = c"".as_ptr().cast_mut();
pub(super) const NUMERIC_RADIX: &CStr = c".";
const LOCALE_ENV: [&CStr; LC_ALL as usize] = [c"LC_CTYPE", c"LC_NUMERIC", c"LC_TIME",
    c"LC_COLLATE", c"LC_MONETARY", c"LC_MESSAGES"];

#[repr(C)]
pub struct Lconv {
    pub decimal_point: *mut c_char,
    pub thousands_sep: *mut c_char,
    pub grouping: *mut c_char,
    pub int_curr_symbol: *mut c_char,
    pub currency_symbol: *mut c_char,
    pub mon_decimal_point: *mut c_char,
    pub mon_thousands_sep: *mut c_char,
    pub mon_grouping: *mut c_char,
    pub positive_sign: *mut c_char,
    pub negative_sign: *mut c_char,
    pub int_frac_digits: c_char,
    pub frac_digits: c_char,
    pub p_cs_precedes: c_char,
    pub p_sep_by_space: c_char,
    pub n_cs_precedes: c_char,
    pub n_sep_by_space: c_char,
    pub p_sign_posn: c_char,
    pub n_sign_posn: c_char,
    pub int_p_cs_precedes: c_char,
    pub int_p_sep_by_space: c_char,
    pub int_n_cs_precedes: c_char,
    pub int_n_sep_by_space: c_char,
    pub int_p_sign_posn: c_char,
    pub int_n_sign_posn: c_char,
}

static mut CONVENTIONS: Lconv = Lconv {
    decimal_point: NUMERIC_RADIX.as_ptr().cast_mut(),
    thousands_sep: EMPTY,
    grouping: EMPTY,
    int_curr_symbol: EMPTY,
    currency_symbol: EMPTY,
    mon_decimal_point: EMPTY,
    mon_thousands_sep: EMPTY,
    mon_grouping: EMPTY,
    positive_sign: EMPTY,
    negative_sign: EMPTY,
    int_frac_digits: c_char::MAX,
    frac_digits: c_char::MAX,
    p_cs_precedes: c_char::MAX,
    p_sep_by_space: c_char::MAX,
    n_cs_precedes: c_char::MAX,
    n_sep_by_space: c_char::MAX,
    p_sign_posn: c_char::MAX,
    n_sign_posn: c_char::MAX,
    int_p_cs_precedes: c_char::MAX,
    int_p_sep_by_space: c_char::MAX,
    int_n_cs_precedes: c_char::MAX,
    int_n_sep_by_space: c_char::MAX,
    int_p_sign_posn: c_char::MAX,
    int_n_sign_posn: c_char::MAX,
};

fn category_mask(category: c_int) -> Option<c_int> {
    match category {
        LC_ALL => Some(LC_ALL_MASK),
        LC_CTYPE..=LC_MESSAGES => Some(1 << category),
        _ => None,
    }
}

fn is_supported(name: &[u8]) -> bool {
    matches!(name, b"C" | b"POSIX")
}

unsafe fn environment_value<'a>(name: &CStr) -> Option<&'a [u8]> {
    let value = unsafe { super::getenv(name.as_ptr()) };
    if value.is_null() || unsafe { *value } == 0 {
        return None;
    }
    Some(unsafe { CStr::from_ptr(value) }.to_bytes())
}

unsafe fn available(mask: c_int, name: &CStr) -> bool {
    if !name.to_bytes().is_empty() {
        return mask == 0 || is_supported(name.to_bytes());
    }
    if mask == 0 {
        return true;
    }
    if let Some(all) = unsafe { environment_value(c"LC_ALL") } {
        return is_supported(all);
    }
    let lang = unsafe { environment_value(c"LANG") }.unwrap_or(b"C");
    LOCALE_ENV.iter().enumerate().all(|(index, variable)| {
        mask & (1 << index) == 0 || is_supported(unsafe { environment_value(variable) }.unwrap_or(lang))
    })
}

/// # Safety
/// A non-null name and the process environment must contain readable C strings.
#[no_mangle]
pub unsafe extern "C" fn setlocale(category: c_int, name: *const c_char) -> *mut c_char {
    let Some(mask) = category_mask(category) else { return ptr::null_mut() };
    if !name.is_null() && !unsafe { available(mask, CStr::from_ptr(name)) } {
        return ptr::null_mut();
    }
    POSIX_NAME.as_ptr().cast_mut()
}

#[no_mangle]
pub extern "C" fn localeconv() -> *mut Lconv {
    ptr::addr_of_mut!(CONVENTIONS)
}

fn allocate_locale() -> *mut Locale {
    let locale = super::malloc(core::mem::size_of::<Locale>()).cast::<Locale>();
    if !locale.is_null() {
        unsafe { locale.write(Locale { reserved: 0 }) };
    }
    locale
}

/// # Safety
/// A non-null name and the process environment must contain readable C strings.
/// A non-null base must be an uninstalled locale returned by libc.
#[no_mangle]
pub unsafe extern "C" fn newlocale(mask: c_int, name: *const c_char, base: *mut Locale) -> *mut Locale {
    if mask & !LC_ALL_MASK != 0 || name.is_null() || base == LC_GLOBAL_LOCALE {
        super::failure(EINVAL as c_int);
        return ptr::null_mut();
    }
    if !unsafe { available(mask, CStr::from_ptr(name)) } {
        super::failure(ENOENT as c_int);
        return ptr::null_mut();
    }
    if base.is_null() { allocate_locale() } else { base }
}

/// # Safety
/// The handle must name a live locale or the global locale.
#[no_mangle]
pub unsafe extern "C" fn duplocale(locale: *mut Locale) -> *mut Locale {
    if locale.is_null() {
        super::failure(EINVAL as c_int);
        return ptr::null_mut();
    }
    allocate_locale()
}

/// # Safety
/// The handle must name a live locale that is currently uninstalled.
#[no_mangle]
pub unsafe extern "C" fn freelocale(locale: *mut Locale) {
    if locale != LC_GLOBAL_LOCALE {
        unsafe { super::free(locale.cast()) };
    }
}

/// # Safety
/// A non-null handle must name a live locale or the global locale.
#[no_mangle]
pub unsafe extern "C" fn uselocale(locale: *mut Locale) -> *mut Locale {
    // The fourth word in the thread control block is the selected locale.
    let current = unsafe { super::__dcpu_errno_location().add(3).cast::<*mut Locale>() };
    let previous = unsafe { current.read() };
    if !locale.is_null() {
        let selected = if locale == LC_GLOBAL_LOCALE { ptr::null_mut() } else { locale };
        unsafe { current.write(selected) };
    }
    if previous.is_null() { LC_GLOBAL_LOCALE } else { previous }
}

/// # Safety
/// The handle must name a live locale or the global locale.
#[no_mangle]
pub unsafe extern "C" fn getlocalename_l(category: c_int, locale: *mut Locale) -> *const c_char {
    if category_mask(category).is_none() || locale.is_null() {
        return ptr::null();
    }
    POSIX_NAME.as_ptr()
}
