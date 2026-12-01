//! POSIX selection lists and per-line selection in the C locale.
use alloc::vec::Vec;
use core::ops::Range;

pub(super) enum Mode {
    Bytes,
    Fields { delimiter: u8, suppress_undelimited: bool },
}

pub(super) fn ranges(list: &[u8]) -> Option<Vec<Range<u64>>> {
    let mut ranges: Vec<Range<u64>> = Vec::new();
    for group in list.split(|&byte| byte == b',') {
        let start = ranges.len();
        for item in group.split(|&byte| matches!(byte, b' ' | b'\t')).filter(|item| !item.is_empty()) {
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

pub(super) fn line(
    line: &[u8],
    mode: &Mode,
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
        Mode::Fields { delimiter, suppress_undelimited } => {
            let mut fields = line.split(|&byte| byte == delimiter);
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
                        emit(&[delimiter])?;
                    }
                    emit(field)?;
                    emitted = true;
                }
            }
        }
    }
    emit(b"\n")
}
