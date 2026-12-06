//! Compare bytes and share diff formatting between commands.
use alloc::vec::Vec;
use dcpu32_user::stat::Timespec;

use super::{changes::{self, Change, push}, lines::BufferedOutput, render::{self, File, Format}};

pub(super) enum Difference<'a> {
    Same,
    Binary,
    Text { before: Vec<&'a [u8]>, after: Vec<&'a [u8]>, edits: Vec<Change> },
}

pub(super) fn files<'a>(
    before: &'a [u8], after: &'a [u8], format: Format, space: bool,
) -> Result<Difference<'a>, u32> {
    if before == after { return Ok(Difference::Same); }
    let ed = matches!(format, Format::Ed | Format::Forward);
    let nontext = |bytes: &[u8]| bytes.contains(&0) || (ed && !bytes.is_empty() && !bytes.ends_with(b"\n"));
    if nontext(before) || nontext(after) { return Ok(Difference::Binary); }
    let before = file_lines(before)?;
    let after = file_lines(after)?;
    let edits = changes::between(before.len(), after.len(), |i, j| {
        if space { equal_blanks(before[i], after[j]) } else { before[i] == after[j] }
    })?;
    if edits.is_empty() { Ok(Difference::Same) } else { Ok(Difference::Text { before, after, edits }) }
}

impl Difference<'_> {
    pub fn write(
        &self, output: &mut BufferedOutput, format: Format, timezone: &[u8],
        (left, left_stamp): (&[u8], Timespec), (right, right_stamp): (&[u8], Timespec),
    ) -> Result<(), u32> {
        match self {
            Self::Same => Ok(()),
            Self::Binary => {
                for part in [b"Binary files ".as_slice(), left, b" and ", right, b" differ\n"] {
                    output.append(part)?;
                }
                Ok(())
            }
            Self::Text { before, after, edits } => render::write(
                output, format, timezone,
                File { name: left, stamp: left_stamp, lines: before },
                File { name: right, stamp: right_stamp, lines: after },
                edits,
            ),
        }
    }
}

fn file_lines(bytes: &[u8]) -> Result<Vec<&[u8]>, u32> {
    let mut lines = Vec::new();
    for line in bytes.split_inclusive(|&byte| byte == b'\n') {
        push(&mut lines, line)?;
    }
    Ok(lines)
}

fn whitespace(byte: u8) -> bool {
    byte.is_ascii_whitespace() || byte == 11
}

fn equal_blanks(before: &[u8], after: &[u8]) -> bool {
    let a = before.strip_suffix(b"\n");
    let b = after.strip_suffix(b"\n");
    if a.is_some() != b.is_some() {
        return false;
    }
    normalized(a.unwrap_or(before)).eq(normalized(b.unwrap_or(after)))
}

fn normalized(bytes: &[u8]) -> impl Iterator<Item = u8> + '_ {
    let end = bytes.iter().rposition(|&byte| !whitespace(byte)).map_or(0, |index| index + 1);
    let mut was_space = false;
    bytes[..end].iter().filter_map(move |&byte| {
        let space = whitespace(byte);
        let repeated = space && was_space;
        was_space = space;
        (!repeated).then_some(if space { b' ' } else { byte })
    })
}

pub(super) fn decimal(bytes: &[u8]) -> Option<usize> {
    if bytes.is_empty() {
        return None;
    }
    bytes.iter().try_fold(0usize, |value, &byte| {
        let digit = byte.checked_sub(b'0').filter(|&digit| digit < 10)?;
        value.checked_mul(10)?.checked_add(usize::from(digit))
    })
}
