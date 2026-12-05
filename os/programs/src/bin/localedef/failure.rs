//! Classify localedef diagnostics by the POSIX exit status they require.

use dcpu32_user::{EFBIG, ENAMETOOLONG, ENOMEM};

pub(super) enum Failure {
    Invalid(&'static [u8]),
    Limit(&'static [u8]),
}

impl Failure {
    pub(super) fn from_io(error: u32, message: &'static [u8]) -> Self {
        match error {
            EFBIG | ENAMETOOLONG | ENOMEM => Self::Limit(message),
            _ => Self::Invalid(message),
        }
    }

    pub(super) fn message(&self) -> &'static [u8] {
        match self {
            Self::Invalid(message) | Self::Limit(message) => message,
        }
    }

    pub(super) fn status(&self) -> i32 {
        match self {
            Self::Limit(_) => 2,
            Self::Invalid(_) => 4,
        }
    }
}

impl From<&'static [u8]> for Failure {
    fn from(message: &'static [u8]) -> Self {
        Self::Invalid(message)
    }
}
