//! Field selection and row formatting for the POSIX join utility.

use crate::fields::{self, Decode, Separator};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Field {
    Key,
    Input { side: usize, index: usize },
}

impl Field {
    pub fn parse(token: &[u8]) -> Option<Self> {
        match token {
            b"0" => Some(Self::Key),
            [file @ (b'1' | b'2'), b'.', number @ ..] => Some(Self::Input {
                side: usize::from(*file - b'1'),
                index: field_index(number)?,
            }),
            _ => None,
        }
    }
}

pub fn field_index(number: &[u8]) -> Option<usize> {
    number.iter().try_fold(0usize, |value, &digit| {
        if !digit.is_ascii_digit() {
            return None;
        }
        value.checked_mul(10)?.checked_add(usize::from(digit - b'0'))
    })?.checked_sub(1)
}

pub fn projection_fields<'a, 'd>(
    list: &'a [u8], decode: &'d Decode<'d>,
) -> impl Iterator<Item = &'a [u8]> + use<'a, 'd> {
    fields::split(list, Separator::Explicit(b","))
        .flat_map(move |part| fields::split(part, Separator::Blanks(decode)))
}

pub struct Layout<'a> {
    pub separator: Option<&'a [u8]>,
    pub keys: [usize; 2],
    pub projection: &'a [Field],
    pub empty: &'a [u8],
    pub decode: &'a Decode<'a>,
}

impl<'s> Layout<'s> {
    fn fields<'a>(&self, line: &'a [u8]) -> impl Iterator<Item = &'a [u8]> + use<'a, 's> {
        let separator = self.separator.map_or(Separator::Blanks(self.decode), Separator::Explicit);
        fields::split(line, separator)
    }

    pub fn key<'a>(&self, side: usize, line: &'a [u8]) -> &'a [u8] {
        self.fields(line).nth(self.keys[side]).unwrap_or_default()
    }

    pub fn write_row<E>(
        &self, rows: [Option<&[u8]>; 2], mut emit: impl FnMut(&[u8]) -> Result<(), E>,
    ) -> Result<(), E> {
        let separator = self.separator.unwrap_or(b" ");
        let key = rows[0].map(|row| self.key(0, row))
            .or_else(|| rows[1].map(|row| self.key(1, row))).unwrap_or_default();
        if self.projection.is_empty() {
            emit(key)?;
            for (side, row) in rows.into_iter().enumerate() {
                if let Some(row) = row {
                    for (index, field) in self.fields(row).enumerate() {
                        if index != self.keys[side] {
                            emit(separator)?;
                            emit(field)?;
                        }
                    }
                }
            }
        } else {
            for (index, &field) in self.projection.iter().enumerate() {
                if index != 0 {
                    emit(separator)?;
                }
                let value = match field {
                    Field::Key => key,
                    Field::Input { side, index } => rows[side]
                        .and_then(|row| self.fields(row).nth(index)).unwrap_or_default(),
                };
                emit(if value.is_empty() { self.empty } else { value })?;
            }
        }
        emit(b"\n")
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use crate::tabs::Character;
    use std::vec::Vec;

    fn decode(bytes: &[u8]) -> Option<Character> {
        Some(Character { blank: matches!(bytes[0], b' ' | b'\t'), ..Character::UNDECODED })
    }

    fn row(layout: Layout<'_>, rows: [Option<&[u8]>; 2]) -> Vec<u8> {
        let mut bytes = Vec::new();
        layout.write_row(rows, |chunk| {
            bytes.extend_from_slice(chunk);
            Ok::<(), ()>(())
        }).unwrap();
        bytes
    }

    #[test]
    fn default_layout_ignores_blank_runs_and_keeps_nonkey_fields_in_order() {
        let layout = Layout { separator: None, keys: [1, 0], projection: &[], empty: b"-", decode: &decode };
        assert_eq!(row(layout, [Some(b" \tfirst k last "), Some(b"k next")]), b"k first last next\n");
    }

    #[test]
    fn explicit_separator_keeps_empty_fields_and_projection_uses_present_side_key() {
        let projection = [b"0".as_slice(), b"1.2", b"2.1", b"2.3"].map(|v| Field::parse(v).unwrap());
        let layout = Layout { separator: Some(b":"), keys: [0, 1], projection: &projection, empty: b"?", decode: &decode };
        assert_eq!(row(layout, [None, Some(b"r:k:")]), b"k:?:r:?\n");
        assert_eq!(Field::parse(b"1.0"), None);
        assert_eq!(Field::parse(b"3.1"), None);
        assert_eq!(field_index(b"0"), None);
    }
}
