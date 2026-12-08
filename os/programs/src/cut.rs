//! POSIX selection lists and per-line selection.
extern crate alloc;

use alloc::vec::Vec;
use core::ops::Range;
use dcpu32_user::encoding::conversion::LocaleCodeset;
use crate::fields::{blank_fields, Decode};

pub enum Mode<'a> {
    Bytes,
    Characters { codeset: LocaleCodeset, by_last_byte: bool },
    Fields { delimiter: &'a [u8], suppress_undelimited: bool },
}

pub fn ranges(list: &[u8], decode: &Decode<'_>) -> Option<Vec<Range<u64>>> {
    let mut ranges: Vec<Range<u64>> = Vec::new();
    for group in list.split(|&byte| byte == b',') {
        let start = ranges.len();
        for item in blank_fields(group, decode) {
            ranges.try_reserve(1).ok()?;
            ranges.push(range(item)?);
        }
        if ranges.len() == start {
            return None;
        }
    }

    ranges.sort_unstable_by_key(|range| range.start);
    let mut used = 0;
    for index in 0..ranges.len() {
        let current = ranges[index].clone();
        if used != 0 && current.start <= ranges[used - 1].end {
            ranges[used - 1].end = ranges[used - 1].end.max(current.end);
        } else {
            ranges[used] = current;
            used += 1;
        }
    }
    ranges.truncate(used);
    Some(ranges)
}

fn range(item: &[u8]) -> Option<Range<u64>> {
    let mut bounds = item.splitn(2, |&byte| byte == b'-');
    let first = bounds.next()?;
    let (low, high) = match bounds.next() {
        None => {
            let position = number(first)?;
            (position, position)
        }
        Some(b"") => (number(first)?, u64::MAX),
        Some(last) => (if first.is_empty() { 1 } else { number(first)? }, number(last)?),
    };
    (low <= high).then_some(low - 1..high)
}

fn number(bytes: &[u8]) -> Option<u64> {
    let mut number = 0u64;
    for &byte in bytes {
        if !byte.is_ascii_digit() {
            return None;
        }
        number = number.checked_mul(10)?.checked_add(u64::from(byte - b'0'))?;
    }
    (number != 0).then_some(number)
}

pub fn line(
    line: &[u8],
    mode: &Mode<'_>,
    ranges: &[Range<u64>],
    mut emit: impl FnMut(&[u8]) -> Result<(), u32>,
) -> Result<(), u32> {
    match *mode {
        Mode::Bytes => {
            let length = line.len() as u64;
            for range in ranges.iter().take_while(|range| range.start < length) {
                emit(&line[range.start as usize..range.end.min(length) as usize])?;
            }
        }
        Mode::Characters { codeset, by_last_byte } => {
            let mut start = 0;
            let mut spans = ranges.iter().peekable();
            for index in 0..line.len() {
                if start == line.len() { break; }
                let end = start + codeset.first_character_width(&line[start..]);
                // With -bn the adjusted range includes exactly the characters
                // whose last byte was selected by the original range.
                let position = if by_last_byte { end - 1 } else { index } as u64;
                while spans.peek().is_some_and(|range| range.end <= position) {
                    spans.next();
                }
                let Some(range) = spans.peek() else { break };
                if position >= range.start {
                    emit(&line[start..end])?;
                }
                start = end;
            }
        }
        Mode::Fields { delimiter, suppress_undelimited } => {
            let mut fields = crate::fields::split(line, crate::fields::Separator::Explicit(delimiter));
            let first = fields.next().unwrap();
            let Some(second) = fields.next() else {
                if suppress_undelimited {
                    return Ok(());
                }
                emit(line)?;
                return emit(b"\n");
            };
            let mut spans = ranges.iter().peekable();
            let mut emitted = false;
            for (index, field) in [first, second].into_iter().chain(fields).enumerate() {
                let index = index as u64;
                while spans.peek().is_some_and(|range| range.end <= index) {
                    spans.next();
                }
                let Some(range) = spans.peek() else { break };
                if index >= range.start {
                    if emitted {
                        emit(delimiter)?;
                    }
                    emit(field)?;
                    emitted = true;
                }
            }
        }
    }
    emit(b"\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_split_uses_selected_last_bytes_even_for_merged_ranges() {
        let mode = Mode::Characters { codeset: LocaleCodeset::UTF8, by_last_byte: true };
        let decode = |bytes: &[u8]| Some(crate::tabs::Character {
            blank: matches!(bytes[0], b' ' | b'\t'),
            ..crate::tabs::Character::UNDECODED
        });
        let selected = ranges(b"10,3,2-3,5,1,7-9", &decode).unwrap();
        let mut output = Vec::new();
        line("aé│🙂z".as_bytes(), &mode, &selected, |bytes| {
            output.extend_from_slice(bytes);
            Ok(())
        }).unwrap();
        assert_eq!(output, "aé🙂\n".as_bytes());
    }
}
