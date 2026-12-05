//! Portable character-column widths, shared by localedef and libc.

use super::{LocaleCodeset, RECORD_MAX, write_parts};
use core::ffi::CStr;

pub const CTYPE_CATEGORY: &[u8] = b"LC_CTYPE";
const MAGIC: &[u8] = b"DCPU32-LOCALE\x01W";
const ENTRY_SIZE: usize = 8;

#[derive(Clone, Copy)]
pub struct WidthRecord<'a> {
    pub codeset: LocaleCodeset,
    default: i32,
    entries: &'a [[u8; ENTRY_SIZE]],
}

impl WidthRecord<'_> {
    pub(super) fn reencode(self, codeset: LocaleCodeset, output: &mut [u8]) -> Option<&[u8]> {
        let widths = self.entries.iter().map(|entry| {
            let (scalar, width) = fields(entry);
            (char::from_u32(scalar).expect("validated width scalar"), width)
        });
        write_width_record(codeset, self.default, widths, output)
    }

    pub(crate) fn columns(self, character: u32) -> i32 {
        self.entries.binary_search_by_key(&character, |entry| fields(entry).0)
            .map_or(self.default, |index| fields(&self.entries[index]).1)
    }
}

fn fields(entry: &[u8; ENTRY_SIZE]) -> (u32, i32) {
    (u32::from_le_bytes(entry[..4].try_into().unwrap()), i32::from_le_bytes(entry[4..].try_into().unwrap()))
}

pub fn read_width_record(record: &[u8]) -> Option<WidthRecord<'_>> {
    if record.len() > RECORD_MAX {
        return None;
    }
    let tail = record.strip_prefix(MAGIC)?;
    let name = CStr::from_bytes_until_nul(tail).ok()?;
    let codeset = LocaleCodeset::named(name.to_bytes())?;
    let tail = &tail[name.to_bytes_with_nul().len()..];
    let (default, tail) = tail.split_first_chunk::<4>()?;
    let default = i32::from_le_bytes(*default);
    let (entries, rest) = tail.as_chunks::<ENTRY_SIZE>();
    if default < 0 || !rest.is_empty() {
        return None;
    }
    let mut previous = 0;
    for entry in entries {
        let (scalar, width) = fields(entry);
        let ch = char::from_u32(scalar)?;
        if scalar <= previous || width < 0 || !codeset.represents(ch.encode_utf8(&mut [0; 4])) {
            return None;
        }
        previous = scalar;
    }
    Some(WidthRecord { codeset, default, entries })
}

pub fn write_width_record(
    codeset: LocaleCodeset, default: i32, widths: impl Iterator<Item = (char, i32)>, output: &mut [u8],
) -> Option<&[u8]> {
    let mut length = write_parts(output, &[MAGIC, codeset.name(), b"\0", &default.to_le_bytes()])?.len();
    for (character, width) in widths {
        let end = length.checked_add(ENTRY_SIZE)?;
        let slot = output.get_mut(length..end)?;
        slot[..4].copy_from_slice(&(character as u32).to_le_bytes());
        slot[4..].copy_from_slice(&width.to_le_bytes());
        length = end;
    }
    let record = &output[..length];
    read_width_record(record)?;
    Some(record)
}
