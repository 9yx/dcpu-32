//! Lazy replacement words for the default and alternative parameter operators.
use super::{
    substring::{parameter_len, MAX_NESTING},
    Error, Fields, Lexer, WordMode,
};

impl Lexer<'_> {
    pub(super) fn default_parameter(
        &mut self, key: &[u8], data: &mut [u8], quoted_bits: Option<&mut [u8]>,
        fields: &mut Fields<'_>, quoted: bool, depth: u8,
    ) -> Result<bool, Error> {
        if depth == MAX_NESTING {
            return Err(Error::Limit);
        }
        let test_empty = self.peek() == Some(b':');
        self.at += usize::from(test_empty);
        let alternative = match self.peek() {
            Some(b'-') => false,
            Some(b'+') => true,
            _ if !self.line[self.at..].contains(&b'}') => return Err(Error::Incomplete),
            _ => return Err(Error::Unsupported),
        };
        self.at += 1;

        let mut buffer = [0; 10];
        let available = match key {
            b"@" | b"*" => self.expansion.values.len() != 0,
            _ => self.expansion.scalar(key, &mut buffer)
                .is_some_and(|value| !test_empty || !value.is_empty()),
        };

        let depth = depth + 1;
        if self.expansion.checking || available != alternative {
            self.skip_replacement(b'}', quoted, depth)?;
            if self.expansion.checking {
                self.push(data, b'1')?;
            } else if !alternative {
                return self.parameter_value(key, data, fields, quoted);
            }
            return Ok(false);
        }

        let mode = WordMode { depth, inherited_quote: quoted, replacement: true };
        let empty_at = self.append_word(data, quoted_bits, fields, mode)?;
        if self.peek() != Some(b'}') {
            return Err(Error::Incomplete);
        }
        self.at += 1;
        Ok(empty_at)
    }

    // Follow quoting and nested delimiters without expanding the operand.
    fn skip_replacement(&mut self, close: u8, inherited_quote: bool, depth: u8) -> Result<(), Error> {
        if depth > MAX_NESTING {
            return Err(Error::Limit);
        }
        let mut quote = 0;
        while let Some(byte) = self.peek() {
            self.at += 1;
            if quote == 0 && byte == close {
                return Ok(());
            }
            match byte {
                0 => return Err(Error::Syntax),
                b'\'' | b'"' if quote == byte => quote = 0,
                b'"' if quote == 0 => quote = byte,
                b'\'' if quote == 0 && !inherited_quote => quote = byte,
                b'\\' if quote != b'\'' => {
                    if self.peek().ok_or(Error::EscapedNewline)? == 0 {
                        return Err(Error::Syntax);
                    }
                    self.at += 1;
                }
                b'$' if quote != b'\'' => match self.peek() {
                    Some(b'{') => {
                        self.at += 1;
                        let tail = &self.line[self.at..];
                        let trim = matches!(tail.get(parameter_len(tail, true)), Some(b'#' | b'%'));
                        self.skip_replacement(b'}', !trim && (quote != 0 || inherited_quote), depth + 1)?;
                    }
                    Some(b'(') => {
                        self.at += 1;
                        self.skip_replacement(b')', false, depth + 1)?;
                    }
                    _ => (),
                },
                b'(' if close == b')' && quote == 0 => {
                    self.skip_replacement(b')', false, depth + 1)?;
                }
                b'`' if close != b'`' && quote != b'\'' => {
                    self.skip_replacement(b'`', false, depth + 1)?;
                }
                _ => (),
            }
        }
        Err(Error::Incomplete)
    }
}
