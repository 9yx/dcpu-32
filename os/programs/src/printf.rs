//! POSIX printf utility formatting over byte strings.
use dcpu32_user::format::Field;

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
    format_with_character_value(format, arguments, byte_value, output, invalid)
}

/// Format with the caller's codeset for integer operands beginning with a quote.
pub fn format_with_character_value(
    format: &[u8], arguments: &[&[u8]], character_value: fn(&[u8]) -> Option<u32>,
    output: &mut Output<'_>, invalid: &mut dyn FnMut(&[u8]),
) -> Result<bool, Error> {
    let mut base = 0;
    let mut valid = true;
    loop {
        let mut rest = format;
        let mut consumed = 0;
        let mut numbered = None;
        while !rest.is_empty() {
            match rest[0] {
                b'\\' => output(&[next_format_byte(&mut rest).unwrap()])?,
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
                    if spec.write_with_character_value(arg, character_value, output, &mut |arg| {
                        invalid(arg);
                        valid = false;
                    })? {
                        return Ok(valid);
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
pub struct Spec {
    kind: u8,
    position: Option<usize>,
    field: Field,
}

impl Spec {
    fn parse(input: &mut &[u8]) -> Result<Self, Error> {
        let spec = Self::modifiers(input)?;
        let Some((&kind, rest)) = input.split_first() else { return Err(Error::Format) };
        *input = rest;
        spec.conversion(kind)
    }

    pub fn modifiers(input: &mut &[u8]) -> Result<Self, Error> {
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
                b'-' => spec.field.left = true,
                b'+' => spec.field.plus = true,
                b' ' => spec.field.space = true,
                b'#' => spec.field.alternate = true,
                b'0' => spec.field.zero = true,
                _ => break,
            }
            *input = rest;
        }
        spec.field.width = take_decimal(input)?;
        if let Some(rest) = input.strip_prefix(b".") {
            *input = rest;
            spec.field.precision = Some(take_decimal(input)?);
        }
        Ok(spec)
    }

    pub fn conversion(mut self, kind: u8) -> Result<Self, Error> {
        if !matches!(kind, b'b' | b'c' | b's' | b'd' | b'i' | b'o' | b'u' | b'x' | b'X') {
            return Err(Error::Format);
        }
        self.kind = kind;
        Ok(self)
    }

    /// Largest input prefix used by a string or character conversion.
    pub fn text_limit(self) -> Option<u64> {
        match self.kind {
            b'c' => Some(1),
            b's' => Some(self.field.precision.map_or(u64::MAX, |precision| precision as u64)),
            _ => None,
        }
    }

    /// Format a text field whose length is known without buffering its bytes.
    pub fn stream_text<E>(
        self, length: u64, output: &mut dyn FnMut(&[u8]) -> Result<(), E>,
        body: impl FnOnce() -> Result<(), E>,
    ) -> Result<(), E> {
        let width_length = usize::try_from(length).unwrap_or(usize::MAX);
        self.field.render(b"", width_length, false, output, |_| body())
    }

    /// Format a single argument. A true result denotes the %b stop escape.
    pub fn write(
        self, arg: &[u8], output: &mut Output<'_>, invalid: &mut dyn FnMut(&[u8]),
    ) -> Result<bool, Error> {
        self.write_with_character_value(arg, byte_value, output, invalid)
    }

    fn write_with_character_value(
        self, arg: &[u8], character_value: fn(&[u8]) -> Option<u32>,
        output: &mut Output<'_>, invalid: &mut dyn FnMut(&[u8]),
    ) -> Result<bool, Error> {
        match self.kind {
            b'b' => return escaped_field(self, arg, output),
            b'c' => text_field(self, &arg[..arg.len().min(1)], output)?,
            b's' => {
                let count = arg.len().min(self.field.precision.unwrap_or(arg.len()));
                text_field(self, &arg[..count], output)?;
            }
            _ => {
                let number = Integer::parse(arg, matches!(self.kind, b'd' | b'i'), character_value);
                if !number.valid { invalid(arg); }
                number_field(self, number, output)?;
            }
        }
        Ok(false)
    }
}

fn byte_value(input: &[u8]) -> Option<u32> {
    input.first().copied().map(u32::from)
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
    fn parse(input: &[u8], signed: bool, character_value: fn(&[u8]) -> Option<u32>) -> Self {
        if input.is_empty() {
            return Self { value: 0, negative: false, valid: true };
        }
        let white = input.iter().take_while(|&&byte| matches!(byte, b' ' | b'\t'..=b'\r')).count();
        let mut text = &input[white..];
        if let [b'\'' | b'"', rest @ ..] = text {
            let value = character_value(rest);
            return Self {
                value: u64::from(value.unwrap_or_default()),
                negative: false,
                valid: value.is_some(),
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
    spec.field.integer(spec.kind, number.value, number.negative, output)
}

fn text_field(spec: Spec, bytes: &[u8], output: &mut Output<'_>) -> Result<(), Error> {
    spec.field.text(bytes, output)
}

fn escaped_field(spec: Spec, text: &[u8], output: &mut Output<'_>) -> Result<bool, Error> {
    let mut rest = text;
    let max = spec.field.precision.unwrap_or(usize::MAX);
    let mut count = 0;
    let mut stop = false;
    while count < max && !rest.is_empty() {
        if next_operand_byte(&mut rest).is_none() {
            stop = true;
            break;
        }
        count += 1;
    }
    let width = spec.field.width.saturating_sub(count);
    if !spec.field.left {
        padding(b' ', width, output)?;
    }
    rest = text;
    let mut buffer = [0; 128];
    while count != 0 {
        let length = count.min(buffer.len());
        for byte in &mut buffer[..length] {
            *byte = next_operand_byte(&mut rest).unwrap();
        }
        output(&buffer[..length])?;
        count -= length;
    }
    if spec.field.left && !stop {
        padding(b' ', width, output)?;
    }
    Ok(stop)
}

/// Consume a byte or escape from an echo or printf %b operand.
/// End of input and the cancellation escape both yield None.
pub fn next_operand_byte(input: &mut &[u8]) -> Option<u8> {
    if input.is_empty() { None } else { escape(input, true) }
}

/// Consume a literal byte or a backslash escape from a printf format.
pub fn next_format_byte(input: &mut &[u8]) -> Option<u8> {
    if input.is_empty() { None } else { escape(input, false) }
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
