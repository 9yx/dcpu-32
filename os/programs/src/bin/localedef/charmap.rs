//! Resolve symbolic names from a charmap for a supported locale encoding.

use alloc::{borrow::Cow, boxed::Box, collections::BTreeMap, format};
use core::{mem::MaybeUninit, str};
use dcpu32_user::encoding::conversion::{Converter, LocaleCodeset};

use super::{failure::Failure, source::{directive, unicode_name}};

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
    let mut comment = b'#';
    let mut escape = b'\\';
    let mut codeset = None;
    let mut minimum = None;
    let mut maximum = None;
    let mut lines = text.split(|&byte| byte == b'\n').map(<[u8]>::trim_ascii);
    loop {
        let line = lines.next().ok_or(b"missing CHARMAP section".as_slice())?;
        if line.is_empty() || line[0] == comment {
            continue;
        }
        let mut words = words(line);
        let key = words.next().unwrap();
        if key == b"CHARMAP" && words.next().is_none_or(|word| word[0] == comment) {
            break;
        }
        let value = words.next().ok_or(b"missing charmap header value".as_slice())?;
        if words.next().is_some_and(|word| word[0] != comment) {
            return Err(Failure::Invalid(b"unexpected charmap header value"));
        }
        match key {
            b"<code_set_name>" if codeset.is_none() => {
                let name = value.strip_prefix(b"\"").and_then(|name| name.strip_suffix(b"\"")).unwrap_or(value);
                codeset = Some(LocaleCodeset::named(name).ok_or(Failure::Limit(b"unsupported charmap codeset"))?);
            }
            b"<comment_char>" => comment = directive(value, comment)?,
            b"<escape_char>" => escape = directive(value, comment)?,
            b"<mb_cur_min>" if minimum.is_none() => minimum = Some(byte_limit(value)?),
            b"<mb_cur_max>" if maximum.is_none() => maximum = Some(byte_limit(value)?),
            _ => return Err(Failure::Invalid(b"unsupported or duplicate charmap header")),
        };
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

pub(super) fn symbolic_name(word: &[u8], escape: u8) -> Result<Cow<'_, [u8]>, Error> {
    let (name, rest) = symbolic_prefix(word, escape)?;
    if rest.is_empty() { Ok(name) } else { Err(b"unexpected text after symbolic name") }
}

pub(super) fn symbolic_prefix(word: &[u8], escape: u8) -> Result<(Cow<'_, [u8]>, &[u8]), Error> {
    let invalid = b"expected charmap symbolic name".as_slice();
    let body = word.strip_prefix(b"<").ok_or(invalid)?;
    let mut name = None::<alloc::vec::Vec<u8>>;
    let mut index = 0;
    while let Some(&byte) = body.get(index) {
        if byte == b'>' && (escape != b'>' || body.get(index + 1) != Some(&escape)) {
            if index == 0 { return Err(invalid); }
            return Ok((name.map_or(Cow::Borrowed(&body[..index]), Cow::Owned), &body[index + 1..]));
        }
        if byte == escape {
            let literal = *body.get(index + 1).filter(|byte| byte.is_ascii_graphic()).ok_or(invalid)?;
            name.get_or_insert_with(|| body[..index].to_vec()).push(literal);
            index += 2;
        } else {
            if !byte.is_ascii_graphic() || byte == b'<' { return Err(invalid); }
            if let Some(name) = &mut name {
                name.push(byte);
            }
            index += 1;
        }
    }
    Err(b"unfinished symbolic name")
}

fn expand_range(
    first: &[u8], suffix: &[u8], escape: u8, mut insert: impl FnMut(&[u8], u32) -> Result<(), Failure>,
) -> Result<(), Failure> {
    let invalid = b"invalid charmap symbolic range".as_slice();
    let (radix, last) = if let Some(last) = suffix.strip_prefix(b"...") {
        (10, last)
    } else {
        (16, suffix.strip_prefix(b"..").ok_or(invalid)?)
    };
    let last = symbolic_name(last, escape)?;
    let is_digit = |byte: u8| byte.is_ascii_digit() || (radix == 16 && matches!(byte, b'A'..=b'F'));
    let prefix_len = first.iter().rposition(|&byte| !is_digit(byte)).map_or(0, |index| index + 1);
    let (prefix, digits) = first.split_at(prefix_len);
    let last = last.strip_prefix(prefix).filter(|last| last.len() == digits.len()).ok_or(invalid)?;
    if digits.is_empty() || !last.iter().copied().all(is_digit)
        || (radix == 10 && prefix.iter().any(u8::is_ascii_digit))
    {
        return Err(Failure::Invalid(invalid));
    }
    let read = |digits| u32::from_str_radix(str::from_utf8(digits).map_err(|_| invalid)?, radix).map_err(|_| invalid);
    let start = read(digits)?;
    let end = read(last)?;
    if start > end {
        return Err(Failure::Invalid(invalid));
    }
    let width = digits.len();
    let prefix = str::from_utf8(prefix).map_err(|_| invalid)?;
    for value in start..=end {
        let name = if radix == 10 { format!("{prefix}{value:0width$}") } else { format!("{prefix}{value:0width$X}") };
        insert(name.as_bytes(), value - start)?;
    }
    Ok(())
}

fn increment(encoded: &mut [u8]) -> Result<(), Error> {
    for byte in encoded.iter_mut().rev() {
        *byte = byte.wrapping_add(1);
        if *byte != 0 {
            return Ok(());
        }
    }
    Err(b"charmap range exceeds encoded byte width")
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

fn words(line: &[u8]) -> impl Iterator<Item = &[u8]> {
    line.split(u8::is_ascii_whitespace).filter(|word| !word.is_empty())
}

fn byte_limit(word: &[u8]) -> Result<usize, Error> {
    let first = word.iter().position(|&byte| byte != b'0').unwrap_or(word.len());
    match &word[first..] {
        [digit @ b'1'..=b'4'] => Ok(usize::from(digit - b'0')),
        _ => Err(b"invalid charmap byte limit"),
    }
}

pub(super) fn encoded_bytes<'a>(mut text: &[u8], escape: u8, buffer: &'a mut [u8; 4]) -> Result<&'a [u8], Error> {
    let mut length = 0;
    while !text.is_empty() {
        let invalid = b"invalid charmap byte escape".as_slice();
        let Some((byte, rest)) = numeric_escape(text, escape)? else { return Err(invalid) };
        *buffer.get_mut(length).ok_or(invalid)? = byte;
        length += 1;
        text = rest;
    }
    Ok(&buffer[..length])
}

/// Read one numeric byte escape, leaving any subsequent text untouched.
pub(super) fn numeric_escape(text: &[u8], escape: u8) -> Result<Option<(u8, &[u8])>, Error> {
    let Some(text) = text.strip_prefix(&[escape]) else { return Ok(None) };
    let (radix, digits, maximum) = match text {
        [b'x', rest @ ..] => (16, rest, 2),
        [b'd', rest @ ..] => (10, rest, 3),
        _ => (8, text, 3),
    };
    let count = digits.iter().take(maximum)
        .take_while(|&&byte| char::from(byte).is_digit(radix)).count();
    if count == 0 || (radix == 8 && count == 1) {
        return Ok(None);
    }
    let invalid = b"invalid charmap byte escape".as_slice();
    if count < 2 {
        return Err(invalid);
    }
    let value = str::from_utf8(&digits[..count]).map_err(|_| invalid)?;
    let byte = u8::from_str_radix(value, radix).map_err(|_| invalid)?;
    Ok(Some((byte, &digits[count..])))
}
