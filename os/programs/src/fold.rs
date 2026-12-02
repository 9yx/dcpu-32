//! Line segmentation for POSIX fold in the guest's single-byte C locale.

use core::num::NonZeroUsize;

use crate::tabs::{DEFAULT_TAB_WIDTH, tab_padding};

#[derive(Clone, Copy)]
pub struct Fold {
    pub width: NonZeroUsize,
    pub bytes: bool,
    pub spaces: bool,
}

impl Fold {
    fn advance(self, column: usize, byte: u8) -> usize {
        match byte {
            b'\r' if !self.bytes => 0,
            b'\x08' if !self.bytes => column.saturating_sub(1),
            b'\t' if !self.bytes => column.saturating_add(tab_padding(column, DEFAULT_TAB_WIDTH)),
            _ => column.saturating_add(1),
        }
    }

    /// Fold a block without word wrapping. Carry the ending column into the next block.
    pub fn hard_wrap<E>(
        self,
        block: &[u8],
        position: &mut Option<usize>,
        mut emit: impl FnMut(&[u8]) -> Result<(), E>,
    ) -> Result<(), E> {
        let width = self.width.get();
        let mut start = 0;
        for (index, &byte) in block.iter().enumerate() {
            if byte == b'\n' {
                *position = None;
                continue;
            }
            let column = position.unwrap_or(0);
            let next = self.advance(column, byte);
            if position.is_some() && (column > width || next > width) {
                emit(&block[start..index])?;
                emit(b"\n")?;
                start = index;
                *position = Some(self.advance(0, byte));
            } else {
                *position = Some(next);
            }
        }
        emit(&block[start..])
    }

    /// Largest permitted segment, optionally ending at the last eligible blank.
    pub fn break_at(self, line: &[u8]) -> usize {
        let width = self.width.get();
        if self.bytes && !self.spaces {
            return line.len().min(width);
        }
        let mut column = 0usize;
        let mut blank = None;
        for (index, &byte) in line.iter().enumerate() {
            column = self.advance(column, byte);
            if column > width {
                // A tab wider than an empty segment is emitted on its own.
                return blank.unwrap_or(index.max(1));
            }
            if self.spaces && matches!(byte, b' ' | b'\t')
                && (self.bytes || !matches!(line.get(index + 1), Some(b'\x08' | b'\r')))
            {
                blank = Some(index + 1);
            }
        }
        line.len()
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;

    fn fold(width: usize, bytes: bool, spaces: bool) -> Fold {
        Fold { width: NonZeroUsize::new(width).unwrap(), bytes, spaces }
    }

    #[test]
    fn hard_wrap_preserves_control_bytes_and_unterminated_input_across_blocks() {
        let input = b"abc\n\nabcD\r\t\x08xy\nend";
        for (bytes, expected) in [
            (false, b"abc\n\nabc\nD\r\n\t\n\x08xy\nend".as_slice()),
            (true, b"abc\n\nabc\nD\r\t\n\x08xy\nend".as_slice()),
        ] {
            for size in 1..=input.len() {
                let mut position = None;
                let mut output = std::vec::Vec::new();
                for block in input.chunks(size) {
                    fold(3, bytes, false).hard_wrap(block, &mut position, |part| {
                        output.extend_from_slice(part);
                        Ok::<_, ()>(())
                    }).unwrap();
                }
                assert_eq!(output, expected);
            }
        }
    }

    #[test]
    fn carriage_return_and_backspace_change_column_not_byte_count() {
        let line = b"abcd\rXYZ12";
        assert_eq!(fold(4, false, false).break_at(line), 9);
        assert_eq!(fold(4, true, false).break_at(line), 4);
        assert_eq!(fold(4, false, false).break_at(b"abcd\x08XY"), 6);
    }

    #[test]
    fn soft_break_handles_blanks_without_removing_bytes() {
        assert_eq!(fold(4, false, true).break_at(b"ab cd ef"), 3);
        assert_eq!(fold(4, false, true).break_at(b"abcd ef"), 4);
        assert_eq!(fold(4, false, true).break_at(b"ab c"), 4);
        assert_eq!(fold(3, true, true).break_at(b"a\tbc"), 2);
        assert_eq!(fold(10, false, true).break_at(b"ab\txyz"), 3);
        assert_eq!(fold(8, false, false).break_at(b"\txyz"), 1);
        assert_eq!(fold(4, false, false).break_at(b"\txyz"), 1);
    }

    #[test]
    fn soft_break_does_not_insert_newline_next_to_carriage_return() {
        assert_eq!(fold(3, false, true).break_at(b"a \rbcdE"), 6);
    }
}
