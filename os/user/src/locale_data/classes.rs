//! Character classification shared by localedef and libc.

use super::{LocaleCodeset, RECORD_MAX, WidthRecord, read_width_record, write_parts};
use core::ffi::CStr;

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

const MAGIC: &[u8] = b"DCPU32-LOCALE\x01K";
const ENTRY_SIZE: usize = 6;
pub const MAX_CLASS_ENTRIES: usize = RECORD_MAX / ENTRY_SIZE;

#[derive(Clone, Copy)]
pub struct ClassRecord<'a> {
    pub codeset: LocaleCodeset,
    pub widths: Option<WidthRecord<'a>>,
    entries: &'a [[u8; ENTRY_SIZE]],
}

fn entry(bytes: &[u8; ENTRY_SIZE]) -> (u32, u16) {
    (u32::from_le_bytes(bytes[..4].try_into().unwrap()), u16::from_le_bytes(bytes[4..].try_into().unwrap()))
}

impl ClassRecord<'_> {
    pub(crate) fn contains(self, character: u32, class: Class) -> bool {
        self.entries.binary_search_by_key(&character, |bytes| entry(bytes).0)
            .is_ok_and(|index| entry(&self.entries[index]).1 & class.bit() != 0)
    }
}

pub fn read_class_record(record: &[u8]) -> Option<ClassRecord<'_>> {
    if record.len() > RECORD_MAX { return None; }
    let tail = record.strip_prefix(MAGIC)?;
    let name = CStr::from_bytes_until_nul(tail).ok()?;
    let codeset = LocaleCodeset::named(name.to_bytes())?;
    let tail = &tail[name.to_bytes_with_nul().len()..];
    let (length, tail) = tail.split_first_chunk::<2>()?;
    let (widths, tail) = tail.split_at_checked(usize::from(u16::from_le_bytes(*length)))?;
    let widths = if widths.is_empty() {
        None
    } else {
        Some(read_width_record(widths).filter(|table| table.codeset.name() == codeset.name())?)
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
    Some(ClassRecord { codeset, widths, entries })
}

pub fn write_class_record<'a>(
    codeset: LocaleCodeset, widths: &[u8], classes: impl Iterator<Item = (char, u16)>, output: &'a mut [u8],
) -> Option<&'a [u8]> {
    let width_length = u16::try_from(widths.len()).ok()?.to_le_bytes();
    let mut length = write_parts(output, &[MAGIC, codeset.name(), b"\0", &width_length, widths])?.len();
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
