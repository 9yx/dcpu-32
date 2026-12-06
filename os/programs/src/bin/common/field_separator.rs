//! Decode a separator option using the process LC_CTYPE.

use dcpu32_user::ffi::{mbrlen, select_environment_ctype, MbState};

pub fn is_character(value: &[u8]) -> bool {
    if value.is_ascii() {
        return value.len() == 1;
    }
    let _ = unsafe { select_environment_ctype() };
    let mut state = MbState::default();
    let width = unsafe { mbrlen(value.as_ptr().cast(), value.len(), &mut state) };
    width == value.len()
}
