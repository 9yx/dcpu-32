//! Read supported category sections from a POSIX locale source.

use alloc::{borrow::Cow, vec::Vec};
use super::{c_escape, charmap_file::{Symbols, numeric_escape, symbolic_prefix}, collate_source, ctype_source, failure::Failure};
use dcpu32_user::{EINVAL, encoding::conversion::{Converter, LocaleCodeset}};
use core::{mem::MaybeUninit, ops::RangeInclusive};
use dcpu32_user::locale_data::{
    ALT_DIGITS_MAX, CTYPE_CATEGORY, ERA_KEYWORDS, MESSAGE_CATEGORY, MONETARY_CATEGORY, MONETARY_SETTINGS, MONETARY_STRINGS, NUMERIC_CATEGORY, RECORD_MAX,
    STOP_GROUPING, TIME_CATEGORY, TIME_KEYWORDS, Messages, valid_name, collation::COLLATE_CATEGORY,
};

const CATEGORIES: &[&[u8]] = &[COLLATE_CATEGORY, CTYPE_CATEGORY, MESSAGE_CATEGORY, MONETARY_CATEGORY, NUMERIC_CATEGORY, TIME_CATEGORY];

pub(super) enum Definition {
    Copy(Vec<u8>),
    Compiled { bytes: Cow<'static, [u8]>, codeset: Option<LocaleCodeset> },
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

pub(super) fn parse(
    text: &[u8], symbols: Option<&Symbols>, codeset: LocaleCodeset, only: Option<&[u8]>,
    warn: &mut dyn FnMut(&'static [u8]),
) -> Result<Vec<(&'static [u8], Definition)>, Failure> {
    let mut comment = b'#';
    let mut escape = b'\\';
    let characters = SourceCharacters::new(symbols, codeset);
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
            _ if terminator(tail, comment) => CATEGORIES.iter().copied().find(|&category| category == key)
                .ok_or(b"expected a supported locale category".as_slice())?,
            _ => return Err(Failure::Invalid(b"expected a supported locale category")),
        };
        if categories.contains(&category) {
            return Err(Failure::Invalid(b"duplicate locale category"));
        }
        categories.push(category);
        if only.is_some_and(|wanted| wanted != category) {
            loop {
                let line = next_keyword(&mut lines, escape, comment)?;
                let (key, tail) = keyword(line.trim_ascii(), comment);
                if key == b"END" {
                    check_end(category, uncomment(tail, comment))?;
                    break;
                }
            }
            continue;
        }
        let mut copied_lines = lines.clone();
        let definition = if let Some(name) = named_copy(&mut copied_lines, category, escape, comment, characters)? {
            lines = copied_lines;
            Definition::Copy(name)
        } else if category == CTYPE_CATEGORY {
            Definition::Ctype(ctype_source::parse(&mut lines, escape, comment, symbols, codeset, warn)?)
        } else if category == COLLATE_CATEGORY {
            Definition::Collate(collate_source::parse(&mut lines, escape, comment, symbols, codeset, warn)?)
        } else {
            section(&mut lines, category, escape, comment, characters)?
        };
        definitions.push((category, definition));
    }
    if definitions.is_empty() {
        return Err(Failure::Invalid(if only.is_some() { b"copied locale lacks the requested category" }
            else { b"incomplete locale category" }));
    }
    Ok(definitions)
}

fn named_copy<'a>(
    lines: &mut impl Iterator<Item = &'a [u8]>, category: &[u8], escape: u8, comment: u8,
    characters: SourceCharacters<'_>,
) -> Result<Option<Vec<u8>>, Failure> {
    let line = next_keyword(lines, escape, comment)?;
    let (key, tail) = keyword(line.trim_ascii(), comment);
    if key != b"copy" {
        return Ok(None);
    }
    let name = name_operand(tail, escape, comment, characters)?;
    if matches!(name.as_ref(), b"C" | b"POSIX") {
        return Ok(None);
    }
    if !valid_name(&name) {
        return Err(Failure::Invalid(b"invalid copied locale name"));
    }
    let end = next_keyword(lines, escape, comment)?;
    let (key, tail) = keyword(end.trim_ascii(), comment);
    if key != b"END" {
        return Err(Failure::Invalid(b"copy must be the only locale category keyword"));
    }
    check_end(category, uncomment(tail, comment))?;
    Ok(Some(name.into_owned()))
}

