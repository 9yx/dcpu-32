//! Read supported category sections from a POSIX locale source.

use alloc::{borrow::Cow, vec::Vec};
use super::{charmap_file::Symbols, collate_source, ctype_source};
use dcpu32_user::encoding::conversion::LocaleCodeset;
use core::ops::RangeInclusive;
use dcpu32_user::locale_data::{
    ALT_DIGITS_MAX, CTYPE_CATEGORY, ERA_KEYWORDS, MESSAGE_CATEGORY, MONETARY_CATEGORY, MONETARY_SETTINGS, MONETARY_STRINGS, NUMERIC_CATEGORY, RECORD_MAX,
    STOP_GROUPING, TIME_CATEGORY, TIME_KEYWORDS, Messages, collation::COLLATE_CATEGORY,
};

pub(super) enum Definition {
    Ctype(ctype_source::Definition),
    Collate(collate_source::Definition),
    Messages(Vec<u8>, Vec<u8>),
    Numeric(Vec<u8>, Vec<u8>, Vec<u8>),
    Monetary([Vec<u8>; MONETARY_STRINGS.len()], [u8; MONETARY_SETTINGS.len()]),
    Time {
        fields: [Option<Vec<Vec<u8>>>; TIME_KEYWORDS.len()],
        alternate_digits: Option<Vec<u8>>,
        era: [Option<Vec<u8>>; ERA_KEYWORDS.len()],
    },
}

pub(super) fn parse(text: &[u8], symbols: Option<&Symbols>, codeset: LocaleCodeset) -> Result<Vec<Definition>, &'static [u8]> {
    let mut comment = b'#';
    let mut escape = b'\\';
    let mut definitions = Vec::new();
    let mut categories = Vec::new();
    let mut lines = text.split_inclusive(|&byte| byte == b'\n');
    while let Some(line) = lines.next() {
        let line = line.trim_ascii();
        if line.is_empty() || line[0] == comment {
            continue;
        }
        let (key, tail) = keyword(line, comment);
        let category = match key {
            b"comment_char" if categories.is_empty() => {
                comment = directive(tail, comment)?;
                continue;
            }
            b"escape_char" if categories.is_empty() => {
                escape = directive(tail, comment)?;
                continue;
            }
            COLLATE_CATEGORY | CTYPE_CATEGORY | MESSAGE_CATEGORY | NUMERIC_CATEGORY | MONETARY_CATEGORY | TIME_CATEGORY
                if terminator(tail, comment) => key,
            _ => return Err(b"expected a supported locale category"),
        };
        if categories.contains(&category) {
            return Err(b"duplicate locale category");
        }
        let definition = if category == CTYPE_CATEGORY {
            Definition::Ctype(ctype_source::parse(&mut lines, escape, comment, symbols, codeset)?)
        } else if category == COLLATE_CATEGORY {
            Definition::Collate(collate_source::parse(&mut lines, escape, comment, symbols, codeset)?)
        } else {
            section(&mut lines, category, escape, comment, symbols)?
        };
        definitions.push(definition);
        categories.push(category);
    }
    if definitions.is_empty() {
        return Err(b"incomplete locale category");
    }
    Ok(definitions)
}

pub(super) fn keyword(line: &[u8], comment: u8) -> (&[u8], &[u8]) {
    let split = line.iter().position(|byte| byte.is_ascii_whitespace() || *byte == comment)
        .unwrap_or(line.len());
    let (key, tail) = line.split_at(split);
    (key, tail.trim_ascii_start())
}

