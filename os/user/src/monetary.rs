//! Locale-aware monetary formatting.
use crate::{
    format::{DigitGroups, Field, Output},
    locale_data::{Monetary, STOP_GROUPING},
    printf::with_fixed_decimal,
    E2BIG, EINVAL,
};

pub(crate) type MonetaryLocale = Monetary<'static>;

pub(crate) static POSIX_MONETARY: MonetaryLocale = MonetaryLocale {
    international: c"", currency: c"", radix: c"", thousands: c"", grouping: c"",
    positive: c"", negative: c"", settings: [u8::MAX; 14],
};

// Currency and decimal data from CLDR 48.
pub(crate) static RUSSIAN_MONETARY: MonetaryLocale = MonetaryLocale {
    international: c"RUB ", currency: c"₽", radix: c",", thousands: c" ", grouping: c"\x03",
    positive: c"", negative: c"-", settings: [2, 2, 0, 1, 1, 0, 1, 1, 0, 1, 1, 0, 1, 1],
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Amount,
    Currency,
    Sign,
}

struct Affixes<'a> {
    prefix: [&'a [u8]; 5],
    suffix: [&'a [u8]; 5],
}

impl Affixes<'_> {
    fn width(parts: &[&[u8]]) -> usize {
        parts.iter().map(|part| part.len()).sum()
    }
}

struct Spec {
    fill: u8,
    parentheses: bool,
    grouped: bool,
    currency: bool,
    international: bool,
    left: bool,
    width: usize,
    integer: Option<usize>,
    fraction: usize,
}

fn number(input: &mut &[u8]) -> Result<Option<usize>, u32> {
    let mut value = None;
    while let Some((&byte, rest)) = input.split_first() {
        if !byte.is_ascii_digit() {
            break;
        }
        let previous: usize = value.unwrap_or(0);
        value = Some(
            previous
                .checked_mul(10)
                .and_then(|n| n.checked_add(usize::from(byte - b'0')))
                .ok_or(E2BIG)?,
        );
        *input = rest;
    }
    Ok(value)
}

impl Spec {
    fn parse(input: &mut &[u8], locale: &MonetaryLocale) -> Result<Self, u32> {
        let mut fill = b' ';
        let mut parentheses = false;
        let mut plus = false;
        let mut grouped = true;
        let mut currency = true;
        let mut left = false;
        while let Some((&byte, rest)) = input.split_first() {
            match byte {
                b'=' => {
                    let (&byte, rest) = rest.split_first().ok_or(EINVAL)?;
                    fill = byte;
                    *input = rest;
                    continue;
                }
                b'+' if !parentheses && !plus => plus = true,
                b'(' if !plus && !parentheses => parentheses = true,
                b'+' | b'(' => return Err(EINVAL),
                b'-' => left = true,
                b'^' => grouped = false,
                b'!' => currency = false,
                _ => break,
            }
            *input = rest;
        }
        let width = number(input)?.unwrap_or(0);
        let integer = if let Some(rest) = input.strip_prefix(b"#") {
            *input = rest;
            Some(number(input)?.ok_or(EINVAL)?)
        } else {
            None
        };
        let fraction_override = if let Some(rest) = input.strip_prefix(b".") {
            *input = rest;
            Some(number(input)?.ok_or(EINVAL)?)
        } else {
            None
        };
        let (&kind, rest) = input.split_first().ok_or(EINVAL)?;
        if !matches!(kind, b'n' | b'i') {
            return Err(EINVAL);
        }
        *input = rest;
        let fraction = fraction_override.unwrap_or_else(|| {
            match locale.settings[usize::from(kind == b'n')] {
                u8::MAX => 2,
                digits => usize::from(digits),
            }
        });
        Ok(Self {
            fill,
            parentheses,
            grouped,
            currency,
            international: kind == b'i',
            left,
            width,
            integer,
            fraction,
        })
    }

    fn affixes(&self, locale: &MonetaryLocale, negative: bool) -> Affixes<'static> {
        use Part::{Amount, Currency, Sign};

