//! Character classification shared by localedef and libc.

use super::{LocaleCodeset, RECORD_MAX, WidthRecord, read_width_record, write_parts};
use core::ffi::CStr;

mod named;
pub use named::{NamedClass, NamedClasses, valid_name as valid_class_name};

#[derive(Clone, Copy)]
pub enum Class { Alnum, Alpha, Blank, Cntrl, Digit, Graph, Lower, Print, Punct, Space, Upper, Xdigit }

impl Class {
    pub const ALL: [Self; 12] = [
        Self::Alnum, Self::Alpha, Self::Blank, Self::Cntrl, Self::Digit, Self::Graph,
        Self::Lower, Self::Print, Self::Punct, Self::Space, Self::Upper, Self::Xdigit,
    ];
    pub const NAMES: [&[u8]; 12] = [
        b"alnum", b"alpha", b"blank", b"cntrl", b"digit", b"graph",
        b"lower", b"print", b"punct", b"space", b"upper", b"xdigit",
    ];

    pub fn named(name: &[u8]) -> Option<Self> {
        Self::NAMES.iter().position(|&entry| entry == name).map(|index| Self::ALL[index])
    }

    pub const fn bit(self) -> u16 { 1 << (self as u16) }

    pub(crate) fn portable(self, byte: u8) -> bool {
        match self {
            Alnum => byte.is_ascii_alphanumeric(),
            Alpha => byte.is_ascii_alphabetic(),
            Blank => matches!(byte, b' ' | b'\t'),
            Cntrl => byte.is_ascii_control(),
            Digit => byte.is_ascii_digit(),
            Graph => byte.is_ascii_graphic(),
            Lower => byte.is_ascii_lowercase(),
            Print => matches!(byte, b' '..=b'~'),
            Punct => byte.is_ascii_punctuation(),
            Space => matches!(byte, b' ' | 9..=13),
            Upper => byte.is_ascii_uppercase(),
            Xdigit => byte.is_ascii_hexdigit(),
        }
    }
}

use Class::{Alnum, Alpha, Blank, Cntrl, Digit, Graph, Lower, Print, Punct, Space, Upper, Xdigit};

pub fn complete_mask(ch: char, specified: u16, defined: u16) -> Option<u16> {
    let mut mask = specified;
    for (include, class) in [
        (ch.is_ascii_uppercase(), Upper),
        (ch.is_ascii_lowercase(), Lower),
        (ch.is_ascii_digit(), Digit),
        (ch.is_ascii_hexdigit(), Xdigit),
        (matches!(ch, ' ' | '\t'), Blank),
        (matches!(ch, ' ' | '\u{9}'..='\u{d}'), Space),
        (defined & Cntrl.bit() == 0 && ch.is_ascii_control(), Cntrl),
        (defined & Punct.bit() == 0 && ch.is_ascii_punctuation(), Punct),
    ] {
        if include { mask |= class.bit(); }
    }
    if mask & (Upper.bit() | Lower.bit()) != 0 { mask |= Alpha.bit(); }
    if mask & Blank.bit() != 0 { mask |= Space.bit(); }
    if mask & (Alpha.bit() | Digit.bit()) != 0 { mask |= Alnum.bit(); }
    if mask & (Alnum.bit() | Xdigit.bit() | Punct.bit()) != 0 { mask |= Graph.bit(); }
    if ch == ' ' || mask & Graph.bit() != 0 { mask |= Print.bit(); }
    if !valid_mask(ch, mask) { return None; }
    Some(mask)
}

fn valid_mask(ch: char, mask: u16) -> bool {
    const ALL: u16 = (1 << Class::ALL.len()) - 1;
    let has = |class: Class| mask & class.bit() != 0;
    mask & !ALL == 0
        && (has(Alnum) == (has(Alpha) || has(Digit)))
        && (!has(Digit) || (ch.is_ascii_digit() && has(Xdigit)))
        && (!has(Upper) && !has(Lower) || has(Alpha))
        && (!has(Blank) || has(Space))
        && (!has(Graph) || has(Print))
        && (!has(Alpha) || !has(Digit) && !has(Space) && !has(Cntrl) && !has(Punct) && has(Graph))
        && (!has(Cntrl) || !has(Punct) && !has(Print))
        && (!has(Xdigit) || !has(Space) && !has(Punct) && has(Graph))
        && (!has(Punct) || !has(Digit) && ch != ' ' && has(Graph))
        && (ch != ' ' || !has(Graph))
}

