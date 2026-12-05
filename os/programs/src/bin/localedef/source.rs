//! Read the LC_MESSAGES section of a POSIX locale source.

use alloc::vec::Vec;
use dcpu32_user::locale_data::Messages;

pub(super) fn parse(text: &[u8]) -> Result<[Vec<u8>; 2], &'static [u8]> {
    let mut comment = b'#';
    let mut escape = b'\\';
    let mut started = false;
    let mut ended = false;
    let mut values = [None, None];

    for line in text.split(|&byte| byte == b'\n').map(<[u8]>::trim_ascii) {
        if line.is_empty() || line[0] == comment {
            continue;
        }
        let split = line.iter().position(|byte| byte.is_ascii_whitespace() || *byte == comment)
            .unwrap_or(line.len());
        let (key, tail) = line.split_at(split);
        let tail = tail.trim_ascii_start();
        if ended {
            return Err(b"unexpected content after LC_MESSAGES");
        }
        if !started {
            match key {
                b"comment_char" => comment = directive(tail, comment)?,
                b"escape_char" => escape = directive(tail, comment)?,
                b"LC_MESSAGES" if terminator(tail, comment) => started = true,
                _ => return Err(b"expected LC_MESSAGES"),
            }
            continue;
        }

        match key {
            b"END" if tail.split(|&byte| byte == comment).next().map(<[u8]>::trim_ascii) == Some(b"LC_MESSAGES") => {
                ended = true;
            }
            b"copy" if values.iter().all(Option::is_none) => {
                if !matches!(quoted(tail, escape, comment)?.as_slice(), b"C" | b"POSIX") {
                    return Err(b"unsupported locale in copy");
                }
                values = [
                    Some(Messages::POSIX.yes.to_bytes().to_vec()),
                    Some(Messages::POSIX.no.to_bytes().to_vec()),
                ];
            }
            b"yesexpr" | b"noexpr" => {
                let slot = &mut values[usize::from(key == b"noexpr")];
                if slot.is_some() {
                    return Err(b"duplicate response expression");
                }
                *slot = Some(quoted(tail, escape, comment)?);
            }
            _ => return Err(b"unsupported LC_MESSAGES keyword"),
        }
    }

    match (ended, values) {
        (true, [Some(yes), Some(no)]) => Ok([yes, no]),
        _ => Err(b"incomplete LC_MESSAGES section"),
    }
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
