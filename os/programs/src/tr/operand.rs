use core::ops::RangeInclusive;
use dcpu32_user::pattern::{ByteClass, ClassLookup};

use super::Invalid;

pub(super) type CaseMap = fn(u8, bool) -> u8;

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

pub(super) enum Part {
    Range(u32, u32),
    Equivalent(u32),
    Class(ByteClass, Case, Option<CaseMap>),
    Repeat(u32, usize),
    Fill(u32),
}

impl Part {
    fn run(self, fill: usize) -> Run {
        match self {
            Self::Range(start, end) => Run::Range(start as u8..=end as u8),
            Self::Equivalent(byte) => Run::Range(byte as u8..=byte as u8),
            Self::Class(contains, case, mapping) => Run::Class(0..=u8::MAX, contains, case, mapping),
            Self::Repeat(byte, count) => Run::Repeat(byte as u8, count),
            Self::Fill(byte) => Run::Repeat(byte as u8, fill),
        }
    }
}

enum Run {
    Range(RangeInclusive<u8>),
    Class(RangeInclusive<u8>, ByteClass, Case, Option<CaseMap>),
    Repeat(u8, usize),
}

impl Iterator for Run {
    type Item = (u8, Case, bool);

    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Self::Range(bytes) => bytes.next().map(|byte| (byte, Case::Plain, true)),
            Self::Class(bytes, contains, case, mapping) => {
                let byte = bytes.find(|&byte| contains.contains(byte))?;
                let mapped = mapping.map_or(byte, |map| map(byte, *case == Case::Upper));
                // Unmapped source members retain their positions without joining the squeeze set.
                Some((mapped, *case, mapping.is_none() || mapped != byte))
            }
            Self::Repeat(byte, count) => {
                *count = count.checked_sub(1)?;
                Some((*byte, Case::Plain, true))
            }
        }
    }
}

#[derive(Clone, Copy)]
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
    role: Role,
    case_map: CaseMap,
}

impl<'a> Array<'a> {
    pub(super) fn parse(text: &'a [u8], role: Role, classes: ClassLookup, case_map: CaseMap) -> Result<Self, Invalid> {
        let mut array = Self { text, length: 0, mask: [false; 256], fill: None, classes, role, case_map };
        for part in parts(text, classes, role, Some(case_map), take_byte_value) {
            let part = part?;
            let count = match part {
                Part::Equivalent(_) | Part::Class(_, Case::Plain, _) if matches!(role, Role::Translation) => {
                    return Err(Invalid);
                }
                Part::Fill(byte) if !matches!(role, Role::First) && array.fill.is_none() => {
                    array.fill = Some(byte as u8);
                    continue;
                }
                Part::Repeat(byte, count) if !matches!(role, Role::First) => {
                    array.mask[byte as usize] = true;
                    count
                }
                Part::Repeat(..) | Part::Fill(_) => return Err(Invalid),
                _ => part.run(0).map(|(byte, _, included)| array.mask[usize::from(byte)] |= included).count(),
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
        parts(self.text, self.classes, self.role, Some(self.case_map), take_byte_value)
            .map_while(Result::ok).flat_map(move |part| part.run(fill)).map(|(byte, case, _)| (byte, case))
    }
}

pub(super) fn parts(
    mut input: &[u8], classes: ClassLookup, role: Role, case_map: Option<CaseMap>,
    take: fn(&mut &[u8]) -> Result<u32, Invalid>,
) -> impl Iterator<Item = Result<Part, Invalid>> + '_ {
    core::iter::from_fn(move || {
        if input.is_empty() {
            return None;
        }
        let part = parse_part(&mut input, classes, role, case_map, take);
        if part.is_err() {
            input = &[];
        }
        Some(part)
    })
}

fn parse_part(
    input: &mut &[u8], classes: ClassLookup, role: Role, case_map: Option<CaseMap>,
    take: fn(&mut &[u8]) -> Result<u32, Invalid>,
) -> Result<Part, Invalid> {
    if let [b'[', marker @ (b':' | b'='), body @ ..] = *input {
        let end = body.windows(2).position(|pair| pair == [*marker, b']']).ok_or(Invalid)?;
        let mut name = &body[..end];
        *input = &body[end + 2..];
        if *marker == b':' {
            let case = Case::named(name);
            let (members, mapping) = match (role, case) {
                (Role::Translation, Case::Lower) => (b"upper".as_slice(), case_map),
                (Role::Translation, Case::Upper) => (b"lower".as_slice(), case_map),
                _ => (name, None),
            };
            return Ok(Part::Class(classes(members).ok_or(Invalid)?, case, mapping));
        }
        let byte = take(&mut name)?;
        if !name.is_empty() {
            return Err(Invalid);
        }
        return Ok(Part::Equivalent(byte));
    }
    if let Some(mut body) = input.strip_prefix(b"[") {
        if let Ok(byte) = take(&mut body) {
            if let Some(digits) = body.strip_prefix(b"*") {
                if let Some(end) = digits.iter().position(|&byte| byte == b']') {
                    let count = repeat_count(&digits[..end])?;
                    *input = &digits[end + 1..];
                    return Ok(if count == 0 { Part::Fill(byte) } else { Part::Repeat(byte, count) });
                }
            }
        }
    }
    let start = take(input)?;
    if let Some(rest) = input.strip_prefix(b"-").filter(|rest| !rest.is_empty()) {
        *input = rest;
        let end = take(input)?;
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

fn take_byte_value(input: &mut &[u8]) -> Result<u32, Invalid> {
    take_byte(input).map(u32::from)
}

pub(super) fn take_utf8(input: &mut &[u8]) -> Result<u32, Invalid> {
    let mut buffer = [0; 4];
    buffer[0] = take_byte(input)?;
    let width = match buffer[0] {
        0..=0x7f => return Ok(u32::from(buffer[0])),
        0xc2..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf4 => 4,
        _ => return Err(Invalid),
    };
    for byte in &mut buffer[1..width] {
        *byte = take_byte(input)?;
    }
    let text = core::str::from_utf8(&buffer[..width]).map_err(|_| Invalid)?;
    text.chars().next().map(u32::from).ok_or(Invalid)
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
