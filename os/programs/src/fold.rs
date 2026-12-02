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
    /// Largest permitted segment, optionally ending at the last eligible blank.
    pub fn break_at(self, line: &[u8]) -> usize {
        let width = self.width.get();
        if self.bytes && !self.spaces {
            return line.len().min(width);
        }
        let mut column = 0usize;
        let mut blank = None;
        for (index, &byte) in line.iter().enumerate() {
            column = if self.bytes {
                index.saturating_add(1)
            } else {
                match byte {
                    b'\r' => 0,
                    b'\x08' => column.saturating_sub(1),
                    b'\t' => column.saturating_add(tab_padding(column, DEFAULT_TAB_WIDTH)),
                    _ => column.saturating_add(1),
                }
            };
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
    use super::*;

    fn fold(width: usize, bytes: bool, spaces: bool) -> Fold {
        Fold { width: NonZeroUsize::new(width).unwrap(), bytes, spaces }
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
