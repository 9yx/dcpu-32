//! Decode one byte escape from an ISO C string literal.

pub(super) fn byte(input: &mut &[u8]) -> Result<u8, &'static [u8]> {
    let (&escaped, rest) = input.split_first().ok_or(b"unfinished escape".as_slice())?;
    *input = rest;
    Ok(match escaped {
        b'a' => 7,
        b'b' => 8,
        b't' => 9,
        b'n' => 10,
        b'v' => 11,
        b'f' => 12,
        b'r' => 13,
        b'?' | b'\'' | b'"' | b'\\' => escaped,
        b'0'..=b'7' => {
            let mut value = u16::from(escaped - b'0');
            for _ in 0..2 {
                let Some((&digit @ b'0'..=b'7', rest)) = input.split_first() else { break; };
                *input = rest;
                value = value * 8 + u16::from(digit - b'0');
            }
            u8::try_from(value).map_err(|_| b"escape outside the byte range".as_slice())?
        }
        b'x' => {
            let mut value = None::<u8>;
            while let Some((&digit, rest)) = input.split_first() {
                let Some(digit) = (digit as char).to_digit(16) else { break; };
                value = Some(value.unwrap_or(0).checked_mul(16)
                    .and_then(|value| value.checked_add(digit as u8))
                    .ok_or(b"escape outside the byte range".as_slice())?);
                *input = rest;
            }
            value.ok_or(b"empty hexadecimal escape".as_slice())?
        }
        _ => return Err(b"unknown escape"),
    })
}