        let base = 2 + 6 * usize::from(self.international) + 3 * usize::from(negative);
        let [precedes, spacing, position] = locale.settings[base..base + 3].try_into().unwrap();
        let position = if matches!(position, 0 | u8::MAX) { 1 } else { position };
        let parentheses = self.parentheses && negative;
        let sign: &[u8] = if parentheses {
            b""
        } else if negative && !self.parentheses {
            if locale.negative.is_empty() { b"-" } else { locale.negative.to_bytes() }
        } else if self.parentheses {
            b""
        } else {
            locale.positive.to_bytes()
        };
        let (currency, space): (&[u8], &[u8]) = if !self.currency {
            (b"", b" ")
        } else if self.international {
            match locale.international.to_bytes().split_at_checked(3) {
                Some((code, separator)) => (code, separator),
                None => (b"", b" "),
            }
        } else {
            (locale.currency.to_bytes(), b" ")
        };
        let before = precedes == 1;
        let parts = match (before, position) {
            (true, 2) => [Currency, Amount, Sign],
            (true, 4) => [Currency, Sign, Amount],
            (true, _) => [Sign, Currency, Amount],
            (false, 2 | 4) => [Amount, Currency, Sign],
            (false, 3) => [Amount, Sign, Currency],
            (false, _) => [Sign, Amount, Currency],
        };
        let adjacent = parts.windows(2).any(|pair| matches!(pair, [Sign, Currency] | [Currency, Sign]))
            && !sign.is_empty() && !currency.is_empty();

        let mut affixes = Affixes { prefix: [b""; 5], suffix: [b""; 5] };
        let mut side = &mut affixes.prefix;
        let mut used = usize::from(parentheses);
        if parentheses {
            side[0] = b"(";
        }
        let mut previous = None;
        for part in parts {
            let bytes = match part {
                Amount => b"".as_slice(),
                Currency if !currency.is_empty() => currency,
                Sign if !sign.is_empty() => sign,
                _ => continue,
            };
            // Spacing follows the displayed order after omitted symbols are removed.
            if let Some(last) = previous {
                let separator = match (spacing, last, part) {
                    (1, Amount, Currency) | (1, Currency, Amount) => space,
                    (1, Amount, Sign) | (1, Sign, Amount) if adjacent => space,
                    (2, Currency, Sign) | (2, Sign, Currency) => b" ",
                    (2, Amount, Sign) | (2, Sign, Amount) if !adjacent => b" ",
                    _ => b"",
                };
                if !separator.is_empty() {
                    side[used] = separator;
                    used += 1;
                }
            }
            if part == Amount {
                side = &mut affixes.suffix;
                used = 0;
            } else {
                side[used] = bytes;
                used += 1;
            }
            previous = Some(part);
        }
        if parentheses {
            side[used] = b")";
        }
        affixes
    }

    fn amount(self, value: f64, locale: &MonetaryLocale, output: &mut impl Output<Error = u32>) -> Result<(), u32> {
        let negative = value.is_sign_negative();
        let affixes = self.affixes(locale, negative);
        let prefix = Affixes::width(&affixes.prefix);
        let suffix = Affixes::width(&affixes.suffix);
        let (prefix_padding, suffix_padding) = if self.integer.is_some() {
            let opposite = self.affixes(locale, !negative);
            (Affixes::width(&opposite.prefix).saturating_sub(prefix),
                Affixes::width(&opposite.suffix).saturating_sub(suffix))
        } else {
            (0, 0)
        };
        let field = Field { width: self.width, left: self.left, ..Field::default() };
        let thousands = locale.thousands.to_bytes();
        let grouping = if self.grouped && value.is_finite() && !thousands.is_empty() {
            locale.grouping.to_bytes()
        } else {
            b""
        };
        let radix = if locale.radix.is_empty() { b".".as_slice() } else { locale.radix.to_bytes() };

        let mut render = |digits: &[u8], zeros: usize| {
            let point = digits.iter().position(|&byte| byte == b'.');
            let places = point.unwrap_or(digits.len());
            let precision = self.integer.unwrap_or(0);
            let groups = DigitGroups::new(places, grouping, STOP_GROUPING);
            let separators = groups.separators();
            let missing_separators = DigitGroups::new(precision, grouping, STOP_GROUPING)
                .separators().saturating_sub(separators);
            let fill = precision.saturating_sub(places).checked_add(missing_separators).ok_or(E2BIG)?;
            let length = [
                places, separators.checked_mul(thousands.len()).ok_or(E2BIG)?, fill,
                point.map_or(0, |point| radix.len() + digits.len() - point - 1),
                zeros, prefix, suffix, prefix_padding, suffix_padding,
            ].into_iter().try_fold(0usize, |total, length| total.checked_add(length).ok_or(E2BIG))?;
            field.render(b"", length, false, output, |output| {
                output.repeat(b' ', prefix_padding)?;
                for part in affixes.prefix {
                    output.bytes(part)?;
                }
                output.repeat(self.fill, fill)?;
                let mut cursor = 0;
                for (index, width) in groups.widths().enumerate() {
                    if index != 0 {
                        output.bytes(thousands)?;
                    }
                    output.bytes(&digits[cursor..cursor + width])?;
                    cursor += width;
                }
                if let Some(point) = point {
                    output.bytes(radix)?;
                    output.bytes(&digits[point + 1..])?;
                }
                output.repeat(b'0', zeros)?;
                for part in affixes.suffix {
                    output.bytes(part)?;
                }
                output.repeat(b' ', suffix_padding)
            })
        };
        if value.is_nan() {
            render(b"nan", 0)
        } else if value.is_infinite() {
            render(b"inf", 0)
        } else {
            with_fixed_decimal(value.abs(), self.fraction, render)
        }
    }
}