fn next_keyword<'a>(
    lines: &mut impl Iterator<Item = &'a [u8]>, escape: u8, comment: u8,
) -> Result<Cow<'a, [u8]>, Failure> {
    loop {
        let line = logical_line(lines, escape, comment, b"incomplete locale category")?;
        let key = line.trim_ascii_start();
        if !key.is_empty() && key[0] != comment {
            return Ok(line);
        }
    }
}

fn check_end(category: &[u8], actual: &[u8]) -> Result<(), Failure> {
    if actual == category { Ok(()) } else { Err(Failure::Invalid(b"mismatched END locale category")) }
}

pub(super) fn keyword(line: &[u8], comment: u8) -> (&[u8], &[u8]) {
    let split = line.iter().position(|byte| byte.is_ascii_whitespace() || *byte == comment)
        .unwrap_or(line.len());
    let (key, tail) = line.split_at(split);
    (key, tail.trim_ascii_start())
}

fn section<'a>(
    lines: &mut impl Iterator<Item = &'a [u8]>, active: &[u8], escape: u8, comment: u8,
    characters: SourceCharacters<'_>,
) -> Result<Definition, Failure> {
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
            check_end(active, uncomment(tail, comment))?;
            break;
        }
        if copied {
            return Err(Failure::Invalid(b"copy must be the only locale category keyword"));
        }
        if key == b"copy" && values.iter().all(Option::is_none)
            && money_strings.iter().all(Option::is_none) && money_settings.iter().all(Option::is_none)
            && time_fields.iter().all(Option::is_none) && alternate_digits.is_none() && era.iter().all(Option::is_none)
        {
            if !matches!(name_operand(tail, escape, comment, characters)?.as_ref(), b"C" | b"POSIX") {
                return Err(Failure::Invalid(b"unsupported locale in copy"));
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
                    return Err(Failure::Invalid(b"duplicate locale category keyword"));
                }
                alternate_digits = Some(compound(tail, escape, comment, ALT_DIGITS_MAX, characters)?);
                continue;
            }
            if let Some(index) = ERA_KEYWORDS.iter().position(|&field| field == key) {
                if era[index].is_some() {
                    return Err(Failure::Invalid(b"duplicate locale category keyword"));
                }
                era[index] = Some(if key == b"era" {
                    compound(tail, escape, comment, RECORD_MAX, characters)?
                } else {
                    quoted(tail, escape, comment, characters)?
                });
                continue;
            }
            let index = TIME_KEYWORDS.iter().position(|&(field, _)| field == key)
                .ok_or(b"unsupported LC_TIME keyword".as_slice())?;
            if time_fields[index].is_some() {
                return Err(Failure::Invalid(b"duplicate locale category keyword"));
            }
            let count = TIME_KEYWORDS[index].1;
            let characters = if matches!(key, b"d_t_fmt" | b"d_fmt" | b"t_fmt") {
                SourceCharacters { control_escapes: true, ..characters }
            } else {
                characters
            };
            time_fields[index] = Some(quoted_list(tail, escape, comment, count..=count, characters)?);
            continue;
        }
        if active == MONETARY_CATEGORY {
            if let Some(index) = MONETARY_STRINGS.iter().position(|&field| field == key) {
                let slot = &mut money_strings[index];
                if slot.is_some() {
                    return Err(Failure::Invalid(b"duplicate locale category keyword"));
                }
                *slot = Some(if key == b"mon_grouping" {
                    groups(uncomment(tail, comment))?
                } else {
                    quoted(tail, escape, comment, characters)?
                });
            } else if let Some(index) = MONETARY_SETTINGS.iter().position(|&(field, _)| field == key) {
                let slot = &mut money_settings[index];
                if slot.is_some() {
                    return Err(Failure::Invalid(b"duplicate locale category keyword"));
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
                return Err(Failure::Invalid(b"unsupported locale category keyword"));
            }
            continue;
        }
        let index = match (active, key) {
            (MESSAGE_CATEGORY, b"yesexpr") | (NUMERIC_CATEGORY, b"decimal_point") => 0,
            (MESSAGE_CATEGORY, b"noexpr") | (NUMERIC_CATEGORY, b"thousands_sep") => 1,
            (NUMERIC_CATEGORY, b"grouping") => 2,
            _ => return Err(Failure::Invalid(b"unsupported locale category keyword")),
        };
        if values[index].is_some() {
            return Err(Failure::Invalid(b"duplicate locale category keyword"));
        }
        values[index] = Some(if index == 2 {
            groups(uncomment(tail, comment))?
        } else {
            quoted(tail, escape, comment, characters)?
        });
    }

    match (active, values) {
        (MESSAGE_CATEGORY, [Some(yes), Some(no), None]) => Ok(Definition::Messages(yes, no)),
        (NUMERIC_CATEGORY, [Some(radix), separator, grouping]) => {
            Ok(Definition::Numeric(
                radix,
                separator.unwrap_or_default(),
                grouping.unwrap_or_else(|| alloc::vec![0]),
            ))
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
        _ => Err(Failure::Invalid(b"incomplete locale category")),
    }
}

