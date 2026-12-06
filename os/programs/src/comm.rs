//! Selection of the next row in a merge of sorted inputs.

use core::cmp::Ordering;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Column {
    Left,
    Right,
    Both,
}

impl Column {
    pub fn next<'a>(left: Option<&'a [u8]>, right: Option<&'a [u8]>) -> Option<(Self, &'a [u8])> {
        Self::next_by(left, right, <[u8]>::cmp)
    }

    pub fn next_by<'a>(
        left: Option<&'a [u8]>, right: Option<&'a [u8]>,
        compare: impl FnOnce(&[u8], &[u8]) -> Ordering,
    ) -> Option<(Self, &'a [u8])> {
        Some(match (left, right) {
            (Some(left), Some(right)) => match compare(left, right) {
                Ordering::Less => (Self::Left, left),
                Ordering::Greater => (Self::Right, right),
                Ordering::Equal => (Self::Both, left),
            },
            (Some(left), None) => (Self::Left, left),
            (None, Some(right)) => (Self::Right, right),
            (None, None) => return None,
        })
    }

    pub fn prefix(self, visible: [bool; 3]) -> Option<&'static [u8]> {
        let index = self as usize;
        visible[index].then(|| &b"\t\t"[..visible[..index].iter().filter(|&&show| show).count()])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinguishes_empty_lines_from_end_of_input() {
        assert_eq!(Column::next(Some(b""), Some(b"a")), Some((Column::Left, b"".as_slice())));
        assert_eq!(Column::next(Some(b""), Some(b"")), Some((Column::Both, b"".as_slice())));
        assert_eq!(Column::next(None, Some(b"")), Some((Column::Right, b"".as_slice())));
        assert_eq!(Column::next(None, None), None);
    }

    #[test]
    fn counts_only_visible_columns_to_the_left() {
        for mask in 0..8 {
            let visible = core::array::from_fn(|index| mask & (1 << index) != 0);
            let mut tabs = 0;
            for column in [Column::Left, Column::Right, Column::Both] {
                if visible[column as usize] {
                    assert_eq!(column.prefix(visible), Some(&b"\t\t"[..tabs]));
                    tabs += 1;
                } else {
                    assert_eq!(column.prefix(visible), None);
                }
            }
        }
    }
}
