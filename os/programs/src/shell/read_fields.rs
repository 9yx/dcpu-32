//! Field boundaries for the logical line consumed by the read builtin.

use super::ifs::{self, Ifs};

pub(super) fn split(
    bytes: &[u8],
    escaped: &[u8],
    ifs: Ifs<'_>,
    fields: &mut [(usize, usize)],
) {
    let separator = |start: usize, unit: &[u8]| {
        ifs.contains(unit) && (start..start + unit.len()).all(|index| {
            escaped.get(index / 8).is_none_or(|&mask| mask & (1 << (index % 8)) == 0)
        })
    };
    let whitespace = |index: usize| {
        let byte = &bytes[index..index + 1];
        ifs::whitespace(byte) && separator(index, byte)
    };
    let mut cursor = 0;
    let (last, first) = fields.split_last_mut().expect("read requires variable operands");
    let mut next = || {
        while cursor < bytes.len() && whitespace(cursor) {
            cursor += 1;
        }
        let start = cursor;
        while cursor < bytes.len() {
            let unit = ifs.unit(&bytes[cursor..]);
            if separator(cursor, unit) {
                break;
            }
            cursor += unit.len();
        }
        let end = cursor;

        // IFS white space immediately before a non-white IFS delimiter
        // belongs to that delimiter.
        while cursor < bytes.len() && whitespace(cursor) {
            cursor += 1;
        }
        if cursor < bytes.len() {
            let unit = ifs.unit(&bytes[cursor..]);
            if separator(cursor, unit) {
                cursor += unit.len();
            }
        }
        (start, end)
    };
    for field in first {
        *field = next();
    }
    // The last variable gets the unsplit remainder with only IFS whitespace removed.
    while cursor < bytes.len() && whitespace(cursor) {
        cursor += 1;
    }
    let mut end = bytes.len();
    while end > cursor && whitespace(end - 1) {
        end -= 1;
    }
    *last = (cursor, end);
}
