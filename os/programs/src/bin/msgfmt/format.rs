//! Compare POSIX printf argument types, including numbered argument reordering.
use alloc::collections::BTreeMap;

use super::po::decimal;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Argument {
    Signed(u8),
    Unsigned(u8),
    Float(bool),
    Character(bool),
    String(bool),
    Pointer,
    Count(u8),
}

pub(super) fn matches(source: &[u8], translation: &[u8]) -> bool {
    signature(source).is_some_and(|expected| signature(translation) == Some(expected))
}

fn signature(mut text: &[u8]) -> Option<(usize, BTreeMap<usize, Argument>)> {
    let mut args = BTreeMap::new();
    let mut next = 1;
    let mut conversions = 0;
    while let Some(percent) = text.iter().position(|&byte| byte == b'%') {
        text = &text[percent + 1..];
        if let Some(tail) = text.strip_prefix(b"%") {
            text = tail;
            continue;
        }
        let position = numbered(&mut text)?;
        while text.first().is_some_and(|byte| b"#0- +'".contains(byte)) {
            text = &text[1..];
        }
        dimension(&mut text, &mut args, &mut next)?;
        if let Some(precision) = text.strip_prefix(b".") {
            text = precision;
            dimension(&mut text, &mut args, &mut next)?;
        }
        let length = match text {
            [b'h', b'h', rest @ ..] => { text = rest; b'H' }
            [b'l', b'l', rest @ ..] => { text = rest; b'q' }
            [length @ (b'h' | b'l' | b'j' | b'z' | b't' | b'L'), rest @ ..] => {
                text = rest;
                *length
            }
            _ => 0,
        };
        let (&conversion, rest) = text.split_first()?;
        text = rest;
        let argument = match conversion {
            b'd' | b'i' if length != b'L' => Argument::Signed(promoted(length)),
            b'o' | b'u' | b'x' | b'X' | b'b' | b'B' if length != b'L' => Argument::Unsigned(promoted(length)),
            b'a' | b'A' | b'e' | b'E' | b'f' | b'F' | b'g' | b'G' if matches!(length, 0 | b'l' | b'L') => {
                Argument::Float(length == b'L')
            }
            b'c' if matches!(length, 0 | b'l') => Argument::Character(length == b'l'),
            b's' if matches!(length, 0 | b'l') => Argument::String(length == b'l'),
            b'p' if length == 0 => Argument::Pointer,
            b'n' if length != b'L' => Argument::Count(length),
            _ => return None,
        };
        record(&mut args, &mut next, position, argument)?;
        conversions += 1;
    }
    Some((conversions, args))
}

fn promoted(length: u8) -> u8 {
    if matches!(length, b'h' | b'H') { 0 } else { length }
}

fn dimension(text: &mut &[u8], args: &mut BTreeMap<usize, Argument>, next: &mut usize) -> Option<()> {
    if let Some(tail) = text.strip_prefix(b"*") {
        *text = tail;
        let position = numbered(text)?;
        record(args, next, position, Argument::Signed(0))
    } else {
        *text = &text[digits(text)..];
        Some(())
    }
}

fn numbered(text: &mut &[u8]) -> Option<Option<usize>> {
    let end = digits(text);
    if end == 0 || text.get(end) != Some(&b'$') {
        return Some(None);
    }
    let position = decimal(&text[..end]).filter(|&value| value != 0)?;
    *text = &text[end + 1..];
    Some(Some(position))
}

fn digits(text: &[u8]) -> usize {
    text.iter().take_while(|byte| byte.is_ascii_digit()).count()
}

fn record(
    args: &mut BTreeMap<usize, Argument>, next: &mut usize, position: Option<usize>, argument: Argument,
) -> Option<()> {
    let index = match position {
        Some(index) => index,
        None => {
            let index = *next;
            *next += 1;
            index
        }
    };
    if let Some(previous) = args.insert(index, argument) {
        if previous != argument { return None; }
    }
    Some(())
}
