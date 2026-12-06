//! Positional translation over decoded characters.

extern crate alloc;

use alloc::vec::Vec;
use dcpu32_user::locale_data::collation::CollationRecord;

use super::{Invalid, character_filter::{count_parts, matches, scalars}, operand::{Case, Part}};

pub(super) enum Translation {
    Uniform { target: char, squeeze: bool },
    Positional {
        source: Vec<Segment>,
        target: Vec<Segment>,
        case_targets: Vec<char>,
    },
}

pub(super) struct Segment {
    start: usize,
    case: Case,
    units: Units,
}

enum Units {
    Range(u32, usize),
    Repeat(char, usize),
    Values(Vec<char>),
}

impl Units {
    fn len(&self) -> usize {
        match self {
            Self::Range(_, count) | Self::Repeat(_, count) => *count,
            Self::Values(values) => values.len(),
        }
    }

    fn at(&self, index: usize) -> Option<char> {
        if index >= self.len() { return None; }
        match self {
            Self::Range(first, _) => {
                let ordinal = *first + index as u32;
                char::from_u32(if ordinal >= 0xd800 { ordinal + 0x800 } else { ordinal })
            }
            Self::Repeat(value, _) => Some(*value),
            Self::Values(values) => Some(values[index]),
        }
    }

    fn position(&self, ch: char) -> Option<usize> {
        match self {
            Self::Range(first, count) => {
                let index = ordinal(ch as u32).checked_sub(*first)? as usize;
                (index < *count).then_some(index)
            }
            Self::Repeat(value, count) => (*value == ch && *count != 0).then_some(0),
            Self::Values(values) => values.binary_search(&ch).ok(),
        }
    }
}

fn ordinal(value: u32) -> u32 {
    if value >= 0xe000 { value - 0x800 } else { value }
}

impl Translation {
    pub(super) fn new(
        first: &[Part], second: &[Part], collation: Option<CollationRecord<'static>>,
        case_map: fn(char, bool) -> char,
    ) -> Result<Self, Invalid> {
        if let Some(ch) = uniform(second) {
            let squeeze = !matches!(second, [Part::Fill(_)]) || count_parts(first, collation, 1) != 0;
            return Ok(Self::Uniform { target: ch, squeeze });
        }
        let mut case_targets = Vec::new();
        let (source, length) = segments(first, collation, None, &mut case_targets)?;
        let (mut target, fixed) = segments(second, collation, Some(case_map), &mut case_targets)?;
        if let Some(index) = second.iter().position(|part| matches!(part, Part::Fill(_))) {
            let fill = length.saturating_sub(fixed);
            if let Units::Repeat(_, count) = &mut target[index].units {
                *count = fill;
            }
            for segment in &mut target[index + 1..] {
                segment.start = segment.start.checked_add(fill).ok_or(Invalid)?;
            }
        }
        target.retain(|segment| segment.units.len() != 0);
        if target.is_empty() || target.iter().any(|to| {
            to.case != Case::Plain && !source.iter().any(|from| {
                to.start == from.start && to.case.accepts(from.case) && to.units.len() == from.units.len()
            })
        }) {
            return Err(Invalid);
        }
        case_targets.sort_unstable();
        case_targets.dedup();
        Ok(Self::Positional { source, target, case_targets })
    }

    pub(super) fn map(&self, ch: char, selected: bool) -> char {
        if !selected { return ch; }
        match self {
            Self::Uniform { target, .. } => *target,
            Self::Positional { source, target, .. } => {
                let Some(index) = source.iter().rev().find_map(|span| {
                    span.units.position(ch).map(|local| span.start + local)
                }) else { return ch; };
                let segment = &target[target.partition_point(|span| span.start <= index).saturating_sub(1)];
                let local = (index - segment.start).min(segment.units.len() - 1);
                segment.units.at(local).unwrap_or(ch)
            }
        }
    }

    pub(super) fn squeezes(&self, ch: char) -> bool {
        match self {
            Self::Uniform { target, squeeze } => *squeeze && *target == ch,
            Self::Positional { target, case_targets, .. } => {
                case_targets.binary_search(&ch).is_ok()
                    || target.iter().any(|span| span.case == Case::Plain && span.units.position(ch).is_some())
            }
        }
    }
}

fn uniform(parts: &[Part]) -> Option<char> {
    let value = |part: &Part| match *part {
        Part::Range(first, last) if first == last => Some(first),
        Part::Repeat(value, _) | Part::Fill(value) => Some(value),
        _ => None,
    };
    let first = value(parts.first()?)?;
    parts.iter().all(|part| value(part) == Some(first)).then(|| char::from_u32(first)).flatten()
}

fn segments(
    parts: &[Part], collation: Option<CollationRecord<'static>>,
    case_map: Option<fn(char, bool) -> char>, case_targets: &mut Vec<char>,
) -> Result<(Vec<Segment>, usize), Invalid> {
    let mut result = Vec::new();
    result.try_reserve_exact(parts.len()).map_err(|_| Invalid)?;
    let mut start = 0usize;
    for part in parts {
        let mut case = Case::Plain;
        let units = match *part {
            Part::Range(first, last) => Units::Range(ordinal(first), (ordinal(last) - ordinal(first) + 1) as usize),
            Part::Repeat(value, count) => Units::Repeat(char::from_u32(value).ok_or(Invalid)?, count),
            Part::Fill(value) => Units::Repeat(char::from_u32(value).ok_or(Invalid)?, 0),
            Part::Equivalent(value) if collation.is_none() => Units::Range(ordinal(value), 1),
            Part::Equivalent(_) => {
                let mut values = Vec::new();
                for ch in scalars().filter(|&ch| matches(part, ch, collation)) {
                    push(&mut values, ch)?;
                }
                Units::Values(values)
            }
            Part::Class(class, marker, _) => {
                case = marker;
                let mut values = Vec::new();
                class.try_for_each_scalar(|ch| {
                    let mapped = case_map.map_or(ch, |map| map(ch, case == Case::Upper));
                    if mapped != ch { push(case_targets, mapped)?; }
                    push(&mut values, mapped)
                })?;
                Units::Values(values)
            }
        };
        let end = start.checked_add(units.len()).ok_or(Invalid)?;
        result.push(Segment { start, case, units });
        start = end;
    }
    Ok((result, start))
}

fn push(values: &mut Vec<char>, ch: char) -> Result<(), Invalid> {
    values.try_reserve(1).map_err(|_| Invalid)?;
    values.push(ch);
    Ok(())
}
