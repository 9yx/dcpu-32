//! Deletion and squeezing over complete UTF-8 characters.

extern crate alloc;

use alloc::vec::Vec;
use dcpu32_user::{locale_data::collation::CollationRecord, pattern::ClassLookup};

use super::{Invalid, Options, operand::{Part, Role, parts, take_utf8}};

pub struct CharacterFilter {
    options: Options,
    first: Vec<Part>,
    second: Vec<Part>,
    collation: Option<CollationRecord<'static>>,
    previous: Option<char>,
}

impl CharacterFilter {
    pub fn new(
        options: Options, first: &[u8], second: Option<&[u8]>, classes: ClassLookup,
        collation: Option<CollationRecord<'static>>,
    ) -> Result<Self, Invalid> {
        if !options.valid(second.is_some()) || !(options.delete || second.is_none()) {
            return Err(Invalid);
        }
        let first = collect(first, Role::First, classes)?;
        let mut second = collect(second.unwrap_or_default(), Role::Squeeze, classes)?;
        if let Some(position) = second.iter().position(|part| matches!(part, Part::Fill(_))) {
            // Only membership of the fill character matters during squeezing.
            let fixed = count_parts(&second, collation, usize::MAX);
            let length = if options.complement {
                scalars().filter(|&ch| !contains(&first, ch, collation)).take(fixed.saturating_add(1)).count()
            } else {
                count_parts(&first, collation, fixed.saturating_add(1))
            };
            if length <= fixed {
                second.remove(position);
            }
        }
        Ok(Self { options, first, second, collation, previous: None })
    }

    /// Return the number of input bytes consumed and output bytes written.
    /// Keep a partial UTF-8 character in the buffer until the next read.
    pub fn apply(&mut self, buffer: &mut [u8], eof: bool) -> (usize, usize) {
        let mut from = 0;
        let mut used = 0;
        while from < buffer.len() {
            let input = &buffer[from..];
            let width = match input[0] {
                0xc2..=0xdf => 2,
                0xe0..=0xef => 3,
                0xf0..=0xf4 => 4,
                _ => 1,
            };
            if width > input.len() && !eof {
                break;
            }
            let character = input.get(..width).and_then(|bytes| core::str::from_utf8(bytes).ok())
                .and_then(|text| text.chars().next());
            let end = from + if character.is_some() { width } else { 1 };
            if let Some(ch) = character {
                let selected = contains(&self.first, ch, self.collation) != self.options.complement;
                let squeeze = self.options.squeeze && self.previous == Some(ch)
                    && if self.options.delete { contains(&self.second, ch, self.collation) } else { selected };
                if self.options.delete && selected || squeeze {
                    from = end;
                    continue;
                }
            }
            self.previous = character;
            if used != from {
                buffer.copy_within(from..end, used);
            }
            used += end - from;
            from = end;
        }
        (from, used)
    }
}

fn collect(text: &[u8], role: Role, classes: ClassLookup) -> Result<Vec<Part>, Invalid> {
    let mut result = Vec::new();
    let mut fill = false;
    for part in parts(text, classes, role, None, take_utf8) {
        let part = part?;
        match part {
            Part::Fill(_) if !matches!(role, Role::First) && !fill => fill = true,
            Part::Fill(_) => return Err(Invalid),
            Part::Repeat(..) if matches!(role, Role::First) => return Err(Invalid),
            _ => {}
        }
        result.try_reserve(1).map_err(|_| Invalid)?;
        result.push(part);
    }
    Ok(result)
}

fn scalars() -> impl Iterator<Item = char> {
    (0..=char::MAX as u32).filter_map(char::from_u32)
}

fn contains(parts: &[Part], ch: char, collation: Option<CollationRecord<'static>>) -> bool {
    parts.iter().any(|part| matches(part, ch, collation))
}

fn matches(part: &Part, ch: char, collation: Option<CollationRecord<'static>>) -> bool {
    let value = ch as u32;
    match *part {
        Part::Range(start, end) => (start..=end).contains(&value),
        Part::Equivalent(character) => char::from_u32(character).is_some_and(|other| {
            ch == other || collation.is_some_and(|profile| profile.equivalent_characters(ch, other))
        }),
        Part::Class(class, ..) => class.contains_scalar(ch),
        Part::Repeat(character, _) | Part::Fill(character) => character == value,
    }
}

fn count_parts(parts: &[Part], collation: Option<CollationRecord<'static>>, limit: usize) -> usize {
    let mut total = 0;
    for part in parts {
        let remaining = limit - total;
        if remaining == 0 { break; }
        let count = match *part {
            Part::Repeat(_, count) => count,
            Part::Fill(_) => 0,
            Part::Range(start, end) => {
                let surrogates = end.min(0xdfff).saturating_add(1).saturating_sub(start.max(0xd800));
                (end - start + 1 - surrogates) as usize
            }
            Part::Equivalent(_) if collation.is_none() => 1,
            _ => scalars().filter(|&ch| matches(part, ch, collation)).take(remaining).count(),
        };
        total += count.min(remaining);
    }
    total
}