fn section<'a>(
    lines: &mut impl Iterator<Item = &'a [u8]>, active: &[u8], escape: u8, comment: u8,
    symbols: Option<&Symbols>,
) -> Result<Definition, &'static [u8]> {
    let mut values = [None, None, None];
    let mut money_strings: [Option<Vec<u8>>; MONETARY_STRINGS.len()] = Default::default();
    let mut money_settings: [Option<u8>; MONETARY_SETTINGS.len()] = Default::default();
    let mut time_fields: [Option<Vec<Vec<u8>>>; TIME_KEYWORDS.len()] = Default::default();
    let mut alternate_digits = None;
    let mut era: [Option<Vec<u8>>; ERA_KEYWORDS.len()] = Default::default();
    let mut copied = false;

    loop {
        let logical = logical_line(lines, escape, comment, b"incomplete locale category")?;
        let line = logical.trim_ascii();
        if line.is_empty() || line[0] == comment {
            continue;
        }
        let (key, tail) = keyword(line, comment);
        if key == b"END" {
            if uncomment(tail, comment) != active {
                return Err(b"mismatched END locale category");
            }
            break;
        }
        if copied {
            return Err(b"copy must be the only locale category keyword");
        }
        if key == b"copy" && values.iter().all(Option::is_none)
            && money_strings.iter().all(Option::is_none) && money_settings.iter().all(Option::is_none)
            && time_fields.iter().all(Option::is_none) && alternate_digits.is_none() && era.iter().all(Option::is_none)
        {
            if !matches!(quoted(tail, escape, comment, symbols)?.as_slice(), b"C" | b"POSIX") {
                return Err(b"unsupported locale in copy");
            }
            copied = true;
            values = if active == MESSAGE_CATEGORY {
                [
                    Some(Messages::POSIX.yes.to_bytes().to_vec()),
                    Some(Messages::POSIX.no.to_bytes().to_vec()),
                    None,
                ]
            } else if active == NUMERIC_CATEGORY {
                [Some(b".".to_vec()), Some(Vec::new()), Some(alloc::vec![0])]
            } else {
                [None, None, None]
            };
            continue;
        }
        if active == TIME_CATEGORY {
            if key == b"alt_digits" {
                if alternate_digits.is_some() {
                    return Err(b"duplicate locale category keyword");
                }
                alternate_digits = Some(compound(tail, escape, comment, ALT_DIGITS_MAX, symbols)?);
                continue;
            }
            if let Some(index) = ERA_KEYWORDS.iter().position(|&field| field == key) {
                if era[index].is_some() {
                    return Err(b"duplicate locale category keyword");
                }
                era[index] = Some(if key == b"era" {
                    compound(tail, escape, comment, RECORD_MAX, symbols)?
                } else {
                    quoted(tail, escape, comment, symbols)?
                });
                continue;
            }
            let index = TIME_KEYWORDS.iter().position(|&(field, _)| field == key)
                .ok_or(b"unsupported LC_TIME keyword".as_slice())?;
            if time_fields[index].is_some() {
                return Err(b"duplicate locale category keyword");
            }
            let count = TIME_KEYWORDS[index].1;
            time_fields[index] = Some(quoted_list(tail, escape, comment, count..=count, symbols)?);
            continue;
        }
        if active == MONETARY_CATEGORY {
            if let Some(index) = MONETARY_STRINGS.iter().position(|&field| field == key) {
                let slot = &mut money_strings[index];
                if slot.is_some() {
                    return Err(b"duplicate locale category keyword");
                }
                *slot = Some(if key == b"mon_grouping" {
                    groups(uncomment(tail, comment))?
                } else {
                    quoted(tail, escape, comment, symbols)?
                });
            } else if let Some(index) = MONETARY_SETTINGS.iter().position(|&(field, _)| field == key) {
                let slot = &mut money_settings[index];
                if slot.is_some() {
                    return Err(b"duplicate locale category keyword");
                }
                let value = uncomment(tail, comment);
                *slot = Some(if value == b"-1" {
                    u8::MAX
                } else {
                    core::str::from_utf8(value).ok().and_then(|value| value.parse::<u8>().ok())
                        .filter(|&value| value <= MONETARY_SETTINGS[index].1)
                        .ok_or(b"invalid monetary setting".as_slice())?
                });
            } else {
                return Err(b"unsupported locale category keyword");
            }
            continue;
        }
        let index = match (active, key) {
            (MESSAGE_CATEGORY, b"yesexpr") | (NUMERIC_CATEGORY, b"decimal_point") => 0,
            (MESSAGE_CATEGORY, b"noexpr") | (NUMERIC_CATEGORY, b"thousands_sep") => 1,
            (NUMERIC_CATEGORY, b"grouping") => 2,
            _ => return Err(b"unsupported locale category keyword"),
        };
        if values[index].is_some() {
            return Err(b"duplicate locale category keyword");
        }
        values[index] = Some(if index == 2 {
            groups(uncomment(tail, comment))?
        } else {
            quoted(tail, escape, comment, symbols)?
        });
    }

    match (active, values) {
        (MESSAGE_CATEGORY, [Some(yes), Some(no), None]) => Ok(Definition::Messages(yes, no)),
        (NUMERIC_CATEGORY, [Some(radix), Some(separator), Some(groups)]) => {
            Ok(Definition::Numeric(radix, separator, groups))
        }
        (MONETARY_CATEGORY, _) => {
            if money_strings[4].is_none() {
                money_strings[4] = Some(alloc::vec![0]);
            }
            Ok(Definition::Monetary(
                money_strings.map(Option::unwrap_or_default),
                money_settings.map(|value| value.unwrap_or(u8::MAX)),
            ))
        }
        (TIME_CATEGORY, _) => Ok(Definition::Time { fields: time_fields, alternate_digits, era }),
        _ => Err(b"incomplete locale category"),
    }
}

