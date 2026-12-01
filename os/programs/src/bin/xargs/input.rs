//! Buffered byte input and the POSIX xargs quoting rules.
use alloc::vec::Vec;
use dcpu32_user::read;

pub(super) enum Token {
    Argument,
    Line,
    End,
}

pub(super) struct Input {
    buffer: [u8; 4096],
    from: usize,
    end: usize,
    line_pending: bool,
    line_has_argument: bool,
    trailing_blank: bool,
}

impl Input {
    pub(super) const fn new() -> Self {
        Self { buffer: [0; 4096], from: 0, end: 0,
               line_pending: false, line_has_argument: false, trailing_blank: false }
    }

    fn byte(&mut self) -> Result<Option<u8>, &'static [u8]> {
        if self.from == self.end {
            self.end = read(0, &mut self.buffer).map_err(|_| b"cannot read stdin".as_slice())?;
            self.from = 0;
        }
        let Some(&byte) = self.buffer[..self.end].get(self.from) else { return Ok(None) };
        self.from += 1;
        Ok(Some(byte))
    }

    pub(super) fn token(
        &mut self, output: &mut Vec<u8>, limit: usize, nul: bool, insert: bool,
    ) -> Result<Token, &'static [u8]> {
        if core::mem::take(&mut self.line_pending) {
            return Ok(Token::Line);
        }
        output.clear();
        if nul {
            while let Some(byte) = self.byte()? {
                if byte == 0 {
                    self.line_pending = true;
                    return Ok(Token::Argument);
                }
                append(output, byte, limit)?;
            }
            return Ok(if output.is_empty() { Token::End } else { Token::Argument });
        }

        let mut quote = None;
        let mut started = false;
        while let Some(byte) = self.byte()? {
            if byte == 0 {
                return Err(b"NUL byte in text input");
            }
            if let Some(delimiter) = quote {
                if byte == delimiter {
                    quote = None;
                } else if byte == b'\n' {
                    return Err(b"unmatched quote");
                } else {
                    append(output, byte, limit)?;
                }
                continue;
            }
            match byte {
                b' ' | b'\t' if !insert || !started => {
                    self.trailing_blank = true;
                    if started {
                        return Ok(Token::Argument);
                    }
                    continue;
                }
                b'\n' => {
                    let line = self.line_has_argument && !self.trailing_blank;
                    self.line_has_argument = false;
                    self.trailing_blank = false;
                    if started {
                        self.line_pending = !insert && line;
                        return Ok(Token::Argument);
                    }
                    if !insert && line {
                        return Ok(Token::Line);
                    }
                    continue;
                }
                b'\'' | b'"' => quote = Some(byte),
                b'\\' => {
                    let escaped = self.byte()?.ok_or(b"trailing backslash".as_slice())?;
                    if escaped == 0 {
                        return Err(b"NUL byte in text input");
                    }
                    append(output, escaped, limit)?;
                }
                _ => append(output, byte, limit)?,
            }
            started = true;
            self.line_has_argument = true;
            self.trailing_blank = false;
        }
        if quote.is_some() {
            return Err(b"unmatched quote");
        }
        Ok(if started { Token::Argument } else { Token::End })
    }
}

fn append(output: &mut Vec<u8>, byte: u8, limit: usize) -> Result<(), &'static [u8]> {
    if output.len() == limit {
        return Err(b"an input argument is too large");
    }
    output.try_reserve(1).map_err(|_| b"out of memory".as_slice())?;
    output.push(byte);
    Ok(())
}
