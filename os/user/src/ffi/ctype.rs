//! Classification and case conversion of individual bytes in LC_CTYPE.

use core::ffi::c_int;

use crate::{encoding::Charmap, locale_data::classes::Class};
use super::{locale::{charmap, ctype_for, ctype_profile, locale_charmap, CtypeProfile, Locale}, wctype};

macro_rules! class {
    ($name:ident, $localized:ident, $builtin:ident, $class:ident) => {
        #[no_mangle]
        pub extern "C" fn $name(c: c_int) -> c_int {
            classify(c, ctype_profile(), Class::$class, wctype::$builtin)
        }

        /// # Safety
        /// The locale must identify a live locale object.
        #[no_mangle]
        pub unsafe extern "C" fn $localized(c: c_int, locale: *mut Locale) -> c_int {
            classify(c, unsafe { ctype_for(locale) }, Class::$class, wctype::$builtin)
        }
    };
}

class!(isalnum, isalnum_l, class_alnum, Alnum);
class!(isalpha, isalpha_l, class_alpha, Alpha);
class!(isblank, isblank_l, class_blank, Blank);
class!(iscntrl, iscntrl_l, class_cntrl, Cntrl);
class!(isdigit, isdigit_l, class_digit, Digit);
class!(isgraph, isgraph_l, class_graph, Graph);
class!(islower, islower_l, class_lower, Lower);
class!(isprint, isprint_l, class_print, Print);
class!(ispunct, ispunct_l, class_punct, Punct);
class!(isspace, isspace_l, class_space, Space);
class!(isupper, isupper_l, class_upper, Upper);
class!(isxdigit, isxdigit_l, class_xdigit, Xdigit);

fn classify(c: c_int, profile: &CtypeProfile, class: Class, builtin: fn(u32, bool) -> c_int) -> c_int {
    let Ok(byte) = u8::try_from(c) else { return 0 };
    if let Some(classes) = profile.classes {
        return c_int::from(profile.charmap.decode_byte(byte)
            .is_some_and(|character| classes.contains(character as u32, class)));
    }
    if byte.is_ascii() {
        return c_int::from(class.portable(byte));
    }
    if matches!(profile.charmap, Charmap::Latin1 | Charmap::Utf8) {
        return 0;
    }
    profile.charmap.decode_byte(byte).map_or(0, |character| builtin(character as u32, true))
}

pub(super) fn lower_byte(byte: u8, map: Charmap) -> u8 {
    if byte.is_ascii() {
        return byte.to_ascii_lowercase();
    }
    map_case(byte, map, wctype::lower_in)
}

fn upper_byte(byte: u8, map: Charmap) -> u8 {
    if byte.is_ascii() {
        return byte.to_ascii_uppercase();
    }
    map_case(byte, map, wctype::upper_in)
}

fn map_case(byte: u8, map: Charmap, case: fn(u32, Charmap) -> u32) -> u8 {
    if matches!(map, Charmap::Latin1 | Charmap::Utf8) {
        return byte;
    }
    map.decode_byte(byte)
        .and_then(|character| char::from_u32(case(character as u32, map)))
        .and_then(|character| map.encode_byte(character))
        .unwrap_or(byte)
}

#[no_mangle]
pub extern "C" fn tolower(c: c_int) -> c_int {
    u8::try_from(c).map_or(c, |byte| c_int::from(lower_byte(byte, charmap())))
}

/// # Safety
/// The locale must identify a live locale object.
#[no_mangle]
pub unsafe extern "C" fn tolower_l(c: c_int, locale: *mut Locale) -> c_int {
    u8::try_from(c).map_or(c, |byte| c_int::from(lower_byte(byte, unsafe { locale_charmap(locale) })))
}

#[no_mangle]
pub extern "C" fn toupper(c: c_int) -> c_int {
    u8::try_from(c).map_or(c, |byte| c_int::from(upper_byte(byte, charmap())))
}

/// # Safety
/// The locale must identify a live locale object.
#[no_mangle]
pub unsafe extern "C" fn toupper_l(c: c_int, locale: *mut Locale) -> c_int {
    u8::try_from(c).map_or(c, |byte| c_int::from(upper_byte(byte, unsafe { locale_charmap(locale) })))
}
