//! Case mappings shared by wide characters and locale-aware matching.

use super::{conversion::decode_utf8, Charmap};
use crate::locale_data::classes::{Case, Class, ClassRecord};

pub(crate) const ALPHA: u16 = 1 << 0;
pub(crate) const LOWERCASE: u16 = 1 << 1;
pub(crate) const UPPERCASE: u16 = 1 << 2;
pub(crate) const BLANK: u16 = 1 << 3;

mod unicode17;

#[derive(Clone, Copy)]
pub struct CaseMapping {
    pub(crate) charmap: Charmap,
    classes: Option<ClassRecord<'static>>,
}

impl CaseMapping {
    pub const PORTABLE: Self = Self::new(Charmap::Latin1, None);
    pub const UTF8: Self = Self::new(Charmap::Utf8, None);

    pub(crate) const fn new(charmap: Charmap, classes: Option<ClassRecord<'static>>) -> Self {
        Self { charmap, classes }
    }

    pub fn is_utf8(self) -> bool {
        self.charmap == Charmap::Utf8
    }

    pub fn has_local_case(self) -> bool {
        self.classes.is_some() || !matches!(self.charmap, Charmap::Latin1 | Charmap::Ascii)
    }

    pub fn decode(self, bytes: &[u8]) -> Option<(char, usize)> {
        if self.is_utf8() {
            decode_utf8(bytes).ok()
        } else {
            self.charmap.decode_byte(*bytes.first()?).map(|ch| (ch, 1))
        }
    }

    pub fn is_alnum(self, ch: char) -> bool {
        self.in_class(ch, Class::Alnum, ALPHA)
    }

    pub fn is_blank(self, ch: char) -> bool {
        self.in_class(ch, Class::Blank, BLANK)
    }

    fn in_class(self, ch: char, class: Class, mask: u16) -> bool {
        match self.classes {
            Some(classes) => classes.contains(ch as u32, class),
            None if ch.is_ascii() => class.portable(ch as u8),
            None => self.charmap.unicode(ch as u32) && properties(ch as u32) & mask != 0,
        }
    }

    /// Convert one lowercase or uppercase character in the locale's encoding.
    pub fn toggle<'a>(self, input: &[u8], output: &'a mut [u8; 4]) -> Option<&'a [u8]> {
        let (ch, _) = self.decode(input)?;
        let value = ch as u32;
        let (lower, upper) = match self.classes {
            Some(classes) => (classes.contains(value, Class::Lower), classes.contains(value, Class::Upper)),
            None if ch.is_ascii() => (ch.is_ascii_lowercase(), ch.is_ascii_uppercase()),
            None if self.charmap.unicode(value) => {
                let mask = properties(value);
                (mask & LOWERCASE != 0, mask & UPPERCASE != 0)
            }
            None => return None,
        };
        let case = match (lower, upper) {
            (true, _) => Case::Upper,
            (false, true) => Case::Lower,
            _ => return None,
        };
        let mapped = self.map(value, case);
        if mapped == value {
            return None;
        }
        let mapped = char::from_u32(mapped)?;
        if self.is_utf8() {
            return Some(mapped.encode_utf8(output).as_bytes());
        }
        output[0] = self.charmap.encode_byte(mapped)?;
        Some(&output[..1])
    }

    /// The installed case pairs. An empty table disables the built-in rules.
    pub fn custom_pairs(self) -> Option<impl Iterator<Item = (u32, u32)> + Clone> {
        self.classes?.case_pairs()
    }

    /// The common key for a character and its built-in Unicode case variants.
    /// Callers use `custom_pairs` for explicitly installed mappings.
    pub fn builtin_fold_key(self, ch: char) -> u32 {
        if ch.is_ascii() {
            return ch.to_ascii_lowercase() as u32;
        }
        let upper = self.map(ch as u32, Case::Upper);
        self.map(upper, Case::Lower)
    }

    pub(crate) fn map(self, value: u32, case: Case) -> u32 {
        if let Some(mapped) = self.classes.and_then(|table| table.map_case(value, case)) {
            return mapped;
        }
        if value < 128 {
            let byte = value as u8;
            return u32::from(match case { Case::Lower => byte.to_ascii_lowercase(), Case::Upper => byte.to_ascii_uppercase() });
        }
        if !self.charmap.unicode(value) {
            return value;
        }
        let table = match case { Case::Lower => unicode17::LOWER, Case::Upper => unicode17::UPPER };
        let mapped = value.wrapping_add_signed(lookup(table, value));
        if mapped < 128 || self.charmap.unicode(mapped) { mapped } else { value }
    }

    pub(crate) fn variants(self, value: char) -> impl Iterator<Item = char> {
        [value as u32, self.map(value as u32, Case::Lower), self.map(value as u32, Case::Upper)]
            .into_iter().filter_map(char::from_u32)
    }

    pub(crate) fn equivalent(self, left: char, right: char) -> bool {
        if left == right { return true; }
        if self.classes.is_none() && left.is_ascii() && right.is_ascii() {
            return left.eq_ignore_ascii_case(&right);
        }
        let right = [right as u32, self.map(right as u32, Case::Lower), self.map(right as u32, Case::Upper)];
        self.variants(left).any(|ch| right.contains(&(ch as u32)))
    }
}