pub(super) fn uncomment(tail: &[u8], comment: u8) -> &[u8] {
    tail.split(|&byte| byte == comment).next().unwrap_or_default().trim_ascii()
}

pub(super) fn symbolic_separator(text: &[u8], escape: u8, separator: impl Fn(u8) -> bool) -> usize {
    let mut index = 0;
    while let Some(&byte) = text.get(index) {
        if byte == escape && index + 1 < text.len() {
            index += 2;
            continue;
        }
        if byte == b'<' {
            if let Ok((_, rest)) = symbolic_prefix(&text[index..], escape) {
                index = text.len() - rest.len();
                continue;
            }
        }
        if separator(byte) { break; }
        index += 1;
    }
    index
}

pub(super) fn logical_line<'a>(
    lines: &mut impl Iterator<Item = &'a [u8]>, escape: u8, comment: u8, missing: &'static [u8],
) -> Result<Cow<'a, [u8]>, Failure> {
    let mut logical = None::<Vec<u8>>;
    let mut quoted = false;
    loop {
        let physical = lines.next().ok_or(if logical.is_some() {
            b"unfinished line continuation".as_slice()
        } else {
            missing
        })?;
        let (line, continued) = match physical.strip_suffix(b"\n") {
            Some(line) => {
                let line = line.strip_suffix(b"\r").unwrap_or(line);
                (line, continues(line, escape, comment, &mut quoted))
            }
            None => (physical, false),
        };
        if !continued && logical.is_none() {
            return Ok(Cow::Borrowed(line));
        }
        let chunk = if continued { &line[..line.len() - 1] } else { line };
        let bytes = logical.get_or_insert_with(Vec::new);
        bytes.try_reserve(chunk.len()).map_err(|_| Failure::Limit(b"continued locale line exceeds available memory"))?;
        bytes.extend_from_slice(chunk);
        if !continued {
            return Ok(Cow::Owned(logical.take().unwrap()));
        }
    }
}

