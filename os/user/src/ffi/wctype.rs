//! Wide-character classes and case mappings for the selected locale.

use core::ffi::{c_char, c_int, c_uint, CStr};

use crate::{encoding::Charmap, locale_data::classes::{Case, Class}};
use crate::pattern::{self, ByteClass};
use super::locale::{ctype_for, ctype_profile, CtypeProfile, Locale};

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

type BuiltinClass = fn(Wint, bool) -> c_int;

macro_rules! classes {
    ($($property:ident => $wide:ident, $wide_l:ident, $kind:ident, $class:ident, $mask:ident => $matches:expr);+ $(;)?) => {
        const CLASSES: &[(Class, BuiltinClass)] = &[$((Class::$kind, $class)),+];

        $(
            pub(super) fn $class(wc: Wint, utf8: bool) -> c_int {
                if wc < 128 {
                    return c_int::from(Class::$kind.portable(wc as u8));
                }
                if !utf8 {
                    return 0;
                }
                let $mask = lookup(unicode17::PROPERTIES, wc);
                c_int::from($matches)
            }

            #[no_mangle]
            pub extern "C" fn $wide(wc: Wint) -> c_int {
                in_profile(wc, Class::$kind, $class, ctype_profile())
            }

            /// # Safety
            /// The locale must identify a live locale object.
            #[no_mangle]
            pub unsafe extern "C" fn $wide_l(wc: Wint, locale: *mut Locale) -> c_int {
                in_profile(wc, Class::$kind, $class, unsafe { ctype_for(locale) })
            }
        )+
    };
}

classes! {
    alnum => iswalnum, iswalnum_l, Alnum, class_alnum, mask => mask & ALPHA != 0;
    alpha => iswalpha, iswalpha_l, Alpha, class_alpha, mask => mask & ALPHA != 0;
    blank => iswblank, iswblank_l, Blank, class_blank, mask => mask & BLANK != 0;
    cntrl => iswcntrl, iswcntrl_l, Cntrl, class_cntrl, mask => mask & CONTROL != 0;
    digit => iswdigit, iswdigit_l, Digit, class_digit, _mask => false;
    graph => iswgraph, iswgraph_l, Graph, class_graph, mask => mask & (PRINT | SPACE) == PRINT;
    lower => iswlower, iswlower_l, Lower, class_lower, mask => mask & LOWERCASE != 0;
    print => iswprint, iswprint_l, Print, class_print, mask => mask & PRINT != 0;
    punct => iswpunct, iswpunct_l, Punct, class_punct, mask => mask & (PRINT | SPACE | ALPHA) == PRINT;
    space => iswspace, iswspace_l, Space, class_space, mask => mask & SPACE != 0;
    upper => iswupper, iswupper_l, Upper, class_upper, mask => mask & UPPERCASE != 0;
    xdigit => iswxdigit, iswxdigit_l, Xdigit, class_xdigit, _mask => false;
}

pub(super) fn utf8_whitespace(wc: i32) -> bool {
    class_space(wc as Wint, true) != 0
}

/// # Safety
/// A non-null property must point to a readable NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn wctype(property: *const c_char) -> Wctype {
    unsafe { class_descriptor(property, ctype_profile()) }
}

unsafe fn class_descriptor(property: *const c_char, profile: &CtypeProfile) -> Wctype {
    if property.is_null() {
        return 0;
    }
    let name = unsafe { CStr::from_ptr(property) }.to_bytes();
    if let Some(index) = Class::NAMES.iter().position(|&property| property == name) {
        return index as Wctype + 1;
    }
    profile.classes.and_then(|table| table.named.iter().position(|class| class.name == name))
        .map_or(0, |index| (CLASSES.len() + index + 1) as Wctype)
}

/// # Safety
/// Property must satisfy the requirements of wctype.
#[no_mangle]
pub unsafe extern "C" fn wctype_l(property: *const c_char, locale: *mut Locale) -> Wctype {
    unsafe { class_descriptor(property, ctype_for(locale)) }
}

fn in_profile(wc: Wint, class: Class, builtin: BuiltinClass, profile: &CtypeProfile) -> c_int {
    profile.classes.map_or_else(|| builtin(wc, wc >= 128 && profile.charmap.unicode(wc)),
        |classes| c_int::from(classes.contains(wc, class)))
}

/// Resolve one byte-oriented character class in the current locale.
pub fn locale_byte_class(name: &[u8]) -> Option<ByteClass> {
    let profile = ctype_profile();
    if let Some(record) = profile.classes {
        ByteClass::installed(name, profile.charmap, record)
    } else {
        pattern::portable_class(name)
    }
}

