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
