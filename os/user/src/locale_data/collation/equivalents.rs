//! Sparse mapping from Unicode scalars to primary class representatives.

const MAGIC: &[u8] = b"DCPU32-EQUIV\x01";
const ROW_BYTES: usize = 6;

fn scalar(bytes: &[u8]) -> u32 {
    u32::from_le_bytes([bytes[0], bytes[1], bytes[2], 0])
}

pub(super) fn rows(table: &[u8]) -> Option<&[u8]> {
    let rows = table.strip_prefix(MAGIC)?;
    if rows.is_empty() || rows.len() % ROW_BYTES != 0 { return None; }
    let mut previous = 0;
    for row in rows.chunks_exact(ROW_BYTES) {
        let key = scalar(row);
        let first = scalar(&row[3..]);
        if key <= previous || first == 0 || first >= key
            || char::from_u32(key).is_none() || char::from_u32(first).is_none()
        {
            return None;
        }
        previous = key;
    }
    rows.chunks_exact(ROW_BYTES)
        .all(|row| {
            let first = scalar(&row[3..]);
            representative(rows, first) == first
        })
        .then_some(rows)
}

pub(super) fn representative(rows: &[u8], key: u32) -> u32 {
    let mut low = 0;
    let mut high = rows.len() / ROW_BYTES;
    while low < high {
        let index = low + (high - low) / 2;
        let row = &rows[index * ROW_BYTES..][..ROW_BYTES];
        match scalar(row).cmp(&key) {
            core::cmp::Ordering::Less => low = index + 1,
            core::cmp::Ordering::Greater => high = index,
            core::cmp::Ordering::Equal => return scalar(&row[3..]),
        }
    }
    key
}

#[cfg(test)]
mod tests {
    use crate::{locale_data::collation::CollationRecord, encoding::conversion::LocaleCodeset, pattern::Pattern};

    #[test]
    fn pattern_uses_primary_representatives_only_for_equivalence() {
        let table = b"DCPU32-EQUIV\x01a\0\0A\0\0\xe4\0\0A\0\0";
        let collation = CollationRecord::with_equivalents(LocaleCodeset::UTF8, table).unwrap();
        let matches = |pat: &str, input: &str| Pattern::posix(pat.as_bytes(), 0)
            .matches_with_collation(input.as_bytes(), collation).unwrap();
        assert!(matches("[[=a=]]", "ä"));
        assert!(!matches("[[=a=]]", "z"));
        assert!(!matches("[a]", "ä"));
        assert!(!matches("[[.a.]]", "ä"));
        assert!(CollationRecord::with_equivalents(LocaleCodeset::UTF8,
            b"DCPU32-EQUIV\x01a\0\0A\0\0\xe4\0\0a\0\0").is_none());
    }
}
