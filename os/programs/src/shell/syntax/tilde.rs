//! Tilde-prefix recognition and insertion of a quoted home pathname.
use super::{continued_prefix, joined_name, word_break, Error, Output, Lexer, WordMode, MAX_LINE};

impl Lexer<'_, '_, '_> {
    #[inline(never)]
    pub(super) fn expand_tilde(&mut self, data: &mut Output<'_>, mode: WordMode) -> Result<bool, Error> {
        if self.expansion.checking {
            return Ok(false);
        }
        let tail = &self.line[self.at..];
        let end = continued_prefix(tail, |byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-')
        });
        let next = tail.get(end).copied();
        let ends_prefix = match next {
            None | Some(b'/') => true,
            Some(b':') if mode.assignment => true,
            Some(byte) if mode.depth == 0 => word_break(byte),
            Some(byte) => byte == b'}',
        };
        if !ends_prefix {
            return Ok(false);
        }

        let login = joined_name(&tail[..end])?;
        let mut named;
        let home = if login.is_empty() {
            self.expansion.variables.view().value(b"HOME")
        } else if let Some(lookup) = self.expansion.user_home {
            named = [0; MAX_LINE];
            lookup(&login, &mut named)?.map(|len| &named[..len])
        } else {
            None
        };
        let Some(home) = home else { return Ok(false); };
        let home = if next == Some(b'/') { home.strip_suffix(b"/").unwrap_or(home) } else { home };
        data.write(self.used, home)?;
        self.used += home.len();
        self.at += end;
        Ok(true)
    }
}
