//! Line segmentation for POSIX fold.

use core::num::NonZeroUsize;

use crate::tabs::{DEFAULT_TAB_WIDTH, tab_padding};

#[derive(Clone, Copy)]
pub struct Fold {
    pub width: NonZeroUsize,
    pub bytes: bool,
    pub spaces: bool,
}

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

impl Fold {
    fn advance(self, column: usize, byte: u8, character: Character) -> usize {
        if self.bytes {
            return column.saturating_add(character.bytes);
        }
        match byte {
            b'\r' => 0,
            b'\x08' => column.saturating_sub(1),
            b'\t' => column.saturating_add(tab_padding(column, DEFAULT_TAB_WIDTH)),
            _ => column.saturating_add(character.columns),
        }
    }

    /// Fold a block without word wrapping, returning the number of consumed bytes.
    pub fn hard_wrap<E>(
        self,
        block: &[u8],
        position: &mut Option<usize>,
        eof: bool,
        decode: impl Fn(&[u8]) -> Option<Character>,
        mut emit: impl FnMut(&[u8]) -> Result<(), E>,
    ) -> Result<usize, E> {
        let width = self.width.get();
        let mut start = 0;
        let mut index = 0;
        while let Some(&byte) = block.get(index) {
            let Some(character) = decode(&block[index..]).or(eof.then_some(Character::UNDECODED)) else { break };
            if byte == b'\n' {
                *position = None;
                index += 1;
                continue;
            }
            let column = position.unwrap_or(0);
            let next = self.advance(column, byte, character);
            if position.is_some() && (column > width || next > width) {
                emit(&block[start..index])?;
                emit(b"\n")?;
                start = index;
                *position = Some(self.advance(0, byte, character));
            } else {
                *position = Some(next);
            }
            index += character.bytes;
        }
        emit(&block[start..index])?;
        Ok(index)
    }

    /// Largest permitted segment, optionally ending at the last eligible blank.
    pub fn break_at(self, line: &[u8], decode: impl Fn(&[u8]) -> Option<Character>) -> usize {
        let width = self.width.get();
        let mut column = 0usize;
        let mut blank = None;
        let mut index = 0;
        while let Some(&byte) = line.get(index) {
            let character = decode(&line[index..]).unwrap_or(Character::UNDECODED);
            let end = index + character.bytes;
            column = self.advance(column, byte, character);
            if column > width {
                // Emit a character wider than an empty segment on its own.
                return blank.unwrap_or(if index == 0 { end } else { index });
            }
            if self.spaces && character.blank
                && (self.bytes || !matches!(line.get(end), Some(b'\x08' | b'\r')))
            {
                blank = Some(end);
            }
            index = end;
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

    fn single_byte(input: &[u8]) -> Option<Character> {
        Some(Character { blank: matches!(input[0], b' ' | b'\t'), ..Character::UNDECODED })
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
                    fold(3, bytes, false).hard_wrap(block, &mut position, false, single_byte, |part| {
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
        assert_eq!(fold(4, false, false).break_at(line, single_byte), 9);
        assert_eq!(fold(4, true, false).break_at(line, single_byte), 4);
        assert_eq!(fold(4, false, false).break_at(b"abcd\x08XY", single_byte), 6);
    }

    #[test]
    fn soft_break_handles_blanks_without_removing_bytes() {
        assert_eq!(fold(4, false, true).break_at(b"ab cd ef", single_byte), 3);
        assert_eq!(fold(4, false, true).break_at(b"abcd ef", single_byte), 4);
        assert_eq!(fold(4, false, true).break_at(b"ab c", single_byte), 4);
        assert_eq!(fold(3, true, true).break_at(b"a\tbc", single_byte), 2);
        assert_eq!(fold(10, false, true).break_at(b"ab\txyz", single_byte), 3);
        assert_eq!(fold(8, false, false).break_at(b"\txyz", single_byte), 1);
        assert_eq!(fold(4, false, false).break_at(b"\txyz", single_byte), 1);
    }

    #[test]
    fn soft_break_does_not_insert_newline_next_to_carriage_return() {
        assert_eq!(fold(3, false, true).break_at(b"a \rbcdE", single_byte), 6);
    }
}
