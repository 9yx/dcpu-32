//! Locale-aware binary64 conversions.
use core::fmt::{self, Write};

use crate::{format::{unsigned, Field, Output}, EOVERFLOW};
use super::{Counted, NumericStyle, PrintOutput};

const LOWER: &[u8; 16] = b"0123456789abcdef";
const UPPER: &[u8; 16] = b"0123456789ABCDEF";
// The smallest binary64 has 1074 places in its exact fixed decimal
// representation. Precision beyond that only adds zeroes.
const EXACT_DECIMALS: usize = 1074;

struct Digits {
    bytes: [u8; 309 + EXACT_DECIMALS + 8],
    end: usize,
}

impl Digits {
    fn new() -> Self {
        Self { bytes: [0; 309 + EXACT_DECIMALS + 8], end: 0 }
    }

    fn encoded(&self) -> &[u8] {
        &self.bytes[..self.end]
    }
}

impl Write for Digits {
    fn write_str(&mut self, string: &str) -> fmt::Result {
        let end = self.end + string.len();
        self.bytes.get_mut(self.end..end).ok_or(fmt::Error)?.copy_from_slice(string.as_bytes());
        self.end = end;
        Ok(())
    }
}

pub(super) fn write_float<O: PrintOutput>(
    field: Field, kind: u8, bits: u64, mut number_style: NumericStyle, out: &mut Counted<'_, O>,
) -> Result<(), u32> {
    let upper = kind.is_ascii_uppercase();
    let kind = kind.to_ascii_lowercase();
    let sign = field.sign(bits >> 63 != 0);
    let magnitude = bits & (u64::MAX >> 1);
    let value = f64::from_bits(magnitude);
    if !value.is_finite() {
        let word = match (value.is_nan(), upper) {
            (true, true) => b"NAN",
            (true, false) => b"nan",
            (false, true) => b"INF",
            (false, false) => b"inf",
        };
        return field.render(sign, word.len(), false, out, |out| out.bytes(word));
    }
    if kind == b'a' {
        number_style.grouping = None;
        return hexadecimal(field, magnitude, sign, upper, number_style, out);
    }

    let mut digits = Digits::new();
    let requested = field.precision.unwrap_or(6);
    let (style, precision, strip) = if kind == b'g' {
        let significant = requested.max(1);
        let p = significant - 1;
        // Choose the notation from the exponent *after* rounding.
        let exp = scientific(&mut digits, value, p)?;
        if (-4..0).contains(&exp) || (exp >= 0 && (exp as usize) < significant) {
            let places = if exp < 0 { p + (-exp) as usize } else { p - exp as usize };
            (b'f', places, !field.alternate)
        } else {
            (b'e', p, !field.alternate)
        }
    } else {
        (kind, requested, false)
    };

    let mut exponent = None;
    if style == b'e' {
        exponent = Some(if kind == b'g' {
            decode_exponent(digits.encoded()).1
        } else {
            scientific(&mut digits, value, precision)?
        });
    } else {
        fixed(&mut digits, value, precision)?;
    }

    let body = if exponent.is_some() { decode_exponent(digits.encoded()).0 } else { digits.encoded() };
    let body = if strip {
        if let Some(point) = body.iter().position(|&byte| byte == b'.') {
            let last = body.iter().rposition(|&byte| byte != b'0').unwrap_or(point);
            &body[..if last == point { point } else { last + 1 }]
        } else {
            body
        }
    } else {
        body
    };
    let point = usize::from(field.alternate && precision == 0);
    let zeros = if strip { 0 } else { precision.saturating_sub(EXACT_DECIMALS) };
    let mut suffix = [0; 8];
    let suffix = exponent.map_or(&[][..], |exp| {
        exponent_bytes(&mut suffix, exp, if upper { b'E' } else { b'e' }, 2)
    });
    numeric(field, sign, body, point != 0, zeros, suffix, number_style, out)
}

fn fixed(digits: &mut Digits, value: f64, precision: usize) -> Result<(), u32> {
    digits.end = 0;
    write!(digits, "{:.*}", precision.min(EXACT_DECIMALS), value).map_err(|_| EOVERFLOW)
}

pub(crate) fn with_fixed_decimal<T>(
    value: f64, precision: usize, consume: impl FnOnce(&[u8], usize) -> Result<T, u32>,
) -> Result<T, u32> {
    let mut digits = Digits::new();
    fixed(&mut digits, value, precision)?;
    consume(digits.encoded(), precision.saturating_sub(EXACT_DECIMALS))
}

