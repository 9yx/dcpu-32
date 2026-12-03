//! Delimit and expand the tokens inside an arithmetic substitution.
use super::{substring::MAX_NESTING, Error, Fields, Lexer};
use crate::shell::{arithmetic, variables::Bindings};

impl Lexer<'_, '_, '_> {
    #[inline(never)]
    pub(super) fn arithmetic(
        &mut self, data: &mut [u8], fields: &mut Fields<'_>, quoted: bool, depth: u8,
    ) -> Result<bool, Error> {
        if self.expansion.checking {
            self.arithmetic_body(None, depth + 1)?;
            Self::push(data, &mut self.used, b'1')?;
            return Ok(false);
        }
        if matches!(self.expansion.variables, Bindings::Read(_)) {
            // Evaluation, including shell expansions inside the expression,
            // belongs to the process that executes the command.
            return Err(Error::Parameter);
        }
        let start = self.used;
        self.arithmetic_body(Some(data), depth + 1)?;
        let require_defined = self.expansion.wordexp.is_some_and(|mode| mode.require_defined);
        let value = arithmetic::evaluate(&data[start..self.used], &mut self.expansion.variables, require_defined)?;
        self.used = start;
        let split = !quoted && fields.arguments.is_some();
        Self::value(data, &mut self.used, fields,
            arithmetic::signed_decimal(value, &mut [0; 11]), self.expansion.ifs(split))?;
        Ok(false)
    }

    pub(super) fn arithmetic_body(&mut self, mut data: Option<&mut [u8]>, depth: u8) -> Result<(), Error> {
        if depth > MAX_NESTING {
            return Err(Error::Limit);
        }
        self.at += 2; // The opening parentheses.
        let mut parens = 0;
        let mut fields = Fields { arguments: None, count: 0, start: self.used, keep_empty: false, whitespace: false };
        while let Some(mut byte) = self.peek() {
            self.at += 1;
            match byte {
                0 => return Err(Error::Syntax),
                b'(' => parens += 1,
                b')' if parens != 0 => parens -= 1,
                b')' => match self.peek() {
                    Some(b')') => {
                        self.at += 1;
                        return Ok(());
                    }
                    None => return Err(Error::Incomplete),
                    _ => return Err(Error::Arithmetic),
                },
                b'\\' => {
                    let escaped = self.peek().ok_or(Error::EscapedNewline)?;
                    if escaped == b'\n' {
                        self.at += 1;
                        continue;
                    }
                    if matches!(escaped, b'$' | b'`' | b'\\') {
                        self.at += 1;
                        byte = escaped;
                    }
                }
                b'$' => {
                    if let Some(buffer) = data.as_deref_mut() {
                        self.parameter(buffer, None, &mut fields, true, depth)?;
                    } else {
                        match self.peek() {
                            Some(b'{') => {
                                self.at += 1;
                                self.skip_replacement(b'}', true, depth + 1)?;
                            }
                            Some(b'(') if self.line[self.at..].starts_with(b"((") => {
                                self.arithmetic_body(None, depth + 1)?;
                            }
                            Some(b'(') => { self.command_source()?; }
                            _ => (),
                        }
                    }
                    continue;
                }
                b'`' => {
                    if let Some(buffer) = data.as_deref_mut() {
                        self.backquote(buffer, &mut fields, true)?;
                    } else {
                        self.backquote_source(None, true)?;
                    }
                    continue;
                }
                _ => (),
            }
            if let Some(buffer) = data.as_deref_mut() {
                Self::push(buffer, &mut self.used, byte)?;
            }
        }
        Err(Error::Incomplete)
    }
}
