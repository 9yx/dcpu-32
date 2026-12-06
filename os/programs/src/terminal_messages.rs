//! Device names and text rendering for terminal messages.

pub fn terminal_name(path: &[u8]) -> &[u8] {
    path.strip_prefix(b"/dev/").unwrap_or(path)
}

pub fn device_path<'a>(line: &[u8], output: &'a mut [u8]) -> Option<&'a [u8]> {
    let line = if line == b"tty" { b"console".as_slice() } else { line };
    if line.split(|&byte| byte == b'/').any(|part| matches!(part, b"" | b"." | b".."))
        || line.contains(&0)
    {
        return None;
    }
    let path = output.get_mut(..5 + line.len())?;
    path[..5].copy_from_slice(b"/dev/");
    path[5..].copy_from_slice(line);
    Some(path)
}

/// Render complete characters and return the number of input bytes consumed.
/// The decoder supplies the character width and whether it can pass through.
pub fn escape_text<E>(
    bytes: &[u8], eof: bool, decode: &impl Fn(&[u8]) -> Option<(usize, bool)>,
    mut emit: impl FnMut(&[u8]) -> Result<(), E>,
) -> Result<usize, E> {
    let mut offset = 0;
    let mut copied = 0;
    while offset < bytes.len() {
        let (width, pass) = match decode(&bytes[offset..]) {
            Some(character) => character,
            None if eof => (1, false),
            None => break,
        };
        let end = offset + width;
        if !pass {
            emit(&bytes[copied..offset])?;
            for &byte in &bytes[offset..end] {
                emit(&[b'\\', b'0' + (byte >> 6), b'0' + (byte >> 3 & 7), b'0' + (byte & 7)])?;
            }
            copied = end;
        }
        offset = end;
    }
    emit(&bytes[copied..offset])?;
    Ok(offset)
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::*;
    use self::std::vec::Vec;

    #[test]
    fn incomplete_character_remains_pending_until_eof() {
        let decode = |bytes: &[u8]| match bytes {
            [0xc3, 0xa9, ..] => Some((2, true)),
            [0xc3] => None,
            [byte, ..] => Some((1, byte.is_ascii_graphic())),
            [] => None,
        };
        let mut output = Vec::new();
        let mut emit = |bytes: &[u8]| {
            output.extend_from_slice(bytes);
            Ok::<(), ()>(())
        };
        assert_eq!(escape_text(b"a\xc3", false, &decode, &mut emit), Ok(1));
        assert_eq!(escape_text(b"\xc3\xa9\x1b\xc3", false, &decode, &mut emit), Ok(3));
        assert_eq!(escape_text(b"\xc3", true, &decode, &mut emit), Ok(1));
        assert_eq!(output, b"a\xc3\xa9\\033\\303");
    }
}