fn scientific(digits: &mut Digits, value: f64, precision: usize) -> Result<i32, u32> {
    digits.end = 0;
    write!(digits, "{:.*e}", precision.min(EXACT_DECIMALS), value).map_err(|_| EOVERFLOW)?;
    Ok(decode_exponent(digits.encoded()).1)
}

fn decode_exponent(bytes: &[u8]) -> (&[u8], i32) {
    let separator = bytes.iter().rposition(|&byte| byte == b'e').expect("finite scientific digits");
    let exponent = &bytes[separator + 1..];
    let negative = exponent.starts_with(b"-");
    let prefix = usize::from(negative || exponent.starts_with(b"+"));
    let value = exponent[prefix..].iter().fold(0, |n, &digit| n * 10 + i32::from(digit - b'0'));
    (&bytes[..separator], if negative { -value } else { value })
}

fn exponent_bytes(buffer: &mut [u8; 8], exponent: i32, letter: u8, minimum: usize) -> &[u8] {
    let mut storage = [0; 4];
    let digits = unsigned(&mut storage, u64::from(exponent.unsigned_abs()), 10, LOWER);
    let count = digits.len().max(minimum);
    buffer[0] = letter;
    buffer[1] = if exponent < 0 { b'-' } else { b'+' };
    buffer[2..2 + count].fill(b'0');
    buffer[2 + count - digits.len()..2 + count].copy_from_slice(digits);
    &buffer[..2 + count]
}

fn hexadecimal<O: PrintOutput>(
    field: Field, bits: u64, sign: &[u8], upper: bool, style: NumericStyle, out: &mut Counted<'_, O>,
) -> Result<(), u32> {
    let bias = (bits >> 52) as i32;
    let exponent = if bits == 0 { 0 } else { bias.max(1) - 1023 };
    let fraction = bits & ((1u64 << 52) - 1);
    let mantissa = fraction | (u64::from(bias != 0) << 52);
    let precision = field.precision.unwrap_or_else(|| {
        13usize.saturating_sub((fraction.trailing_zeros() / 4) as usize)
    });
    let places = precision.min(13);
    let shift = 4 * (13 - places);
    let mut rounded = mantissa >> shift;
    if shift != 0 {
        let lost = mantissa & ((1u64 << shift) - 1);
        let half = 1u64 << (shift - 1);
        rounded += u64::from(lost > half || lost == half && rounded & 1 != 0);
    }

    let digits = if upper { UPPER } else { LOWER };
    let mut body = [0; 15];
    body[0] = digits[(rounded >> (4 * places)) as usize];
    let point = places != 0 || field.alternate || precision != 0;
    let start = 1 + usize::from(point);
    if point {
        body[1] = b'.';
    }
    for i in 0..places {
        body[start + i] = digits[((rounded >> (4 * (places - i - 1))) & 15) as usize];
    }
    let mut suffix = [0; 8];
    let suffix = exponent_bytes(&mut suffix, exponent, if upper { b'P' } else { b'p' }, 1);
    let mut prefix = [0; 3];
    prefix[..sign.len()].copy_from_slice(sign);
    prefix[sign.len()..sign.len() + 2].copy_from_slice(if upper { b"0X" } else { b"0x" });
    numeric(field, &prefix[..sign.len() + 2], &body[..start + places], false, precision - places, suffix, style, out)
}

fn numeric<O: PrintOutput>(
    field: Field, prefix: &[u8], body: &[u8], force_point: bool, zeros: usize, suffix: &[u8],
    style: NumericStyle, out: &mut Counted<'_, O>,
) -> Result<(), u32> {
    let decimal = body.iter().position(|&byte| byte == b'.');
    let integer_end = decimal.unwrap_or(body.len());
    let separator_count = style.grouping.map_or(0, |grouping| grouping.extra::<O>(integer_end));
    let has_point = decimal.is_some() || force_point;
    let radix_units = if O::WIDE { 1 } else { style.radix.len() };
    let body_length = body.len() - usize::from(decimal.is_some()) + usize::from(has_point) * radix_units;
    let length = body_length + zeros + suffix.len() + separator_count;
    field.render(prefix, length, field.zero, out, |out| {
        let integer = &body[..integer_end];
        if let Some(grouping) = style.grouping {
            grouping.write(out, integer)?;
        } else {
            out.bytes(integer)?;
        }
        if has_point {
            if O::WIDE {
                out.wide(&[style.radix_character as i32])?;
            } else {
                out.bytes(style.radix)?;
            }
        }
        if let Some(point) = decimal {
            out.bytes(&body[point + 1..])?;
        }
        out.repeat(b'0', zeros)?;
        out.bytes(suffix)
    })
}
