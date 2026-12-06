//! Logical pages and signed number formatting for XSI nl.

use core::num::NonZeroUsize;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Section {
    Header,
    Body,
    Footer,
}

pub struct Page<'a> {
    marker: [&'a [u8]; 2],
    section: Section,
    start: i64,
    increment: i64,
    next: Option<i64>,
    continuous: bool,
    blanks: usize,
    blank_group: NonZeroUsize,
}

impl<'a> Page<'a> {
    pub fn new(marker: [&'a [u8]; 2], start: i64, increment: i64, continuous: bool, blank_group: NonZeroUsize) -> Self {
        Self {
            marker, section: Section::Body, start, increment, next: Some(start),
            continuous, blanks: 0, blank_group,
        }
    }

    pub fn section(&self) -> Section {
        self.section
    }

    /// Consume a section marker. Repeating a section or going back starts a new page.
    pub fn delimiter(&mut self, line: &[u8]) -> bool {
        let [first, second] = self.marker;
        let width = first.len() + second.len();
        if width == 0 || line.len() % width != 0 {
            return false;
        }
        let section = match line.len() / width {
            1 => Section::Footer,
            2 => Section::Body,
            3 => Section::Header,
            _ => return false,
        };
        if !line.chunks_exact(width).all(|pair| pair.strip_prefix(first) == Some(second)) {
            return false;
        }
        if !self.continuous && section <= self.section {
            self.next = Some(self.start);
        }
        self.section = section;
        self.blanks = 0;
        true
    }

    /// Select lines under the "all" rule, respecting the adjacent blank lines.
    pub fn all(&mut self, blank: bool) -> bool {
        if blank {
            self.blanks += 1;
            if self.blanks < self.blank_group.get() {
                return false;
            }
        }
        self.blanks = 0;
        true
    }

    pub fn number(&mut self) -> Option<i64> {
        let number = self.next?;
        self.next = number.checked_add(self.increment);
        Some(number)
    }
}

#[derive(Clone, Copy)]
pub enum Alignment {
    Left,
    Right,
    Zero,
}

impl Alignment {
    pub fn write<E>(
        self, value: i64, width: usize, mut emit: impl FnMut(&[u8]) -> Result<(), E>,
    ) -> Result<(), E> {
        let mut bytes = [0; 20];
        let mut start = bytes.len();
        let mut magnitude = value.unsigned_abs();
        loop {
            start -= 1;
            bytes[start] = b'0' + (magnitude % 10) as u8;
            magnitude /= 10;
            if magnitude == 0 {
                break;
            }
        }
        let digits = &bytes[start..];
        let negative = value < 0;
        let pad = width.saturating_sub(digits.len() + usize::from(negative));
        if matches!(self, Self::Right) {
            padding(pad, b' ', &mut emit)?;
        }
        if negative {
            emit(b"-")?;
        }
        if matches!(self, Self::Zero) {
            padding(pad, b'0', &mut emit)?;
        }
        emit(digits)?;
        if matches!(self, Self::Left) {
            padding(pad, b' ', &mut emit)?;
        }
        Ok(())
    }
}

fn padding<E>(mut length: usize, byte: u8, emit: &mut impl FnMut(&[u8]) -> Result<(), E>) -> Result<(), E> {
    let block = [byte; 64];
    while length != 0 {
        let count = length.min(block.len());
        emit(&block[..count])?;
        length -= count;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::vec::Vec;

    #[test]
    fn page_counter_flows_through_sections_and_restarts_at_header_or_repeat() {
        let mut page = Page::new([b":", b":"], 3, 2, false, NonZeroUsize::new(1).unwrap());
        assert_eq!(page.number(), Some(3));
        assert!(page.delimiter(b"::::::"));
        assert_eq!(page.number(), Some(3));
        assert!(page.delimiter(b"::::"));
        assert_eq!(page.number(), Some(5));
        assert!(page.delimiter(b"::"));
        assert_eq!(page.number(), Some(7));
        assert!(page.delimiter(b"::"));
        assert_eq!(page.number(), Some(3));
        assert!(!page.delimiter(b":: "));
    }

    #[test]
    fn blank_groups_restart_on_text_and_delimiters() {
        let mut page = Page::new([b":", b":"], 1, 1, true, NonZeroUsize::new(2).unwrap());
        assert!(!page.all(true));
        assert!(page.all(true));
        assert!(!page.all(true));
        assert!(page.all(false));
        assert!(!page.all(true));
        assert!(page.delimiter(b"::::"));
        assert!(!page.all(true));
    }

    #[test]
    fn width_is_a_minimum_and_zero_padding_keeps_the_sign_first() {
        for (alignment, value, width, wanted) in [
            (Alignment::Zero, -12, 6, b"-00012".as_slice()),
            (Alignment::Left, -12, 5, b"-12  "),
            (Alignment::Right, 123, 1, b"123"),
            (Alignment::Right, i64::MIN, 3, b"-9223372036854775808"),
        ] {
            let mut result = Vec::new();
            alignment.write(value, width, |bytes| {
                result.extend_from_slice(bytes);
                Ok::<(), ()>(())
            }).unwrap();
            assert_eq!(result, wanted);
        }
    }
}
