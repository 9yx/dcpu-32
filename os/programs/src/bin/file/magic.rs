//! POSIX position-sensitive tests, using a reader supplied by the caller.
use alloc::{format, vec, vec::Vec};

pub(super) struct Rule {
    continuation: bool,
    offset: i64,
    test: Test,
    message: Vec<u8>,
}

enum Test {
    String(Vec<u8>),
    Number {
        width: usize,
        signed: bool,
        mask: u64,
        operator: u8,
        expected: i64,
    },
}

type Read<'a> = dyn FnMut(i64, &mut [u8]) -> Result<usize, u32> + 'a;

pub(super) enum Error {
    Read,
    Format,
}

impl Rule {
    pub fn parse(line: &[u8]) -> Result<Option<Self>, &'static [u8]> {
        let line = line.trim_ascii_start();
        if line.is_empty() || line.starts_with(b"#") {
            return Ok(None);
        }
        let (offset, line) = field(line);
        let (kind, line) = field(line);
        let (value, message) = field(line);
        let (continuation, offset) = match offset.strip_prefix(b">") {
            Some(offset) => (true, offset),
            None => (false, offset),
        };
        let offset = unsigned(offset).and_then(|offset| i64::try_from(offset).ok())
            .ok_or(b"invalid offset".as_slice())?;
        if value.is_empty() || message.is_empty() {
            return Err(b"missing value or message");
        }

        let test = if matches!(kind, b"s" | b"string") {
            let mut input = value;
            let mut bytes = Vec::new();
            while let Some((&byte, rest)) = input.split_first() {
                input = rest;
                if byte == b'\\' {
                    if let Some(rest) = input.strip_prefix(b" ") {
                        input = rest;
                        bytes.push(b' ');
                    } else {
                        bytes.push(super::c_escape::byte(&mut input)?);
                    }
                } else {
                    bytes.push(byte);
                }
            }
            Test::String(bytes)
        } else {
            number_test(kind, value).ok_or(b"invalid numeric test".as_slice())?
        };
        Ok(Some(Self { continuation, offset, test, message: message.to_vec() }))
    }

    fn apply(&self, read: &mut Read<'_>) -> Result<Option<Vec<u8>>, u32> {
        match &self.test {
            Test::String(expected) => {
                let mut data = vec![0; expected.len()];
                if read(self.offset, &mut data)? == expected.len() && data == *expected {
                    Ok(Some(data))
                } else {
                    Ok(None)
                }
            }
            &Test::Number { width, signed, mask, operator, expected } => {
                let mut bytes = [0; 8];
                if read(self.offset, &mut bytes[..width])? != width {
                    return Ok(None);
                }
                let bits = u64::from_le_bytes(bytes) & mask;
                let actual = numeric_value(bits, width, signed);
                let matches = match operator {
                    b'=' => actual == expected,
                    b'<' => actual < expected,
                    b'>' => actual > expected,
                    b'&' => bits & expected as u64 == expected as u64 & width_mask(width),
                    b'^' => bits & expected as u64 != expected as u64 & width_mask(width),
                    b'x' => true,
                    _ => unreachable!(),
                };
                Ok(matches.then(|| format!("{actual}").into_bytes()))
            }
        }
    }

    fn render(&self, data: &[u8], output: &mut Vec<u8>) -> Result<(), Error> {
        if dcpu32_programs::printf::format(&self.message, &[data], &mut |bytes| {
            output.extend_from_slice(bytes);
            Ok(())
        }, &mut |_| {}).ok() == Some(true) {
            Ok(())
        } else {
            Err(Error::Format)
        }
    }
}

pub(super) fn classify(rules: &[Rule], read: &mut Read<'_>) -> Result<Option<Vec<u8>>, Error> {
    let mut result = None::<Vec<u8>>;
    for rule in rules {
        match (rule.continuation, result.as_mut()) {
            (false, Some(_)) => break,
            (true, None) => continue,
            (true, Some(output)) => {
                if let Some(data) = rule.apply(read).map_err(|_| Error::Read)? {
                    output.push(b' ');
                    rule.render(&data, output)?;
                }
            }
            (false, None) => {
                if let Some(data) = rule.apply(read).map_err(|_| Error::Read)? {
                    let mut output = Vec::new();
                    rule.render(&data, &mut output)?;
                    result = Some(output);
                }
            }
        }
    }
    Ok(result)
}

fn field(input: &[u8]) -> (&[u8], &[u8]) {
    let input = input.trim_ascii_start();
    let mut escaped = false;
    for (index, &byte) in input.iter().enumerate() {
        if byte.is_ascii_whitespace() && !escaped {
            return (&input[..index], input[index..].trim_ascii_start());
        }
        escaped = byte == b'\\' && !escaped;
    }
    (input, &[])
}

fn number_test(kind: &[u8], value: &[u8]) -> Option<Test> {
    let mut parts = kind.splitn(2, |&byte| byte == b'&');
    let kind = parts.next()?;
    let (signed, width) = match kind {
        b"byte" => (true, 1),
        b"short" => (true, 2),
        b"long" => (true, 4),
        [kind @ (b'd' | b'u'), size @ ..] => (*kind == b'd', match size {
            b"C" | b"1" => 1,
            b"S" | b"2" => 2,
            b"" | b"I" | b"L" | b"4" => 4,
            _ => return None,
        }),
        _ => return None,
    };
    let mask = match parts.next() {
        Some(mask) => unsigned(mask)?,
        None => width_mask(width),
    } & width_mask(width);
    let (operator, value) = match value {
        [op @ (b'=' | b'<' | b'>' | b'&' | b'^'), value @ ..] => (*op, value),
        b"x" => (b'x', b"0".as_slice()),
        _ => (b'=', value),
    };
    let expected = if let Some(rest) = value.strip_prefix(b"-") {
        -i64::try_from(unsigned(rest)?).ok()?
    } else {
        let bits = unsigned(value.strip_prefix(b"+").unwrap_or(value))?;
        if signed && value.starts_with(b"0") && bits <= width_mask(width) && !matches!(operator, b'&' | b'^') {
            numeric_value(bits, width, true)
        } else {
            i64::try_from(bits).ok()?
        }
    };
    Some(Test::Number { width, signed, mask, operator, expected })
}

fn width_mask(width: usize) -> u64 {
    (1 << (width * 8)) - 1
}

fn numeric_value(bits: u64, width: usize, signed: bool) -> i64 {
    let shift = 64 - width * 8;
    if signed { ((bits << shift) as i64) >> shift } else { bits as i64 }
}

fn unsigned(input: &[u8]) -> Option<u64> {
    let (digits, radix) = match input {
        [b'0', b'x' | b'X', digits @ ..] => (digits, 16),
        [b'0', ..] => (input, 8),
        _ => (input, 10),
    };
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    u64::from_str_radix(core::str::from_utf8(digits).ok()?, radix).ok()
}
