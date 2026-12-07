//! Command substitution syntax and insertion of captured word bytes.
use super::{conditional, Error, Output, Fields, Lexer, Vec};

pub(super) const MAX_GRAMMAR_DEPTH: u8 = 6;

impl<'line> Lexer<'line, '_, '_> {
    pub(super) fn command_source(&mut self) -> Result<&'line [u8], Error> {
        if self.expansion.wordexp.is_some_and(|mode| mode.no_command) {
            return Err(Error::CommandSubstitution);
        }
        if self.grammar_depth >= MAX_GRAMMAR_DEPTH {
            return Err(Error::Limit);
        }
        let start = self.at + 1;
        self.at = conditional::substitution(self.line, start, self.grammar_depth, self.expansion.here)?;
        let source = &self.line[start..self.at - 1];
        Ok(if source.trim_ascii().is_empty() { &source[..0] } else { source })
    }

    #[inline(never)]
    pub(super) fn command(&mut self, data: &mut Output<'_>, fields: &mut Fields<'_>, quoted: bool) -> Result<bool, Error> {
        if !self.expansion.checking && self.expansion.capture.is_none() {
            return Err(Error::Parameter);
        }
        let source = self.command_source()?;
        self.capture_word(source, data, fields, quoted)?;
        Ok(false)
    }

    #[inline(never)]
    pub(super) fn backquote(&mut self, data: &mut Output<'_>, fields: &mut Fields<'_>, quoted: bool) -> Result<(), Error> {
        if self.expansion.checking {
            self.backquote_source(None, quoted)?;
            return Self::push(data, &mut self.used, b'1');
        }
        if self.expansion.capture.is_none() {
            return Err(Error::Parameter);
        }
        let mut source = Vec::new();
        let len = self.backquote_source(Some(&mut Output(&mut source)), quoted)?;
        #[cfg(target_arch = "dcpu32")]
        let previous = core::mem::replace(&mut self.expansion.aliases_expanded, false);
        let result = self.capture_word(&source[..len], data, fields, quoted);
        #[cfg(target_arch = "dcpu32")]
        {
            self.expansion.aliases_expanded = previous;
        }
        result
    }

    // The opening backquote has been consumed. Decode only the backslashes
    // that belong to this layer before the child parses the resulting script.
    pub(super) fn backquote_source(&mut self, mut output: Option<&mut Output<'_>>, quoted: bool) -> Result<usize, Error> {
        if self.expansion.wordexp.is_some_and(|mode| mode.no_command) {
            return Err(Error::CommandSubstitution);
        }
        if self.grammar_depth >= MAX_GRAMMAR_DEPTH {
            return Err(Error::Limit);
        }
        let mut used = 0;
        while let Some(mut byte) = self.peek() {
            self.at += 1;
            match byte {
                0 => return Err(Error::Syntax),
                b'`' => return Ok(used),
                b'\\' => {
                    let next = self.peek().ok_or(Error::EscapedNewline)?;
                    if next == b'\n' {
                        self.at += 1;
                        continue;
                    }
                    if matches!(next, b'$' | b'`' | b'\\') || (quoted && next == b'"') {
                        self.at += 1;
                        byte = next;
                    }
                }
                _ => (),
            }
            if let Some(buffer) = output.as_mut() {
                Self::push(buffer, &mut used, byte)?;
            }
        }
        Err(Error::Incomplete)
    }

    #[inline(never)]
    fn capture_word(&mut self, source: &[u8], data: &mut Output<'_>, fields: &mut Fields<'_>, quoted: bool) -> Result<(), Error> {
        if self.expansion.checking {
            return Self::push(data, &mut self.used, b'1');
        }
        let mut output = Vec::new();
        let (len, status) = self.expansion.capture(source, &mut Output(&mut output))?;
        self.expansion.capture_status = Some(status);
        let split = !quoted && fields.arguments.is_some();
        Self::value(data, &mut self.used, fields, &output[..len], self.expansion.ifs(split))
    }
}
