//! Tab stops and whitespace conversion for guest text utilities.

use core::num::NonZeroUsize;

pub(crate) const DEFAULT_TAB_WIDTH: NonZeroUsize = NonZeroUsize::new(8).unwrap();

#[derive(Clone, Copy)]
pub struct Character {
    pub bytes: usize,
    pub columns: usize,
    pub blank: bool,
}

impl Character {
    /// An input byte which the current encoding cannot decode.
    pub const UNDECODED: Self = Self { bytes: 1, columns: 1, blank: false };
}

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

fn advance(column: usize, byte: u8, character: Character) -> usize {
    if byte == b'\x08' {
        column.saturating_sub(1)
    } else {
        column.saturating_add(character.columns)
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
    decode: impl Fn(&[u8]) -> Option<Character>,
    mut emit: impl FnMut(&[u8]) -> Result<(), E>,
) -> Result<(), E> {
    let mut column = 0;
    let mut copied = 0;
    let mut index = 0;
    while let Some(&byte) = line.get(index) {
        let character = decode(&line[index..]).unwrap_or(Character::UNDECODED);
        if byte == b'\t' {
            let next = stops.next(column).unwrap_or(column.saturating_add(1));
            emit(&line[copied..index])?;
            spaces(next - column, &mut emit)?;
            column = next;
            copied = index + 1;
        } else {
            column = advance(column, byte, character);
        }
        index += character.bytes;
    }
    emit(&line[copied..])
}

pub fn unexpand_line<E>(
    mut line: &[u8],
    stops: &TabStops<'_>,
    all: bool,
    decode: impl Fn(&[u8]) -> Option<Character>,
    mut emit: impl FnMut(&[u8]) -> Result<(), E>,
) -> Result<(), E> {
    let mut column = 0;
    let mut leading = true;
    while !line.is_empty() {
        let (used, next) = compress(line, column, leading, stops, &decode, &mut emit)?;
        line = &line[used..];
        if !all {
            return emit(line);
        }
        column = next;
        let mut used = 0;
        while let Some(&byte) = line.get(used) {
            let character = decode(&line[used..]).unwrap_or(Character::UNDECODED);
            if character.blank { break; }
            column = advance(column, byte, character);
            used += character.bytes;
        }
        emit(&line[..used])?;
        line = &line[used..];
        leading = false;
    }
    Ok(())
}

fn compress<E>(
    line: &[u8],
    start: usize,
    leading: bool,
    stops: &TabStops<'_>,
    decode: &impl Fn(&[u8]) -> Option<Character>,
    emit: &mut impl FnMut(&[u8]) -> Result<(), E>,
) -> Result<(usize, usize), E> {
    let mut end = start;
    let mut used = 0;
    let mut active_bytes = 0;
    let mut active_count = 0;
    let mut active_end = start;
    while let Some(&byte) = line.get(used) {
        let character = decode(&line[used..]).unwrap_or(Character::UNDECODED);
        if !character.blank { break; }
        let next = stops.next(end);
        end = if byte == b'\t' { next.unwrap_or(end.saturating_add(1)) }
            else { advance(end, byte, character) };
        used += character.bytes;
        if next.is_some() {
            active_bytes = used;
            active_count += 1;
            active_end = end;
        }
    }
    if leading || active_count > 1 && stops.next(start).is_some_and(|next| next <= active_end) {
        let mut column = start;
        while let Some(next) = stops.next(column).filter(|&next| next <= active_end) {
            emit(b"\t")?;
            column = next;
        }
        spaces(active_end - column, emit)?;
    } else {
        emit(&line[..active_bytes])?;
    }
    emit(&line[active_bytes..used])?;
    Ok((used, end))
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
        let decode = |bytes: &[u8]| Some(Character {
            blank: matches!(bytes[0], b' ' | b'\t'),
            ..Character::UNDECODED
        });
        match all {
            Some(all) => unexpand_line(line, &stops, all, decode, emit),
            None => expand_line(line, &stops, decode, emit),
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