pub(crate) fn format(
    mut format: &[u8],
    locale: &MonetaryLocale,
    mut argument: impl FnMut() -> f64,
    output: &mut impl Output<Error = u32>,
) -> Result<(), u32> {
    while !format.is_empty() {
        let literal = format
            .iter()
            .position(|&byte| byte == b'%')
            .unwrap_or(format.len());
        output.bytes(&format[..literal])?;
        format = &format[literal..];
        if let Some(rest) = format.strip_prefix(b"%") {
            if let Some(rest) = rest.strip_prefix(b"%") {
                output.bytes(b"%")?;
                format = rest;
            } else {
                format = rest;
                Spec::parse(&mut format, locale)?.amount(argument(), locale, output)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::ffi::CStr;

    #[test]
    fn aligns_rounded_amounts_before_padding_and_preserves_the_literal_percent() {
        let inputs = [9.5, -9.5];
        let mut next = inputs.into_iter();
        let mut bytes = [0; 20];
        let mut written = 0;
        format(
            b"%=x#3.0n%%%(#3.0i",
            &POSIX_MONETARY,
            || next.next().unwrap(),
            &mut |part: &[u8]| {
                let end = written + part.len();
                bytes
                    .get_mut(written..end)
                    .ok_or(E2BIG)?
                    .copy_from_slice(part);
                written = end;
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(&bytes[..written], b" x10%( 10)");
        assert!(next.next().is_none());
    }

    #[test]
    fn monetary_layout_uses_distinct_national_and_international_rules() {
        let money = MonetaryLocale {
            international: c"USD_", currency: c"T$", radix: c":", thousands: c".",
            grouping: CStr::from_bytes_with_nul(b"\x03\xff\0").unwrap(),
            positive: c"+", negative: c"~", settings: [3, 2, 1, 1, 1, 1, 2, 4, 0, 1, 3, 0, 2, 3],
        };
        let mut values = [12345678.5, -1234.5, 1234.5, -1234.5].into_iter();
        let mut output = [0; 96];
        let mut used = 0;
        format(b"%n|%n|%i|%i", &money, || values.next().unwrap(), &mut |part: &[u8]| {
            let end = used + part.len();
            output[used..end].copy_from_slice(part);
            used = end;
            Ok(())
        }).unwrap();
        assert_eq!(&output[..used], b"+T$ 12345.678:50|T$ ~1.234:50|1.234:500_+USD|1.234:500~ USD");
    }
}