/// Resolve a character class for regex atoms, which consume whole UTF-8 characters.
pub fn locale_regex_class(name: &[u8]) -> Option<ByteClass> {
    let profile = ctype_profile();
    if let Some(record) = profile.classes {
        ByteClass::installed(name, profile.charmap, record)
    } else if profile.charmap == crate::encoding::Charmap::Utf8 {
        let index = Class::NAMES.iter().position(|&property| property == name)?;
        Some(ByteClass::utf8(CLASSES[index].1))
    } else {
        pattern::portable_class(name)
    }
}

fn classify(wc: Wint, desc: Wctype, profile: &CtypeProfile) -> c_int {
    let Some(index) = desc.checked_sub(1).map(|index| index as usize) else { return 0; };
    if let Some(&(class, builtin)) = CLASSES.get(index) {
        return in_profile(wc, class, builtin, profile);
    }
    c_int::from(profile.classes.and_then(|table| table.named.iter().nth(index - CLASSES.len()))
        .is_some_and(|class| class.contains(wc)))
}

#[no_mangle]
pub extern "C" fn iswctype(wc: Wint, desc: Wctype) -> c_int {
    classify(wc, desc, ctype_profile())
}

/// # Safety
/// The locale must identify a live locale object.
#[no_mangle]
pub unsafe extern "C" fn iswctype_l(wc: Wint, desc: Wctype, locale: *mut Locale) -> c_int {
    classify(wc, desc, unsafe { ctype_for(locale) })
}

pub(super) fn case_in(wc: Wint, profile: &CtypeProfile, case: Case) -> Wint {
    if let Some(mapped) = profile.classes.and_then(|table| table.map_case(wc, case)) {
        return mapped;
    }
    if wc < 128 {
        let byte = wc as u8;
        return u32::from(match case { Case::Lower => byte.to_ascii_lowercase(), Case::Upper => byte.to_ascii_uppercase() });
    }
    let mapping = match case { Case::Lower => unicode17::LOWER, Case::Upper => unicode17::UPPER };
    map_case(wc, profile.charmap, mapping)
}

fn map_case(wc: Wint, charmap: Charmap, mapping: &[(u32, u32, i32)]) -> Wint {
    if !charmap.unicode(wc) {
        return wc;
    }
    let mapped = wc.wrapping_add_signed(lookup(mapping, wc));
    if mapped < 128 || charmap.unicode(mapped) { mapped } else { wc }
}

#[no_mangle]
pub extern "C" fn towlower(wc: Wint) -> Wint {
    case_in(wc, ctype_profile(), Case::Lower)
}

/// # Safety
/// The locale must identify a live locale object.
#[no_mangle]
pub unsafe extern "C" fn towlower_l(wc: Wint, locale: *mut Locale) -> Wint {
    case_in(wc, unsafe { ctype_for(locale) }, Case::Lower)
}

#[no_mangle]
pub extern "C" fn towupper(wc: Wint) -> Wint {
    case_in(wc, ctype_profile(), Case::Upper)
}

/// # Safety
/// The locale must identify a live locale object.
#[no_mangle]
pub unsafe extern "C" fn towupper_l(wc: Wint, locale: *mut Locale) -> Wint {
    case_in(wc, unsafe { ctype_for(locale) }, Case::Upper)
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

fn transform(wc: Wint, desc: Wctrans, profile: &CtypeProfile) -> Wint {
    match desc {
        LOWER => case_in(wc, profile, Case::Lower),
        UPPER => case_in(wc, profile, Case::Upper),
        0 => wc,
        _ => {
            super::failure(crate::EINVAL as c_int);
            wc
        }
    }
}

#[no_mangle]
pub extern "C" fn towctrans(wc: Wint, desc: Wctrans) -> Wint {
    transform(wc, desc, ctype_profile())
}

/// # Safety
/// The locale must identify a live locale object.
#[no_mangle]
pub unsafe extern "C" fn towctrans_l(wc: Wint, desc: Wctrans, locale: *mut Locale) -> Wint {
    transform(wc, desc, unsafe { ctype_for(locale) })
}

pub(super) fn width(wc: Wint, utf8: bool) -> c_int {
    if wc == 0 {
        return 0;
    }
    if wc < 128 {
        return if Class::Print.portable(wc as u8) { 1 } else { -1 };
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
