//! Classification and case conversion of individual bytes in LC_CTYPE.

use core::ffi::c_int;

use crate::encoding::Charmap;
use super::{locale::{charmap, locale_charmap, Locale}, wctype};

macro_rules! class {
    ($name:ident, $localized:ident, $class:ident, $contains:expr) => {
        #[no_mangle]
        pub extern "C" fn $name(c: c_int) -> c_int {
            match u8::try_from(c) {
                Ok(byte) if byte.is_ascii() => c_int::from(($contains)(byte)),
                Ok(byte) => classify(byte, charmap(), wctype::$class),
                Err(_) => 0,
            }
        }

        /// # Safety
        /// The locale must identify a live locale object.
        #[no_mangle]
        pub unsafe extern "C" fn $localized(c: c_int, locale: *mut Locale) -> c_int {
            match u8::try_from(c) {
                Ok(byte) if byte.is_ascii() => c_int::from(($contains)(byte)),
                Ok(byte) => classify(byte, unsafe { locale_charmap(locale) }, wctype::$class),
                Err(_) => 0,
            }
        }
    };
}

class!(isalnum, isalnum_l, class_alnum, |byte: u8| byte.is_ascii_alphanumeric());
class!(isalpha, isalpha_l, class_alpha, |byte: u8| byte.is_ascii_alphabetic());
class!(isblank, isblank_l, class_blank, |byte: u8| matches!(byte, b' ' | b'\t'));
class!(iscntrl, iscntrl_l, class_cntrl, |byte: u8| byte.is_ascii_control());
class!(isdigit, isdigit_l, class_digit, |byte: u8| byte.is_ascii_digit());
class!(isgraph, isgraph_l, class_graph, |byte: u8| byte.is_ascii_graphic());
class!(islower, islower_l, class_lower, |byte: u8| byte.is_ascii_lowercase());
class!(isprint, isprint_l, class_print, |byte: u8| matches!(byte, b' '..=b'~'));
class!(ispunct, ispunct_l, class_punct, |byte: u8| byte.is_ascii_punctuation());
class!(isspace, isspace_l, class_space, |byte: u8| matches!(byte, b' ' | 9..=13));
class!(isupper, isupper_l, class_upper, |byte: u8| byte.is_ascii_uppercase());
class!(isxdigit, isxdigit_l, class_xdigit, |byte: u8| byte.is_ascii_hexdigit());

fn classify(byte: u8, map: Charmap, class: fn(u32, bool) -> c_int) -> c_int {
    if matches!(map, Charmap::Latin1 | Charmap::Utf8) {
        return 0;
    }
    map.decode_byte(byte).map_or(0, |character| class(character as u32, true))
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
