use dcpu32_ne_resources::{os2, InvalidResource};

/// Numbered PM text resources stored in OS/2 NE modules.
pub enum TextResource {
    String,
    Message,
}

impl TextResource {
    fn find(self, module: &[u8], id: u16) -> Result<Option<&[u8]>, InvalidResource> {
        let kind = match self {
            Self::String => 5,
            Self::Message => 10,
        };
        let Some(block) = os2::resource(module, kind, id / 16 + 1)? else { return Ok(None); };
        // The block's code page precedes the length-prefixed entries.
        let mut bytes = block.get(2..).ok_or(InvalidResource)?;
        let mut text = &[][..];
        for _ in 0..=id % 16 {
            let (&len, tail) = bytes.split_first().ok_or(InvalidResource)?;
            (text, bytes) = tail.split_at_checked(usize::from(len)).ok_or(InvalidResource)?;
        }
        Ok(Some(text))
    }

    pub fn load(self, module: &[u8], id: u16, output: &mut [u8]) -> Result<u32, InvalidResource> {
        let Some(text) = self.find(module, id)? else { return Ok(0); };
        Ok(crate::resources::copy_c_string(text, output))
    }
}

/// Replace percent escapes in a string. A replacement callback receives the
/// remaining space including the terminator and returns its length without it.
pub fn substitute_strings(
    mut source: &[u8], output: &mut [u8],
    mut replacement: impl FnMut(u8, &mut [u8]) -> Option<usize>,
) -> usize {
    if output.is_empty() { return 0; }
    let mut used = 0;
    while let Some((&byte, rest)) = source.split_first() {
        if used == output.len() - 1 { break; }
        source = rest;
        if byte == b'%' {
            match rest.first().copied() {
                Some(b'%') => source = &rest[1..],
                Some(digit @ b'0'..=b'9') => {
                    let available = &mut output[used..];
                    if let Some(length) = replacement(digit - b'0', available) {
                        used += length.min(available.len() - 1);
                        source = &rest[1..];
                        continue;
                    }
                }
                _ => (),
            }
        }
        output[used] = byte;
        used += 1;
    }
    output[used] = 0;
    used
}
