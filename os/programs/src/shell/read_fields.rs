//! Field boundaries for the logical line consumed by the read builtin.

pub(super) fn split(
    bytes: &[u8],
    escaped: &[u8],
    ifs: &[u8],
    fields: &mut [(usize, usize)],
) {
    let separator = |index: usize| {
        escaped[index / 8] & (1 << (index % 8)) == 0 && ifs.contains(&bytes[index])
    };
    let whitespace = |index: usize| {
        matches!(bytes[index], b' ' | b'\t' | b'\n') && separator(index)
    };
    let mut cursor = 0;
    let (last, first) = fields.split_last_mut().expect("read requires variable operands");
    for field in first {
        while cursor < bytes.len() && whitespace(cursor) {
            cursor += 1;
        }
        let start = cursor;
        while cursor < bytes.len() && !separator(cursor) {
            cursor += 1;
        }
        *field = (start, cursor);

        // IFS white space immediately before a non-white IFS delimiter is
        // part of that delimiter. A non-white delimiter can end an empty field.
        while cursor < bytes.len() && whitespace(cursor) {
            cursor += 1;
        }
        if cursor < bytes.len() && separator(cursor) {
            cursor += 1;
        }
    }

    // The last variable gets the unsplit remainder with edge IFS white space removed.
    while cursor < bytes.len() && whitespace(cursor) {
        cursor += 1;
    }
    let mut end = bytes.len();
    while end > cursor && whitespace(end - 1) {
        end -= 1;
    }
    *last = (cursor, end);
}
