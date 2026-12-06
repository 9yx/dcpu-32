//! Character encodings for the built-in POSIX locale and applications.

use core::ffi::CStr;
use conversion::single_byte::{SingleByte, CP866, ISO_8859_5, ISO_8859_15, KOI8_R, WINDOWS_1251, WINDOWS_1252};

pub mod conversion;
pub mod case;
pub mod pm;
pub(crate) mod multibyte;

pub(crate) fn encode_wide(value: i32) -> Option<u8> {
    u8::try_from(value).ok()
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Charmap {
    Latin1,
    Utf8,
    Windows1251,
    Koi8R,
    Cp866,
    Iso8859_5,
    Ascii,
    Windows1252,
    Iso8859_15,
}

impl Charmap {
    pub(crate) const ALL: [Self; 9] = [
        Self::Latin1, Self::Utf8, Self::Windows1251, Self::Koi8R, Self::Cp866, Self::Iso8859_5,
        Self::Ascii, Self::Windows1252, Self::Iso8859_15,
    ];

    pub(crate) fn name(self) -> &'static CStr {
        match self {
            Self::Latin1 => c"ISO-8859-1",
            Self::Utf8 => c"UTF-8",
            Self::Windows1251 => c"WINDOWS-1251",
            Self::Koi8R => c"KOI8-R",
            Self::Cp866 => c"CP866",
            Self::Iso8859_5 => c"ISO-8859-5",
            Self::Ascii => c"ASCII",
            Self::Windows1252 => c"WINDOWS-1252",
            Self::Iso8859_15 => c"ISO-8859-15",
        }
    }

    fn table(self) -> Option<&'static SingleByte> {
        match self {
            Self::Windows1251 => Some(&WINDOWS_1251),
            Self::Koi8R => Some(&KOI8_R),
            Self::Cp866 => Some(&CP866),
            Self::Iso8859_5 => Some(&ISO_8859_5),
            Self::Windows1252 => Some(&WINDOWS_1252),
            Self::Iso8859_15 => Some(&ISO_8859_15),
            Self::Latin1 | Self::Utf8 | Self::Ascii => None,
        }
    }

    pub(crate) fn decode_byte(self, value: u8) -> Option<char> {
        if value.is_ascii() || self == Self::Latin1 {
            Some(char::from(value))
        } else {
            self.table()?.decode(value)
        }
    }

    pub(crate) fn encode_byte(self, value: char) -> Option<u8> {
        if value.is_ascii() || self == Self::Latin1 {
            encode_wide(value as i32)
        } else {
            self.table()?.encode(value)
        }
    }

    /// The C locale keeps its existing ASCII character classes.
    pub(crate) fn unicode(self, value: u32) -> bool {
        if self == Self::Utf8 {
            return char::from_u32(value).is_some();
        }
        self.table().is_some_and(|table| char::from_u32(value).is_some_and(|ch| table.encode(ch).is_some()))
    }
}
