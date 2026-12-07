//! Lazy words for default values, assignments, alternatives and parameter errors.
use super::{
    substring::{parameter_len, MAX_NESTING},
    valid_name, Error, Output, Fields, Lexer, WordMode, SCALAR_BYTES,
};

use crate::shell::variables::Bindings;

impl Lexer<'_, '_, '_> {
    pub(super) fn default_parameter(
        &mut self, key: &[u8], data: &mut Output<'_>, quoted_bits: Option<&mut Output<'_>>,
        fields: &mut Fields<'_>, quoted: bool, depth: u8,
    ) -> Result<bool, Error> {
        if depth == MAX_NESTING {
            return Err(Error::Limit);
        }
        let test_empty = self.peek() == Some(b':');
        self.at += usize::from(test_empty);
        self.skip_line_continuations();
        let operator = match self.peek() {
            Some(operator @ (b'-' | b'+' | b'?' | b'=')) => operator,
            _ if !self.line[self.at..].contains(&b'}') => return Err(Error::Incomplete),
            _ => return Err(Error::Unsupported),
        };
        self.at += 1;

        let mut buffer = [0; SCALAR_BYTES];
        let available = match key {
            b"@" | b"*" => self.expansion.values.len() != 0,
            _ => self.expansion.scalar(key, &mut buffer)
                .is_some_and(|value| !test_empty || !value.is_empty()),
        };

        let depth = depth + 1;
        let alternative = operator == b'+';
        if self.expansion.checking || available != alternative {
            self.skip_replacement(b'}', quoted, depth)?;
            if self.expansion.checking {
                Self::push(data, &mut self.used, b'1')?;
            } else if !alternative {
                return self.parameter_value(key, data, fields, quoted);
            }
            return Ok(false);
        }

        let mode = WordMode { depth, inherited_quote: quoted, replacement: true, ..WordMode::TOKEN };
        if operator == b'=' {
            if matches!(self.expansion.variables, Bindings::Read(_)) || !valid_name(key) {
                self.skip_replacement(b'}', quoted, depth)?;
                if let Some(report) = self.expansion.parameter_error {
                    report(key, b"cannot assign to this parameter");
                }
                return Err(Error::Parameter);
            }
            let start = self.used;
            self.word_until(data, None, None, mode)?;
            self.finish_replacement()?;
            self.expansion.variables.assign(key, &data.bytes()[start..self.used], false)?;
            // Substitute the assigned value under the enclosing word's quoting.
            self.used = start;
            return self.parameter_value(key, data, fields, quoted);
        }
        if operator == b'?' {
            let Some(report) = self.expansion.parameter_error else {
                self.skip_replacement(b'}', quoted, depth)?;
                return Err(Error::Parameter);
            };
            let start = self.used;
            let omitted = self.peek() == Some(b'}');
            self.word_until(data, None, None, mode)?;
            self.finish_replacement()?;
            let message: &[u8] = if !omitted {
                &data.bytes()[start..self.used]
            } else if test_empty {
                b"parameter is unset or null"
            } else {
                b"parameter is unset"
            };
            report(key, message);
            return Err(Error::Parameter);
        }
        let empty_at = self.append_word(data, quoted_bits, fields, mode)?;
        self.finish_replacement()?;
        Ok(empty_at)
    }

    fn finish_replacement(&mut self) -> Result<(), Error> {
        if self.peek() != Some(b'}') {
            return Err(Error::Incomplete);
        }
        self.at += 1;
        Ok(())
    }

    // Follow quoting and nested delimiters without expanding the operand.
    pub(super) fn skip_replacement(&mut self, close: u8, inherited_quote: bool, depth: u8) -> Result<(), Error> {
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
                b'$' if quote != b'\'' => {
                    self.skip_line_continuations();
                    match self.peek() {
                        Some(b'\'') if quote == 0 && !inherited_quote => self.dollar_quote(None)?,
                        Some(b'{') => {
                            self.at += 1;
                            let tail = &self.line[self.at..];
                            let trim = matches!(tail.get(parameter_len(tail, true)), Some(b'#' | b'%'));
                            self.skip_replacement(b'}', !trim && (quote != 0 || inherited_quote), depth + 1)?;
                        }
                        Some(b'(') if self.line[self.at..].starts_with(b"((") => {
                            self.arithmetic_body(None, depth + 1)?;
                        }
                        Some(b'(') => { self.command_source()?; }
                        _ => (),
                    }
                }
                b'`' if quote != b'\'' => {
                    self.backquote_source(None, quote != 0 || inherited_quote)?;
                }
                _ => (),
            }
        }
        Err(Error::Incomplete)
    }
}
