//! Restartable conversion for the character encodings used by guest locales.

use super::{conversion::{decode_utf8, DecodeError}, encode_wide};
use crate::EILSEQ;

pub(crate) fn decode(
    utf8: bool, state: &mut u32, mut byte: impl FnMut() -> Result<Option<u8>, u32>,
) -> Result<Option<char>, u32> {
    if !utf8 {
        *state = 0;
        return Ok(byte()?.map(char::from));
    }

    // At most three bytes can remain between calls. The high byte holds
    // their count, keeping mbstate_t zero-initializable and four bytes wide.
    let mut buffer = state.to_le_bytes();
    let mut length = usize::from(buffer[3]);
    if length > 3 {
        *state = 0;
        return Err(EILSEQ);
    }
    loop {
        let Some(next) = byte()? else {
            buffer[3] = length as u8;
            *state = u32::from_le_bytes(buffer);
            return Ok(None);
        };
        buffer[length] = next;
        length += 1;
        match decode_utf8(&buffer[..length]) {
            Ok((character, _)) => {
                *state = 0;
                return Ok(Some(character));
            }
            Err(DecodeError::Incomplete) => {}
            Err(DecodeError::Illegal(_)) => {
                *state = 0;
                return Err(EILSEQ);
            }
        }
    }
}

pub(crate) fn encode(utf8: bool, wide: i32, buffer: &mut [u8; 4]) -> Option<&[u8]> {
    if utf8 {
        Some(char::from_u32(wide as u32)?.encode_utf8(buffer).as_bytes())
    } else {
        buffer[0] = encode_wide(wide)?;
        Some(&buffer[..1])
    }
}
