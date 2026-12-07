//! Braced parameter references, length and POSIX pattern removal.
use super::{
    continued_prefix, joined_name, name_byte, pattern, Error, Output, Fields, Lexer, WordMode, SCALAR_BYTES,
};
use crate::shell::parameters::decimal;

pub(super) const MAX_NESTING: u8 = 16;

pub(super) fn parameter_len(bytes: &[u8], braced: bool) -> usize {
    let start = continued_prefix(bytes, |_| false);
    let bytes = &bytes[start..];
    match bytes.first().copied() {
        Some(b'0'..=b'9') if braced => start + continued_prefix(bytes, |byte| byte.is_ascii_digit()),
        Some(b'0'..=b'9' | b'?' | b'!' | b'@' | b'*' | b'#' | b'$' | b'-') => {
            start + 1 + continued_prefix(&bytes[1..], |_| false)
        }
        Some(byte) if name_byte(byte, true) => {
            start + 1 + continued_prefix(&bytes[1..], |byte| name_byte(byte, false))
        }
        _ => 0,
    }
}

impl Lexer<'_, '_, '_> {
    pub(super) fn braced_parameter(
        &mut self, data: &mut Output<'_>, quoted_bits: Option<&mut Output<'_>>,
        fields: &mut Fields<'_>, quoted: bool, depth: u8,
    ) -> Result<bool, Error> {
        self.at += 1; // The opening brace.
        self.skip_line_continuations();
        let tail = &self.line[self.at..];
        let split = !quoted && fields.arguments.is_some();
        let mut value_buffer = [0; SCALAR_BYTES];
        if let Some(rest) = tail.strip_prefix(b"#") {
            let len = parameter_len(rest, true);
            if len != 0 && rest.get(len) == Some(&b'}') {
                self.at += len + 2;
                let key = joined_name(&rest[..len])?;
                let key = key.as_ref();
                let length = match key {
                    b"@" | b"*" => self.expansion.values.len(),
                    _ => self.expansion.required_scalar(key, &mut value_buffer)?.map_or(0, |value| self.expansion.character_count(value)),
                };
                let value = decimal(length as u32, value_buffer.first_chunk_mut().unwrap());
                Self::value(data, &mut self.used, fields, value, self.expansion.ifs(split))?;
                return Ok(false);
            }
        }

        let len = parameter_len(tail, true);
        let key = joined_name(&tail[..len])?;
        let key = key.as_ref();
        self.at += len;
        match self.peek() {
            Some(b'}') if len != 0 => {
                self.at += 1;
                self.parameter_value(key, data, fields, quoted)
            }
            Some(operator @ (b'#' | b'%')) if len != 0 => {
                if depth == MAX_NESTING {
                    return Err(Error::Limit);
                }
                if matches!(key, b"@" | b"*") {
                    return Err(Error::Unsupported);
                }
                self.at += 1;
                self.skip_line_continuations();
                let longest = self.peek() == Some(operator);
                self.at += usize::from(longest);
                let output_start = self.used;
                // Keep temporary pattern bytes out of the expanded word.
                let mut pattern_data = super::Vec::new();
                self.used = 0;
                let mut pattern_bits = super::Vec::new();

                if self.expansion.nounset {
                    self.expansion.required_scalar(key, &mut value_buffer)?;
                }
                self.word_until(&mut Output(&mut pattern_data), Some(&mut Output(&mut pattern_bits)), None, WordMode { depth: depth + 1, ..WordMode::TOKEN })?;
                if self.peek() != Some(b'}') {
                    return Err(Error::Incomplete);
                }
                self.at += 1;
                let pattern = pattern::Pattern::new(&pattern_data[..self.used], &pattern_bits);
                let value = self.expansion.required_scalar(key, &mut value_buffer)?.unwrap_or_default();
                let locale = if pattern.might_expand() {
                    self.expansion.pattern_locale()
                } else {
                    pattern::PatternLocale::PORTABLE
                };
                let value = pattern::remove(pattern, value, operator == b'#', longest, &locale)?;
                self.used = output_start;
                Self::value(data, &mut self.used, fields, value, self.expansion.ifs(split))?;
                Ok(false)
            }
            Some(b'-' | b'+' | b'?' | b'=' | b':') if len != 0 => {
                self.default_parameter(key, data, quoted_bits, fields, quoted, depth)
            }
            Some(b'}') => Err(Error::Syntax),
            _ if !tail.contains(&b'}') => Err(Error::Incomplete),
            _ => Err(Error::Unsupported),
        }
    }
}
