//! Character encodings for the built-in POSIX locale and applications.

pub mod conversion;
pub(crate) mod multibyte;

pub(crate) fn encode_wide(value: i32) -> Option<u8> {
    u8::try_from(value).ok()
}
