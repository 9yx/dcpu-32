use core::ops::Range;

pub const MAX_ENTRY: usize = 32768;
const HEADER_SIZE: usize = 12;

pub struct Layout {
    flags: Range<usize>,
    numbers: Range<usize>,
    offsets: Range<usize>,
    strings: Range<usize>,
    number_width: usize,
}

impl Layout {
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        if bytes.len() > MAX_ENTRY {
            return None;
        }
        let number_width = match short(bytes, 0)? {
            0o432 => 2,
            0o1036 => 4,
            _ => return None,
        };
        let names = usize::try_from(short(bytes, 2)?).ok()?;
        let flags = usize::try_from(short(bytes, 4)?).ok()?;
        let numbers = usize::try_from(short(bytes, 6)?).ok()?;
        let offsets = usize::try_from(short(bytes, 8)?).ok()?;
        let strings = usize::try_from(short(bytes, 10)?).ok()?;
        if !(2..=128).contains(&names) {
            return None;
        }
        let name_end = HEADER_SIZE + names;
        let names = bytes.get(HEADER_SIZE..name_end)?;
        if names.last() != Some(&0) || names[..names.len() - 1].contains(&0) {
            return None;
        }
        let flag_end = name_end + flags;
        let number_start = (flag_end + 1) & !1;
        let offset_start = number_start + numbers * number_width;
        let string_start = offset_start + offsets * 2;
        let end = string_start + strings;
        bytes.get(..end)?;
        let layout = Self {
            flags: name_end..flag_end,
            numbers: number_start..offset_start,
            offsets: offset_start..string_start,
            strings: string_start..end,
            number_width,
        };
        let last_nul = bytes[layout.strings.clone()].iter().rposition(|&byte| byte == 0);
        for index in 0..offsets {
            let raw = short(bytes, offset_start + index * 2)?;
            if raw < -2 || (raw >= 0 && last_nul.is_none_or(|last| raw as usize > last)) {
                return None;
            }
        }
        Some(layout)
    }

    pub fn names<'a>(&self, bytes: &'a [u8]) -> &'a [u8] {
        &bytes[HEADER_SIZE..self.flags.start]
    }

    pub fn flag(&self, bytes: &[u8], index: usize) -> bool {
        bytes[self.flags.clone()].get(index) == Some(&1)
    }

    pub fn number(&self, bytes: &[u8], index: usize) -> Option<i32> {
        let start = index.checked_mul(self.number_width)?;
        let raw = bytes[self.numbers.clone()].get(start..start.checked_add(self.number_width)?)?;
        let value = if self.number_width == 2 {
            i32::from(i16::from_le_bytes(raw.try_into().ok()?))
        } else {
            i32::from_le_bytes(raw.try_into().ok()?)
        };
        (value >= 0).then_some(value)
    }

    pub fn string<'a>(&self, bytes: &'a [u8], index: usize) -> Option<&'a [u8]> {
        let offset = usize::try_from(short(&bytes[self.offsets.clone()], index.checked_mul(2)?)?).ok()?;
        let suffix = bytes[self.strings.clone()].get(offset..)?;
        let end = suffix.iter().position(|&byte| byte == 0)?;
        Some(&suffix[..=end])
    }
}

fn short(bytes: &[u8], pos: usize) -> Option<i16> {
    Some(i16::from_le_bytes(bytes.get(pos..pos.checked_add(2)?)?.try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_aligned_sections_in_both_number_formats() {
        let legacy = [
            0x1a, 1, 3, 0, 2, 0, 1, 0, 2, 0, 2, 0, b'v', b't', 0,
            0, 1, 0, 80, 0, 0xff, 0xff, 0, 0, b'x', 0,
        ];
        let entry = Layout::parse(&legacy).unwrap();
        assert_eq!(legacy.len(), 26);
        assert_eq!(entry.names(&legacy), b"vt\0");
        assert!(entry.flag(&legacy, 1));
        assert_eq!(entry.number(&legacy, 0), Some(80));
        assert_eq!(entry.string(&legacy, 0), None);
        assert_eq!(entry.string(&legacy, 1), Some(b"x\0".as_slice()));

        let wide = [0x1e, 2, 2, 0, 0, 0, 1, 0, 0, 0, 0, 0, b't', 0, 0, 0, 1, 0];
        let entry = Layout::parse(&wide).unwrap();
        assert_eq!(entry.names(&wide), b"t\0");
        assert!(!entry.flag(&wide, 0));
        assert_eq!(entry.number(&wide, 0), Some(65536));
        assert_eq!(entry.number(&wide, 1), None);
    }

    #[test]
    fn rejects_truncation_and_invalid_string_table_offsets() {
        let mut bytes = [
            0x1a, 1, 2, 0, 0, 0, 0, 0, 1, 0, 2, 0, b't', 0, 0, 0, b'x', 0,
        ];
        for length in 0..bytes.len() {
            assert!(Layout::parse(&bytes[..length]).is_none());
        }
        assert!(Layout::parse(&bytes).is_some());
        bytes[14] = 2;
        assert!(Layout::parse(&bytes).is_none());
        bytes[14] = 0;
        bytes[17] = b'y';
        assert!(Layout::parse(&bytes).is_none());
    }
}
