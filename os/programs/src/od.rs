//! POSIX od formatting for the DCPU-32 little-endian ILP32 ABI.

use core::fmt::{self, Write};

pub const BLOCK: usize = 16;
pub const CHARACTER_LOOKAHEAD: usize = 3;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Named,
    Character,
    Signed,
    Unsigned,
    Octal,
    Hex,
    Float,
}

#[derive(Clone, Copy)]
pub struct Format {
    kind: Kind,
    bytes: usize,
}

impl Format {
    pub const DEFAULT: Self = Self { kind: Kind::Octal, bytes: 2 };

    pub fn parse(types: &mut &[u8]) -> Option<Self> {
        let (&letter, mut rest) = types.split_first()?;
        let kind = match letter {
            b'a' => Kind::Named,
            b'c' => Kind::Character,
            b'd' => Kind::Signed,
            b'f' => Kind::Float,
            b'o' => Kind::Octal,
            b'u' => Kind::Unsigned,
            b'x' => Kind::Hex,
            _ => return None,
        };
        let bytes = if matches!(kind, Kind::Named | Kind::Character) {
            1
        } else {
            let digits = rest.iter().take_while(|byte| byte.is_ascii_digit()).count();
            if digits > 0 {
                let (size, tail) = rest.split_at(digits);
                rest = tail;
                usize::try_from(number(size, 10)?).ok()?
            } else {
                let suffix = match (kind, rest.first()) {
                    (Kind::Float, Some(b'F')) => Some(4),
                    (Kind::Float, Some(b'D' | b'L')) => Some(8),
                    (Kind::Float, _) => None,
                    (_, Some(b'C')) => Some(1),
                    (_, Some(b'S')) => Some(2),
                    (_, Some(b'I' | b'L')) => Some(4),
                    _ => None,
                };
                if suffix.is_some() {
                    rest = &rest[1..];
                }
                suffix.unwrap_or(if kind == Kind::Float { 8 } else { 4 })
            }
        };
        if !matches!(bytes, 1 | 2 | 4 | 8) || (kind == Kind::Float && bytes < 4) {
            return None;
        }
        *types = rest;
        Some(Self { kind, bytes })
    }

    fn width(self) -> usize {
        let bits = self.bytes * 8;
        match self.kind {
            Kind::Named | Kind::Character => 3,
            Kind::Signed => match self.bytes { 1 => 4, 2 => 6, 4 => 11, _ => 20 },
            Kind::Unsigned => match self.bytes { 1 => 3, 2 => 5, 4 => 10, _ => 20 },
            Kind::Octal => bits.div_ceil(3),
            Kind::Hex => self.bytes * 2,
            Kind::Float => if self.bytes == 4 { 16 } else { 24 },
        }
    }

    pub fn write<E>(self, data: &[u8], radix: &[u8], mut emit: impl FnMut(&[u8]) -> Result<(), E>) -> Result<(), E> {
        for bytes in data.chunks(self.bytes) {
            let value = bits(bytes);
            let mut digits = [0; 24];
            let mut floating = FloatText::new();
            let sign_bits = 64 - self.bytes * 8;
            let signed = ((value << sign_bits) as i64) >> sign_bits;
            let masked = [value as u8 & 127];
            let text = match self.kind {
                Kind::Named => named(masked[0]).unwrap_or(&masked),
                Kind::Character if matches!(value, 32..=126) => bytes,
                Kind::Character => character(value as u8).unwrap_or_else(|| render(value, 8, 3, &mut digits)),
                Kind::Octal => render(value, 8, self.width(), &mut digits),
                Kind::Hex => render(value, 16, self.width(), &mut digits),
                Kind::Unsigned => render(value, 10, 1, &mut digits),
                Kind::Signed if signed >= 0 => render(signed as u64, 10, 1, &mut digits),
                Kind::Signed => {
                    let text = render(signed.unsigned_abs(), 10, 1, &mut digits);
                    let start = 24 - text.len() - 1;
                    digits[start] = b'-';
                    &digits[start..]
                }
                Kind::Float => {
                    if self.bytes == 4 {
                        let _ = write!(floating, "{:e}", f32::from_bits(value as u32));
                    } else {
                        let _ = write!(floating, "{:e}", f64::from_bits(value));
                    }
                    &floating.bytes[..floating.used]
                }
            };
            let spaces = [b' '; 25];
            if self.is_float() {
                if let Some(point) = text.iter().position(|&byte| byte == b'.') {
                    let length = text.len() - 1 + radix.len();
                    emit(&spaces[..1 + self.width().saturating_sub(length)])?;
                    emit(&text[..point])?;
                    emit(radix)?;
                    emit(&text[point + 1..])?;
                    continue;
                }
            }
            emit(&spaces[..1 + self.width().saturating_sub(text.len())])?;
            emit(text)?;
        }
        Ok(())
    }