const PROPERTY_BITS: u32 = 9;
const PROPERTY_MASK: u32 = (1 << PROPERTY_BITS) - 1;

const fn property_transition_count(ranges: &[(u32, u32, u16)]) -> usize {
    let mut count = 0;
    let mut index = 0;
    while index < ranges.len() {
        count += 1;
        if index + 1 == ranges.len() || ranges[index].1 + 1 < ranges[index + 1].0 {
            count += 1;
        }
        index += 1;
    }
    count
}

// A transition holds a Unicode position and the property bits from there.
// Explicit zero transitions represent gaps in the generated ranges.
const fn property_transitions<const N: usize>(ranges: &[(u32, u32, u16)]) -> [u32; N] {
    let mut packed = [0; N];
    let mut index = 0;
    let mut next = 0;
    while index < ranges.len() {
        let (start, end, properties) = ranges[index];
        assert!((properties as u32) <= PROPERTY_MASK && end <= 0x10_ffff);
        packed[next] = (start << PROPERTY_BITS) | properties as u32;
        next += 1;
        if index + 1 == ranges.len() || end + 1 < ranges[index + 1].0 {
            packed[next] = (end + 1) << PROPERTY_BITS;
            next += 1;
        }
        index += 1;
    }
    packed
}

const PROPERTY_TRANSITIONS: [u32; property_transition_count(unicode17::PROPERTIES)] =
    property_transitions(unicode17::PROPERTIES);

pub(crate) fn properties(value: u32) -> u16 {
    let index = PROPERTY_TRANSITIONS.partition_point(|entry| entry >> PROPERTY_BITS <= value);
    index.checked_sub(1).map_or(0, |previous| (PROPERTY_TRANSITIONS[previous] & PROPERTY_MASK) as u16)
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub(crate) fn property_ranges() -> impl Iterator<Item = (u32, u32)> {
    unicode17::PROPERTIES.iter().map(|&(start, end, _)| (start, end))
}

pub(crate) fn lookup<T: Copy + Default>(table: &[(u32, u32, T)], value: u32) -> T {
    let index = table.partition_point(|&(_, end, _)| end < value);
    table.get(index).filter(|&&(start, _, _)| start <= value).map_or_else(T::default, |&(_, _, item)| item)
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_properties_match_generated_ranges_and_gaps() {
        for &(start, end, _) in unicode17::PROPERTIES {
            for value in [start - 1, start, end, end + 1] {
                assert_eq!(properties(value), lookup(unicode17::PROPERTIES, value), "{value:#x}");
            }
        }
        assert_eq!(properties(u32::MAX), 0);
    }

    #[test]
    fn built_in_fold_keys_agree_for_every_encoded_case_pair() {
        let utf8 = CaseMapping::UTF8;
        for table in [unicode17::LOWER, unicode17::UPPER] {
            for &(start, end, delta) in table {
                for value in start..=end {
                    let source = char::from_u32(value).unwrap();
                    let target = char::from_u32(value.wrapping_add_signed(delta)).unwrap();
                    assert_eq!(utf8.builtin_fold_key(source), utf8.builtin_fold_key(target), "{source:?}, {target:?}");
                }
            }
        }
        for charmap in Charmap::ALL.into_iter().filter(|map| *map != Charmap::Utf8) {
            let mapping = CaseMapping::new(charmap, None);
            for source in (0..=u8::MAX).filter_map(|byte| charmap.decode_byte(byte)) {
                for target in mapping.variants(source) {
                    assert_eq!(mapping.builtin_fold_key(source), mapping.builtin_fold_key(target),
                               "{} {source:?}, {target:?}", charmap.name().to_str().unwrap());
                }
            }
        }
    }
}
