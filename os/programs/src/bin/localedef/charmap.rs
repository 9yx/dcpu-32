//! Resolve symbolic names from a charmap for a supported locale encoding.

use alloc::{boxed::Box, collections::BTreeMap};
use core::{mem::MaybeUninit, str};
use dcpu32_user::encoding::conversion::{Converter, LocaleCodeset};

use super::{charmap_syntax::{Header, expand_range, header, increment, words}, failure::Failure, source::unicode_name};
pub(super) use super::charmap_syntax::{encoded_bytes, numeric_escape, symbolic_name, symbolic_prefix};

type Error = &'static [u8];
pub(super) type Symbols = BTreeMap<Box<[u8]>, char>;
const SYMBOL_BYTES_MAX: usize = 256 * 1024;

pub(super) struct Charmap {
    pub codeset: LocaleCodeset,
    pub symbols: Symbols,
    pub widths: Option<Widths>,
}

pub(super) struct Widths {
    pub default: i32,
    pub entries: BTreeMap<char, i32>,
}

pub(super) fn parse(text: &[u8], requested: Option<LocaleCodeset>) -> Result<Charmap, Failure> {
    let mut lines = text.split(|&byte| byte == b'\n').map(<[u8]>::trim_ascii);
    let Header { codeset, minimum, maximum, escape, comment } = header(&mut lines)?;
    let codeset = codeset.map(|name| LocaleCodeset::named(name)
        .ok_or(Failure::Limit(b"unsupported charmap codeset"))).transpose()?;
    if minimum.is_some_and(|size| size > 4) || maximum.is_some_and(|size| size > 4) {
        return Err(Failure::Invalid(b"invalid charmap byte limit"));
    }

    let codeset = codeset.or(requested).unwrap_or(LocaleCodeset::UTF8);
    if requested.is_some_and(|target| target.name() != codeset.name()) {
        return Err(Failure::Invalid(b"charmap codeset conflicts with -u"));
    }
    let maximum = maximum.unwrap_or(if requested.is_some() && codeset.name() == b"UTF-8" { 4 } else { 1 });
    let minimum = minimum.unwrap_or(1);
    if minimum > maximum || (codeset.name() != b"UTF-8" && maximum != 1) {
        return Err(Failure::Invalid(b"invalid charmap byte limits"));
    }

    let decoder = Converter::new(b"UTF-8", codeset.name()).unwrap();
    let encoder = Converter::new(codeset.name(), b"UTF-8").unwrap();
    let mut symbols = BTreeMap::new();
    let mut remaining = SYMBOL_BYTES_MAX;
    let mut ended = false;
    for line in lines.by_ref() {
        if line.is_empty() || line[0] == comment {
            continue;
        }
        let mut words = words(line);
        let key = words.next().unwrap();
        let value = words.next().ok_or(b"missing charmap mapping".as_slice())?;
        if key == b"END" && value == b"CHARMAP" && words.next().is_none_or(|word| word[0] == comment) {
            ended = true;
            break;
        }
        let mut storage = [0; 4];
        let unicode = if requested.is_some() && value.starts_with(b"<U") {
            Some(unicode_name(&symbolic_name(value, escape)?).ok_or(b"invalid Unicode charmap value".as_slice())?)
        } else {
            None
        };
        let encoded = match unicode {
            Some(_) => &mut storage[..0],
            None => {
                let length = encoded_bytes(value, escape, &mut storage)?.len();
                &mut storage[..length]
            }
        };
        let mut insert = |symbol: &[u8], offset| -> Result<(), Failure> {
            let size = symbol.len() + core::mem::size_of::<(Box<[u8]>, char)>();
            remaining = remaining.checked_sub(size).ok_or(Failure::Limit(b"charmap expands beyond symbol limit"))?;
            let mut utf8 = [0; 4];
            let mut output = [MaybeUninit::uninit(); 4];
            let bytes = if let Some(first) = unicode {
                let scalar = u32::from(first).checked_add(offset).and_then(char::from_u32)
                    .ok_or(b"invalid Unicode charmap value".as_slice())?;
                let progress = encoder.convert(scalar.encode_utf8(&mut utf8).as_bytes(), &mut output);
                if progress.error.is_some() || progress.nonidentical != 0 {
                    return Err(Failure::Invalid(b"Unicode charmap value cannot be encoded in target codeset"));
                }
                progress.output
            } else {
                if offset != 0 {
                    increment(encoded)?;
                }
                &*encoded
            };
            if !(minimum..=maximum).contains(&bytes.len()) {
                return Err(Failure::Invalid(b"charmap byte sequence outside declared limits"));
            }
            insert_symbol(&mut symbols, symbol, bytes, decoder).map_err(Failure::from)
        };
        let (symbol, suffix) = symbolic_prefix(key, escape)?;
        if suffix.is_empty() {
            insert(&symbol, 0)?;
        } else {
            expand_range(&symbol, suffix, escape, insert)?;
        }
    }
    if !ended || symbols.is_empty() {
        return Err(Failure::Invalid(b"incomplete CHARMAP section"));
    }
    let widths = widths(lines, &symbols, codeset, escape, comment)?;
    Ok(Charmap { codeset, symbols, widths })
}

