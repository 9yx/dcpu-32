//! Interpret IFS using the selected character encoding.

use dcpu32_user::encoding::conversion::LocaleCodeset;

#[derive(Clone, Copy)]
pub(super) struct Ifs<'a> {
    separators: &'a [u8],
    multibyte: bool,
}

impl<'a> Ifs<'a> {
    pub(super) fn new(separators: &'a [u8], utf8: impl FnOnce() -> bool) -> Self {
        Self { separators, multibyte: !separators.is_ascii() && utf8() }
    }

    pub(super) fn is_empty(self) -> bool {
        self.separators.is_empty()
    }

    pub(super) fn first(self) -> &'a [u8] {
        self.unit(self.separators)
    }

    pub(super) fn unit<'b>(self, input: &'b [u8]) -> &'b [u8] {
        let width = if self.multibyte {
            LocaleCodeset::UTF8.first_character_width(input)
        } else {
            usize::from(!input.is_empty())
        };
        &input[..width]
    }

    pub(super) fn contains(self, unit: &[u8]) -> bool {
        if let [byte] = unit {
            if !self.multibyte || byte.is_ascii() {
                return self.separators.contains(byte);
            }
        }
        let mut remaining = self.separators;
        while !remaining.is_empty() {
            let separator = self.unit(remaining);
            if unit == separator {
                return true;
            }
            remaining = &remaining[separator.len()..];
        }
        false
    }
}

pub(super) fn whitespace(unit: &[u8]) -> bool {
    matches!(unit, b" " | b"\t" | b"\n")
}
