//! Lexical rules shared by localedef and iconv character set description files.

use alloc::{borrow::Cow, format};
use core::str;

type Error = &'static [u8];

pub(super) struct Header<'a> {
    pub codeset: Option<&'a [u8]>,
    pub minimum: Option<usize>,
    pub maximum: Option<usize>,
    pub escape: u8,
    pub comment: u8,
}

pub(super) fn header<'a>(lines: &mut impl Iterator<Item = &'a [u8]>) -> Result<Header<'a>, Error> {
    let mut comment = b'#';
    let mut escape = b'\\';
    let mut codeset = None;
    let mut minimum = None;
    let mut maximum = None;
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
                codeset = Some(name);
            }
            b"<comment_char>" => comment = directive(value, comment)?,
            b"<escape_char>" => escape = directive(value, comment)?,
            b"<mb_cur_min>" if minimum.is_none() => minimum = Some(byte_limit(value)?),
            b"<mb_cur_max>" if maximum.is_none() => maximum = Some(byte_limit(value)?),
            _ => return Err(b"unsupported or duplicate charmap header"),
        };
    }

    Ok(Header { codeset, minimum, maximum, escape, comment })
}

fn terminator(tail: &[u8], comment: u8) -> bool {
    let tail = tail.trim_ascii_start();
    tail.is_empty() || tail[0] == comment
}

pub(super) fn directive(tail: &[u8], comment: u8) -> Result<u8, &'static [u8]> {
    let (&value, rest) = tail.split_first().ok_or(b"missing directive character".as_slice())?;
    if !value.is_ascii_punctuation() || value == b'"' || !terminator(rest, comment) {
        return Err(b"invalid directive character");
    }
    Ok(value)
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

pub(super) fn expand_range<E: From<Error>>(
    first: &[u8], suffix: &[u8], escape: u8, mut insert: impl FnMut(&[u8], u32) -> Result<(), E>,
) -> Result<(), E> {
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
        return Err(invalid.into());
    }
    let read = |digits| u32::from_str_radix(str::from_utf8(digits).map_err(|_| invalid)?, radix).map_err(|_| invalid);
    let start = read(digits)?;
    let end = read(last)?;
    if start > end {
        return Err(invalid.into());
    }
    let width = digits.len();
    let prefix = str::from_utf8(prefix).map_err(|_| invalid)?;
    for value in start..=end {
        let name = if radix == 10 { format!("{prefix}{value:0width$}") } else { format!("{prefix}{value:0width$X}") };
        insert(name.as_bytes(), value - start)?;
    }
    Ok(())
}

pub(super) fn increment(encoded: &mut [u8]) -> Result<(), Error> {
    for byte in encoded.iter_mut().rev() {
        *byte = byte.wrapping_add(1);
        if *byte != 0 {
            return Ok(());
        }
    }
    Err(b"charmap range exceeds encoded byte width")
}

pub(super) fn words(line: &[u8]) -> impl Iterator<Item = &[u8]> {
    line.split(u8::is_ascii_whitespace).filter(|word| !word.is_empty())
}

fn byte_limit(word: &[u8]) -> Result<usize, Error> {
    str::from_utf8(word).ok().filter(|_| word.iter().all(u8::is_ascii_digit))
        .and_then(|value| value.parse::<usize>().ok()).filter(|&value| value != 0)
        .ok_or(b"invalid charmap byte limit")
}

pub(super) fn encoded_bytes<'a>(mut text: &[u8], escape: u8, buffer: &'a mut [u8]) -> Result<&'a [u8], Error> {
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
