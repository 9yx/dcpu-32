//! Delimit and expand the tokens inside an arithmetic substitution.
use super::{substring::MAX_NESTING, Error, Output, Fields, Lexer};
use crate::shell::{arithmetic, variables::Bindings};

impl Lexer<'_, '_, '_> {
    // The cursor is on the first opening parenthesis.
    pub(super) fn has_arithmetic_open(&self) -> bool {
        self.line.get(self.after_line_continuations(self.at + 1)) == Some(&b'(')
    }

    #[inline(never)]
    pub(super) fn arithmetic(
        &mut self, data: &mut Output<'_>, fields: &mut Fields<'_>, quoted: bool, depth: u8,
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
        let unset = self.expansion.unset_policy();
        let value = arithmetic::evaluate(
            &data.bytes()[start..self.used], &mut self.expansion.variables, unset, self.expansion.line_number,
        )?;
        self.used = start;
        let split = !quoted && fields.arguments.is_some();
        Self::value(data, &mut self.used, fields,
            arithmetic::signed_decimal(value, &mut [0; 11]), self.expansion.ifs(split))?;
        Ok(false)
    }

    pub(super) fn arithmetic_body(&mut self, mut data: Option<&mut Output<'_>>, depth: u8) -> Result<(), Error> {
        if depth > MAX_NESTING {
            return Err(Error::Limit);
        }
        self.at += 1;
        self.skip_line_continuations();
        self.at += 1;
        let mut parens = 0;
        let mut fields = Fields { arguments: None, count: 0, start: self.used, keep_empty: false, whitespace: false };
        while let Some(mut byte) = self.peek() {
            self.at += 1;
            match byte {
                0 => return Err(Error::Syntax),
                b'(' => parens += 1,
                b')' if parens != 0 => parens -= 1,
                b')' => {
                    self.skip_line_continuations();
                    match self.peek() {
                        Some(b')') => {
                            self.at += 1;
                            return Ok(());
                        }
                        None => return Err(Error::Incomplete),
                        _ => return Err(Error::Arithmetic),
                    }
                }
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
                    if let Some(buffer) = data.as_mut() {
                        self.parameter(buffer, None, &mut fields, true, depth)?;
                    } else {
                        self.skip_line_continuations();
                        match self.peek() {
                            Some(b'{') => {
                                self.at += 1;
                                self.skip_replacement(b'}', true, depth + 1)?;
                            }
                            Some(b'(') if self.has_arithmetic_open() => {
                                self.arithmetic_body(None, depth + 1)?;
                            }
                            Some(b'(') => { self.command_source()?; }
                            _ => (),
                        }
                    }
                    continue;
                }
                b'`' => {
                    if let Some(buffer) = data.as_mut() {
                        self.backquote(buffer, &mut fields, true)?;
                    } else {
                        self.backquote_source(None, true)?;
                    }
                    continue;
                }
                _ => (),
            }
            if let Some(buffer) = data.as_mut() {
                Self::push(buffer, &mut self.used, byte)?;
            }
        }
        Err(Error::Incomplete)
    }
}
