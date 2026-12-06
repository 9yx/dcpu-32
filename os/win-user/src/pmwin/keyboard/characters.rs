use super::alloc::vec::Vec;

use super::word;

const HEADER_BYTES: usize = 14;

enum Mapping {
    System([u8; 256]),
    Resource(Vec<u8>),
}

/// A character table maps the glyph IDs from a keyboard layout to a code page.
pub struct KeyboardCharacterTable {
    page: u16,
    mapping: Mapping,
}

impl KeyboardCharacterTable {
    pub fn system(page: u16, mut map: impl FnMut(u8) -> u8) -> Self {
        Self { page, mapping: Mapping::System(core::array::from_fn(|byte| map(byte as u8))) }
    }

    pub fn from_resource(module: &[u8], page: u16) -> Option<Self> {
        let data = dcpu32_ne_resources::os2::resource(module, 14, page).ok()??;
        let found = word(data, 4)?;
        if data.len() > u16::MAX as usize + 1 || found != page { return None; }
        Self::validate(data)?;
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(data.len()).ok()?;
        bytes.extend_from_slice(data);
        Some(Self { page, mapping: Mapping::Resource(bytes) })
    }

    fn validate(data: &[u8]) -> Option<()> {
        if data.len() < HEADER_BYTES || word(data, 0)? as usize != HEADER_BYTES || data.get(2..4)? != b"XC" {
            return None;
        }
        let (count, mut rows) = Self::rows(data)?;
        let mut last = None;
        for _ in 0..count {
            let (low, high, _, rest) = range(rows)?;
            if last.is_some_and(|last| low <= last) { return None; }
            last = Some(high);
            rows = rest;
        }
        Some(())
    }

    fn rows(data: &[u8]) -> Option<(u16, &[u8])> {
        let offset = usize::from(word(data, 8)?);
        if offset < HEADER_BYTES { return None; }
        Some((word(data, 6)?, data.get(offset..)?))
    }

    pub fn code_page(&self) -> u16 {
        self.page
    }

    pub fn character(&self, glyph: u16) -> Option<u16> {
        let character = match &self.mapping {
            Mapping::System(bytes) => u16::from(*bytes.get(usize::from(glyph))?),
            Mapping::Resource(data) => {
                let (count, mut rows) = Self::rows(data)?;
                let mut value = 0;
                for _ in 0..count {
                    let (low, high, characters, rest) = range(rows)?;
                    if glyph < low { break; }
                    if glyph <= high {
                        value = word(characters, usize::from(glyph - low) * 2)?;
                        break;
                    }
                    rows = rest;
                }
                value
            }
        };
        (character != 0).then_some(character)
    }
}

fn range(row: &[u8]) -> Option<(u16, u16, &[u8], &[u8])> {
    let low = word(row, 0)?;
    let high = word(row, 2)?;
    let count = usize::from(high.checked_sub(low)?) + 1;
    let (values, rest) = row.get(4..)?.split_at_checked(count * 2)?;
    Some((low, high, values, rest))
}
