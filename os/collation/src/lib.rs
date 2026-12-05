//! Unicode collation for guest applications that use a process allocator.
#![no_std]

extern crate alloc;

use alloc::vec::Vec;
use core::{cmp::Ordering, convert::Infallible, mem::MaybeUninit};
use icu_collator::{options::{CollatorOptions, Strength}, provider::*, CollationKeySink, Collator};
use icu_locale_core::{locale, Locale};
use icu_normalizer::provider::{NormalizerNfdDataV1, NormalizerNfdTablesV1};
use icu_provider::prelude::*;

struct GuestData;
include!(concat!(env!("OUT_DIR"), "/collation_data.rs"));

pub struct UnicodeCollator(Collator);

pub type Russian = UnicodeCollator;

impl UnicodeCollator {
    pub fn new() -> Self {
        Self::with_strength(locale!("ru"), None)
    }

    pub fn root() -> Self {
        Self::with_strength(locale!("und"), None)
    }

    pub fn root_primary() -> Self {
        Self::with_strength(locale!("und"), Some(Strength::Primary))
    }

    pub fn russian_primary() -> Self {
        Self::with_strength(locale!("ru"), Some(Strength::Primary))
    }

    fn with_strength(locale: Locale, strength: Option<Strength>) -> Self {
        let mut options = CollatorOptions::default();
        options.strength = strength;
        Self(Collator::try_new_unstable(&GuestData, locale.into(), options)
            .expect("root and Russian collation data are compiled in"))
    }

    pub fn compare(&self, left: &[u8], right: &[u8]) -> Ordering {
        self.0.as_borrowed().compare_utf8(left, right)
    }

    /// Append the sort key without a NUL terminator.
    pub fn append_key(&self, input: &str, output: &mut Vec<u8>) {
        let Ok(()) = self.0.as_borrowed().write_sort_key_to(input, output);
    }

    pub fn compare_wide(&self, left: &[i32], right: &[i32]) -> Ordering {
        self.0.as_borrowed().compare_utf16(&utf16(left), &utf16(right))
    }

    /// Returns the key length excluding NUL and terminates keys that fit.
    pub fn key(&self, input: &[u8], output: &mut [MaybeUninit<u8>]) -> usize {
        let Ok(length) = self.0.as_borrowed().write_sort_key_utf8_to(input, &mut Key(output));
        length
    }

    pub fn wide_key(&self, input: &[i32], output: &mut [MaybeUninit<i32>]) -> usize {
        let Ok(length) = self.0.as_borrowed().write_sort_key_utf16_to(&utf16(input), &mut Key(output));
        length
    }
}

struct Key<'a, T>(&'a mut [MaybeUninit<T>]);

impl<T: From<u8>> CollationKeySink for Key<'_, T> {
    type Error = Infallible;
    type State = usize;
    type Output = usize;

    fn write(&mut self, offset: &mut usize, bytes: &[u8]) -> Result<(), Infallible> {
        if let Some(tail) = self.0.get_mut(*offset..) {
            for (dst, &byte) in tail.iter_mut().zip(bytes) {
                dst.write(T::from(byte));
            }
        }
        *offset += bytes.len();
        Ok(())
    }

    fn finish(&mut self, length: usize) -> Result<usize, Infallible> {
        if let Some(end) = self.0.get_mut(length) {
            end.write(T::from(0));
        }
        Ok(length)
    }
}

impl Default for UnicodeCollator {
    fn default() -> Self {
        Self::new()
    }
}

fn utf16(input: &[i32]) -> Vec<u16> {
    let mut result = Vec::with_capacity(input.len());
    for &value in input {
        let character = char::from_u32(value as u32).unwrap_or(char::REPLACEMENT_CHARACTER);
        result.extend_from_slice(character.encode_utf16(&mut [0; 2]));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_and_russian_order_follow_their_profile() {
        assert_eq!(UnicodeCollator::root().compare("ä".as_bytes(), b"z"), Ordering::Less);
        assert_eq!(Russian::new().compare("ёж".as_bytes(), "ж".as_bytes()), Ordering::Less);
        assert_eq!(UnicodeCollator::root_primary().compare("ä".as_bytes(), b"A"), Ordering::Equal);
        assert_eq!(UnicodeCollator::root_primary().compare("ё".as_bytes(), "е".as_bytes()), Ordering::Equal);
        assert_eq!(UnicodeCollator::russian_primary().compare("ё".as_bytes(), "Ё".as_bytes()), Ordering::Equal);
    }
}