const CLASS_MAGIC: &[u8] = b"DCPU32-LOCALE\x01K";
const CASE_MAGIC: &[u8] = b"DCPU32-LOCALE\x02K";
const MAGIC: &[u8] = b"DCPU32-LOCALE\x03K";
const ENTRY_SIZE: usize = 6;
const PAIR_SIZE: usize = 8;
pub const MAX_CLASS_ENTRIES: usize = RECORD_MAX / ENTRY_SIZE;

#[derive(Clone, Copy)]
pub enum Case { Lower, Upper }

impl Case {
    pub const ALL: [Self; 2] = [Self::Lower, Self::Upper];

    pub fn from_class(self) -> Class {
        match self { Self::Lower => Upper, Self::Upper => Lower }
    }

    pub fn to_class(self) -> Class {
        match self { Self::Lower => Lower, Self::Upper => Upper }
    }
}

#[derive(Clone, Copy)]
pub struct ClassRecord<'a> {
    pub codeset: LocaleCodeset,
    pub widths: Option<WidthRecord<'a>>,
    pub named: NamedClasses<'a>,
    entries: &'a [[u8; ENTRY_SIZE]],
    mappings: Option<[&'a [[u8; PAIR_SIZE]]; 2]>,
}

fn entry(bytes: &[u8; ENTRY_SIZE]) -> (u32, u16) {
    (u32::from_le_bytes(bytes[..4].try_into().unwrap()), u16::from_le_bytes(bytes[4..].try_into().unwrap()))
}

impl<'a> ClassRecord<'a> {
    pub(crate) fn contains(self, character: u32, class: Class) -> bool {
        self.entries.binary_search_by_key(&character, |bytes| entry(bytes).0)
            .is_ok_and(|index| entry(&self.entries[index]).1 & class.bit() != 0)
    }

    pub(crate) fn map_case(self, character: u32, case: Case) -> Option<u32> {
        let pairs = self.mappings?[case as usize];
        Some(pairs.binary_search_by_key(&character, |bytes| pair(bytes).0)
            .map_or(character, |index| pair(&pairs[index]).1))
    }

    pub(crate) fn case_pairs(self) -> Option<impl Iterator<Item = (u32, u32)> + Clone + 'a> {
        Some(self.mappings?.into_iter().flatten().map(pair))
    }

    fn valid_mappings(self, pairs: &[[u8; PAIR_SIZE]], case: Case) -> bool {
        let mut previous = None;
        for bytes in pairs {
            let (source, target) = pair(bytes);
            if previous.is_some_and(|last| last >= source)
                || !self.contains(source, case.from_class()) || !self.contains(target, case.to_class())
            {
                return false;
            }
            previous = Some(source);
        }
        true
    }
}

fn pair(bytes: &[u8; PAIR_SIZE]) -> (u32, u32) {
    (u32::from_le_bytes(bytes[..4].try_into().unwrap()), u32::from_le_bytes(bytes[4..].try_into().unwrap()))
}

fn take_section(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let (length, tail) = bytes.split_first_chunk::<2>()?;
    tail.split_at_checked(usize::from(u16::from_le_bytes(*length)))
}

