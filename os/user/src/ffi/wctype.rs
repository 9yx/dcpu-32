//! Wide-character classes and case mappings for the built-in locales.

use core::ffi::{c_char, c_int, c_uint, CStr};

use super::{ctype, locale::{Locale, locale_uses_utf8, uses_utf8}};

mod unicode17;

const ALPHA: u16 = 1 << 0;
const LOWERCASE: u16 = 1 << 1;
const UPPERCASE: u16 = 1 << 2;
const BLANK: u16 = 1 << 3;
const CONTROL: u16 = 1 << 4;
const SPACE: u16 = 1 << 5;
const PRINT: u16 = 1 << 6;

fn lookup<T: Copy + Default>(table: &[(u32, u32, T)], wc: Wint) -> T {
    let index = table.partition_point(|&(_, end, _)| end < wc);
    table.get(index).filter(|&&(start, _, _)| start <= wc).map_or_else(T::default, |&(_, _, value)| value)
}

pub type Wint = c_uint;
pub type Wctype = c_uint;
pub type Wctrans = c_uint;

pub const WEOF: Wint = Wint::MAX;

type Class = fn(Wint, bool) -> c_int;

macro_rules! classes {
    ($($property:ident => $wide:ident, $wide_l:ident, $byte:ident, $mask:ident => $matches:expr);+ $(;)?) => {
        const CLASSES: &[(&str, Class)] = &[$((stringify!($property), $byte)),+];

        $(
            fn $byte(wc: Wint, utf8: bool) -> c_int {
                if wc < 128 {
                    return ctype::$byte(wc as c_int);
                }
                if !utf8 {
                    return 0;
                }
                let $mask = lookup(unicode17::PROPERTIES, wc);
                c_int::from($matches)
            }

            #[no_mangle]
            pub extern "C" fn $wide(wc: Wint) -> c_int {
                $byte(wc, wc >= 128 && uses_utf8())
            }

            /// # Safety
            /// The locale must identify a live locale object.
            #[no_mangle]
            pub unsafe extern "C" fn $wide_l(wc: Wint, locale: *mut Locale) -> c_int {
                $byte(wc, wc >= 128 && unsafe { locale_uses_utf8(locale) })
            }
        )+
    };
}

classes! {
    alnum => iswalnum, iswalnum_l, isalnum, mask => mask & ALPHA != 0;
    alpha => iswalpha, iswalpha_l, isalpha, mask => mask & ALPHA != 0;
    blank => iswblank, iswblank_l, isblank, mask => mask & BLANK != 0;
    cntrl => iswcntrl, iswcntrl_l, iscntrl, mask => mask & CONTROL != 0;
    digit => iswdigit, iswdigit_l, isdigit, _mask => false;
    graph => iswgraph, iswgraph_l, isgraph, mask => mask & (PRINT | SPACE) == PRINT;
    lower => iswlower, iswlower_l, islower, mask => mask & LOWERCASE != 0;
    print => iswprint, iswprint_l, isprint, mask => mask & PRINT != 0;
    punct => iswpunct, iswpunct_l, ispunct, mask => mask & (PRINT | SPACE | ALPHA) == PRINT;
    space => iswspace, iswspace_l, isspace, mask => mask & SPACE != 0;
    upper => iswupper, iswupper_l, isupper, mask => mask & UPPERCASE != 0;
    xdigit => iswxdigit, iswxdigit_l, isxdigit, _mask => false;
}

pub(super) fn utf8_whitespace(wc: i32) -> bool {
    isspace(wc as Wint, true) != 0
}

/// # Safety
/// A non-null property must point to a readable NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn wctype(property: *const c_char) -> Wctype {
    if property.is_null() {
        return 0;
    }
    let name = unsafe { CStr::from_ptr(property) }.to_bytes();
    CLASSES.iter().position(|(property, _)| property.as_bytes() == name)
        .map_or(0, |index| index as Wctype + 1)
}

/// # Safety
/// Property must satisfy the requirements of wctype.
#[no_mangle]
pub unsafe extern "C" fn wctype_l(property: *const c_char, _locale: *mut Locale) -> Wctype {
    unsafe { wctype(property) }
}

