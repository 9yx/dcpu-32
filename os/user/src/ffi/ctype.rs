//! Single-byte character classification and case conversion in the C locale.

use core::ffi::c_int;

use super::locale::Locale;

macro_rules! class {
    ($name:ident, $localized:ident, $contains:expr) => {
        #[no_mangle]
        pub extern "C" fn $name(c: c_int) -> c_int {
            c_int::from(u8::try_from(c).is_ok_and($contains))
        }

        #[no_mangle]
        pub extern "C" fn $localized(c: c_int, _locale: *mut Locale) -> c_int {
            $name(c)
        }
    };
}

class!(isalnum, isalnum_l, |byte: u8| byte.is_ascii_alphanumeric());
class!(isalpha, isalpha_l, |byte: u8| byte.is_ascii_alphabetic());
class!(isblank, isblank_l, |byte: u8| matches!(byte, b' ' | b'\t'));
class!(iscntrl, iscntrl_l, |byte: u8| byte.is_ascii_control());
class!(isdigit, isdigit_l, |byte: u8| byte.is_ascii_digit());
class!(isgraph, isgraph_l, |byte: u8| byte.is_ascii_graphic());
class!(islower, islower_l, |byte: u8| byte.is_ascii_lowercase());
class!(isprint, isprint_l, |byte: u8| matches!(byte, b' '..=b'~'));
class!(ispunct, ispunct_l, |byte: u8| byte.is_ascii_punctuation());
class!(isspace, isspace_l, |byte: u8| matches!(byte, b' ' | 9..=13));
class!(isupper, isupper_l, |byte: u8| byte.is_ascii_uppercase());
class!(isxdigit, isxdigit_l, |byte: u8| byte.is_ascii_hexdigit());

#[no_mangle]
pub extern "C" fn tolower(c: c_int) -> c_int {
    u8::try_from(c).map_or(c, |byte| c_int::from(byte.to_ascii_lowercase()))
}

#[no_mangle]
pub extern "C" fn tolower_l(c: c_int, _locale: *mut Locale) -> c_int {
    tolower(c)
}

#[no_mangle]
pub extern "C" fn toupper(c: c_int) -> c_int {
    u8::try_from(c).map_or(c, |byte| c_int::from(byte.to_ascii_uppercase()))
}

#[no_mangle]
pub extern "C" fn toupper_l(c: c_int, _locale: *mut Locale) -> c_int {
    toupper(c)
}
