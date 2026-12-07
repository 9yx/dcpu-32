//! Compare bytes and share diff formatting between commands.
use alloc::vec::Vec;
use dcpu32_user::{
    calendar::TimeZone,
    encoding::case::CaseMapping,
    ffi::{iswspace, locale_regex_case, select_environment_ctype},
    stat::Timespec,
};

use super::{changes::{self, Change, push}, lines::BufferedOutput, render::{self, File, Format}};

pub(super) enum Difference<'a> {
    Same,
    Binary,
    Text { before: Vec<&'a [u8]>, after: Vec<&'a [u8]>, edits: Vec<Change> },
}

pub(super) fn whitespace_locale(enabled: bool) -> Option<CaseMapping> {
    enabled.then(|| {
        let _ = unsafe { select_environment_ctype() };
        locale_regex_case()
    })
}

pub(super) fn files<'a>(
    before: &'a [u8], after: &'a [u8], format: Format, ctype: Option<CaseMapping>,
) -> Result<Difference<'a>, u32> {
    if before == after { return Ok(Difference::Same); }
    let ed = matches!(format, Format::Ed | Format::Forward);
    let nontext = |bytes: &[u8]| bytes.contains(&0) || (ed && !bytes.is_empty() && !bytes.ends_with(b"\n"));
    if nontext(before) || nontext(after) { return Ok(Difference::Binary); }
    let before = file_lines(before)?;
    let after = file_lines(after)?;
    let edits = changes::between(before.len(), after.len(), |i, j| {
        before[i] == after[j] || ctype.is_some_and(|ctype| equal_blanks(before[i], after[j], ctype))
    })?;
    if edits.is_empty() { Ok(Difference::Same) } else { Ok(Difference::Text { before, after, edits }) }
}

impl Difference<'_> {
    pub fn write(
        &self, output: &mut BufferedOutput, format: Format, zone: Option<&TimeZone<'_>>,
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
                output, format, zone,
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

fn equal_blanks(before: &[u8], after: &[u8], ctype: CaseMapping) -> bool {
    let a = before.strip_suffix(b"\n");
    let b = after.strip_suffix(b"\n");
    if a.is_some() != b.is_some() {
        return false;
    }
    normalized(a.unwrap_or(before), ctype).eq(normalized(b.unwrap_or(after), ctype))
}

// An empty slice represents a run of whitespace before a non-space character.
fn normalized(mut bytes: &[u8], ctype: CaseMapping) -> impl Iterator<Item = &[u8]> {
    core::iter::from_fn(move || {
        let mut space = false;
        while !bytes.is_empty() {
            let (width, is_space) = ctype.decode(bytes)
                .map_or((1, false), |(ch, width)| (width, iswspace(ch as u32) != 0));
            if is_space {
                space = true;
                bytes = &bytes[width..];
            } else if space {
                return Some(b"".as_slice());
            } else {
                let (character, rest) = bytes.split_at(width);
                bytes = rest;
                return Some(character);
            }
        }
        None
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