fn classify(wc: Wint, desc: Wctype, utf8: bool) -> c_int {
    CLASSES.get(desc.wrapping_sub(1) as usize).map_or(0, |(_, class)| class(wc, utf8))
}

#[no_mangle]
pub extern "C" fn iswctype(wc: Wint, desc: Wctype) -> c_int {
    classify(wc, desc, wc >= 128 && uses_utf8())
}

/// # Safety
/// The locale must identify a live locale object.
#[no_mangle]
pub unsafe extern "C" fn iswctype_l(wc: Wint, desc: Wctype, locale: *mut Locale) -> c_int {
    classify(wc, desc, wc >= 128 && unsafe { locale_uses_utf8(locale) })
}

pub(super) fn lower_in(wc: Wint, utf8: bool) -> Wint {
    if wc < 128 {
        ctype::tolower(wc as c_int) as Wint
    } else if utf8 {
        wc.wrapping_add_signed(lookup(unicode17::LOWER, wc))
    } else {
        wc
    }
}

fn upper_in(wc: Wint, utf8: bool) -> Wint {
    if wc < 128 {
        ctype::toupper(wc as c_int) as Wint
    } else if utf8 {
        wc.wrapping_add_signed(lookup(unicode17::UPPER, wc))
    } else {
        wc
    }
}

#[no_mangle]
pub extern "C" fn towlower(wc: Wint) -> Wint {
    lower_in(wc, wc >= 128 && uses_utf8())
}

/// # Safety
/// The locale must identify a live locale object.
#[no_mangle]
pub unsafe extern "C" fn towlower_l(wc: Wint, locale: *mut Locale) -> Wint {
    lower_in(wc, wc >= 128 && unsafe { locale_uses_utf8(locale) })
}

#[no_mangle]
pub extern "C" fn towupper(wc: Wint) -> Wint {
    upper_in(wc, wc >= 128 && uses_utf8())
}

/// # Safety
/// The locale must identify a live locale object.
#[no_mangle]
pub unsafe extern "C" fn towupper_l(wc: Wint, locale: *mut Locale) -> Wint {
    upper_in(wc, wc >= 128 && unsafe { locale_uses_utf8(locale) })
}

const LOWER: Wctrans = 1;
const UPPER: Wctrans = 2;

/// # Safety
/// A non-null property must point to a readable NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn wctrans(property: *const c_char) -> Wctrans {
    if property.is_null() {
        return 0;
    }
    match unsafe { CStr::from_ptr(property) }.to_bytes() {
        b"tolower" => LOWER,
        b"toupper" => UPPER,
        _ => 0,
    }
}

/// # Safety
/// Property must satisfy the requirements of wctrans.
#[no_mangle]
pub unsafe extern "C" fn wctrans_l(property: *const c_char, _locale: *mut Locale) -> Wctrans {
    unsafe { wctrans(property) }
}

fn transform(wc: Wint, desc: Wctrans, utf8: bool) -> Wint {
    match desc {
        LOWER => lower_in(wc, utf8),
        UPPER => upper_in(wc, utf8),
        0 => wc,
        _ => {
            super::failure(crate::EINVAL as c_int);
            wc
        }
    }
}

#[no_mangle]
pub extern "C" fn towctrans(wc: Wint, desc: Wctrans) -> Wint {
    transform(wc, desc, wc >= 128 && uses_utf8())
}

/// # Safety
/// The locale must identify a live locale object.
#[no_mangle]
pub unsafe extern "C" fn towctrans_l(wc: Wint, desc: Wctrans, locale: *mut Locale) -> Wint {
    transform(wc, desc, wc >= 128 && unsafe { locale_uses_utf8(locale) })
}

pub(super) fn width(wc: Wint, utf8: bool) -> c_int {
    if wc == 0 {
        return 0;
    }
    if wc < 128 {
        return if ctype::isprint(wc as c_int) != 0 { 1 } else { -1 };
    }
    if !utf8 {
        return -1;
    }
    let properties = lookup(unicode17::PROPERTIES, wc);
    if properties & PRINT == 0 {
        return -1;
    }
    match properties >> 7 {
        1 => 0,
        2 => 2,
        _ => 1,
    }
}
