//! Resolve symbolic names from a charmap for a supported locale encoding.

use alloc::collections::BTreeMap;
use core::mem::MaybeUninit;
use dcpu32_user::encoding::conversion::{Converter, LocaleCodeset};

use super::source::{directive, unicode_name};

type Error = &'static [u8];
pub(super) type Symbols<'a> = BTreeMap<&'a [u8], char>;

pub(super) struct Charmap<'a> {
    pub codeset: LocaleCodeset,
    pub symbols: Symbols<'a>,
}

pub(super) fn parse(text: &[u8]) -> Result<Charmap<'_>, Error> {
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
            return Err(b"unexpected charmap header value");
        }
        match key {
            b"<code_set_name>" if codeset.is_none() => {
                let name = value.strip_prefix(b"\"").and_then(|name| name.strip_suffix(b"\"")).unwrap_or(value);
                codeset = Some(LocaleCodeset::named(name).ok_or(b"unsupported charmap codeset".as_slice())?);
            }
            b"<comment_char>" => comment = directive(value, comment)?,
            b"<escape_char>" => escape = directive(value, comment)?,
            b"<mb_cur_min>" if minimum.is_none() => minimum = Some(byte_limit(value)?),
            b"<mb_cur_max>" if maximum.is_none() => maximum = Some(byte_limit(value)?),
            _ => return Err(b"unsupported or duplicate charmap header"),
        };
    }

    let codeset = codeset.ok_or(b"missing charmap codeset".as_slice())?;
    let maximum = maximum.unwrap_or(1);
    let minimum = minimum.unwrap_or(1);
    if minimum > maximum || (codeset.name() != b"UTF-8" && maximum != 1) {
        return Err(b"invalid charmap byte limits");
    }

    let decoder = Converter::new(b"UTF-8", codeset.name()).unwrap();
    let mut symbols = BTreeMap::new();
    let mut ended = false;
    for line in lines {
        if line.is_empty() || line[0] == comment {
            continue;
        }
        let mut words = words(line);
        let key = words.next().unwrap();
        let value = words.next().ok_or(b"missing charmap mapping".as_slice())?;
        if ended {
            return Err(b"unsupported section after END CHARMAP");
        }
        if key == b"END" && value == b"CHARMAP" && words.next().is_none_or(|word| word[0] == comment) {
            ended = true;
            continue;
        }
        let symbol = key.strip_prefix(b"<").and_then(|name| name.strip_suffix(b">"))
            .filter(|name| !name.is_empty() && name.iter().all(|byte| byte.is_ascii_graphic() && !matches!(byte, b'<' | b'>')))
            .ok_or(b"expected a single charmap symbolic name".as_slice())?;
        let mut storage = [0; 4];
        let encoded = encoded_bytes(value, escape, &mut storage)?;
        if !(minimum..=maximum).contains(&encoded.len()) {
            return Err(b"charmap byte sequence outside declared limits");
        }
        let mut output = [MaybeUninit::uninit(); 4];
        let decoded = decoder.convert(encoded, &mut output);
        let mut chars = core::str::from_utf8(decoded.output).unwrap_or_default().chars();
        let scalar = chars.next().filter(|_| chars.next().is_none() && decoded.error.is_none()
            && decoded.nonidentical == 0 && decoded.consumed == encoded.len())
            .ok_or(b"invalid charmap byte sequence".as_slice())?;
        if unicode_name(symbol).is_some_and(|character| character != scalar) {
            return Err(b"charmap mapping conflicts with its Unicode name");
        }
        if symbols.insert(symbol, scalar).is_some() {
            return Err(b"duplicate charmap symbolic name");
        }
    }
    if !ended || symbols.is_empty() {
        return Err(b"incomplete CHARMAP section");
    }
    Ok(Charmap { codeset, symbols })
}

fn words(line: &[u8]) -> impl Iterator<Item = &[u8]> {
    line.split(u8::is_ascii_whitespace).filter(|word| !word.is_empty())
}

fn byte_limit(word: &[u8]) -> Result<usize, Error> {
    match word {
        [digit @ b'1'..=b'4'] => Ok(usize::from(digit - b'0')),
        _ => Err(b"invalid charmap byte limit"),
    }
}

fn encoded_bytes<'a>(mut text: &[u8], escape: u8, buffer: &'a mut [u8; 4]) -> Result<&'a [u8], Error> {
    let mut length = 0;
    while !text.is_empty() {
        let invalid = b"invalid charmap byte escape".as_slice();
        text = text.strip_prefix(&[escape]).ok_or(invalid)?;
        let (radix, digits) = match text {
            [b'x', rest @ ..] => (16, rest),
            [b'd', rest @ ..] => (10, rest),
            _ => (8, text),
        };
        let end = digits.iter().position(|&byte| byte == escape).unwrap_or(digits.len());
        let count = if radix == 16 { 2..=2 } else { 2..=3 };
        if !count.contains(&end) {
            return Err(invalid);
        }
        let digits_text = core::str::from_utf8(&digits[..end]).map_err(|_| invalid)?;
        if !digits_text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(invalid);
        }
        *buffer.get_mut(length).ok_or(invalid)? = u8::from_str_radix(digits_text, radix).map_err(|_| invalid)?;
        length += 1;
        text = &digits[end..];
    }
    Ok(&buffer[..length])
}
