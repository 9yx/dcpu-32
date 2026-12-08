//! Byte ranges of text fields as encoded in the input.

use crate::tabs::Character;

pub(crate) type Decode<'a> = dyn Fn(&[u8]) -> Option<Character> + 'a;

#[derive(Clone, Copy)]
pub(crate) enum Separator<'a> {
    Explicit(&'a [u8]),
    Blanks(&'a Decode<'a>),
}

pub(crate) fn blank_span(line: &[u8], blanks: bool, decode: &Decode<'_>) -> usize {
    let mut offset = 0;
    while offset < line.len() {
        let character = decode(&line[offset..]).unwrap_or(Character::UNDECODED);
        if character.blank != blanks { break; }
        offset += character.bytes;
    }
    offset
}

/// Split at runs of locale-defined blank characters, skipping empty fields.
pub fn blank_fields<'a, 'd>(
    line: &'a [u8], decode: &'d Decode<'d>,
) -> impl Iterator<Item = &'a [u8]> + use<'a, 'd> {
    split(line, Separator::Blanks(decode))
}

pub(crate) fn split<'a, 's>(
    line: &'a [u8], separator: Separator<'s>,
) -> impl Iterator<Item = &'a [u8]> + use<'a, 's> {
    let mut remaining = Some(line);
    core::iter::from_fn(move || {
        let line = remaining.take()?;
        let separator = match separator {
            Separator::Explicit(separator) => separator,
            Separator::Blanks(decode) => {
                let line = &line[blank_span(line, true, decode)..];
                if line.is_empty() { return None; }
                let (field, rest) = line.split_at(blank_span(line, false, decode));
                remaining = Some(rest);
                return Some(field);
            }
        };
        let next = match separator {
            [] => None,
            [byte] => line.iter().position(|value| value == byte),
            separator => line.windows(separator.len()).position(|field| field == separator),
        };
        if let Some(end) = next {
            remaining = Some(&line[end + separator.len()..]);
            Some(&line[..end])
        } else {
            Some(line)
        }
    })
}
