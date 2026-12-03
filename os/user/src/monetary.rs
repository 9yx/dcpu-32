//! Monetary formatting for the guest C/POSIX locale.
use crate::{
    format::{Field, Output},
    printf::with_fixed_decimal,
    E2BIG, EINVAL,
};

struct Spec {
    fill: u8,
    parentheses: bool,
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
    fn parse(input: &mut &[u8]) -> Result<Self, u32> {
        let mut fill = b' ';
        let mut parentheses = false;
        let mut left = false;
        while let Some((&byte, rest)) = input.split_first() {
            match byte {
                b'=' => {
                    let (&byte, rest) = rest.split_first().ok_or(EINVAL)?;
                    fill = byte;
                    *input = rest;
                    continue;
                }
                b'+' => return Err(EINVAL), // C locale has two empty sign strings.
                b'(' => parentheses = true,
                b'-' => left = true,
                b'^' | b'!' => (), // No grouping or currency symbol in this locale.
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
            2
        };
        let (&kind, rest) = input.split_first().ok_or(EINVAL)?;
        if !matches!(kind, b'n' | b'i') {
            return Err(EINVAL);
        }
        *input = rest;
        Ok(Self {
            fill,
            parentheses,
            left,
            width,
            integer,
            fraction,
        })
    }

    fn amount(self, value: f64, output: &mut impl Output<Error = u32>) -> Result<(), u32> {
        let (prefix, suffix): (&[u8], &[u8]) = match (value.is_sign_negative(), self.parentheses) {
            (true, true) => (b"(", b")"),
            (true, false) => (b"-", b""),
            (false, true) if self.integer.is_some() => (b" ", b" "),
            (false, false) if self.integer.is_some() => (b" ", b""),
            _ => (b"", b""),
        };
        let field = Field {
            width: self.width,
            left: self.left,
            ..Field::default()
        };
        let mut render = |digits: &[u8], zeros: usize| {
            let places = digits
                .iter()
                .position(|&byte| byte == b'.')
                .unwrap_or(digits.len());
            let fill = self.integer.unwrap_or(0).saturating_sub(places);
            let length = digits
                .len()
                .checked_add(zeros)
                .and_then(|n| n.checked_add(fill))
                .and_then(|n| n.checked_add(suffix.len()))
                .ok_or(E2BIG)?;
            field.render(prefix, length, false, output, |output| {
                output.repeat(self.fill, fill)?;
                output.bytes(digits)?;
                output.repeat(b'0', zeros)?;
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
                Spec::parse(&mut format)?.amount(argument(), output)?;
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
