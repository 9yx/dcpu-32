//! Encoded-order intervals used by LC_COLLATE ellipses.

use super::{LocaleCodeset, MAX_LEVELS, scalar};

pub struct RangeWeights {
    /// Inclusive first ordinal in the interval.
    pub start: u32,
    /// Exclusive upper bound of the interval.
    pub end: u32,
    pub weights: [u16; MAX_LEVELS],
}

/// UTF-8 byte order agrees with Unicode scalar order. Legacy locale
/// encodings collate ellipses by their encoded byte values.
pub fn encoded_ordinal(codeset: LocaleCodeset, character: char) -> Option<u32> {
    if codeset.name() == b"UTF-8" {
        Some(character as u32)
    } else {
        codeset.charmap().encode_byte(character).map(u32::from)
    }
}

pub fn max_encoded_ordinal(codeset: LocaleCodeset) -> u32 {
    match codeset.name() {
        b"UTF-8" => char::MAX as u32,
        b"ASCII" => 127,
        _ => 255,
    }
}

pub(super) fn find(rows: &[u8], levels: usize, ordinal: u32) -> Option<&[u8]> {
    let stride = 8 + levels * 2;
    let (mut low, mut high) = (0, rows.len() / stride);
    while low < high {
        let mid = low + (high - low) / 2;
        let row = &rows[mid * stride..][..stride];
        if ordinal < scalar(row) {
            high = mid;
        } else if ordinal >= scalar(&row[4..]) {
            low = mid + 1;
        } else {
            return Some(&row[8..]);
        }
    }
    None
}
