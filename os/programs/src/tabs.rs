//! C-locale tab stops and whitespace conversion for guest text utilities.

use core::num::NonZeroUsize;

pub(crate) const DEFAULT_TAB_WIDTH: NonZeroUsize = NonZeroUsize::new(8).unwrap();

pub(crate) fn tab_padding(column: usize, width: NonZeroUsize) -> usize {
    let width = width.get();
    width - column % width
}

fn words(list: &[u8]) -> impl Iterator<Item = &[u8]> {
    list.split(|byte| matches!(byte, b',' | b' ' | b'\t'))
        .filter(|word| !word.is_empty())
}

fn decimal(word: &[u8]) -> Option<NonZeroUsize> {
    NonZeroUsize::new(word.iter().try_fold(0usize, |position, &byte| {
        if !byte.is_ascii_digit() {
            return None;
        }
        position.checked_mul(10)?.checked_add(usize::from(byte - b'0'))
    })?)
}

/// Parse each decimal position. The caller supplies storage for the list.
pub fn tab_positions(list: &[u8]) -> impl Iterator<Item = Option<NonZeroUsize>> + '_ {
    words(list).map(decimal)
}

/// Parse terminal positions in ascending order, applying increments to the previous stop.
pub fn terminal_positions(list: &[u8]) -> impl Iterator<Item = Option<usize>> + '_ {
    let mut previous = 0usize;
    words(list).map(move |word| {
        let position = if let Some(increment) = word.strip_prefix(b"+") {
            if previous == 0 {
                return None;
            }
            previous.checked_add(decimal(increment)?.get())?
        } else {
            decimal(word)?.get()
        };
        if position <= previous {
            return None;
        }
        previous = position;
        Some(position)
    })
}

#[derive(Default)]
pub struct TabStops<'a>(&'a [NonZeroUsize]);

impl<'a> TabStops<'a> {
    pub fn from_positions(positions: &'a [NonZeroUsize]) -> Option<Self> {
        (!positions.is_empty() && positions.windows(2).all(|pair| pair[0] < pair[1]))
            .then_some(Self(positions))
    }

    fn next(&self, column: usize) -> Option<usize> {
        let width = match self.0 {
            [] => DEFAULT_TAB_WIDTH,
            [width] => *width,
            stops => {
                let index = stops.partition_point(|stop| stop.get() <= column);
                return stops.get(index).map(|stop| stop.get());
            }
        };
        column.checked_add(tab_padding(column, width))
    }
}

fn advance(column: usize, byte: u8) -> usize {
    if byte == b'\x08' {
        column.saturating_sub(1)
    } else {
        column.saturating_add(1)
    }
}

fn spaces<E>(mut count: usize, emit: &mut impl FnMut(&[u8]) -> Result<(), E>) -> Result<(), E> {
    let block = [b' '; 64];
    while count != 0 {
        let length = count.min(block.len());
        emit(&block[..length])?;
        count -= length;
    }
    Ok(())
}

pub fn expand_line<E>(
    line: &[u8],
    stops: &TabStops<'_>,
    mut emit: impl FnMut(&[u8]) -> Result<(), E>,
) -> Result<(), E> {
    let mut column = 0;
    let mut copied = 0;
    for (index, &byte) in line.iter().enumerate() {
        if byte == b'\t' {
            let next = stops.next(column).unwrap_or(column.saturating_add(1));
            emit(&line[copied..index])?;
            spaces(next - column, &mut emit)?;
            column = next;
            copied = index + 1;
        } else {
            column = advance(column, byte);
        }
    }
    emit(&line[copied..])
}

pub fn unexpand_line<E>(
    mut line: &[u8],
    stops: &TabStops<'_>,
    all: bool,
    mut emit: impl FnMut(&[u8]) -> Result<(), E>,
) -> Result<(), E> {
    let mut column = 0;
    let mut leading = true;
    while !line.is_empty() {
        let blanks = line.iter().take_while(|&&byte| matches!(byte, b' ' | b'\t')).count();
        let (blank, rest) = line.split_at(blanks);
        column = compress(blank, column, leading, stops, &mut emit)?;
        let text = rest.iter().take_while(|&&byte| !matches!(byte, b' ' | b'\t')).count();
        let (plain, rest) = rest.split_at(text);
        emit(plain)?;
        if !all {
            return emit(rest);
        }
        for &byte in plain {
            column = advance(column, byte);
        }
        leading = false;
        line = rest;
    }
    Ok(())
}

fn compress<E>(
    blank: &[u8],
    start: usize,
    leading: bool,
    stops: &TabStops<'_>,
    emit: &mut impl FnMut(&[u8]) -> Result<(), E>,
) -> Result<usize, E> {
    let mut end = start;
    let mut converted = 0;
    for &byte in blank {
        let Some(next) = stops.next(end) else { break };
        end = if byte == b'\t' { next } else { end + 1 };
        converted += 1;
    }
    let (active, rest) = blank.split_at(converted);
    if leading || active.len() > 1 {
        let mut column = start;
        while let Some(next) = stops.next(column).filter(|&next| next <= end) {
            emit(b"\t")?;
            column = next;
        }
        spaces(end - column, emit)?;
    } else {
        emit(active)?;
    }
    emit(rest)?;
    Ok(end.saturating_add(rest.len()))
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use core::convert::Infallible;
    use std::vec::Vec;

    fn positions(list: &[u8]) -> Option<Vec<NonZeroUsize>> {
        tab_positions(list).collect()
    }

    fn transformed(line: &[u8], list: Option<&[u8]>, all: Option<bool>) -> Vec<u8> {
        let positions = list.map(|list| positions(list).unwrap()).unwrap_or_default();
        let stops = TabStops::from_positions(&positions).unwrap_or_default();
        let mut result = Vec::new();
        let emit = |bytes: &[u8]| {
            result.extend_from_slice(bytes);
            Ok::<(), Infallible>(())
        };
        match all {
            Some(all) => unexpand_line(line, &stops, all, emit),
            None => expand_line(line, &stops, emit),
        }.unwrap();
        result
    }

    #[test]
    fn tab_lists_require_positive_increasing_positions() {
        for invalid in [b"".as_slice(), b"0", b"4,3", b"4,4", b"+4", b"4,r", b"999999999999999999999999"] {
            assert!(positions(invalid).is_none_or(|positions| TabStops::from_positions(&positions).is_none()));
        }
        let positions = positions(b"2, 4\t8").unwrap();
        let stops = TabStops::from_positions(&positions).unwrap();
        assert_eq!(stops.next(2), Some(4));
        assert_eq!(stops.next(7), Some(8));
        assert_eq!(stops.next(8), None);
    }

    #[test]
    fn expansion_respects_backspace_and_finite_lists() {
        assert_eq!(transformed(b"a\x08\tb\tc\t", Some(b"2,4"), None), b"a\x08  b c ");
        assert_eq!(transformed(b"\x08\tx\t", Some(b"4"), None), b"\x08    x   ");
    }

    #[test]
    fn compression_changes_indentation_and_eligible_interior_runs() {
        assert_eq!(transformed(b"        x       y", None, Some(false)), b"\tx       y");
        assert_eq!(transformed(b"1234567 x  y", None, Some(true)), b"1234567 x  y");
        assert_eq!(transformed(b"1234567  x", None, Some(true)), b"1234567\t x");
        assert_eq!(transformed(b"x      \t y", Some(b"2,4"), Some(true)), b"x\t\t   \t y");
        assert_eq!(transformed(b"a\x08        z", None, Some(true)), b"a\x08\tz");
    }
}
