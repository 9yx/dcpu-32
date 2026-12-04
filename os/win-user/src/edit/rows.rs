use crate::{Name, OemLeadBytes};

use super::MAX_EDIT_BYTES;

pub(super) const SOFT_BREAK: &[u8] = b"\r\r\n";

#[derive(Clone, Copy)]
pub(super) struct RowLayout {
    pub(super) columns: Option<usize>,
    pub(super) lead_bytes: OemLeadBytes,
}

pub(super) struct EditRow {
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) next: usize,
}

impl EditRow {
    pub(super) fn len(&self) -> usize {
        self.end - self.start
    }
}

impl RowLayout {
    pub(super) fn rows(self, text: &[u8]) -> impl Iterator<Item = EditRow> + '_ {
        let mut start = 0;
        let mut hard_end = 0;
        let mut next_hard = 0;
        core::iter::from_fn(move || {
            if start > text.len() {
                return None;
            }
            if start == next_hard {
                if let Some(newline) = text[start..].iter().position(|&byte| byte == b'\n') {
                    let newline = start + newline;
                    next_hard = newline + 1;
                    let line = &text[start..next_hard];
                    let delimiter = if line.ends_with(SOFT_BREAK) {
                        SOFT_BREAK.len()
                    } else if line.ends_with(b"\r\n") {
                        2
                    } else {
                        1
                    };
                    hard_end = next_hard - delimiter;
                } else {
                    hard_end = text.len() - usize::from(text[start..].ends_with(b"\r"));
                    next_hard = text.len() + 1;
                }
            }
            let end = match self.columns {
                Some(columns) if hard_end - start > columns => {
                    start + self.wrap_at(&text[start..hard_end], columns)
                }
                _ => hard_end,
            };
            let next = if end == hard_end { next_hard } else { end };
            let row = EditRow { start, end, next };
            start = next;
            Some(row)
        })
    }

    pub(super) fn format_breaks(self, text: &[u8]) -> Option<Name<MAX_EDIT_BYTES>> {
        let mut rows = self.rows(text);
        if self.columns.is_none() || rows.next()?.next >= text.len() {
            return None;
        }
        let mut output = Name::EMPTY;
        let mut copied = 0;
        let mut append = |bytes: &[u8]| {
            let end = output.len + bytes.len();
            output.bytes.get_mut(output.len..end)?.copy_from_slice(bytes);
            output.len = end;
            Some(())
        };
        for row in self.rows(text) {
            if row.next != row.end || row.end <= copied {
                continue;
            }
            // The marker follows spaces at the beginning of the next row.
            let spaces = text[row.end..].iter().take_while(|&&byte| byte == b' ').count();
            let position = row.end + spaces;
            append(&text[copied..position])?;
            append(SOFT_BREAK)?;
            copied = position;
        }
        append(&text[copied..])?;
        Some(output)
    }

    pub(super) fn remove_breaks(text: &mut Name<MAX_EDIT_BYTES>) {
        let mut read = 0;
        let mut write = 0;
        while read < text.len {
            if text.bytes[read..text.len].starts_with(SOFT_BREAK) {
                read += SOFT_BREAK.len();
            } else {
                text.bytes[write] = text.bytes[read];
                write += 1;
                read += 1;
            }
        }
        text.len = write;
    }

    fn wrap_at(self, bytes: &[u8], columns: usize) -> usize {
        if self.lead_bytes != OemLeadBytes::SINGLE_BYTE {
            let mut end = 0;
            while end < columns {
                let width = 1 + usize::from(self.lead_bytes.edit_lead_byte(bytes[end]) && end + 1 < bytes.len());
                if end + width > columns {
                    // A field narrower than one double-byte symbol still fits one row.
                    return if end == 0 { width } else { end };
                }
                end += width;
            }
            return end;
        }

        // OEM 11:1224 takes complete words that fit and attaches their following
        // spaces to the same row. The first overlong word is split at the limit.
        let mut end = 0;
        loop {
            let word = bytes[end..].iter().position(|&byte| byte == b' ').unwrap_or(bytes.len() - end);
            let word_end = end + word;
            if end == 0 && word_end >= columns {
                return columns;
            }
            if word_end > columns {
                return end;
            }
            end = word_end;
            while bytes.get(end) == Some(&b' ') {
                end += 1;
            }
            if end >= columns || end == bytes.len() {
                return end;
            }
        }
    }
}