    pub fn equivalent(self, left: &[u8], right: &[u8]) -> bool {
        left.len().div_ceil(self.bytes) == right.len().div_ceil(self.bytes)
            && left.chunks(self.bytes).zip(right.chunks(self.bytes)).all(|(left, right)| {
                let (left, right) = (bits(left), bits(right));
                left == right || match self.kind {
                    Kind::Named => left & 127 == right & 127,
                    Kind::Float if self.bytes == 4 => {
                        f32::from_bits(left as u32).is_nan() && f32::from_bits(right as u32).is_nan()
                    }
                    Kind::Float => f64::from_bits(left).is_nan() && f64::from_bits(right).is_nan(),
                    _ => false,
                }
            })
    }

    pub fn is_character(self) -> bool {
        self.kind == Kind::Character
    }

    pub fn is_float(self) -> bool {
        self.kind == Kind::Float
    }
}

/// One rendered character row, including a cell for each continuation byte.
pub struct CharacterRow {
    bytes: [u8; BLOCK * 8],
    used: usize,
}

impl CharacterRow {
    pub fn render(
        data: &[u8], length: usize, continued: &mut usize,
        decode: &impl Fn(&[u8]) -> Option<(usize, usize)>,
    ) -> Self {
        let length = length.min(BLOCK).min(data.len());
        let mut row = Self { bytes: [0; BLOCK * 8], used: 0 };
        let mut offset = 0;
        while offset < length {
            if *continued != 0 {
                row.append(b"  **");
                *continued -= 1;
            } else if let Some((width, columns)) = decode(&data[offset..])
                .filter(|&(width, _)| (1..=4).contains(&width) && width <= data.len() - offset)
            {
                row.append(&b"    "[..1 + 3usize.saturating_sub(columns)]);
                row.append(&data[offset..offset + width]);
                *continued = width - 1;
            } else {
                let format = Format { kind: Kind::Character, bytes: 1 };
                let _: Result<(), core::convert::Infallible> = format.write(&data[offset..offset + 1], b".", |text| {
                    row.append(text);
                    Ok(())
                });
            }
            offset += 1;
        }
        row
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.used]
    }

    fn append(&mut self, data: &[u8]) {
        let end = self.used + data.len();
        self.bytes[self.used..end].copy_from_slice(data);
        self.used = end;
    }
}

#[derive(Clone, Copy)]
pub enum Address {
    Octal,
    Decimal,
    Hex,
    None,
}

impl Address {
    pub fn format(self, offset: u64, buffer: &mut [u8; 24]) -> &[u8] {
        match self {
            Self::Octal => render(offset, 8, 7, buffer),
            Self::Decimal => render(offset, 10, 7, buffer),
            Self::Hex => render(offset, 16, 6, buffer),
            Self::None => b"",
        }
    }
}

/// Offset and integer conversions fit in 22 octal digits for a u64.
fn render(mut value: u64, base: u64, minimum: usize, output: &mut [u8; 24]) -> &[u8] {
    let mut start = output.len();
    loop {
        start -= 1;
        output[start] = b"0123456789abcdef"[(value % base) as usize];
        value /= base;
        if value == 0 && output.len() - start >= minimum {
            return &output[start..];
        }
    }
}

fn bits(bytes: &[u8]) -> u64 {
    let mut block = [0; 8];
    block[..bytes.len()].copy_from_slice(bytes);
    u64::from_le_bytes(block)
}

fn named(byte: u8) -> Option<&'static [u8]> {
    Some(match byte {
        0..=32 => [
            b"nul".as_slice(), b"soh", b"stx", b"etx", b"eot", b"enq", b"ack", b"bel",
            b"bs", b"ht", b"nl", b"vt", b"ff", b"cr", b"so", b"si", b"dle", b"dc1",
            b"dc2", b"dc3", b"dc4", b"nak", b"syn", b"etb", b"can", b"em", b"sub",
            b"esc", b"fs", b"gs", b"rs", b"us", b"sp",
        ][usize::from(byte)],
        127 => b"del",
        _ => return None,
    })
}

