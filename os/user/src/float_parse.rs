//! Floating-point subject sequences in the C locale.

#[derive(Clone, Copy)]
pub(crate) enum Format {
    Single,
    Double,
}

impl Format {
    fn layout(self) -> (u32, i64, u32) {
        match self {
            Self::Single => (23, 127, 31),
            Self::Double => (52, 1023, 63),
        }
    }

    pub(crate) fn decimal(self, text: &[u8]) -> Option<u64> {
        let text = core::str::from_utf8(text).ok()?;
        match self {
            Self::Single => text.parse::<f32>().ok().map(|n| u64::from(n.to_bits())),
            Self::Double => text.parse::<f64>().ok().map(f64::to_bits),
        }
    }

    pub(crate) fn bits(self, subject: Subject, decimal: impl FnOnce() -> Option<u64>) -> Option<(u64, bool)> {
        let (fraction, bias, sign_bit) = self.layout();
        let infinity = ((2 * bias + 1) as u64) << fraction;
        let sign = u64::from(subject.negative) << sign_bit;
        let (magnitude, range) = match subject.kind {
            Kind::Infinity => (infinity, false),
            Kind::Nan => (infinity | (1 << (fraction - 1)), false),
            Kind::Hex(hex) => {
                let (bits, tiny) = hex.round(fraction, bias, infinity);
                (bits, bits == infinity || tiny)
            }
            Kind::Decimal { nonzero, .. } => {
                let magnitude = decimal()? & !sign;
                (magnitude, magnitude == infinity || nonzero && magnitude < (1 << fraction))
            }
        };
        Some((magnitude | sign, range))
    }
}

pub(crate) struct Subject {
    pub start: usize,
    pub end: usize,
    negative: bool,
    kind: Kind,
}

impl Subject {
    /// The decimal subject and the radix byte or character range relative to it.
    pub(crate) fn decimal(&self) -> Option<(core::ops::Range<usize>, Option<core::ops::Range<usize>>)> {
        let Kind::Decimal { ref radix, .. } = self.kind else { return None };
        Some((self.start..self.end, radix.clone()))
    }
}

enum Kind {
    Infinity,
    Nan,
    Decimal { nonzero: bool, radix: Option<core::ops::Range<usize>> },
    Hex(Hex),
}

struct Hex {
    significand: u64,
    scale: i64,
    sticky: bool,
}

impl Hex {
    fn round(self, fraction: u32, bias: i64, infinity: u64) -> (u64, bool) {
        if self.significand == 0 {
            return (0, false);
        }
        let length = i64::from(u64::BITS - self.significand.leading_zeros());
        let high = self.scale.saturating_add(length - 1);
        if high > bias {
            return (infinity, false);
        }

        let minimum = 1 - bias;
        let exponent = high.max(minimum);
        let drop = (exponent - i64::from(fraction)).saturating_sub(self.scale);
        let rounded = match drop {
            ..=0 => self.significand << -drop,
            1..=64 => {
                let guard = 1u64 << (drop - 1);
                let lower = self.significand & (guard - 1);
                let kept = (self.significand >> (drop - 1)) >> 1;
                kept + u64::from(self.significand & guard != 0 && (lower != 0 || self.sticky || kept & 1 != 0))
            }
            _ => 0,
        };

        if rounded < 1u64 << fraction {
            return (rounded, true);
        }
        let carry = rounded >> (fraction + 1);
        let exponent = (exponent + bias) as u64 + carry;
        let payload = (rounded >> carry) & ((1u64 << fraction) - 1);
        ((exponent << fraction) | payload, false)
    }
}

fn ascii(value: impl Into<i32>) -> u8 {
    u8::try_from(value.into()).unwrap_or(u8::MAX)
}

fn starts_at<T: Copy + Into<i32>>(input: &[T], index: usize, prefix: &[u8]) -> bool {
    input.get(index..).is_some_and(|tail| {
        tail.len() >= prefix.len() &&
            tail.iter().zip(prefix).all(|(&value, &byte)| ascii(value).to_ascii_lowercase() == byte)
    })
}

fn exponent<T: Copy + Into<i32>>(input: &[T], index: &mut usize, marker: u8) -> i64 {
    if !starts_at(input, *index, &[marker]) {
        return 0;
    }
    let mut end = *index + 1;
    let negative = starts_at(input, end, b"-");
    end += usize::from(negative || starts_at(input, end, b"+"));
    let first = end;
    let mut value = 0i64;
    while let Some(digit) = input.get(end).copied().map(ascii).filter(u8::is_ascii_digit) {
        value = value.saturating_mul(10).saturating_add(i64::from(digit - b'0'));
        end += 1;
    }
    if end == first {
        return 0;
    }
    *index = end;
    if negative { -value } else { value }
}

