//! Fixed-string search over bytes or locale case keys.

extern crate alloc;
use alloc::vec::Vec;
use dcpu32_user::{encoding::case::CaseMapping, ENOMEM};

/// One case table for all fixed patterns in an invocation.
pub struct Fold {
    mapping: CaseMapping,
    installed: Option<Vec<(u32, u32)>>,
}

impl Fold {
    pub fn new(mapping: CaseMapping) -> Result<Option<Self>, u32> {
        if !mapping.has_local_case() {
            return Ok(None);
        }
        let installed = mapping.custom_pairs().map(case_classes).transpose()?;
        Ok(Some(Self { mapping, installed }))
    }

    fn key(&self, ch: char) -> u32 {
        let Some(installed) = &self.installed else { return self.mapping.builtin_fold_key(ch); };
        let value = ch as u32;
        installed.binary_search_by_key(&value, |entry| entry.0)
            .map_or(value, |index| installed[index].1)
    }

    fn keys<'a>(&'a self, mut bytes: &'a [u8]) -> impl Iterator<Item = u32> + 'a {
        core::iter::from_fn(move || {
            let first = *bytes.first()?;
            let (key, width) = self.mapping.decode(bytes).map_or_else(
                || (0x11_0000 + u32::from(first), 1),
                |(ch, width)| (self.key(ch), width),
            );
            bytes = &bytes[width..];
            Some(key)
        })
    }
}

/// KMP requires an equality relation. Use one key per component even when
/// an installed table lists several directed pairs for the same letter.
fn case_classes(pairs: impl Iterator<Item = (u32, u32)> + Clone) -> Result<Vec<(u32, u32)>, u32> {
    let mut keys = Vec::new();
    for (from, to) in pairs.clone() {
        keys.try_reserve(2).map_err(|_| ENOMEM)?;
        keys.extend([(from, 0), (to, 0)]);
    }
    keys.sort_unstable_by_key(|entry| entry.0);
    keys.dedup_by_key(|entry| entry.0);
    for (index, entry) in keys.iter_mut().enumerate() {
        entry.1 = index as u32;
    }
    for (from, to) in pairs {
        let from = keys.binary_search_by_key(&from, |entry| entry.0).unwrap();
        let to = keys.binary_search_by_key(&to, |entry| entry.0).unwrap();
        let from = root(&mut keys, from);
        let to = root(&mut keys, to);
        keys[from.max(to)].1 = from.min(to) as u32;
    }
    for index in 0..keys.len() {
        keys[index].1 = root(&mut keys, index) as u32;
    }
    // Roots precede members because union always picks the smaller index.
    // Replace parent indices with the representative Unicode scalar.
    for index in (0..keys.len()).rev() {
        keys[index].1 = keys[keys[index].1 as usize].0;
    }
    Ok(keys)
}

fn root(keys: &mut [(u32, u32)], mut index: usize) -> usize {
    while keys[index].1 as usize != index {
        let parent = keys[index].1 as usize;
        keys[index].1 = keys[parent].1;
        index = parent;
    }
    index
}

pub struct Fixed<'a> {
    search: Search<'a>,
    whole: bool,
}

enum Search<'a> {
    Bytes { needle: Needle<u8>, ignore_case: bool },
    Folded { needle: Needle<u32>, fold: &'a Fold },
}

impl<'a> Fixed<'a> {
    pub fn new(line: &[u8], ignore_case: bool, whole: bool, fold: Option<&'a Fold>) -> Result<Self, u32> {
        let search = if let Some(fold) = fold.filter(|_| ignore_case) {
            Search::Folded { needle: Needle::new(fold.keys(line), line.len(), whole)?, fold }
        } else {
            Search::Bytes {
                needle: Needle::new(bytes(line, ignore_case), line.len(), whole)?,
                ignore_case,
            }
        };
        Ok(Self { search, whole })
    }

    pub fn matches(&self, line: &[u8]) -> bool {
        match &self.search {
            Search::Bytes { needle, ignore_case } => needle.matches(bytes(line, *ignore_case), self.whole),
            Search::Folded { needle, fold } => needle.matches(fold.keys(line), self.whole),
        }
    }
}

fn bytes(line: &[u8], ignore_case: bool) -> impl Iterator<Item = u8> + '_ {
    line.iter().map(move |&byte| if ignore_case { byte.to_ascii_lowercase() } else { byte })
}

struct Needle<T> {
    keys: Vec<T>,
    prefix: Vec<usize>,
}

impl<T: Copy + Eq> Needle<T> {
    fn new(input: impl Iterator<Item = T>, capacity: usize, whole: bool) -> Result<Self, u32> {
        let mut keys = Vec::new();
        keys.try_reserve_exact(capacity).map_err(|_| ENOMEM)?;
        keys.extend(input);
        let mut prefix = Vec::new();
        if !whole && !keys.is_empty() {
            prefix.try_reserve_exact(keys.len()).map_err(|_| ENOMEM)?;
            prefix.push(0);
            let mut matched = 0;
            for &key in &keys[1..] {
                matched = advance(&keys, &prefix, matched, key);
                prefix.push(matched);
            }
        }
        Ok(Self { keys, prefix })
    }

    fn matches(&self, input: impl Iterator<Item = T>, whole: bool) -> bool {
        if whole {
            return self.keys.iter().copied().eq(input);
        }
        if self.keys.is_empty() {
            return true;
        }
        let mut matched = 0;
        for key in input {
            matched = advance(&self.keys, &self.prefix, matched, key);
            if matched == self.keys.len() {
                return true;
            }
        }
        false
    }
}

fn advance<T: Eq>(keys: &[T], prefix: &[usize], mut matched: usize, key: T) -> usize {
    while matched != 0 && keys[matched] != key {
        matched = prefix[matched - 1];
    }
    matched + usize::from(keys[matched] == key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn case_keys_keep_fixed_search_linear_and_compare_complete_characters() {
        let fold = Fold::new(CaseMapping::UTF8).unwrap().unwrap();
        let search = Fixed::new("kΣk".as_bytes(), true, false, Some(&fold)).unwrap();
        assert!(search.matches("xKσKz".as_bytes()));
        assert!(search.matches("KΣkKςK".as_bytes()));
        assert!(!search.matches("KσXk".as_bytes()));
        let whole = Fixed::new("kΣk".as_bytes(), true, true, Some(&fold)).unwrap();
        assert!(whole.matches("KςK".as_bytes()));
        assert!(!whole.matches("KςKx".as_bytes()));
        let raw = Fixed::new(b"\x84", true, false, Some(&fold)).unwrap();
        assert!(!raw.matches("K".as_bytes()));
        assert!(raw.matches(b"_\x84_"));
        assert!(Fixed::new(b"\x84", false, false, Some(&fold)).unwrap().matches("K".as_bytes()));
        assert!(Fixed::new(b"", true, false, Some(&fold)).unwrap().matches(b"x"));
        assert!(!Fixed::new(b"", true, true, Some(&fold)).unwrap().matches(b"x"));
    }

    #[test]
    fn installed_case_classes_handle_shared_and_indirect_pairs() {
        assert_eq!(
            case_classes([(98, 67), (97, 66), (67, 97), (100, 68)].into_iter()).unwrap(),
            [(66, 66), (67, 66), (68, 68), (97, 66), (98, 66), (100, 68)],
        );
    }
}