fn widths<'a>(
    lines: impl Iterator<Item = &'a [u8]>, symbols: &Symbols, codeset: LocaleCodeset, escape: u8, comment: u8,
) -> Result<Option<Widths>, Failure> {
    let mut default = None;
    let mut entries = BTreeMap::new();
    let mut by_encoding = None;
    let mut started = false;
    let mut ended = false;
    for line in lines.filter(|line| !line.is_empty() && line[0] != comment) {
        let invalid = b"invalid charmap width definition".as_slice();
        let mut words = words(line).take_while(|word| word[0] != comment);
        let key = words.next().ok_or(invalid)?;
        let value = words.next();
        if words.next().is_some() {
            return Err(Failure::Invalid(invalid));
        }
        match (key, value) {
            (b"WIDTH_DEFAULT", Some(value)) if default.is_none() && (!started || ended) => {
                default = Some(column_count(value)?);
            }
            (b"WIDTH", None) if !started => started = true,
            (b"END", Some(b"WIDTH")) if started && !ended => ended = true,
            (key, Some(value)) if started && !ended => {
                let columns = column_count(value)?;
                let (first, suffix) = symbolic_prefix(key, escape)?;
                let resolve = |name: &[u8]| symbols.get(name).copied()
                    .ok_or(b"undefined charmap width symbol".as_slice());
                let first = resolve(&first)?;
                if suffix.is_empty() {
                    insert_width(&mut entries, first, columns)?;
                    continue;
                }
                let last = suffix.strip_prefix(b"...").or_else(|| suffix.strip_prefix(b"..")).ok_or(invalid)?;
                let last = resolve(&symbolic_name(last, escape)?)?;
                let encoder = Converter::new(codeset.name(), b"UTF-8").unwrap();
                let encoded = |ch: char| {
                    let mut utf8 = [0; 4];
                    let mut output = [MaybeUninit::uninit(); 4];
                    let progress = encoder.convert(ch.encode_utf8(&mut utf8).as_bytes(), &mut output);
                    progress.output.iter().fold(0u32, |value, &byte| (value << 8) | u32::from(byte))
                };
                let range = encoded(first)..=encoded(last);
                if range.is_empty() {
                    return Err(Failure::Invalid(invalid));
                }
                let names = by_encoding.get_or_insert_with(|| symbols.values().copied()
                    .map(|ch| (encoded(ch), ch)).collect::<BTreeMap<_, _>>());
                for (_, &ch) in names.range(range) {
                    insert_width(&mut entries, ch, columns)?;
                }
            }
            _ => return Err(Failure::Invalid(invalid)),
        }
    }
    if started && !ended {
        return Err(Failure::Invalid(b"missing END WIDTH"));
    }
    Ok((started || default.is_some()).then_some(Widths { default: default.unwrap_or(1), entries }))
}

fn insert_width(entries: &mut BTreeMap<char, i32>, ch: char, columns: i32) -> Result<(), Failure> {
    if ch == '\0' {
        return Err(Failure::Invalid(b"invalid width for null character"));
    }
    if entries.insert(ch, columns).is_some() {
        return Err(Failure::Invalid(b"duplicate charmap character width"));
    }
    if entries.len() > dcpu32_user::locale_data::RECORD_MAX / 8 {
        return Err(Failure::Limit(b"charmap width table exceeds record size"));
    }
    Ok(())
}

fn column_count(value: &[u8]) -> Result<i32, Error> {
    let invalid = b"invalid charmap column count".as_slice();
    if !value.iter().all(u8::is_ascii_digit) {
        return Err(invalid);
    }
    str::from_utf8(value).map_err(|_| invalid)?.parse().map_err(|_| invalid)
}

fn insert_symbol(symbols: &mut Symbols, symbol: &[u8], encoded: &[u8], decoder: Converter) -> Result<(), Error> {
    let mut output = [MaybeUninit::uninit(); 4];
    let decoded = decoder.convert(encoded, &mut output);
    let mut chars = str::from_utf8(decoded.output).unwrap_or_default().chars();
    let scalar = chars.next().filter(|_| chars.next().is_none() && decoded.error.is_none()
        && decoded.nonidentical == 0 && decoded.consumed == encoded.len())
        .ok_or(b"invalid charmap byte sequence".as_slice())?;
    if unicode_name(symbol).is_some_and(|character| character != scalar) {
        return Err(b"charmap mapping conflicts with its Unicode name");
    }
    if symbols.insert(symbol.into(), scalar).is_some() {
        return Err(b"duplicate charmap symbolic name");
    }
    Ok(())
}