fn hex_at<T: Copy + Into<i32> + PartialEq>(input: &[T], start: usize, radix: &[T]) -> Option<(Hex, usize)> {
    let mut end = start;
    let mut significand = 0u64;
    let mut sticky = false;
    let mut stored = 0;
    let mut scale = 0i64;
    let mut digits = 0;
    let mut point = false;
    while let Some(byte) = input.get(end).copied().map(ascii) {
        if !point && input[end..].starts_with(radix) {
            point = true;
            end += radix.len();
            continue;
        } else {
            let Some(digit) = (byte as char).to_digit(16) else { break };
            digits += 1;
            if stored == 16 {
                sticky |= digit != 0;
                if !point {
                    scale += 4;
                }
            } else {
                if point {
                    scale -= 4;
                }
                if significand != 0 || digit != 0 {
                    significand = (significand << 4) | u64::from(digit);
                    stored += 1;
                }
            }
        }
        end += 1;
    }
    if digits == 0 {
        return None;
    }
    let scale = scale.saturating_add(exponent(input, &mut end, b'p'));
    Some((Hex { significand, sticky, scale }, end))
}

pub(crate) fn subject<T: Copy + Into<i32> + PartialEq>(
    input: &[T], radix: &[T], whitespace: fn(i32) -> bool,
) -> Option<Subject> {
    debug_assert!(!radix.is_empty());
    let start = input.iter().take_while(|&&value| whitespace(value.into())).count();
    let negative = starts_at(input, start, b"-");
    let digits = start + usize::from(negative || starts_at(input, start, b"+"));
    let make = |end, kind| Some(Subject { start, end, negative, kind });

    if starts_at(input, digits, b"inf") {
        let length = if starts_at(input, digits + 3, b"inity") { 8 } else { 3 };
        return make(digits + length, Kind::Infinity);
    }
    if starts_at(input, digits, b"nan") {
        let mut end = digits + 3;
        if starts_at(input, end, b"(") {
            let payload = input[end + 1..].iter().take_while(|&&value| {
                let byte = ascii(value);
                byte.is_ascii_alphanumeric() || byte == b'_'
            }).count();
            if starts_at(input, end + 1 + payload, b")") {
                end += payload + 2;
            }
        }
        return make(end, Kind::Nan);
    }
    if starts_at(input, digits, b"0x") {
        if let Some((hex, end)) = hex_at(input, digits + 2, radix) {
            return make(end, Kind::Hex(hex));
        }
    }

    let mut end = digits;
    let mut point = None;
    let mut seen = false;
    let mut nonzero = false;
    while let Some(byte) = input.get(end).copied().map(ascii) {
        if point.is_none() && input[end..].starts_with(radix) {
            point = Some(end - start..end - start + radix.len());
            end += radix.len();
            continue;
        } else if byte.is_ascii_digit() {
            seen = true;
            nonzero |= byte != b'0';
        } else {
            break;
        }
        end += 1;
    }
    if !seen {
        return None;
    }
    exponent(input, &mut end, b'e');
    make(end, Kind::Decimal { nonzero, radix: point })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(input: &[u8], format: Format) -> Option<(u64, bool, usize)> {
        let token = subject(input, b".", |value| matches!(value, 9..=13 | 32))?;
        let (start, end) = (token.start, token.end);
        let (bits, range) = format.bits(token, || format.decimal(&input[start..end]))?;
        Some((bits, range, end))
    }

    #[test]
    fn recognizes_posix_floating_subjects() {
        for (text, bits, end) in [
            (b"  -1.25e+tail".as_slice(), (-1.25f64).to_bits(), 7),
            (b"0x1.8tail", 1.5f64.to_bits(), 5),
            (b"0x.p3", 0, 1),
            (b"0x1p+", 1.0f64.to_bits(), 3),
            (b"+INFINITYx", f64::INFINITY.to_bits(), 9),
            (b"-NaN(tag_1)x", 0xfff8_0000_0000_0000, 11),
            (b"NAN(tag-more)", f64::NAN.to_bits(), 3),
        ] {
            assert_eq!(parse(text, Format::Double), Some((bits, false, end)), "{text:?}");
        }
        assert_eq!(parse(b" -.", Format::Double), None);
    }

    #[test]
    fn rounds_hexadecimal_ties_and_subnormals() {
        for (text, bits, range) in [
            (b"0x1.000001p0".as_slice(), 0x3f80_0000, false),
            (b"0x1.00000100000000001p0", 0x3f80_0001, false),
            (b"0x1.000003p0", 0x3f80_0002, false),
            (b"-0x1p-150", 0x8000_0000, true),
            (b"0x1.1p-150", 1, true),
            (b"0x1.fffffep127", 0x7f7f_ffff, false),
            (b"0x1.ffffffp127", 0x7f80_0000, true),
        ] {
            assert_eq!(parse(text, Format::Single), Some((bits, range, text.len())), "{text:?}");
        }
        assert_eq!(parse(b"0x1p-1074", Format::Double), Some((1, true, 9)));
    }
}