pub fn read_class_record(record: &[u8]) -> Option<ClassRecord<'_>> {
    if record.len() > RECORD_MAX { return None; }
    let (tail, version) = if let Some(tail) = record.strip_prefix(MAGIC) { (tail, 3) }
        else if let Some(tail) = record.strip_prefix(CASE_MAGIC) { (tail, 2) }
        else { (record.strip_prefix(CLASS_MAGIC)?, 1) };
    let name = CStr::from_bytes_until_nul(tail).ok()?;
    let codeset = LocaleCodeset::named(name.to_bytes())?;
    let tail = &tail[name.to_bytes_with_nul().len()..];
    let (widths, mut tail) = take_section(tail)?;
    let widths = if widths.is_empty() {
        None
    } else {
        Some(read_width_record(widths).filter(|table| table.codeset.name() == codeset.name())?)
    };
    let mut mappings = [&[][..]; 2];
    if version >= 2 {
        for mapping in &mut mappings {
            let (section, rest) = take_section(tail)?;
            let (pairs, extra) = section.as_chunks::<PAIR_SIZE>();
            if !extra.is_empty() { return None; }
            *mapping = pairs;
            tail = rest;
        }
    }
    let named = if version >= 3 {
        let (section, rest) = take_section(tail)?;
        tail = rest;
        NamedClasses::read(section, codeset)?
    } else {
        NamedClasses::EMPTY
    };
    let (entries, rest) = tail.as_chunks::<ENTRY_SIZE>();
    if !rest.is_empty() { return None; }
    let mut previous = None;
    for bytes in entries {
        let (scalar, mask) = entry(bytes);
        let ch = char::from_u32(scalar)?;
        if previous.is_some_and(|last| last >= scalar) || !valid_mask(ch, mask)
            || !codeset.represents(ch.encode_utf8(&mut [0; 4]))
        {
            return None;
        }
        previous = Some(scalar);
    }
    let profile = ClassRecord { codeset, widths, named, entries, mappings: (version >= 2).then_some(mappings) };
    if version >= 2 && !Case::ALL.into_iter().zip(mappings).all(|(case, pairs)| profile.valid_mappings(pairs, case)) {
        return None;
    }
    Some(profile)
}

pub fn write_class_record<'a, 'names>(
    codeset: LocaleCodeset, widths: &[u8], classes: impl Iterator<Item = (char, u16)>,
    mappings: [impl ExactSizeIterator<Item = (char, char)>; 2],
    named: impl ExactSizeIterator<Item = (&'names [u8], impl ExactSizeIterator<Item = char>)>,
    output: &'a mut [u8],
) -> Option<&'a [u8]> {
    let has_names = named.len() != 0;
    let magic = if has_names { MAGIC } else { CASE_MAGIC };
    let width_length = u16::try_from(widths.len()).ok()?.to_le_bytes();
    let mut length = write_parts(output, &[magic, codeset.name(), b"\0", &width_length, widths])?.len();
    for pairs in mappings {
        let bytes = u16::try_from(pairs.len().checked_mul(PAIR_SIZE)?).ok()?.to_le_bytes();
        let end = length.checked_add(bytes.len())?;
        output.get_mut(length..end)?.copy_from_slice(&bytes);
        length = end;
        for (source, target) in pairs {
            let end = length.checked_add(PAIR_SIZE)?;
            let slot = output.get_mut(length..end)?;
            slot[..4].copy_from_slice(&(source as u32).to_le_bytes());
            slot[4..].copy_from_slice(&(target as u32).to_le_bytes());
            length = end;
        }
    }
    if has_names {
        let start = length.checked_add(2)?;
        length = start;
        for (name, members) in named {
            let bytes = u16::try_from(members.len().checked_mul(4)?).ok()?.to_le_bytes();
            let tail = output.get_mut(length..)?;
            length += write_parts(tail, &[name, b"\0", &bytes])?.len();
            for character in members {
                let end = length.checked_add(4)?;
                output.get_mut(length..end)?.copy_from_slice(&(character as u32).to_le_bytes());
                length = end;
            }
        }
        output.get_mut(start - 2..start)?.copy_from_slice(&u16::try_from(length - start).ok()?.to_le_bytes());
    }
    for (character, mask) in classes {
        let end = length.checked_add(ENTRY_SIZE)?;
        let slot = output.get_mut(length..end)?;
        slot[..4].copy_from_slice(&(character as u32).to_le_bytes());
        slot[4..].copy_from_slice(&mask.to_le_bytes());
        length = end;
    }
    let record = &output[..length];
    read_class_record(record)?;
    Some(record)
}
