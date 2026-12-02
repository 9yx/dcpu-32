//! Single-byte encoding used by the built-in POSIX locale.

pub(crate) fn encode_wide(value: i32) -> Option<u8> {
    u8::try_from(value).ok()
}
