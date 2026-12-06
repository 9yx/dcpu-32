//! Locale-aware display for the line-listing commands in ed and sed.

use dcpu32_user::ffi::{iswprint, locale_regex_case, wcwidth};

pub fn write<E>(
    mut bytes: &[u8], width: usize, escape_dollar: bool,
    mut emit: impl FnMut(&[u8]) -> Result<(), E>,
) -> Result<(), E> {
    let ctype = locale_regex_case();
    let mut column = 0;
    while let Some(&first) = bytes.first() {
        let decoded = ctype.decode(bytes);
        let (character_bytes, rest) = bytes.split_at(decoded.map_or(1, |(_, width)| width));
        let escape: Option<&[u8]> = match first {
            b'$' if escape_dollar => Some(b"\\$"),
            b'\\' => Some(b"\\\\"),
            7 => Some(b"\\a"),
            8 => Some(b"\\b"),
            12 => Some(b"\\f"),
            b'\r' => Some(b"\\r"),
            b'\t' => Some(b"\\t"),
            11 => Some(b"\\v"),
            _ => None,
        };
        let mut octal = [0; 16];
        let (repr, columns) = if let Some(escape) = escape {
            (escape, escape.len())
        } else if let Some((character, _)) = decoded.filter(|&(ch, _)| iswprint(ch as u32) != 0) {
            (character_bytes, usize::try_from(wcwidth(character as i32)).unwrap_or(1))
        } else {
            for (&byte, digits) in character_bytes.iter().zip(octal.chunks_exact_mut(4)) {
                digits.copy_from_slice(&[b'\\', b'0' + (byte >> 6), b'0' + ((byte >> 3) & 7), b'0' + (byte & 7)]);
            }
            let len = character_bytes.len() * 4;
            (&octal[..len], len)
        };
        if column + columns > width {
            emit(b"\\\n")?;
            column = 0;
        }
        emit(repr)?;
        column += columns;
        bytes = rest;
    }
    emit(b"$\n")
}
