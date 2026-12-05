use super::ErrorKind;
use crate::pattern::{ByteClass, ClassLookup};

/// A bracket expression in the single-byte C locale.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Bracket {
    bytes: [u32; 8],
    negated: bool,
}

impl Bracket {
    fn insert(&mut self, byte: u8) {
        self.bytes[usize::from(byte / 32)] |= 1 << (byte % 32);
    }

    fn includes(&self, byte: u8) -> bool {
        self.bytes[usize::from(byte / 32)] & (1 << (byte % 32)) != 0
    }

    /// Apply the bracket test, including the REG_ICASE and REG_NEWLINE rules.
    pub fn matches(self, byte: u8, ignore_case: bool, newline_sensitive: bool) -> bool {
        if byte == 0 || (self.negated && newline_sensitive && byte == b'\n') {
            return false;
        }
        let included = self.includes(byte)
            || (ignore_case && byte.is_ascii_alphabetic() && self.includes(byte ^ 0x20));
        included != self.negated
    }
}

enum Element {
    Literal(u8),
    Equivalent(u8),
    Class(ByteClass),
}

impl Element {
    fn add(self, bracket: &mut Bracket) {
        match self {
            Self::Literal(byte) | Self::Equivalent(byte) => bracket.insert(byte),
            Self::Class(accepts) => {
                for byte in 1..=u8::MAX {
                    if accepts.contains(byte) {
                        bracket.insert(byte);
                    }
                }
            }
        }
    }
}

pub(super) fn parse(text: &[u8], classes: ClassLookup) -> Result<(Bracket, usize), ErrorKind> {
    let negated = text.starts_with(b"^");
    let mut bracket = Bracket { bytes: [0; 8], negated };
    let mut at = usize::from(negated);

    loop {
        let (start, next) = element(text, at, classes)?;
        at = next;
        if text.get(at) == Some(&b'-') && text.get(at + 1) != Some(&b']') {
            let (end, next) = element(text, at + 1, classes)?;
            let (Element::Literal(start), Element::Literal(end)) = (start, end) else {
                return Err(ErrorKind::Range);
            };
            if start > end {
                return Err(ErrorKind::Range);
            }
            for byte in start..=end {
                bracket.insert(byte);
            }
            at = next;
        } else {
            start.add(&mut bracket);
        }
        if text.get(at) == Some(&b']') {
            return Ok((bracket, at + 1));
        }
    }
}

fn element(text: &[u8], at: usize, classes: ClassLookup) -> Result<(Element, usize), ErrorKind> {
    let byte = *text.get(at).ok_or(ErrorKind::Bracket)?;
    let marker = match text.get(at..) {
        Some([b'[', marker @ (b'.' | b'=' | b':'), ..]) => *marker,
        _ => return Ok((Element::Literal(byte), at + 1)),
    };
    let body = &text[at + 2..];
    let end = body.windows(2).position(|pair| pair == [marker, b']']).ok_or(ErrorKind::Bracket)?;
    let name = &body[..end];
    let entry = if marker == b':' {
        Element::Class(classes(name).ok_or(ErrorKind::CharacterClass)?)
    } else {
        let &[byte] = name else { return Err(ErrorKind::CollatingElement); };
        if marker == b'.' { Element::Literal(byte) } else { Element::Equivalent(byte) }
    };
    Ok((entry, at + end + 4))
}
