//! POSIX printf utility formatting over byte strings in the C locale.

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Format,
    Output,
}

type Output<'a> = dyn FnMut(&[u8]) -> Result<(), Error> + 'a;

/// Writes the format and reports each invalid numeric operand before continuing.
/// `Ok(false)` means that at least one numeric operand was invalid.
pub fn format(
    format: &[u8], arguments: &[&[u8]], output: &mut Output<'_>,
    invalid: &mut dyn FnMut(&[u8]),
) -> Result<bool, Error> {
    let mut base = 0;
    let mut valid = true;
    loop {
        let mut rest = format;
        let mut consumed = 0;
        let mut numbered = None;
        while !rest.is_empty() {
            match rest[0] {
                b'\\' => output(&[escape(&mut rest, false).unwrap()])?,
                b'%' if rest.starts_with(b"%%") => {
                    output(b"%")?;
                    rest = &rest[2..];
                }
                b'%' => {
                    rest = &rest[1..];
                    let spec = Spec::parse(&mut rest)?;
                    let positional = spec.position.is_some();
                    if numbered.is_some_and(|previous| previous != positional) {
                        return Err(Error::Format);
                    }
                    numbered = Some(positional);
                    let index = spec.position.map_or(consumed, |position| position - 1);
                    consumed = consumed.max(index + 1);
                    let arg = arguments.get(base + index).copied().unwrap_or_default();
                    match spec.kind {
                        b'b' => {
                            if escaped_field(spec, arg, output)? {
                                return Ok(valid);
                            }
                        }
                        b'c' => text_field(spec, &arg[..arg.len().min(1)], output)?,
                        b's' => {
                            let count = arg.len().min(spec.precision.unwrap_or(arg.len()));
                            text_field(spec, &arg[..count], output)?;
                        }
                        _ => {
                            let number = Integer::parse(arg, matches!(spec.kind, b'd' | b'i'));
                            if !number.valid {
                                invalid(arg);
                                valid = false;
                            }
                            number_field(spec, number, output)?;
                        }
                    }
                }
                _ => {
                    let end = rest.iter().position(|&byte| matches!(byte, b'%' | b'\\'))
                        .unwrap_or(rest.len());
                    output(&rest[..end])?;
                    rest = &rest[end..];
                }
            }
        }
        base += consumed;
        if consumed == 0 || base >= arguments.len() {
            return Ok(valid);
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Spec {
    kind: u8,
    position: Option<usize>,
    width: usize,
    precision: Option<usize>,
    left: bool,
    plus: bool,
    space: bool,
    alternate: bool,
    zero: bool,
}

impl Spec {
    fn parse(input: &mut &[u8]) -> Result<Self, Error> {
        let mut spec = Self::default();
        let digits = input.iter().take_while(|byte| byte.is_ascii_digit()).count();
        if digits != 0 && input.get(digits) == Some(&b'$') {
            let index = decimal(&input[..digits])?;
            if index == 0 {
                return Err(Error::Format);
            }
            spec.position = Some(index);
            *input = &input[digits + 1..];
        }
        while let [flag, rest @ ..] = *input {
            match flag {
                b'-' => spec.left = true,
                b'+' => spec.plus = true,
                b' ' => spec.space = true,
                b'#' => spec.alternate = true,
                b'0' => spec.zero = true,
                _ => break,
            }
            *input = rest;
        }
        spec.width = take_decimal(input)?;
        if let Some(rest) = input.strip_prefix(b".") {
            *input = rest;
            spec.precision = Some(take_decimal(input)?);
        }
        let Some((&kind, rest)) = input.split_first() else { return Err(Error::Format) };
        if !matches!(kind, b'b' | b'c' | b's' | b'd' | b'i' | b'o' | b'u' | b'x' | b'X') {
            return Err(Error::Format);
        }
        *input = rest;
        spec.kind = kind;
        Ok(spec)
    }
}

fn take_decimal(input: &mut &[u8]) -> Result<usize, Error> {
    let count = input.iter().take_while(|byte| byte.is_ascii_digit()).count();
    let (digits, rest) = input.split_at(count);
    *input = rest;
    decimal(digits)
}

fn decimal(input: &[u8]) -> Result<usize, Error> {
    // The usual signed int range bounds field sizes and argument positions.
    let mut value = 0i32;
    for &byte in input {
        value = value.checked_mul(10).and_then(|n| n.checked_add(i32::from(byte - b'0')))
            .ok_or(Error::Format)?;
    }
    Ok(value as usize)
}

struct Integer {
    value: u64,
    negative: bool,
    valid: bool,
}

impl Integer {
    fn parse(input: &[u8], signed: bool) -> Self {
        if input.is_empty() {
            return Self { value: 0, negative: false, valid: true };
        }
        let white = input.iter().take_while(|&&byte| matches!(byte, b' ' | b'\t'..=b'\r')).count();
        let mut text = &input[white..];
        if let [b'\'' | b'"', rest @ ..] = text {
            return Self {
                value: rest.first().copied().unwrap_or_default() as u64,
                negative: false,
                valid: !rest.is_empty(),
            };
        }
        let negative = text.starts_with(b"-");
        if text.starts_with(b"+") || negative {
            text = &text[1..];
        }
        let radix = if text.starts_with(b"0x") || text.starts_with(b"0X") {
            text = &text[2..];
            16
        } else if text.starts_with(b"0") {
            8
        } else {
            10
        };
        let limit = if signed { i64::MAX as u64 + u64::from(negative) } else { u64::MAX };
        let mut value = 0u64;
        let mut digits = 0;
        let mut overflow = false;
        for &byte in text {
            let Some(digit) = (byte as char).to_digit(radix as u32) else { break };
            digits += 1;
            match value.checked_mul(radix).and_then(|n| n.checked_add(u64::from(digit))) {
                Some(current) if current <= limit => value = current,
                _ => {
                    overflow = true;
                    value = limit;
                    break;
                }
            }
        }
        Self {
            value: if negative && !signed && !overflow { value.wrapping_neg() } else { value },
            negative: signed && negative && value != 0,
            valid: !overflow && digits != 0 && digits == text.len(),
        }
    }
}

fn number_field(spec: Spec, number: Integer, output: &mut Output<'_>) -> Result<(), Error> {
    let radix = match spec.kind { b'o' => 8, b'x' | b'X' => 16, _ => 10 };
    let letters = if spec.kind == b'X' { b"0123456789ABCDEF" } else { b"0123456789abcdef" };
    let mut buffer = [0; 22];
    let mut start = buffer.len();
    if number.value != 0 || spec.precision != Some(0) {
        let mut value = number.value;
        loop {
            start -= 1;
            buffer[start] = letters[(value % radix) as usize];
            value /= radix;
            if value == 0 { break; }
        }
    }
    let digits = &buffer[start..];
    let prefix: &[u8] = if matches!(spec.kind, b'd' | b'i') {
        if number.negative { b"-" } else if spec.plus { b"+" } else if spec.space { b" " } else { b"" }
    } else if spec.alternate && number.value != 0 {
        match spec.kind { b'x' => b"0x", b'X' => b"0X", _ => b"" }
    } else {
        b""
    };
    let mut zeros = spec.precision.unwrap_or(0).saturating_sub(digits.len());
    if spec.alternate && spec.kind == b'o' && digits.first() != Some(&b'0') {
        zeros = zeros.max(1);
    }
    let width = spec.width.saturating_sub(prefix.len() + zeros + digits.len());
    if !spec.left {
        if spec.zero && spec.precision.is_none() {
            zeros += width;
        } else {
            padding(b' ', width, output)?;
        }
    }
    output(prefix)?;
    padding(b'0', zeros, output)?;
    output(digits)?;
    if spec.left {
        padding(b' ', width, output)?;
    }
    Ok(())
}

fn text_field(spec: Spec, bytes: &[u8], output: &mut Output<'_>) -> Result<(), Error> {
    let width = spec.width.saturating_sub(bytes.len());
    if !spec.left {
        padding(b' ', width, output)?;
    }
    output(bytes)?;
    if spec.left {
        padding(b' ', width, output)?;
    }
    Ok(())
}

fn escaped_field(spec: Spec, text: &[u8], output: &mut Output<'_>) -> Result<bool, Error> {
    let mut rest = text;
    let max = spec.precision.unwrap_or(usize::MAX);
    let mut count = 0;
    let mut stop = false;
    while count < max && !rest.is_empty() {
        if escape(&mut rest, true).is_none() {
            stop = true;
            break;
        }
        count += 1;
    }
    let width = spec.width.saturating_sub(count);
    if !spec.left {
        padding(b' ', width, output)?;
    }
    rest = text;
    let mut buffer = [0; 128];
    while count != 0 {
        let length = count.min(buffer.len());
        for byte in &mut buffer[..length] {
            *byte = escape(&mut rest, true).unwrap();
        }
        output(&buffer[..length])?;
        count -= length;
    }
    if spec.left && !stop {
        padding(b' ', width, output)?;
    }
    Ok(stop)
}

/// Returns one decoded byte, or None at the %b cancellation escape.
fn escape(input: &mut &[u8], operand: bool) -> Option<u8> {
    let (&first, rest) = input.split_first().unwrap();
    *input = rest;
    if first != b'\\' {
        return Some(first);
    }
    let Some((&code, tail)) = rest.split_first() else { return Some(b'\\') };
    let byte = match code {
        b'\\' => b'\\',
        b'a' => 7,
        b'b' => 8,
        b'f' => 12,
        b'n' => b'\n',
        b'r' => b'\r',
        b't' => b'\t',
        b'v' => 11,
        b'c' if operand => {
            *input = tail;
            return None;
        }
        b'0'..=b'7' if !operand || code == b'0' => {
            let digits = if operand { tail } else { rest };
            let length = digits.iter().take(3).take_while(|&&b| matches!(b, b'0'..=b'7')).count();
            *input = &digits[length..];
            return Some(digits[..length].iter().fold(0u8, |n, &byte| n.wrapping_mul(8) + (byte - b'0')));
        }
        _ => return Some(b'\\'),
    };
    *input = tail;
    Some(byte)
}

fn padding(byte: u8, mut count: usize, output: &mut Output<'_>) -> Result<(), Error> {
    let buffer = [byte; 128];
    while count != 0 {
        let length = count.min(buffer.len());
        output(&buffer[..length])?;
        count -= length;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::vec::Vec;

    fn render(source: &[u8], args: &[&[u8]]) -> (Result<bool, Error>, Vec<u8>, Vec<Vec<u8>>) {
        let mut bytes = Vec::new();
        let mut errors = Vec::new();
        let status = format(source, args, &mut |part| {
            bytes.extend_from_slice(part);
            Ok(())
        }, &mut |arg| errors.push(arg.to_vec()));
        (status, bytes, errors)
    }

    #[test]
    fn numbered_and_sequential_reuse_default_missing_operands() {
        let (status, output, _) = render(b"%3$s:%1$03d:%%\\n", &[b"7", b"skip", b"three", b"2"]);
        assert_eq!(status, Ok(true));
        assert_eq!(output, b"three:007:%\n:002:%\n");
        let (status, output, _) = render(b"%s:%d:%c\\n", &[b"first", b"8", b"x", b"last"]);
        assert_eq!(status, Ok(true));
        assert_eq!(output, b"first:8:x\nlast:0:\n");
        assert_eq!(render(b"%1$s:%s", &[b"a", b"b"]).0, Err(Error::Format));
    }

    #[test]
    fn octal_escapes_binary_output_and_cancellation() {
        let (status, output, _) = render(br"\101\045\000[%8b]:ignored", &[br"a\0000\0377\cz", b"extra"]);
        assert_eq!(status, Ok(true));
        assert_eq!(output, b"A%\0[     a\0\xff");
        let (status, output, _) = render(br"[%-6.3b][%.1b]", &[br"a\nBC", br"d\ce"]);
        assert_eq!(status, Ok(true));
        assert_eq!(output, b"[a\nB   ][d]");
    }

    #[test]
    fn integer_flags_bases_and_partial_conversion() {
        let (status, output, errors) = render(
            b"%+06d|% .4i|%#06X|%#5.0o|%.0u|%u|%d|%d|%d|%-5.2s",
            &[b"-010", b"0x10", b"42", b"0", b"0", b"-1", b"12bad", b"9223372036854775808", b"'A", b"hello"],
        );
        assert_eq!(status, Ok(false));
        assert_eq!(output, b"-00008| 0016|0X002A|    0||18446744073709551615|12|9223372036854775807|65|he   ");
        assert_eq!(errors, [b"12bad".to_vec(), b"9223372036854775808".to_vec()]);
    }

    #[test]
    fn padding_stops_on_output_failure() {
        let result = format(b"%2147483647s", &[b"x"], &mut |_| Err(Error::Output), &mut |_| {});
        assert_eq!(result, Err(Error::Output));
    }
}
