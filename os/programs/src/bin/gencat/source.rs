use alloc::{borrow::Cow, vec::Vec};
use dcpu32_user::message_catalog::{DEFAULT_SET, MESSAGE_MAX, SET_MAX, TEXT_MAX};

use super::catalog::Message;

pub struct Error {
    pub line: u64,
    pub reason: &'static [u8],
}

pub fn merge<'a>(messages: &mut Vec<Message<'a>>, source: &[u8]) -> Result<(), Error> {
    let mut set = DEFAULT_SET;
    let mut quote = None;
    let mut lines = source.split_inclusive(|&byte| byte == b'\n').enumerate();
    let mut joined = Vec::new();
    while let Some((index, bytes)) = lines.next() {
        let error = |reason| Error { line: index as u64 + 1, reason };
        let mut line = bytes.strip_suffix(b"\n").unwrap_or(bytes);
        if continuation(line, bytes.ends_with(b"\n")) && line.first().is_some_and(u8::is_ascii_digit) {
            joined.clear();
            loop {
                append(&mut joined, &line[..line.len() - 1]).map_err(error)?;
                let (_, bytes) = lines.next().ok_or_else(|| error(b"unfinished continuation"))?;
                line = bytes.strip_suffix(b"\n").unwrap_or(bytes);
                if !continuation(line, bytes.ends_with(b"\n")) {
                    append(&mut joined, line).map_err(error)?;
                    break;
                }
            }
            line = &joined;
        }
        let (key, tail) = split_field(line);
        match key {
            b"" | b"$" => (),
            b"$set" | b"$delset" => {
                let (id, _) = split_field(trim_blanks(tail.unwrap_or_default()));
                let id = number(id, SET_MAX).ok_or_else(|| error(b"invalid set number"))?;
                if key == b"$set" {
                    set = id;
                } else {
                    messages.retain(|message| message.set != id);
                }
            }
            b"$quote" => {
                quote = match trim_blanks(tail.unwrap_or_default()) {
                    [] => None,
                    [byte, rest @ ..] if *byte != 0 && trim_blanks(rest).is_empty() => Some(*byte),
                    _ => return Err(error(b"invalid quote character")),
                };
            }
            _ => {
                let number = number(key, MESSAGE_MAX).ok_or_else(|| error(b"invalid message number"))?;
                let slot = messages.binary_search_by_key(&(set, number), Message::key);
                if let Some(text) = tail {
                    let text = text_value(text, quote).map_err(error)?;
                    let message = Message { set, number, text: Cow::Owned(text) };
                    match slot {
                        Ok(index) => messages[index] = message,
                        Err(index) => {
                            messages.try_reserve(1).map_err(|_| error(b"out of memory"))?;
                            messages.insert(index, message);
                        }
                    }
                } else if let Ok(index) = slot {
                    messages.remove(index);
                }
            }
        }
    }
    Ok(())
}

fn blank(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t')
}

fn split_field(bytes: &[u8]) -> (&[u8], Option<&[u8]>) {
    match bytes.iter().position(|&byte| blank(byte)) {
        Some(at) => (&bytes[..at], Some(&bytes[at + 1..])),
        None => (bytes, None),
    }
}

fn trim_blanks(bytes: &[u8]) -> &[u8] {
    bytes.iter().position(|&byte| !blank(byte)).map_or(b"", |at| &bytes[at..])
}

fn number(bytes: &[u8], limit: u32) -> Option<u32> {
    let value = dcpu32_programs::split::decimal(bytes)?.get();
    (value <= u64::from(limit)).then_some(value as u32)
}

fn continuation(line: &[u8], has_newline: bool) -> bool {
    has_newline && line.iter().rev().take_while(|&&byte| byte == b'\\').count() % 2 == 1
}

fn append(output: &mut Vec<u8>, bytes: &[u8]) -> Result<(), &'static [u8]> {
    output.try_reserve(bytes.len()).map_err(|_| b"out of memory".as_slice())?;
    output.extend_from_slice(bytes);
    Ok(())
}

fn text_value(mut source: &[u8], quote: Option<u8>) -> Result<Vec<u8>, &'static [u8]> {
    let quoted = quote.filter(|quote| source.first() == Some(quote));
    if quoted.is_some() {
        source = &source[1..];
    }
    let mut output = Vec::new();
    let mut closed = quoted.is_none();
    while let Some((&byte, rest)) = source.split_first() {
        source = rest;
        if Some(byte) == quoted {
            if !trim_blanks(source).is_empty() {
                return Err(b"unexpected data after quoted text");
            }
            closed = true;
            break;
        }
        let value = if byte == b'\\' {
            let (&code, tail) = source.split_first().ok_or(b"incomplete escape".as_slice())?;
            source = tail;
            match code {
                b'n' => b'\n',
                b't' => b'\t',
                b'v' => 11,
                b'b' => 8,
                b'r' => b'\r',
                b'f' => 12,
                b'0'..=b'7' => {
                    let mut value = code - b'0';
                    for _ in 0..2 {
                        let Some((&next @ b'0'..=b'7', tail)) = source.split_first() else { break };
                        value = value.wrapping_mul(8).wrapping_add(next - b'0');
                        source = tail;
                    }
                    value
                }
                _ => code,
            }
        } else {
            byte
        };
        if output.len() == TEXT_MAX {
            return Err(b"message too long");
        }
        append(&mut output, &[value])?;
    }
    if !closed {
        return Err(b"missing closing quote");
    }
    if let Some(nul) = output.iter().position(|&byte| byte == 0) {
        output.truncate(nul);
    }
    Ok(output)
}
