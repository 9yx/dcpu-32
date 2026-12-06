//! POSIX tr byte transformation tables and streaming state.

mod operand;
mod character_filter;
mod character_translation;

pub use character_filter::CharacterFilter;
pub use character_translation::CharacterOrder;

use dcpu32_user::pattern::{ClassLookup, portable_class};
use operand::{Array, Case, Role};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Invalid;

#[derive(Clone, Copy, Default)]
pub struct Options {
    pub complement: bool,
    pub delete: bool,
    pub squeeze: bool,
}

impl Options {
    fn valid(self, second: bool) -> bool {
        match (self.delete, self.squeeze) {
            (true, false) => !second,
            (true, true) | (false, false) => second,
            (false, true) => true,
        }
    }
}

pub struct Translator {
    translation: [u8; 256],
    deletion: [bool; 256],
    squeezing: [bool; 256],
    previous: Option<u8>,
}

impl Translator {
    pub fn new(options: Options, first: &[u8], second: Option<&[u8]>) -> Result<Self, Invalid> {
        Self::new_with_locale(options, first, second, portable_class, |byte, upper| {
            if upper { byte.to_ascii_uppercase() } else { byte.to_ascii_lowercase() }
        }, None)
    }

    pub fn new_with_locale(
        options: Options, first: &[u8], second: Option<&[u8]>, classes: ClassLookup,
        case_map: fn(u8, bool) -> u8,
        complement_order: Option<&[u8]>,
    ) -> Result<Self, Invalid> {
        if !options.valid(second.is_some()) {
            return Err(Invalid);
        }

        let first = Array::parse(first, Role::First, classes, case_map)?;
        let binary_order: [u8; 256] = core::array::from_fn(|byte| byte as u8);
        let alphabet = complement_order.unwrap_or(&binary_order);
        let first_mask = first.mask(0);
        let selected = if options.complement {
            let mut selected = [false; 256];
            for &byte in alphabet {
                selected[usize::from(byte)] = !first_mask[usize::from(byte)];
            }
            selected
        } else {
            first_mask
        };
        let length = if options.complement {
            selected.iter().filter(|&&included| included).count()
        } else {
            first.length
        };
        let mut translator = Self {
            translation: core::array::from_fn(|byte| byte as u8),
            deletion: if options.delete { selected } else { [false; 256] },
            squeezing: [false; 256],
            previous: None,
        };

        if let Some(second) = second {
            let role = if options.delete { Role::Squeeze } else { Role::Translation };
            let second = Array::parse(second, role, classes, case_map)?;
            if options.squeeze {
                translator.squeezing = second.mask(length);
            }
            if !options.delete {
                let mut targets = second.bytes(length);
                let mut last = None;
                let complement = alphabet.iter().copied().filter(|&byte| selected[usize::from(byte)])
                    .map(|byte| (byte, Case::Plain));
                let source = complement.take(if options.complement { length } else { 0 })
                    .chain(first.bytes(0).take(if options.complement { 0 } else { length }));
                for (byte, case) in source {
                    let (target, target_case) = targets.next().or(last).ok_or(Invalid)?;
                    if !target_case.accepts(case) {
                        return Err(Invalid);
                    }
                    translator.translation[usize::from(byte)] = target;
                    last = Some((target, target_case));
                }
            }
        } else if options.squeeze {
            translator.squeezing = selected;
        }
        Ok(translator)
    }

    /// Compact a block in place. Squeezing remembers the last output byte.
    pub fn apply(&mut self, bytes: &mut [u8]) -> usize {
        let mut used = 0;
        for index in 0..bytes.len() {
            let input = usize::from(bytes[index]);
            if self.deletion[input] {
                continue;
            }
            let byte = self.translation[input];
            if self.previous == Some(byte) && self.squeezing[usize::from(byte)] {
                continue;
            }
            bytes[used] = byte;
            used += 1;
            self.previous = Some(byte);
        }
        used
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translation_preserves_relative_case_class_and_duplicate_positions() {
        let mut translator = Translator::new(Options::default(), b"[:lower:]aa", Some(b"[:upper:]xy")).unwrap();
        let mut data = *b"azAa";
        let length = translator.apply(&mut data);
        assert_eq!(&data[..length], b"yZAy");
        assert!(Translator::new(Options::default(), b"a", Some(b"[:upper:]")).is_err());
    }

    #[test]
    fn complements_and_counted_repeats_are_bounded_by_the_byte_alphabet() {
        let options = Options { complement: true, ..Options::default() };
        let mut translator = Translator::new(options, b"a", Some(b"[x*]y")).unwrap();
        let mut data = [0, b'a', 254, 255];
        let length = translator.apply(&mut data);
        assert_eq!(&data[..length], b"xaxy");
        let mut translator = Translator::new(Options::default(), b"abc", Some(b"[q*1000000000]")).unwrap();
        let mut data = *b"abc";
        translator.apply(&mut data);
        assert_eq!(&data, b"qqq");
        let mut translator = Translator::new(Options::default(), b"abcde", Some(b"[x*02][y*]z")).unwrap();
        let mut data = *b"abcde";
        translator.apply(&mut data);
        assert_eq!(&data, b"xxyyz");
    }

    #[test]
    fn deletion_precedes_squeezing_across_blocks() {
        let options = Options { delete: true, squeeze: true, ..Options::default() };
        let mut translator = Translator::new(options, br"[=x=]\000", Some(b"[:digit:]")).unwrap();
        let mut first = *b"\x00a11x";
        let mut second = *b"x1b222";
        let length = translator.apply(&mut first);
        assert_eq!(&first[..length], b"a1");
        let length = translator.apply(&mut second);
        assert_eq!(&second[..length], b"b2");
    }

    #[test]
    fn squeezing_uses_the_complement_when_given_one_operand() {
        let options = Options { complement: true, squeeze: true, ..Options::default() };
        let mut translator = Translator::new(options, b"a", None).unwrap();
        let mut data = *b"aabbcc\xff\xff";
        let length = translator.apply(&mut data);
        assert_eq!(&data[..length], b"aabc\xff");
    }
}
