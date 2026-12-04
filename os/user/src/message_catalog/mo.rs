//! GNU MO revision 0 in either byte order.
mod plural;

pub(crate) const FILE_SUFFIX: &[u8] = b".mo";
const MAGIC: u32 = 0x9504_12de;
const HEADER: usize = 28;
const ENTRY: usize = 8;

#[derive(Clone, Copy)]
pub(crate) struct Layout {
    big_endian: bool,
    originals: usize,
    translations: usize,
    count: usize,
}

impl Layout {
    pub(crate) fn parse(bytes: &[u8]) -> Option<Self> {
        let header = bytes.get(..HEADER)?;
        let magic = u32::from_le_bytes(header[..4].try_into().ok()?);
        let big_endian = match magic {
            MAGIC => false,
            value if value.swap_bytes() == MAGIC => true,
            _ => return None,
        };
        let mut layout = Self { big_endian, originals: 0, translations: 0, count: 0 };
        if layout.word(header.get(4..)?)? != 0 {
            return None;
        }
        layout.count = layout.word(header.get(8..)?)? as usize;
        layout.originals = layout.word(header.get(12..)?)? as usize;
        layout.translations = layout.word(header.get(16..)?)? as usize;
        let table = layout.count.checked_mul(ENTRY)?;
        bytes.get(layout.originals..layout.originals.checked_add(table)?)?;
        bytes.get(layout.translations..layout.translations.checked_add(table)?)?;
        Some(layout)
    }

    fn word(self, bytes: &[u8]) -> Option<u32> {
        let bytes = bytes.get(..4)?.try_into().ok()?;
        Some(if self.big_endian { u32::from_be_bytes(bytes) } else { u32::from_le_bytes(bytes) })
    }

    fn record(self, bytes: &[u8], table: usize, index: usize) -> Option<&[u8]> {
        let slot = table.checked_add(index.checked_mul(ENTRY)?)?;
        let record = bytes.get(slot..slot.checked_add(ENTRY)?)?;
        let length = self.word(record)? as usize;
        let offset = self.word(&record[4..])? as usize;
        let end = offset.checked_add(length)?;
        if *bytes.get(end)? != 0 {
            return None;
        }
        bytes.get(offset..end)
    }

    pub(crate) fn find<'a>(self, bytes: &'a [u8], key: &[u8]) -> Option<&'a [u8]> {
        let (mut low, mut high) = (0, self.count);
        while low < high {
            let at = low + (high - low) / 2;
            let stored = self.record(bytes, self.originals, at)?;
            let singular = stored.split(|&byte| byte == 0).next()?;
            match singular.cmp(key) {
                core::cmp::Ordering::Less => low = at + 1,
                core::cmp::Ordering::Greater => high = at,
                core::cmp::Ordering::Equal => return self.record(bytes, self.translations, at),
            }
        }
        None
    }

    pub(crate) fn charset(self, bytes: &[u8]) -> Option<&[u8]> {
        let header = self.find(bytes, b"")?;
        let content_type = header_field(header, b"Content-Type")?;
        for parameter in content_type.split(|&byte| byte == b';').skip(1) {
            let Some((key, value)) = split_at_byte(parameter, b'=') else { continue; };
            if key.trim_ascii().eq_ignore_ascii_case(b"charset") {
                let value = value.trim_ascii();
                return Some(value.strip_prefix(b"\"")
                    .and_then(|value| value.strip_suffix(b"\"")).unwrap_or(value));
            }
        }
        None
    }

    pub(crate) fn translated<'a>(self, bytes: &'a [u8], key: &[u8], n: Option<u32>) -> Option<&'a [u8]> {
        let form = match n {
            None => 0,
            Some(n) => {
                let header = self.find(bytes, b"");
                match header.and_then(|header| header_field(header, b"Plural-Forms")) {
                    Some(forms) => plural::evaluate(forms, n)? as usize,
                    None => usize::from(n != 1),
                }
            }
        };
        self.find(bytes, key)?.split(|&byte| byte == 0).nth(form)
    }
}

fn header_field<'a>(header: &'a [u8], field: &[u8]) -> Option<&'a [u8]> {
    header.split(|&byte| byte == b'\n').find_map(|line| {
        let (name, value) = split_at_byte(line, b':')?;
        name.trim_ascii().eq_ignore_ascii_case(field).then(|| value.trim_ascii())
    })
}

fn split_at_byte(bytes: &[u8], separator: u8) -> Option<(&[u8], &[u8])> {
    let split = bytes.iter().position(|&byte| byte == separator)?;
    Some((&bytes[..split], &bytes[split + 1..]))
}
