//! Wide-character classes and case mappings for the built-in C locale.

use core::ffi::{c_char, c_int, c_uint, CStr};

use super::{ctype, locale::Locale};

pub type Wint = c_uint;
pub type Wctype = c_uint;
pub type Wctrans = c_uint;

pub const WEOF: Wint = Wint::MAX;

type Class = extern "C" fn(Wint) -> c_int;

macro_rules! classes {
    ($($property:ident => $wide:ident, $wide_l:ident, $byte:ident);+ $(;)?) => {
        const CLASSES: &[(&str, Class)] = &[$((stringify!($property), $wide)),+];

        $(
            #[no_mangle]
            pub extern "C" fn $wide(wc: Wint) -> c_int {
                u8::try_from(wc).map_or(0, |byte| ctype::$byte(c_int::from(byte)))
            }

            #[no_mangle]
            pub extern "C" fn $wide_l(wc: Wint, _locale: *mut Locale) -> c_int {
                $wide(wc)
            }
        )+
    };
}

classes! {
    alnum => iswalnum, iswalnum_l, isalnum;
    alpha => iswalpha, iswalpha_l, isalpha;
    blank => iswblank, iswblank_l, isblank;
    cntrl => iswcntrl, iswcntrl_l, iscntrl;
    digit => iswdigit, iswdigit_l, isdigit;
    graph => iswgraph, iswgraph_l, isgraph;
    lower => iswlower, iswlower_l, islower;
    print => iswprint, iswprint_l, isprint;
    punct => iswpunct, iswpunct_l, ispunct;
    space => iswspace, iswspace_l, isspace;
    upper => iswupper, iswupper_l, isupper;
    xdigit => iswxdigit, iswxdigit_l, isxdigit;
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

#[no_mangle]
pub extern "C" fn iswctype(wc: Wint, desc: Wctype) -> c_int {
    CLASSES.get(desc.wrapping_sub(1) as usize).map_or(0, |(_, class)| class(wc))
}

#[no_mangle]
pub extern "C" fn iswctype_l(wc: Wint, desc: Wctype, _locale: *mut Locale) -> c_int {
    iswctype(wc, desc)
}

#[no_mangle]
pub extern "C" fn towlower(wc: Wint) -> Wint {
    u8::try_from(wc).map_or(wc, |byte| ctype::tolower(c_int::from(byte)) as Wint)
}

#[no_mangle]
pub extern "C" fn towlower_l(wc: Wint, _locale: *mut Locale) -> Wint {
    towlower(wc)
}

#[no_mangle]
pub extern "C" fn towupper(wc: Wint) -> Wint {
    u8::try_from(wc).map_or(wc, |byte| ctype::toupper(c_int::from(byte)) as Wint)
}

#[no_mangle]
pub extern "C" fn towupper_l(wc: Wint, _locale: *mut Locale) -> Wint {
    towupper(wc)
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

#[no_mangle]
pub extern "C" fn towctrans(wc: Wint, desc: Wctrans) -> Wint {
    match desc {
        LOWER => towlower(wc),
        UPPER => towupper(wc),
        0 => wc,
        _ => {
            super::failure(crate::EINVAL as c_int);
            wc
        }
    }
}

#[no_mangle]
pub extern "C" fn towctrans_l(wc: Wint, desc: Wctrans, _locale: *mut Locale) -> Wint {
    towctrans(wc, desc)
}
