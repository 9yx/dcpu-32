//! Braced parameter references, length and POSIX pattern removal.
use super::{
    name_byte, pattern, Error, Output, Fields, Lexer, WordMode,
};
use crate::shell::parameters::decimal;

pub(super) const MAX_NESTING: u8 = 16;

pub(super) fn parameter_len(bytes: &[u8], braced: bool) -> usize {
    match bytes.first().copied() {
        Some(b'0'..=b'9') if braced => bytes.iter().take_while(|byte| byte.is_ascii_digit()).count(),
        Some(b'0'..=b'9' | b'?' | b'!' | b'@' | b'*' | b'#' | b'$' | b'-') => 1,
        Some(byte) if name_byte(byte, true) => {
            1 + bytes[1..].iter().take_while(|&&byte| name_byte(byte, false)).count()
        }
        _ => 0,
    }
}

impl Lexer<'_, '_, '_> {
    pub(super) fn braced_parameter(
        &mut self, data: &mut Output<'_>, quoted_bits: Option<&mut [u8]>,
        fields: &mut Fields<'_>, quoted: bool, depth: u8,
    ) -> Result<bool, Error> {
        self.at += 1; // The opening brace.
        let tail = &self.line[self.at..];
        let split = !quoted && fields.arguments.is_some();
        let mut value_buffer = [0; 10];
        if let Some(rest) = tail.strip_prefix(b"#") {
            let len = parameter_len(rest, true);
            if len != 0 && rest.get(len) == Some(&b'}') {
                self.at += len + 2;
                let key = &rest[..len];
                let length = match key {
                    b"@" | b"*" => self.expansion.values.len(),
                    _ => self.expansion.required_scalar(key, &mut value_buffer)?.map_or(0, |value| self.expansion.character_count(value)),
                };
                let value = decimal(length as u32, &mut value_buffer);
                Self::value(data, &mut self.used, fields, value, self.expansion.ifs(split))?;
                return Ok(false);
            }
        }

        let len = parameter_len(tail, true);
        let key = &tail[..len];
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
                let longest = self.peek() == Some(operator);
                self.at += usize::from(longest);
                let output_start = self.used;
                // The quote bitmap is indexed within a bounded word buffer.
                let mut scratch;
                let mut pattern_data = match data {
                    Output::Fixed(bytes) => Output::Fixed(bytes),
                    Output::Growing(_) => {
                        scratch = super::Vec::new();
                        Output::Growing(&mut scratch).slot(0, super::MAX_LINE)?;
                        self.used = 0;
                        Output::Fixed(&mut scratch)
                    }
                };
                let start = self.used;
                let mut pattern_bits = [0; dcpu32_user::wordexp::MAX_BYTES.div_ceil(8)];

                if self.expansion.nounset {
                    self.expansion.required_scalar(key, &mut value_buffer)?;
                }
                // Expand at the end of the output area, then reclaim that space.
                self.word_until(&mut pattern_data, Some(&mut pattern_bits), None, WordMode { depth: depth + 1, ..WordMode::TOKEN })?;
                if self.peek() != Some(b'}') {
                    return Err(Error::Incomplete);
                }
                self.at += 1;
                let pattern = pattern::Pattern::new(&pattern_data.bytes()[..self.used], &pattern_bits).slice(start, self.used);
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
