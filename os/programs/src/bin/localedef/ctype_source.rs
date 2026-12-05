//! Compile LC_CTYPE source declarations into portable character classes.

use alloc::{collections::BTreeMap, vec::Vec};
use core::{mem::MaybeUninit, str};
use dcpu32_user::{
    encoding::conversion::{Converter, LocaleCodeset},
    locale_data::{CTYPE_CATEGORY, classes::{Class, MAX_CLASS_ENTRIES, complete_mask}},
};

use super::{
    charmap_file::{Symbols, encoded_bytes},
    source::{continues, keyword, quoted, uncomment, unicode_name},
};

type Error = &'static [u8];
pub(super) type Classes = BTreeMap<char, u16>;

pub(super) fn parse<'a>(
    lines: &mut impl Iterator<Item = &'a [u8]>, escape: u8, comment: u8,
    symbols: Option<&Symbols>, codeset: LocaleCodeset,
) -> Result<Classes, Error> {
    let mut entries: Classes = (0u8..=127).map(|byte| (char::from(byte), 0)).collect();
    let mut defined = 0;
    let mut copied = false;
    let decoder = Converter::new(b"UTF-8", codeset.name()).unwrap();
    let encoder = Converter::new(codeset.name(), b"UTF-8").unwrap();
    loop {
        let mut line = lines.next().ok_or(b"incomplete LC_CTYPE category".as_slice())?;
        let mut joined = Vec::new();
        while continues(line, escape, comment) {
            joined.extend_from_slice(&line[..line.len() - 1]);
            line = lines.next().ok_or(b"unfinished line continuation".as_slice())?;
        }
        if !joined.is_empty() {
            joined.extend_from_slice(line);
            line = &joined;
        }
        if line.is_empty() || line[0] == comment { continue; }
        let (key, tail) = keyword(line, comment);
        if key == b"END" {
            if uncomment(tail, comment) != CTYPE_CATEGORY { return Err(b"mismatched END locale category"); }
            break;
        }
        if copied { return Err(b"copy must be the only locale category keyword"); }
        if key == b"copy" && defined == 0 {
            if !matches!(quoted(tail, escape, comment, symbols)?.as_slice(), b"C" | b"POSIX") {
                return Err(b"unsupported locale in copy");
            }
            copied = true;
            continue;
        }
        let class = Class::named(key).ok_or(b"unsupported LC_CTYPE keyword".as_slice())?;
        if defined & class.bit() != 0 { return Err(b"duplicate LC_CTYPE keyword"); }
        defined |= class.bit();
        let mut insert = |ch| {
            *entries.entry(ch).or_default() |= class.bit();
            if entries.len() > MAX_CLASS_ENTRIES { return Err(b"LC_CTYPE classes exceed the record size".as_slice()); }
            Ok(())
        };
        let mut names = uncomment(tail, comment).split(|&byte| byte == b';').map(<[u8]>::trim_ascii);
        let mut previous = character(names.next().unwrap_or_default(), symbols, escape, decoder)?;
        insert(previous)?;
        while let Some(name) = names.next() {
            if name == b"..." {
                let end = character(names.next().unwrap_or_default(), symbols, escape, decoder)?;
                range(previous, end, encoder, decoder, &mut insert)?;
                previous = end;
            } else {
                previous = character(name, symbols, escape, decoder)?;
                insert(previous)?;
            }
        }
    }
    for (&ch, mask) in &mut entries {
        *mask = complete_mask(ch, *mask, defined).ok_or(b"incompatible character classes".as_slice())?;
    }
    entries.retain(|_, mask| *mask != 0);
    Ok(entries)
}

fn character(name: &[u8], symbols: Option<&Symbols>, escape: u8, decoder: Converter) -> Result<char, Error> {
    if let Some(name) = name.strip_prefix(b"<").and_then(|name| name.strip_suffix(b">")) {
        return match symbols {
            Some(symbols) => symbols.get(name).copied(),
            None => unicode_name(name).or_else(|| {
                let [byte] = name else { return None };
                byte.is_ascii_alphanumeric().then_some(char::from(*byte))
            }),
        }.ok_or(b"undefined LC_CTYPE symbolic name".as_slice());
    }
    if name.first() == Some(&escape) {
        let mut bytes = [0; 4];
        return decode(encoded_bytes(name, escape, &mut bytes)?, decoder);
    }
    single(name).ok_or(b"expected LC_CTYPE character".as_slice())
}

fn single(text: &[u8]) -> Option<char> {
    let mut chars = str::from_utf8(text).ok()?.chars();
    chars.next().filter(|_| chars.next().is_none())
}

fn decode(bytes: &[u8], decoder: Converter) -> Result<char, Error> {
    let mut output = [MaybeUninit::uninit(); 4];
    let progress = decoder.convert(bytes, &mut output);
    single(progress.output).filter(|_| progress.error.is_none() && progress.nonidentical == 0
        && progress.consumed == bytes.len()).ok_or(b"invalid encoded LC_CTYPE character".as_slice())
}

fn range(
    first: char, last: char, encoder: Converter, decoder: Converter, insert: &mut impl FnMut(char) -> Result<(), Error>,
) -> Result<(), Error> {
    let encode = |ch: char| {
        let mut utf8 = [0; 4];
        let mut output = [MaybeUninit::uninit(); 4];
        let progress = encoder.convert(ch.encode_utf8(&mut utf8).as_bytes(), &mut output);
        let value = progress.output.iter().fold(0u32, |value, &byte| (value << 8) | u32::from(byte));
        (progress.error.is_none() && progress.nonidentical == 0).then_some((value, progress.output.len()))
    };
    let invalid = b"invalid LC_CTYPE character range".as_slice();
    let (begin, width) = encode(first).ok_or(invalid)?;
    let (end, end_width) = encode(last).ok_or(invalid)?;
    if width == 0 || width != end_width || begin > end || end - begin >= MAX_CLASS_ENTRIES as u32 {
        return Err(invalid);
    }
    for value in (begin..end).map(|value| value + 1) {
        insert(decode(&value.to_be_bytes()[4 - width..], decoder)?)?;
    }
    Ok(())
}