fn character(byte: u8) -> Option<&'static [u8]> {
    Some(match byte {
        0 => br"\0",
        7 => br"\a",
        8 => br"\b",
        b'\t' => br"\t",
        b'\n' => br"\n",
        11 => br"\v",
        12 => br"\f",
        b'\r' => br"\r",
        _ => return None,
    })
}

struct FloatText {
    bytes: [u8; 32],
    used: usize,
}

impl FloatText {
    fn new() -> Self {
        Self { bytes: [0; 32], used: 0 }
    }
}

impl Write for FloatText {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        // Shortest scientific binary32/binary64 output fits in 32 bytes.
        let end = self.used + text.len();
        self.bytes.get_mut(self.used..end).ok_or(fmt::Error)?.copy_from_slice(text.as_bytes());
        self.used = end;
        Ok(())
    }
}

pub fn count(text: &[u8], skip: bool) -> Option<u64> {
    let hex = text.strip_prefix(b"0x").or_else(|| text.strip_prefix(b"0X"));
    let (base, digits) = hex.map_or_else(|| (if text.starts_with(b"0") { 8 } else { 10 }, text),
        |digits| (16, digits));
    let (digits, scale) = if skip {
        match digits.last() {
            Some(b'b') if base != 16 => (&digits[..digits.len() - 1], 512),
            Some(b'k') => (&digits[..digits.len() - 1], 1024),
            Some(b'm') => (&digits[..digits.len() - 1], 1024 * 1024),
            _ => (digits, 1),
        }
    } else {
        (digits, 1)
    };
    number(digits, base)?.checked_mul(scale)
}

pub fn old_offset(text: &[u8]) -> Option<u64> {
    let text = text.strip_prefix(b"+").unwrap_or(text);
    let (text, scale) = text.strip_suffix(b"b").map_or((text, 1), |text| (text, 512));
    let (text, base) = text.strip_suffix(b".").map_or((text, 8), |text| (text, 10));
    number(text, base)?.checked_mul(scale)
}

fn number(bytes: &[u8], base: u64) -> Option<u64> {
    if bytes.is_empty() {
        return None;
    }
    bytes.iter().try_fold(0u64, |value, &byte| {
        let digit = u64::from(char::from(byte).to_digit(base as u32)?);
        value.checked_mul(base)?.checked_add(digit)
    })
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::vec::Vec;

    fn dump(types: &[u8], bytes: &[u8]) -> Vec<u8> {
        let mut result = Vec::new();
        let format = Format::parse(&mut &*types).unwrap();
        format.write(bytes, b".", |chunk| {
            result.extend_from_slice(chunk);
            Ok::<(), ()>(())
        }).unwrap();
        result
    }

    #[test]
    fn integer_float_and_character_formats_use_the_guest_abi() {
        assert_eq!(dump(b"xL", b"abcdef"), b" 64636261 00006665");
        assert_eq!(dump(b"d2", &[0, 0x80, 0xff]), b" -32768    255");
        assert_eq!(dump(b"c", b"\x00\x07\\\xff"), br"  \0  \a   \ 377");
        assert_eq!(dump(b"a", b"\x00\x8a\xff"), b" nul  nl del");
        assert!(dump(b"fF", &1.5f32.to_le_bytes()).ends_with(b"1.5e0"));
        assert!(dump(b"fL", &(-0.25f64).to_le_bytes()).ends_with(b"-2.5e-1"));
    }

    #[test]
    fn duplicate_groups_compare_rendered_values() {
        let named = Format::parse(&mut b"a".as_slice()).unwrap();
        assert!(named.equivalent(b"a", b"\xe1"));
        assert!(Format::DEFAULT.equivalent(b"A", b"A\0"));
        assert!(!Format::DEFAULT.equivalent(b"A", b"A\0\0"));
    }

    #[test]
    fn counts_distinguish_hex_digits_and_block_suffix() {
        assert_eq!(count(b"0x1b", true), Some(27));
        assert_eq!(count(b"01b", true), Some(512));
        assert_eq!(count(b"0x2k", true), Some(2048));
        assert_eq!(count(b"0x2k", false), None);
        assert_eq!(count(b"08", false), None);
        assert_eq!(old_offset(b"+10.b"), Some(5120));
    }
}
