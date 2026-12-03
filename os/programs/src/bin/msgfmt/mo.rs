//! GNU MO revision 0, little-endian, with sorted original strings.
use alloc::{collections::BTreeMap, vec::Vec};

const MAGIC: u32 = 0x9504_12de;
const HEADER: usize = 7 * 4;
const RECORD: usize = 2 * 4;

pub(super) fn encode(entries: &BTreeMap<Vec<u8>, Vec<u8>>) -> Option<Vec<u8>> {
    let count = u32::try_from(entries.len()).ok()?;
    let originals = HEADER;
    let translations = originals.checked_add(entries.len().checked_mul(RECORD)?)?;
    let strings = translations.checked_add(entries.len().checked_mul(RECORD)?)?;
    let mut end = strings;
    for (original, translation) in entries {
        end = end.checked_add(original.len())?.checked_add(translation.len())?.checked_add(2)?;
    }
    u32::try_from(end).ok()?;
    let mut data = Vec::new();
    data.try_reserve_exact(end).ok()?;
    for word in [MAGIC, 0, count, originals as u32, translations as u32, 0, 0] {
        data.extend_from_slice(&word.to_le_bytes());
    }
    data.resize(strings, 0);
    for (table, use_orig) in [(originals, true), (translations, false)] {
        for (index, (original, translation)) in entries.iter().enumerate() {
            let bytes = if use_orig { original } else { translation };
            let record = table + index * RECORD;
            let offset = data.len() as u32;
            data[record..record + 4].copy_from_slice(&(bytes.len() as u32).to_le_bytes());
            data[record + 4..record + 8].copy_from_slice(&offset.to_le_bytes());
            data.extend_from_slice(bytes);
            data.push(0);
        }
    }
    Some(data)
}