pub(super) fn uncomment(tail: &[u8], comment: u8) -> &[u8] {
    tail.split(|&byte| byte == comment).next().unwrap_or_default().trim_ascii()
}

pub(super) fn logical_line<'a>(
    lines: &mut impl Iterator<Item = &'a [u8]>, escape: u8, comment: u8, missing: &'static [u8],
) -> Result<Cow<'a, [u8]>, &'static [u8]> {
    let mut logical = None::<Vec<u8>>;
    let mut quoted = false;
    loop {
        let physical = lines.next().ok_or(if logical.is_some() {
            b"unfinished line continuation".as_slice()
        } else {
            missing
        })?;
        let mut line = physical.strip_suffix(b"\n").unwrap_or(physical);
        if line.len() != physical.len() {
            line = line.strip_suffix(b"\r").unwrap_or(line);
            if continues(line, escape, comment, &mut quoted) {
                logical.get_or_insert_with(Vec::new).extend_from_slice(&line[..line.len() - 1]);
                continue;
            }
        }
        return Ok(match logical {
            Some(mut bytes) => {
                bytes.extend_from_slice(line);
                Cow::Owned(bytes)
            }
            None => Cow::Borrowed(line),
        });
    }
}

fn continues(line: &[u8], escape: u8, comment: u8, quoted: &mut bool) -> bool {
    let mut bytes = line.iter().copied();
    while let Some(byte) = bytes.next() {
        if byte == comment && !*quoted {
            return false;
        }
        if byte == escape {
            if bytes.next().is_none() {
                return true;
            }
        } else if byte == b'"' {
            *quoted = !*quoted;
        }
    }
    false
}

fn groups(source: &[u8]) -> Result<Vec<u8>, &'static [u8]> {
    let mut output = Vec::new();
    let mut values = source.split(|&byte| byte == b';').peekable();
    while let Some(value) = values.next() {
        let value = value.trim_ascii();
        if value == b"-1" && values.peek().is_none() {
            output.push(STOP_GROUPING);
        } else {
            let size = core::str::from_utf8(value).ok().and_then(|value| value.parse::<u8>().ok())
                .filter(|size| (1..=126).contains(size)).ok_or(b"invalid numeric grouping".as_slice())?;
            output.push(size);
        }
    }
    output.push(0);
    Ok(output)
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

