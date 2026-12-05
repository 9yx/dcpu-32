use super::fixed::{Fixed, Fold};
use dcpu32_user::{
    locale_data::collation::CollationRecord,
    regex::{self, CompileError, MatchOptions, Regex},
    EINVAL, ENOMEM,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Syntax {
    Basic,
    Extended,
    Fixed,
}

pub(super) enum Error {
    Syntax,
    Space,
}

impl Error {
    pub(super) fn code(&self) -> u32 {
        match self { Self::Syntax => EINVAL, Self::Space => ENOMEM }
    }

    pub(super) fn message(&self) -> &'static [u8] {
        match self {
            Self::Syntax => b"invalid regular expression",
            Self::Space => b"not enough space to compile pattern",
        }
    }
}

pub(super) enum Pattern<'a> {
    Regex(Regex),
    Fixed(Fixed<'a>),
}

pub(super) enum Matcher<'a> {
    Regex(regex::Matcher<'a>),
    Fixed(&'a Fixed<'a>),
}

impl<'a> Pattern<'a> {
    pub(super) fn compile(
        line: &[u8], syntax: Syntax, ignore_case: bool, whole: bool,
        collation: Option<CollationRecord<'static>>, fold: Option<&'a Fold>,
    ) -> Result<Self, Error> {
        let syntax = match syntax {
            Syntax::Basic => regex::Syntax::Basic,
            Syntax::Extended => regex::Syntax::Extended { minimal: false },
            Syntax::Fixed => return Fixed::new(line, ignore_case, whole, fold).map(Self::Fixed).map_err(|_| Error::Space),
        };
        Regex::compile_with_ctype(line, syntax, dcpu32_user::ffi::locale_regex_class, collation, dcpu32_user::ffi::locale_regex_case(), ignore_case).map(Self::Regex).map_err(|error| match error {
            CompileError::Syntax(_) => Error::Syntax,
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
            Self::Fixed(fixed) => Ok(fixed.matches(line)),
        }
    }
}
