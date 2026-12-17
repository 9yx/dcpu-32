//! Locale-specific character class names and sorted Unicode members.

use core::ffi::CStr;
use super::{Class, LocaleCodeset, take_section};

pub const CHARCLASS_NAME_MAX: usize = 14;

pub fn valid_name(name: &[u8]) -> bool {
    name.len() <= CHARCLASS_NAME_MAX && name.first().is_some_and(u8::is_ascii_alphabetic)
        && name.iter().all(u8::is_ascii_alphanumeric) && Class::named(name).is_none()
        && !matches!(name, b"charclass" | b"copy" | b"tolower" | b"toupper" | b"END" | b"LC_CTYPE")
}

#[derive(Clone, Copy, Debug)]
pub struct NamedClass<'a> {
    pub name: &'a [u8],
    members: &'a [[u8; 4]],
}

impl<'a> NamedClass<'a> {
    pub fn contains(self, scalar: u32) -> bool {
        self.members.binary_search_by_key(&scalar, |bytes| u32::from_le_bytes(*bytes)).is_ok()
    }

    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
    pub(crate) fn members(self) -> impl Iterator<Item = char> + 'a {
        self.members.iter().filter_map(|bytes| char::from_u32(u32::from_le_bytes(*bytes)))
    }
}

fn take_class(bytes: &[u8]) -> Option<(NamedClass<'_>, &[u8])> {
    let name = CStr::from_bytes_until_nul(bytes).ok()?;
    let (members, tail) = take_section(&bytes[name.to_bytes_with_nul().len()..])?;
    let (members, extra) = members.as_chunks::<4>();
    extra.is_empty().then_some((NamedClass { name: name.to_bytes(), members }, tail))
}

#[derive(Clone, Copy)]
pub struct NamedClasses<'a>(&'a [u8]);

impl<'a> NamedClasses<'a> {
    pub(super) fn read(mut bytes: &'a [u8], codeset: LocaleCodeset) -> Option<Self> {
        let start = bytes;
        let mut previous_name: &[u8] = &[];
        while !bytes.is_empty() {
            let (class, tail) = take_class(bytes)?;
            if !valid_name(class.name) || previous_name >= class.name { return None; }
            let mut previous = None;
            for bytes in class.members {
                let scalar = u32::from_le_bytes(*bytes);
                let character = char::from_u32(scalar)?;
                if previous.is_some_and(|last| last >= scalar)
                    || !codeset.represents(character.encode_utf8(&mut [0; 4]))
                {
                    return None;
                }
                previous = Some(scalar);
            }
            previous_name = class.name;
            bytes = tail;
        }
        Some(Self(start))
    }

    pub(super) const EMPTY: Self = Self(&[]);

    pub fn iter(self) -> impl Iterator<Item = NamedClass<'a>> {
        let mut tail = self.0;
        core::iter::from_fn(move || {
            let (class, rest) = take_class(tail)?;
            tail = rest;
            Some(class)
        })
    }
}
