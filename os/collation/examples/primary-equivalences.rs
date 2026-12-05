//! Produce the single-scalar primary equivalence classes for a built-in locale.

use dcpu32_collation::UnicodeCollator;
use std::{
    collections::HashMap,
    io::{self, Write},
};

fn equivalences(collator: &UnicodeCollator) -> Vec<[u8; 6]> {
    let mut representatives = HashMap::<Vec<u8>, u32>::new();
    let mut rows = Vec::new();
    let mut utf8 = [0; 4];
    let mut key = Vec::new();
    for ch in (1..=0x10ffff).filter_map(char::from_u32) {
        let scalar = ch as u32;
        key.clear();
        collator.append_key(ch.encode_utf8(&mut utf8), &mut key);
        if let Some(first) = representatives.get(key.as_slice()) {
            let mut row = [0; 6];
            row[..3].copy_from_slice(&scalar.to_le_bytes()[..3]);
            row[3..].copy_from_slice(&first.to_le_bytes()[..3]);
            rows.push(row);
        } else {
            representatives.insert(key.clone(), scalar);
        }
    }
    rows
}

fn main() -> io::Result<()> {
    let rows = equivalences(&UnicodeCollator::root_primary());
    // The guest can share one file as long as both ICU4X profiles have the
    // same classes. Detect a change when upgrading the pinned ICU4X data.
    if rows != equivalences(&UnicodeCollator::russian_primary()) {
        return Err(io::Error::other("root and Russian primary equivalence classes differ"));
    }

    let mut output = io::BufWriter::new(io::stdout().lock());
    output.write_all(b"DCPU32-EQUIV\x01")?;
    for row in rows {
        output.write_all(&row)?;
    }
    output.flush()
}