fn continues(line: &[u8], escape: u8, comment: u8, quoted: &mut bool) -> bool {
    let comment_ends_line = comment != b';' || line.trim_ascii_start().first() == Some(&comment);
    let mut bytes = line.iter().copied();
    while let Some(byte) = bytes.next() {
        if byte == comment && !*quoted && comment_ends_line {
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

pub(super) fn quoted(tail: &[u8], escape: u8, comment: u8, characters: SourceCharacters<'_>) -> Result<Vec<u8>, &'static [u8]> {
    let (value, rest) = quoted_prefix(tail, escape, characters)?;
    if !terminator(rest, comment) {
        return Err(b"unexpected text after quoted string");
    }
    Ok(value)
}

pub(super) fn name_operand<'a>(
    tail: &'a [u8], escape: u8, comment: u8, characters: SourceCharacters<'_>,
) -> Result<Cow<'a, [u8]>, &'static [u8]> {
    if tail.starts_with(b"\"") {
        return quoted(tail, escape, comment, characters).map(Cow::Owned);
    }
    Ok(Cow::Borrowed(uncomment(tail, comment)))
}

fn quoted_list(
    mut tail: &[u8], escape: u8, comment: u8, count: RangeInclusive<usize>,
    characters: SourceCharacters<'_>,
) -> Result<Vec<Vec<u8>>, &'static [u8]> {
    let mut values = Vec::new();
    loop {
        let (value, next) = quoted_prefix(tail, escape, characters)?;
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
    tail: &[u8], escape: u8, comment: u8, limit: usize, characters: SourceCharacters<'_>,
) -> Result<Vec<u8>, &'static [u8]> {
    let values = quoted_list(tail, escape, comment, 1..=limit, characters)?;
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

pub(super) fn named_character(name: &[u8], symbols: Option<&Symbols>) -> Option<char> {
    match symbols {
        Some(symbols) => symbols.get(name).copied(),
        None => unicode_name(name).or_else(|| portable_character(name)),
    }
}

// Symbolic names and aliases from the POSIX Portable Character Set.
fn portable_character(name: &[u8]) -> Option<char> {
    Some(char::from(match name {
        [byte] if byte.is_ascii_alphanumeric() => *byte,
        b"NUL" => 0,
        b"alert" | b"BEL" => b'\x07',
        b"backspace" | b"BS" => b'\x08',
        b"tab" | b"HT" => b'\t',
        b"newline" | b"LF" => b'\n',
        b"vertical-tab" | b"VT" => b'\x0b',
        b"form-feed" | b"FF" => b'\x0c',
        b"carriage-return" | b"CR" => b'\r',
        b"space" => b' ',
        b"exclamation-mark" => b'!',
        b"quotation-mark" => b'"',
        b"number-sign" => b'#',
        b"dollar-sign" => b'$',
        b"percent-sign" => b'%',
        b"ampersand" => b'&',
        b"apostrophe" => b'\'',
        b"left-parenthesis" => b'(',
        b"right-parenthesis" => b')',
        b"asterisk" => b'*',
        b"plus-sign" => b'+',
        b"comma" => b',',
        b"hyphen" | b"hyphen-minus" => b'-',
        b"full-stop" | b"period" => b'.',
        b"slash" | b"solidus" => b'/',
        b"zero" => b'0',
        b"one" => b'1',
        b"two" => b'2',
        b"three" => b'3',
        b"four" => b'4',
        b"five" => b'5',
        b"six" => b'6',
        b"seven" => b'7',
        b"eight" => b'8',
        b"nine" => b'9',
        b"colon" => b':',
        b"semicolon" => b';',
        b"less-than-sign" => b'<',
        b"equals-sign" => b'=',
        b"greater-than-sign" => b'>',
        b"question-mark" => b'?',
        b"commercial-at" => b'@',
        b"left-square-bracket" => b'[',
        b"backslash" | b"reverse-solidus" => b'\\',
        b"right-square-bracket" => b']',
        b"circumflex" | b"circumflex-accent" => b'^',
        b"low-line" | b"underscore" => b'_',
        b"grave-accent" => 0x60,
        b"left-brace" | b"left-curly-bracket" => b'{',
        b"vertical-line" => b'|',
        b"right-brace" | b"right-curly-bracket" => b'}',
        b"tilde" => b'~',
        _ => return None,
    }))
}

#[derive(Clone, Copy)]
pub(super) struct SourceCharacters<'a> {
    symbols: Option<&'a Symbols>,
    decoder: Converter,
    control_escapes: bool,
}

impl<'a> SourceCharacters<'a> {
    pub(super) fn new(symbols: Option<&'a Symbols>, codeset: LocaleCodeset) -> Self {
        Self { symbols, decoder: Converter::new(b"UTF-8", codeset.name()).unwrap(), control_escapes: false }
    }

    pub(super) fn numeric<'text>(
        self, input: &'text [u8], escape: u8,
    ) -> Result<Option<(char, &'text [u8])>, &'static [u8]> {
        let Some((first, mut rest)) = numeric_escape(input, escape)? else { return Ok(None) };
        let invalid = b"invalid encoded locale character".as_slice();
        let mut bytes = [first, 0, 0, 0];
        let mut output = [MaybeUninit::uninit(); 4];
        for width in 1..=bytes.len() {
            let progress = self.decoder.convert(&bytes[..width], &mut output);
            match progress.error {
                None if progress.nonidentical == 0 && progress.consumed == width => {
                    let mut scalars = core::str::from_utf8(progress.output).map_err(|_| invalid)?.chars();
                    let ch = scalars.next().filter(|_| scalars.next().is_none()).ok_or(invalid)?;
                    if self.symbols.is_some_and(|symbols| !symbols.values().any(|&value| value == ch)) {
                        return Err(b"encoded locale character is absent from charmap");
                    }
                    return Ok(Some((ch, rest)));
                }
                Some(EINVAL) if width < bytes.len() => {
                    let (byte, next) = numeric_escape(rest, escape)?.ok_or(invalid)?;
                    bytes[width] = byte;
                    rest = next;
                }
                _ => return Err(invalid),
            }
        }
        Err(invalid)
    }
}

fn quoted_prefix<'a>(
    tail: &'a [u8], escape: u8, characters: SourceCharacters<'_>,
) -> Result<(Vec<u8>, &'a [u8]), &'static [u8]> {
    quoted_symbols(
        tail, escape, characters,
        |name| characters.symbols.is_some() || name.starts_with(b"U") || portable_character(name).is_some(),
        |name| named_character(name, characters.symbols).map(Some).ok_or(
            if characters.symbols.is_some() { b"undefined charmap symbolic name".as_slice() }
            else { b"invalid Unicode name".as_slice() },
        ),
    )
}

pub(super) fn quoted_symbols<'a>(
    mut tail: &'a [u8], escape: u8, characters: SourceCharacters<'_>, recognizes_symbol: impl Fn(&[u8]) -> bool,
    mut resolve: impl FnMut(&[u8]) -> Result<Option<char>, &'static [u8]>,
) -> Result<(Vec<u8>, &'a [u8]), &'static [u8]> {
    tail = tail.strip_prefix(b"\"").ok_or(b"expected quoted string".as_slice())?;
    let mut result = Vec::new();
    while let Some((&byte, rest)) = tail.split_first() {
        let input = tail;
        tail = rest;
        if byte == b'"' {
            core::str::from_utf8(&result).map_err(|_| b"invalid UTF-8 in locale source".as_slice())?;
            return Ok((result, tail));
        }
        if byte == escape {
            if let Some((scalar, rest)) = characters.numeric(input, escape)? {
                let mut utf8 = [0; 4];
                result.extend_from_slice(scalar.encode_utf8(&mut utf8).as_bytes());
                tail = rest;
            } else if characters.control_escapes && matches!(tail.first(), Some(b'a' | b'b' | b'f' | b'n' | b'r' | b't' | b'v')) {
                result.push(c_escape::byte(&mut tail)?);
            } else {
                let (&literal, rest) = tail.split_first().ok_or(b"unfinished escape".as_slice())?;
                tail = rest;
                result.push(literal);
            }
        } else if byte == b'<' {
            match symbolic_prefix(input, escape) {
                Ok((name, rest)) if recognizes_symbol(&name) => {
                    if let Some(scalar) = resolve(&name)? {
                        let mut utf8 = [0; 4];
                        result.extend_from_slice(scalar.encode_utf8(&mut utf8).as_bytes());
                    }
                    tail = rest;
                }
                Err(error) if recognizes_symbol(tail) => return Err(error),
                _ => result.push(byte),
            }
        } else {
            result.push(byte);
        }
    }
    Err(b"unterminated quoted string")
}
