//! Positional translation over decoded characters.

extern crate alloc;

use alloc::vec::Vec;
use core::{cmp::Ordering, ops::Range};
use dcpu32_user::locale_data::collation::CollationRecord;

use super::{Invalid, character_filter::{contains, count_parts, matches, scalars}, operand::{Case, Part}};

const SCALARS: usize = 0x110000 - 0x800;

#[derive(Clone, Copy)]
pub enum CharacterOrder<'a> {
    Scalar,
    Installed(CollationRecord<'static>),
    Locale(&'a dyn Fn(char, char) -> Ordering),
}

pub(super) enum Translation {
    Uniform { target: char, squeeze: bool },
    Positional {
        source: Source,
        target: Vec<Segment>,
        case_targets: Vec<char>,
    },
}

pub(super) struct Segment {
    start: usize,
    case: Case,
    units: Units,
}

pub(super) enum Source {
    Ordered(Vec<Segment>),
    Complement(Complement),
}

pub(super) struct Complement {
    excluded: Vec<(Range<u32>, usize)>,
    length: usize,
    cache: [Option<(char, char)>; 32],
}

impl Complement {
    fn new(source: &[Segment]) -> Result<Self, Invalid> {
        let mut ranges: Vec<Range<u32>> = Vec::new();
        let mut append = |range: Range<u32>| {
            if let Some(last) = ranges.last_mut().filter(|last| last.end == range.start) {
                last.end = range.end;
            } else {
                ranges.try_reserve(1).map_err(|_| Invalid)?;
                ranges.push(range);
            }
            Ok(())
        };
        for segment in source {
            match &segment.units {
                Units::Range(first, count) => append(*first..*first + *count as u32)?,
                Units::Values(values) => {
                    for &value in values {
                        let start = ordinal(value as u32);
                        append(start..start + 1)?;
                    }
                }
                Units::Repeat(..) => return Err(Invalid),
            }
        }
        ranges.sort_unstable_by_key(|range| range.start);
        let mut excluded: Vec<(Range<u32>, usize)> = Vec::new();
        excluded.try_reserve_exact(ranges.len()).map_err(|_| Invalid)?;
        for range in ranges {
            if let Some((last, _)) = excluded.last_mut().filter(|(last, _)| range.start <= last.end) {
                last.end = last.end.max(range.end);
            } else {
                let below = excluded.last().map_or(0, |(last, below)| below + last.len());
                excluded.push((range, below));
            }
        }
        let removed = excluded.last().map_or(0, |(last, below)| below + last.len());
        Ok(Self { excluded, length: SCALARS - removed, cache: [None; 32] })
    }

    fn below(&self, value: u32) -> usize {
        let value = ordinal(value);
        let index = self.excluded.partition_point(|(range, _)| range.start < value);
        let removed = index.checked_sub(1).map_or(0, |previous| {
            let (range, below) = &self.excluded[previous];
            below + (range.end.min(value) - range.start) as usize
        });
        value as usize - removed
    }

    fn includes(&self, value: char) -> bool {
        let value = ordinal(value as u32);
        let index = self.excluded.partition_point(|(range, _)| range.end <= value);
        !self.excluded.get(index).is_some_and(|(range, _)| range.contains(&value))
    }

    fn map(&mut self, ch: char, target: &[Segment], order: CharacterOrder<'_>) -> char {
        if matches!(order, CharacterOrder::Scalar) {
            return target_at(target, self.below(ch as u32));
        }
        let slot = (ch as usize) % self.cache.len();
        if let Some((_, output)) = self.cache[slot].filter(|&(input, _)| input == ch) {
            return output;
        }
        let rank = if let CharacterOrder::Installed(record) = order {
            record.character_rank_in(ch, |value| self.below(value), |value| self.includes(value))
        } else {
            None
        };
        let mapped = rank.map_or_else(|| self.scan_rank(ch, target, order), |rank| target_at(target, rank));
        self.cache[slot] = Some((ch, mapped));
        mapped
    }

    fn scan_rank(&self, ch: char, target: &[Segment], order: CharacterOrder<'_>) -> char {
        let mut low = 0;
        let mut high = self.length - 1;
        for candidate in scalars().filter(|&value| value != ch && self.includes(value)) {
            let comparison = match order {
                CharacterOrder::Scalar => candidate.cmp(&ch),
                CharacterOrder::Installed(record) => record.compare_wide(&[candidate as i32], &[ch as i32]),
                CharacterOrder::Locale(compare) => compare(candidate, ch),
            };
            if comparison.then(candidate.cmp(&ch)).is_lt() { low += 1; } else { high -= 1; }
            // Once the remaining rank interval lies in one repeat, further
            // comparisons cannot affect the replacement.
            let span = target_segment(target, low);
            if core::ptr::eq(span, target_segment(target, high))
                && (matches!(span.units, Units::Repeat(..)) || low >= span.start + span.units.len() - 1)
            {
                return target_at(target, low);
            }
        }
        target_at(target, low)
    }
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
    value - value.saturating_sub(0xd800).min(0x800)
}

fn target_segment(target: &[Segment], index: usize) -> &Segment {
    &target[target.partition_point(|span| span.start <= index).saturating_sub(1)]
}

fn target_at(target: &[Segment], index: usize) -> char {
    let span = target_segment(target, index);
    span.units.at((index - span.start).min(span.units.len() - 1)).unwrap()
}

impl Translation {
    pub(super) fn new(
        first: &[Part], second: &[Part], collation: Option<CollationRecord<'static>>,
        case_map: fn(char, bool) -> char, complement: bool,
    ) -> Result<Self, Invalid> {
        if let Some(ch) = uniform(second) {
            let nonempty = || if complement {
                scalars().any(|ch| !contains(first, ch, collation))
            } else {
                count_parts(first, collation, 1) != 0
            };
            let squeeze = !matches!(second, [Part::Fill(_)]) || nonempty();
            return Ok(Self::Uniform { target: ch, squeeze });
        }
        let mut case_targets = Vec::new();
        let (source, mut length) = segments(first, collation, None, &mut case_targets)?;
        let source = if complement {
            let complement = Complement::new(&source)?;
            length = complement.length;
            Source::Complement(complement)
        } else {
            Source::Ordered(source)
        };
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
            to.case != Case::Plain && match &source {
                Source::Complement(_) => true,
                Source::Ordered(source) => !source.iter().any(|from| {
                    to.start == from.start && to.case.accepts(from.case) && to.units.len() == from.units.len()
                }),
            }
        }) {
            return Err(Invalid);
        }
        case_targets.sort_unstable();
        case_targets.dedup();
        Ok(Self::Positional { source, target, case_targets })
    }

    pub(super) fn map(&mut self, ch: char, selected: bool, order: CharacterOrder<'_>) -> char {
        if !selected { return ch; }
        match self {
            Self::Uniform { target, .. } => *target,
            Self::Positional { source: Source::Complement(source), target, .. } => source.map(ch, target, order),
            Self::Positional { source: Source::Ordered(source), target, .. } => {
                let Some(index) = source.iter().rev().find_map(|span| {
                    span.units.position(ch).map(|local| span.start + local)
                }) else { return ch; };
                target_at(target, index)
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