pub(super) fn quoted(tail: &[u8], escape: u8, comment: u8, symbols: Option<&Symbols>) -> Result<Vec<u8>, &'static [u8]> {
    let (value, rest) = quoted_prefix(tail, escape, symbols)?;
    if !terminator(rest, comment) {
        return Err(b"unexpected text after quoted string");
    }
    Ok(value)
}

fn quoted_list(
    mut tail: &[u8], escape: u8, comment: u8, count: RangeInclusive<usize>,
    symbols: Option<&Symbols>,
) -> Result<Vec<Vec<u8>>, &'static [u8]> {
    let mut values = Vec::new();
    loop {
        let (value, next) = quoted_prefix(tail, escape, symbols)?;
        values.push(value);
        tail = next.trim_ascii_start();
        if terminator(tail, comment) && count.contains(&values.len()) {
            return Ok(values);
        }
        if values.len() == *count.end() {
            return Err(b"unexpected text after locale list");
        }
        tail = tail.strip_prefix(b";").ok_or(b"missing locale list separator".as_slice())?.trim_ascii_start();
    }
}

fn compound(
    tail: &[u8], escape: u8, comment: u8, limit: usize, symbols: Option<&Symbols>,
) -> Result<Vec<u8>, &'static [u8]> {
    let values = quoted_list(tail, escape, comment, 1..=limit, symbols)?;
    if values.iter().any(|value| value.contains(&b';')) {
        return Err(b"a locale list entry cannot contain the list separator");
    }
    Ok(values.join(&b';'))
}

pub(super) fn unicode_name(symbol: &[u8]) -> Option<char> {
    let digits = symbol.strip_prefix(b"U")?;
    if !matches!(digits.len(), 4 | 8) || !digits.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    char::from_u32(u32::from_str_radix(core::str::from_utf8(digits).ok()?, 16).ok()?)
}

fn quoted_prefix<'a>(
    tail: &'a [u8], escape: u8, symbols: Option<&Symbols>,
) -> Result<(Vec<u8>, &'a [u8]), &'static [u8]> {
    quoted_symbols(tail, escape, |tail| symbols.is_some() || tail.first() == Some(&b'U'), |name| {
        match symbols {
            Some(symbols) => symbols.get(name).copied().ok_or(b"undefined charmap symbolic name".as_slice()),
            None => unicode_name(name).ok_or(b"invalid Unicode name".as_slice()),
        }
    })
}

pub(super) fn quoted_symbols<'a>(
    mut tail: &'a [u8], escape: u8, recognizes_symbol: impl Fn(&[u8]) -> bool,
    resolve: impl Fn(&[u8]) -> Result<char, &'static [u8]>,
) -> Result<(Vec<u8>, &'a [u8]), &'static [u8]> {
    tail = tail.strip_prefix(b"\"").ok_or(b"expected quoted string".as_slice())?;
    let mut result = Vec::new();
    while let Some((&byte, rest)) = tail.split_first() {
        tail = rest;
        if byte == b'"' {
            core::str::from_utf8(&result).map_err(|_| b"invalid UTF-8 in locale source".as_slice())?;
            return Ok((result, tail));
        }
        if byte == escape {
            let (&literal, rest) = tail.split_first().ok_or(b"unfinished escape".as_slice())?;
            tail = rest;
            result.push(literal);
        } else if byte == b'<' && recognizes_symbol(tail) {
            let end = tail.iter().position(|&value| value == b'>').ok_or(b"unfinished symbolic name".as_slice())?;
            let name = &tail[..end];
            let scalar = resolve(name)?;
            let mut utf8 = [0; 4];
            result.extend_from_slice(scalar.encode_utf8(&mut utf8).as_bytes());
            tail = &tail[end + 1..];
        } else {
            result.push(byte);
        }
    }
    Err(b"unterminated quoted string")
}
