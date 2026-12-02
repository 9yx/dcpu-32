use alloc::vec::Vec;
use dcpu32_user::{
    regex::{self, CompileError, MatchOptions, Regex},
    EINVAL, ENOMEM, EOPNOTSUPP,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Syntax {
    Basic,
    Extended,
    Fixed,
}

pub(super) enum Error {
    Syntax,
    BackReference,
    Space,
}

impl Error {
    pub(super) fn code(&self) -> u32 {
        match self { Self::Syntax => EINVAL, Self::BackReference => EOPNOTSUPP, Self::Space => ENOMEM }
    }

    pub(super) fn message(&self) -> &'static [u8] {
        match self {
            Self::Syntax => b"invalid regular expression",
            Self::BackReference => b"regular expression backreferences are not supported",
            Self::Space => b"not enough space to compile pattern",
        }
    }
}

pub(super) enum Pattern {
    Regex(Regex),
    Fixed(Fixed),
}

pub(super) enum Matcher<'a> {
    Regex(regex::Matcher<'a>),
    Fixed(&'a Fixed),
}

impl Pattern {
    pub(super) fn compile(
        line: &[u8], syntax: Syntax, ignore_case: bool, whole: bool,
    ) -> Result<Self, Error> {
        let syntax = match syntax {
            Syntax::Basic => regex::Syntax::Basic,
            Syntax::Extended => regex::Syntax::Extended { minimal: false },
            Syntax::Fixed => return Fixed::new(line, ignore_case, whole).map(Self::Fixed),
        };
        Regex::compile(line, syntax).map(Self::Regex).map_err(|error| match error {
            CompileError::Syntax(_) => Error::Syntax,
            CompileError::BackReference => Error::BackReference,
            CompileError::Space => Error::Space,
        })
    }

    pub(super) fn matcher(&self) -> Result<Matcher<'_>, u32> {
        match self {
            Self::Regex(regex) => regex.matcher().map(Matcher::Regex),
            Self::Fixed(fixed) => Ok(Matcher::Fixed(fixed)),
        }
    }
}

impl Matcher<'_> {
    pub(super) fn matches(&mut self, line: &[u8], ignore_case: bool, whole: bool) -> Result<bool, u32> {
        match self {
            Self::Regex(regex) => {
                let flags = MatchOptions { ignore_case, ..MatchOptions::default() };
                if whole { regex.is_full_match(line, flags) } else { regex.is_match(line, flags) }
            }
            Self::Fixed(fixed) => Ok(fixed.matches(line, ignore_case, whole)),
        }
    }
}

pub(super) struct Fixed {
    needle: Vec<u8>,
    prefix: Vec<usize>,
}

fn fold(byte: u8, ignore_case: bool) -> u8 {
    if ignore_case { byte.to_ascii_lowercase() } else { byte }
}

impl Fixed {
    fn new(line: &[u8], ignore_case: bool, whole: bool) -> Result<Self, Error> {
        let mut needle = Vec::new();
        needle.try_reserve_exact(line.len()).map_err(|_| Error::Space)?;
        needle.extend(line.iter().map(|&byte| fold(byte, ignore_case)));
        let mut prefix = Vec::new();
        if !whole && !needle.is_empty() {
            prefix.try_reserve_exact(needle.len()).map_err(|_| Error::Space)?;
            prefix.push(0);
            let mut matched = 0;
            for at in 1..needle.len() {
                matched = advance(&needle, &prefix, matched, needle[at]);
                prefix.push(matched);
            }
        }
        Ok(Self { needle, prefix })
    }

    fn matches(&self, line: &[u8], ignore_case: bool, whole: bool) -> bool {
        if whole {
            return self.needle.len() == line.len()
                && self.needle.iter().copied().eq(line.iter().map(|&byte| fold(byte, ignore_case)));
        }
        if self.needle.is_empty() {
            return true;
        }
        let mut matched = 0;
        for &byte in line {
            matched = advance(&self.needle, &self.prefix, matched, fold(byte, ignore_case));
            if matched == self.needle.len() {
                return true;
            }
        }
        false
    }
}

fn advance(needle: &[u8], prefix: &[usize], mut matched: usize, byte: u8) -> usize {
    while matched != 0 && needle[matched] != byte {
        matched = prefix[matched - 1];
    }
    matched + usize::from(needle[matched] == byte)
}
