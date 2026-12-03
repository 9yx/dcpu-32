//! GNU gencat catalogs: native-endian header, two index planes, then strings.

pub const DEFAULT_SET: u32 = 1;
pub(crate) mod mo;

pub const SET_MAX: u32 = i32::MAX as u32;
pub const MESSAGE_MAX: u32 = i32::MAX as u32;
pub const TEXT_MAX: usize = 65_535;

pub const MAGIC: u32 = 0x9604_08de;
pub const HEADER: usize = 12;
pub const ENTRY: usize = 12;

#[derive(Clone, Copy)]
pub struct Layout {
    columns: usize,
    depth: usize,
    text: usize,
}

pub fn word(bytes: &[u8]) -> u32 {
    u32::from_le_bytes(bytes[..4].try_into().unwrap())
}

impl Layout {
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let header = bytes.get(..HEADER)?;
        let decode: fn(&[u8]) -> u32 = match word(header) {
            MAGIC => word,
            value if value.swap_bytes() == MAGIC => |bytes| word(bytes).swap_bytes(),
            _ => return None,
        };
        let columns = decode(&header[4..]) as usize;
        let depth = decode(&header[8..]) as usize;
        if columns == 0 || depth == 0 {
            return None;
        }
        let table = columns.checked_mul(depth)?.checked_mul(ENTRY)?;
        let text = HEADER.checked_add(table.checked_mul(2)?)?;
        let strings = bytes.get(text..)?;

        // A terminal NUL bounds every validated message offset, even when
        // hostile input uses the same long string for many table entries.
        for entry in bytes[HEADER..HEADER + table].chunks_exact(ENTRY) {
            if word(entry) != 0
                && (word(&entry[8..]) as usize >= strings.len() || strings.last() != Some(&0))
            {
                return None;
            }
        }
        Some(Self {
            columns,
            depth,
            text,
        })
    }

    pub fn columns(self) -> usize { self.columns }

    pub fn text_offset(self) -> usize { self.text }

    /// The catalog bytes must be the same immutable buffer validated by parse.
    pub(crate) fn find(self, bytes: &[u8], set: i32, message: i32) -> Option<usize> {
        if set <= 0 || message <= 0 {
            return None;
        }
        // Zero marks an empty slot. The generator stores set IDs plus one.
        let key = set as u32 + 1;
        let message = message as u32;
        let col = key.wrapping_mul(message) as usize % self.columns;
        for row in 0..self.depth {
            let at = HEADER + (row * self.columns + col) * ENTRY;
            let entry = bytes.get(at..at + ENTRY)?;
            if word(entry) == key && word(&entry[4..]) == message {
                return self
                    .text
                    .checked_add(word(&entry[8..]) as usize)
                    .filter(|&at| at < bytes.len());
            }
        }
        None
    }
}

pub(crate) fn expand<'a>(
    template: &[u8],
    name: &[u8],
    locale: &[u8],
    output: &'a mut [u8],
) -> Option<&'a [u8]> {
    fn split(bytes: &[u8], separator: u8) -> (&[u8], &[u8]) {
        match bytes.iter().position(|&byte| byte == separator) {
            Some(at) => (&bytes[..at], &bytes[at + 1..]),
            None => (bytes, &[]),
        }
    }

    let (base, _) = split(locale, b'@');
    let (language_territory, codeset) = split(base, b'.');
    let (language, territory) = split(language_territory, b'_');
    let mut input = if template.is_empty() { b"%N" } else { template };
    let mut used = 0;
    while let Some((&byte, rest)) = input.split_first() {
        let mut next = rest;
        let value: &[u8] = if byte == b'%' {
            let (&code, remaining) = rest.split_first()?;
            next = remaining;
            match code {
                b'N' => name,
                b'L' => locale,
                b'l' => language,
                b't' => territory,
                b'c' => codeset,
                b'%' => b"%",
                _ => return None,
            }
        } else {
            &input[..1]
        };
        let end = used + value.len();
        output.get_mut(used..end)?.copy_from_slice(value);
        used = end;
        input = next;
    }
    Some(&output[..used])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_validates_tables_and_following_text() {
        let mut bytes = [0; HEADER + ENTRY * 2 + 3];
        bytes[..4].copy_from_slice(&MAGIC.to_be_bytes());
        bytes[4..8].copy_from_slice(&1_u32.to_be_bytes());
        bytes[8..12].copy_from_slice(&1_u32.to_be_bytes());
        bytes[12..16].copy_from_slice(&2_u32.to_le_bytes());
        bytes[16..20].copy_from_slice(&7_u32.to_le_bytes());
        bytes[24..28].copy_from_slice(&2_u32.to_be_bytes());
        bytes[28..32].copy_from_slice(&7_u32.to_be_bytes());
        bytes[36..].copy_from_slice(b"ok\0");
        let layout = Layout::parse(&bytes).unwrap();
        assert_eq!(layout.find(&bytes, 1, 7), Some(36));
        assert_eq!(layout.find(&bytes, 2, 7), None);
        assert!(Layout::parse(&bytes[..38]).is_none());
        bytes[20..24].copy_from_slice(&3_u32.to_le_bytes());
        assert!(Layout::parse(&bytes).is_none());
        bytes[4..8].fill(0xff);
        assert!(Layout::parse(&bytes).is_none());
    }

    #[test]
    fn catalog_path_expands_locale_parts_and_empty_templates() {
        let mut output = [0; 128];
        assert_eq!(
            expand(
                b"/%L/%l/%t/%c/%%/%N",
                b"cat",
                b"ru_RU.UTF-8@custom",
                &mut output
            ),
            Some(b"/ru_RU.UTF-8@custom/ru/RU/UTF-8/%/cat".as_slice()),
        );
        assert_eq!(
            expand(b"", b"cat", b"C", &mut output),
            Some(b"cat".as_slice())
        );
        assert_eq!(expand(b"/%N", b"cat", b"C", &mut output[..3]), None);
    }
}
