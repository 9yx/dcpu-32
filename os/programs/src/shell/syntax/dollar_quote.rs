//! Decode POSIX dollar-single-quotes in the byte-oriented C locale.
use super::{Error, Output, Lexer};

impl Lexer<'_, '_, '_> {
    // The dollar has already been consumed. With no destination, scan only.
    pub(super) fn dollar_quote(&mut self, mut output: Option<&mut Output<'_>>) -> Result<(), Error> {
        self.skip_line_continuations();
        self.at += 1;
        while let Some(byte) = self.peek() {
            self.at += 1;
            let byte = match byte {
                b'\'' => return Ok(()),
                0 => return Err(Error::Syntax),
                b'\\' => self.dollar_escape(),
                byte => byte,
            };
            // Neither shell variables nor argv can carry a NUL. Keep looking
            // for the closing quote, even after discarding the remaining bytes.
            if byte == 0 {
                output = None;
            }
            if let Some(data) = output.as_mut() {
                Self::push(data, &mut self.used, byte)?;
            }
        }
        Err(Error::Incomplete)
    }

    fn dollar_escape(&mut self) -> u8 {
        let Some(code) = self.peek() else { return b'\\' };
        let byte = match code {
            b'\'' | b'"' | b'\\' => code,
            b'a' => 7,
            b'b' => 8,
            b'e' => 27,
            b'f' => 12,
            b'n' => b'\n',
            b'r' => b'\r',
            b't' => b'\t',
            b'v' => 11,
            b'0'..=b'7' => return self.dollar_digits(8, 3),
            b'x' if self.line.get(self.at + 1).is_some_and(u8::is_ascii_hexdigit) => {
                self.at += 1;
                return self.dollar_digits(16, 2);
            }
            b'c' => {
                let tail = &self.line[self.at + 1..];
                let (value, consumed) = match tail {
                    [b'\\', b'\\', ..] => (28, 2),
                    [b'?', ..] => (127, 1),
                    [byte, ..] if matches!(byte.to_ascii_uppercase(), b'@'..=b'_')
                        && *byte != b'\\' => (byte.to_ascii_uppercase() & 31, 1),
                    _ => return b'\\',
                };
                self.at += consumed;
                value
            }
            _ => return b'\\',
        };
        self.at += 1;
        byte
    }

    fn dollar_digits(&mut self, base: u32, limit: usize) -> u8 {
        let mut value = 0u8;
        for _ in 0..limit {
            let Some(digit) = self.peek().and_then(|byte| char::from(byte).to_digit(base)) else {
                break;
            };
            self.at += 1;
            value = value.wrapping_mul(base as u8).wrapping_add(digit as u8);
        }
        value
    }
}
