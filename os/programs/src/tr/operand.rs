use core::ops::RangeInclusive;
use dcpu32_user::pattern::{ByteClass, ClassLookup};

use super::Invalid;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Case {
    Plain,
    Lower,
    Upper,
}

impl Case {
    fn named(name: &[u8]) -> Self {
        match name {
            b"lower" => Self::Lower,
            b"upper" => Self::Upper,
            _ => Self::Plain,
        }
    }

    pub(super) fn accepts(self, source: Self) -> bool {
        matches!((self, source),
            (Self::Plain, _) | (Self::Upper, Self::Lower) | (Self::Lower, Self::Upper))
    }
}

enum Part {
    Range(u8, u8),
    Equivalent(u8),
    Class(ByteClass, Case),
    Repeat(u8, usize),
    Fill(u8),
}

impl Part {
    fn run(self, fill: usize) -> Run {
        match self {
            Self::Range(start, end) => Run::Range(start..=end),
            Self::Equivalent(byte) => Run::Range(byte..=byte),
            Self::Class(contains, case) => Run::Class(0..=u8::MAX, contains, case),
            Self::Repeat(byte, count) => Run::Repeat(byte, count),
            Self::Fill(byte) => Run::Repeat(byte, fill),
        }
    }
}

enum Run {
    Range(RangeInclusive<u8>),
    Class(RangeInclusive<u8>, ByteClass, Case),
    Repeat(u8, usize),
}

impl Iterator for Run {
    type Item = (u8, Case);

    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Self::Range(bytes) => bytes.next().map(|byte| (byte, Case::Plain)),
            Self::Class(bytes, contains, case) => bytes.find(|&byte| contains.contains(byte)).map(|byte| (byte, *case)),
            Self::Repeat(byte, count) => {
                *count = count.checked_sub(1)?;
                Some((*byte, Case::Plain))
            }
        }
    }
}

pub(super) enum Role {
    First,
    Translation,
    Squeeze,
}

pub(super) struct Array<'a> {
    text: &'a [u8],
    pub(super) length: usize,
    mask: [bool; 256],
    fill: Option<u8>,
    classes: ClassLookup,
}

impl<'a> Array<'a> {
    pub(super) fn parse(text: &'a [u8], role: Role, classes: ClassLookup) -> Result<Self, Invalid> {
        let mut array = Self { text, length: 0, mask: [false; 256], fill: None, classes };
        for part in parts(text, classes) {
            let part = part?;
            let count = match part {
                Part::Equivalent(_) | Part::Class(_, Case::Plain) if matches!(role, Role::Translation) => {
                    return Err(Invalid);
                }
                Part::Fill(byte) if !matches!(role, Role::First) && array.fill.is_none() => {
                    array.fill = Some(byte);
                    continue;
                }
                Part::Repeat(byte, count) if !matches!(role, Role::First) => {
                    array.mask[usize::from(byte)] = true;
                    count
                }
                Part::Repeat(..) | Part::Fill(_) => return Err(Invalid),
                _ => part.run(0).map(|(byte, _)| array.mask[usize::from(byte)] = true).count(),
            };
            array.length = array.length.checked_add(count).ok_or(Invalid)?;
        }
        Ok(array)
    }

    pub(super) fn mask(&self, source_length: usize) -> [bool; 256] {
        let mut mask = self.mask;
        if let Some(byte) = self.fill.filter(|_| source_length > self.length) {
            mask[usize::from(byte)] = true;
        }
        mask
    }

    pub(super) fn bytes(&self, source_length: usize) -> impl Iterator<Item = (u8, Case)> + '_ {
        let fill = source_length.saturating_sub(self.length);
        // parse() already validated the same immutable byte slice.
        parts(self.text, self.classes).map_while(Result::ok).flat_map(move |part| part.run(fill))
    }
}

fn parts(mut input: &[u8], classes: ClassLookup) -> impl Iterator<Item = Result<Part, Invalid>> + '_ {
    core::iter::from_fn(move || {
        if input.is_empty() {
            return None;
        }
        let part = parse_part(&mut input, classes);
        if part.is_err() {
            input = &[];
        }
        Some(part)
    })
}

fn parse_part(input: &mut &[u8], classes: ClassLookup) -> Result<Part, Invalid> {
    if let [b'[', marker @ (b':' | b'='), body @ ..] = *input {
        let end = body.windows(2).position(|pair| pair == [*marker, b']']).ok_or(Invalid)?;
        let mut name = &body[..end];
        *input = &body[end + 2..];
        if *marker == b':' {
            return Ok(Part::Class(classes(name).ok_or(Invalid)?, Case::named(name)));
        }
        let byte = take_byte(&mut name)?;
        if !name.is_empty() {
            return Err(Invalid);
        }
        return Ok(Part::Equivalent(byte));
    }
    if let Some(mut body) = input.strip_prefix(b"[") {
        if let Ok(byte) = take_byte(&mut body) {
            if let Some(digits) = body.strip_prefix(b"*") {
                if let Some(end) = digits.iter().position(|&byte| byte == b']') {
                    let count = repeat_count(&digits[..end])?;
                    *input = &digits[end + 1..];
                    return Ok(if count == 0 { Part::Fill(byte) } else { Part::Repeat(byte, count) });
                }
            }
        }
    }
    let start = take_byte(input)?;
    if let Some(rest) = input.strip_prefix(b"-").filter(|rest| !rest.is_empty()) {
        *input = rest;
        let end = take_byte(input)?;
        if end < start {
            return Err(Invalid);
        }
        return Ok(Part::Range(start, end));
    }
    Ok(Part::Range(start, start))
}

fn repeat_count(digits: &[u8]) -> Result<usize, Invalid> {
    let base = if digits.starts_with(b"0") { 8 } else { 10 };
    digits.iter().try_fold(0usize, |value, &byte| {
        let digit = usize::from(byte.wrapping_sub(b'0'));
        if digit >= base {
            return Err(Invalid);
        }
        value.checked_mul(base).and_then(|value| value.checked_add(digit)).ok_or(Invalid)
    })
}

fn take_byte(input: &mut &[u8]) -> Result<u8, Invalid> {
    let (&byte, rest) = input.split_first().ok_or(Invalid)?;
    *input = rest;
    if byte != b'\\' {
        return Ok(byte);
    }
    let (&escape, rest) = rest.split_first().ok_or(Invalid)?;
    *input = rest;
    Ok(match escape {
        b'a' => 7,
        b'b' => 8,
        b'f' => 12,
        b'n' => b'\n',
        b'r' => b'\r',
        b't' => b'\t',
        b'v' => 11,
        b'0'..=b'7' => {
            let mut value = u16::from(escape - b'0');
            for _ in 0..2 {
                let Some((&digit @ b'0'..=b'7', rest)) = input.split_first() else { break };
                let next = value * 8 + u16::from(digit - b'0');
                if next > u16::from(u8::MAX) {
                    break;
                }
                value = next;
                *input = rest;
            }
            value as u8
        }
        escape => escape,
    })
}
