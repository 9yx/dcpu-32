use alloc::vec::Vec;

pub(super) fn quoted(mut input: &[u8], output: &mut Vec<u8>) -> core::result::Result<(), &'static [u8]> {
    input = input.strip_prefix(b"\"").ok_or(b"expected quoted string".as_slice())?;
    while let Some((&byte, rest)) = input.split_first() {
        input = rest;
        let byte = match byte {
            b'"' if input.is_empty() => return Ok(()),
            b'"' => return Err(b"unexpected data after quoted string"),
            b'\\' => super::c_escape::byte(&mut input)?,
            _ => byte,
        };
        if byte == 0 {
            return Err(b"embedded NUL in message");
        }
        output.push(byte);
    }
    Err(b"unterminated quoted string")
}
