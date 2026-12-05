//! Locale-aware monetary formatting.
use core::ffi::CStr;
use crate::{
    format::{group_count, write_digit_groups, Field, NumericLocale, Output, POSIX_NUMERIC, RUSSIAN_NUMERIC},
    printf::with_fixed_decimal,
    E2BIG, EINVAL,
};

pub(crate) struct MonetaryLocale {
    pub numeric: &'static NumericLocale,
    pub currency: &'static CStr,
    pub international: &'static CStr,
    pub negative_sign: &'static CStr,
    pub fraction: u8,
}

pub(crate) static POSIX_MONETARY: MonetaryLocale = MonetaryLocale {
    numeric: &POSIX_NUMERIC,
    currency: c"",
    international: c"",
    negative_sign: c"",
    fraction: 2,
};

// Currency and decimal data from CLDR 48. Currency follows the amount.
pub(crate) static RUSSIAN_MONETARY: MonetaryLocale = MonetaryLocale {
    numeric: &RUSSIAN_NUMERIC,
    currency: c"₽",
    international: c"RUB ",
    negative_sign: c"-",
    fraction: 2,
};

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
                b'+' if !parentheses && !locale.currency.is_empty() => plus = true,
                b'(' if !plus => parentheses = true,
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
        let fraction = if let Some(rest) = input.strip_prefix(b".") {
            *input = rest;
            number(input)?.ok_or(EINVAL)?
        } else {
            usize::from(locale.fraction)
        };
        let (&kind, rest) = input.split_first().ok_or(EINVAL)?;
        if !matches!(kind, b'n' | b'i') {
            return Err(EINVAL);
        }
        *input = rest;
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

    fn amount(self, value: f64, locale: &MonetaryLocale, output: &mut impl Output<Error = u32>) -> Result<(), u32> {
        let negative_sign = if locale.negative_sign.is_empty() { b"-" } else { locale.negative_sign.to_bytes() };
        let (prefix, suffix): (&[u8], &[u8]) = match (value.is_sign_negative(), self.parentheses) {
            (true, true) => (b"(", b")"),
            (true, false) => (negative_sign, b""),
            (false, true) if self.integer.is_some() => (b" ", b" "),
            (false, false) if self.integer.is_some() => (b" ", b""),
            _ => (b"", b""),
        };
        let (currency, separator) = if !self.currency {
            (b"".as_slice(), b"".as_slice())
        } else if self.international {
            match locale.international.to_bytes().split_last() {
                Some((fourth, code)) => (code, core::slice::from_ref(fourth)),
                None => (b"".as_slice(), b"".as_slice()),
            }
        } else {
            let symbol = locale.currency.to_bytes();
            (symbol, if symbol.is_empty() { b"".as_slice() } else { b" ".as_slice() })
        };
        let field = Field { width: self.width, left: self.left, ..Field::default() };
        let interval = locale.numeric.grouping.to_bytes().first().copied()
            .filter(|_| self.grouped && value.is_finite()).map(usize::from);
        let thousands = locale.numeric.thousands.to_bytes();
        let radix = locale.numeric.radix.to_bytes();
        let mut render = |digits: &[u8], zeros: usize| {
            let point = digits.iter().position(|&byte| byte == b'.');
            let places = point.unwrap_or(digits.len());
            let precision = self.integer.unwrap_or(0);
            let separators = interval.map_or(0, |every| group_count(places, every));
            let missing_separators = interval.map_or(0, |every| group_count(precision, every))
                .saturating_sub(separators);
            let fill = precision.saturating_sub(places).checked_add(missing_separators).ok_or(E2BIG)?;
            let length = [
                places, separators.checked_mul(thousands.len()).ok_or(E2BIG)?, fill,
                point.map_or(0, |point| radix.len() + digits.len() - point - 1),
                zeros, separator.len(), currency.len(), suffix.len(),
            ].into_iter().try_fold(0usize, |total, length| total.checked_add(length).ok_or(E2BIG))?;
            field.render(prefix, length, false, output, |output| {
                output.repeat(self.fill, fill)?;
                let integer = &digits[..places];
                if let Some(every) = interval {
                    write_digit_groups::<u32>(integer, every, |group, more| {
                        output.bytes(group)?;
                        if more { output.bytes(thousands)?; }
                        Ok(())
                    })?;
                } else {
                    output.bytes(integer)?;
                }
                if let Some(point) = point {
                    output.bytes(radix)?;
                    output.bytes(&digits[point + 1..])?;
                }
                output.repeat(b'0', zeros)?;
                output.bytes(separator)?;
                output.bytes(currency)?;
                output.bytes(suffix)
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
}
