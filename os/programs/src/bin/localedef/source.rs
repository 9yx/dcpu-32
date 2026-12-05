//! Read a supported category section from a POSIX locale source.

use alloc::vec::Vec;
use dcpu32_user::locale_data::{
    MESSAGE_CATEGORY, MONETARY_CATEGORY, MONETARY_SETTINGS, MONETARY_STRINGS, NUMERIC_CATEGORY,
    STOP_GROUPING, Messages,
};

pub(super) enum Definition {
    Messages(Vec<u8>, Vec<u8>),
    Numeric(Vec<u8>, Vec<u8>, Vec<u8>),
    Monetary([Vec<u8>; MONETARY_STRINGS.len()], [u8; MONETARY_SETTINGS.len()]),
}

pub(super) fn parse(text: &[u8]) -> Result<Definition, &'static [u8]> {
    let mut comment = b'#';
    let mut escape = b'\\';
    let mut category = None;
    let mut ended = false;
    let mut values = [None, None, None];
    let mut money_strings: [Option<Vec<u8>>; MONETARY_STRINGS.len()] = Default::default();
    let mut money_settings: [Option<u8>; MONETARY_SETTINGS.len()] = Default::default();
    let mut copied = false;

    for line in text.split(|&byte| byte == b'\n').map(<[u8]>::trim_ascii) {
        if line.is_empty() || line[0] == comment {
            continue;
        }
        let split = line.iter().position(|byte| byte.is_ascii_whitespace() || *byte == comment)
            .unwrap_or(line.len());
        let (key, tail) = line.split_at(split);
        let tail = tail.trim_ascii_start();
        if ended {
            return Err(b"unexpected content after locale category");
        }
        let Some(active) = category else {
            match key {
                b"comment_char" => comment = directive(tail, comment)?,
                b"escape_char" => escape = directive(tail, comment)?,
                MESSAGE_CATEGORY | NUMERIC_CATEGORY | MONETARY_CATEGORY if terminator(tail, comment) => {
                    category = Some(key);
                }
                _ => return Err(b"expected LC_MESSAGES, LC_NUMERIC or LC_MONETARY"),
            }
            continue;
        };

        if key == b"END" && uncomment(tail, comment) == active {
            ended = true;
            continue;
        }
        if copied {
            return Err(b"copy must be the only locale category keyword");
        }
        if key == b"copy" && values.iter().all(Option::is_none)
            && money_strings.iter().all(Option::is_none) && money_settings.iter().all(Option::is_none)
        {
            if !matches!(quoted(tail, escape, comment)?.as_slice(), b"C" | b"POSIX") {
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
        if active == MONETARY_CATEGORY {
            if let Some(index) = MONETARY_STRINGS.iter().position(|&field| field == key) {
                let slot = &mut money_strings[index];
                if slot.is_some() {
                    return Err(b"duplicate locale category keyword");
                }
                *slot = Some(if key == b"mon_grouping" {
                    groups(uncomment(tail, comment))?
                } else {
                    quoted(tail, escape, comment)?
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
            quoted(tail, escape, comment)?
        });
    }

    match (ended, category, values) {
        (true, Some(MESSAGE_CATEGORY), [Some(yes), Some(no), None]) => Ok(Definition::Messages(yes, no)),
        (true, Some(NUMERIC_CATEGORY), [Some(radix), Some(separator), Some(groups)]) => {
            Ok(Definition::Numeric(radix, separator, groups))
        }
        (true, Some(MONETARY_CATEGORY), _) => {
            if money_strings[4].is_none() {
                money_strings[4] = Some(alloc::vec![0]);
            }
            Ok(Definition::Monetary(
                money_strings.map(Option::unwrap_or_default),
                money_settings.map(|value| value.unwrap_or(u8::MAX)),
            ))
        }
        _ => Err(b"incomplete locale category"),
    }
}

fn uncomment(tail: &[u8], comment: u8) -> &[u8] {
    tail.split(|&byte| byte == comment).next().unwrap_or_default().trim_ascii()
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

fn directive(tail: &[u8], comment: u8) -> Result<u8, &'static [u8]> {
    let (&value, rest) = tail.split_first().ok_or(b"missing directive character".as_slice())?;
    if !value.is_ascii_punctuation() || value == b'"' || !terminator(rest, comment) {
        return Err(b"invalid directive character");
    }
    Ok(value)
}

fn quoted(mut tail: &[u8], escape: u8, comment: u8) -> Result<Vec<u8>, &'static [u8]> {
    tail = tail.strip_prefix(b"\"").ok_or(b"expected quoted string".as_slice())?;
    let mut result = Vec::new();
    while let Some((&byte, rest)) = tail.split_first() {
        tail = rest;
        if byte == b'"' && terminator(tail, comment) {
            core::str::from_utf8(&result).map_err(|_| b"invalid UTF-8 in locale source".as_slice())?;
            return Ok(result);
        }
        if byte == escape {
            let (&literal, rest) = tail.split_first().ok_or(b"unfinished escape".as_slice())?;
            tail = rest;
            result.push(literal);
        } else if byte == b'<' && tail.first() == Some(&b'U') {
            let end = tail.iter().position(|&value| value == b'>').ok_or(b"unfinished Unicode name".as_slice())?;
            let name = &tail[1..end];
            let name = core::str::from_utf8(name).map_err(|_| b"invalid Unicode name".as_slice())?;
            let number = u32::from_str_radix(name, 16).ok().filter(|_| matches!(name.len(), 4 | 8));
            let scalar = number.and_then(char::from_u32).ok_or(b"invalid Unicode name".as_slice())?;
            let mut utf8 = [0; 4];
            result.extend_from_slice(scalar.encode_utf8(&mut utf8).as_bytes());
            tail = &tail[end + 1..];
        } else if byte == b'"' {
            return Err(b"unexpected text after quoted string");
        } else {
            result.push(byte);
        }
    }
    Err(b"unterminated quoted string")
}
