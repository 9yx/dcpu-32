//! Command substitution syntax and insertion of captured word bytes.
use super::{conditional, Error, Output, Fields, Lexer, SourceLines, Vec};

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
        let line_number = self.source_line(source).or(self.expansion.line_number);
        #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
        let source_lines = self.expansion.here.map(|here| here.source_lines(source)).transpose()?.flatten();
        #[cfg(not(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none"))))]
        let source_lines = None;
        self.capture_word(source, line_number, source_lines, data, fields, quoted)?;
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
        let first = self.source_line(&self.line[self.at..]);
        let line_number = first.or(self.expansion.line_number);
        let mut lines = first.map(SourceLines::new);
        let mut source = Vec::new();
        let len = self.backquote_source(Some((&mut Output(&mut source), &mut lines)), quoted)?;
        #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
        let previous = core::mem::replace(&mut self.expansion.aliases_expanded, false);
        let result = self.capture_word(&source[..len], line_number, lines, data, fields, quoted);
        #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
        {
            self.expansion.aliases_expanded = previous;
        }
        result
    }

    // The opening backquote has been consumed. Decode only the backslashes
    // that belong to this layer before the child parses the resulting script.
    pub(super) fn backquote_source(
        &mut self, mut output: Option<(&mut Output<'_>, &mut Option<SourceLines>)>, quoted: bool,
    ) -> Result<usize, Error> {
        if self.expansion.wordexp.is_some_and(|mode| mode.no_command) {
            return Err(Error::CommandSubstitution);
        }
        if self.grammar_depth >= MAX_GRAMMAR_DEPTH {
            return Err(Error::Limit);
        }
        let mut used = 0;
        while let Some(mut byte) = self.peek() {
            let start = self.at;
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
            if let Some((buffer, lines)) = output.as_mut() {
                if let Some(lines) = lines.as_mut() {
                    if let Some(number) = self.source_line(&self.line[start..]) {
                        lines.reach(used, number)?;
                    }
                }
                Self::push(buffer, &mut used, byte)?;
            }
        }
        Err(Error::Incomplete)
    }

    fn source_line(&self, source: &[u8]) -> Option<u32> {
        #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
        {
            self.expansion.here.and_then(|here| here.line_number(source, 0))
        }
        #[cfg(not(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none"))))]
        {
            let _ = source;
            None
        }
    }

    #[inline(never)]
    fn capture_word(
        &mut self, source: &[u8], line_number: Option<u32>, source_lines: Option<SourceLines>,
        data: &mut Output<'_>, fields: &mut Fields<'_>, quoted: bool,
    ) -> Result<(), Error> {
        if self.expansion.checking {
            return Self::push(data, &mut self.used, b'1');
        }
        let mut output = Vec::new();
        let (len, status) = self.expansion.capture(source, line_number, source_lines, &mut Output(&mut output))?;
        self.expansion.capture_status = Some(status);
        let split = !quoted && fields.arguments.is_some();
        Self::value(data, &mut self.used, fields, &output[..len], self.expansion.ifs(split))
    }
}
