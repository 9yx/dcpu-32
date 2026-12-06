//! OS/2 Presentation Manager dialog templates.

use dcpu32_ne_resources::{os2, InvalidResource};

const RT_DIALOG: u16 = 4;
const HEADER_BYTES: usize = 14;
const ITEM_BYTES: usize = 30;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DialogClass<'a> {
    System(u16),
    Named(&'a [u8]),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DialogItem<'a> {
    pub id: u16,
    pub children: u16,
    pub class: DialogClass<'a>,
    pub text: &'a [u8],
    pub style: u32,
    /// Lower-left position and extents in dialog units.
    pub position: [i16; 4],
    /// Class-specific bytes beginning at this offset in the template. The
    /// control class defines their structure and length.
    pub control_data: Option<&'a [u8]>,
    pub presentation: Option<&'a [u8]>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DialogTemplate<'a> {
    bytes: &'a [u8],
    entries: &'a [u8],
    pub code_page: u16,
    pub focus_index: Option<u16>,
}

impl<'a> DialogTemplate<'a> {
    pub fn from_module(module: &'a [u8], id: u16) -> Result<Option<Self>, InvalidResource> {
        os2::resource(module, RT_DIALOG, id)?.map(Self::parse).transpose()
    }

    pub fn parse(bytes: &'a [u8]) -> Result<Self, InvalidResource> {
        let header = bytes.get(..HEADER_BYTES).ok_or(InvalidResource)?;
        let bytes = bytes.get(..usize::from(word(header, 0))).ok_or(InvalidResource)?;
        let start = usize::from(word(header, 6));
        if start < HEADER_BYTES || word(header, 8) != 1 {
            return Err(InvalidResource);
        }

        // Every item consumes one pending slot and declares its direct
        // children. The root is the only pending slot before the first item.
        let mut pending = 1;
        let mut end = start;
        while pending != 0 {
            let item = bytes.get(end..end + ITEM_BYTES).ok_or(InvalidResource)?;
            pending = pending - 1 + usize::from(word(item, 2));
            end += ITEM_BYTES;
        }
        let entries = &bytes[start..end];
        let focus = word(header, 10);
        let focus_index = (focus != u16::MAX).then_some(focus);
        if focus_index.is_some_and(|index| usize::from(index) >= entries.len() / ITEM_BYTES) {
            return Err(InvalidResource);
        }

        for item in entries.chunks_exact(ITEM_BYTES) {
            for (length, offset) in [(word(item, 4), word(item, 6)), (word(item, 8), word(item, 10))] {
                if length != 0 {
                    let start = usize::from(offset);
                    if start < end || start + usize::from(length) > bytes.len() {
                        return Err(InvalidResource);
                    }
                }
            }
            for offset in [word(item, 26), word(item, 28)] {
                if !matches!(offset, 0 | u16::MAX) {
                    let start = usize::from(offset);
                    if start < end || start >= bytes.len() {
                        return Err(InvalidResource);
                    }
                }
            }
        }

        Ok(Self { bytes, entries, code_page: word(header, 4), focus_index })
    }

    /// The root and descendants in template order. A subtree immediately
    /// follows its parent.
    pub fn items(self) -> impl ExactSizeIterator<Item = DialogItem<'a>> + 'a {
        self.entries.chunks_exact(ITEM_BYTES).map(move |item| {
            let counted = |length, offset| {
                let length = usize::from(word(item, length));
                if length == 0 { return &[][..]; }
                let offset = usize::from(word(item, offset));
                &self.bytes[offset..offset + length]
            };
            let payload = |field| {
                let offset = word(item, field);
                (!matches!(offset, 0 | u16::MAX)).then(|| &self.bytes[usize::from(offset)..])
            };
            let class = if word(item, 4) == 0 {
                DialogClass::System(word(item, 6))
            } else {
                DialogClass::Named(counted(4, 6))
            };
            DialogItem {
                id: word(item, 24),
                children: word(item, 2),
                class,
                text: counted(8, 10),
                style: u32::from_le_bytes(item[12..16].try_into().unwrap()),
                position: [16, 18, 20, 22].map(|offset| word(item, offset) as i16),
                presentation: payload(26),
                control_data: payload(28),
            }
        })
    }
}

fn word(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

/// PM's system font has an eight-pixel character cell.
pub fn dialog_point(point: crate::Point, to_pixels: bool) -> crate::Point {
    let (numerator, denominator) = if to_pixels { (8, 4) } else { (4, 8) };
    crate::Point::new((i32::from(point.x as i16) * numerator + denominator / 2) / denominator,
        (i32::from(point.y as i16) * 8 + 4) / 8)
}
