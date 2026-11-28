//! Tilde-prefix recognition and insertion of a quoted home pathname.
use super::{word_break, Error, Lexer, WordMode, MAX_LINE};

impl Lexer<'_, '_, '_> {
    #[inline(never)]
    pub(super) fn expand_tilde(&mut self, data: &mut [u8], mode: WordMode) -> Result<bool, Error> {
        if self.expansion.checking {
            return Ok(false);
        }
        let tail = &self.line[self.at..];
        let len = tail.iter().take_while(|&&byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-')
        }).count();
        let next = tail.get(len).copied();
        let ends_prefix = match next {
            None | Some(b'/') => true,
            Some(b':') if mode.assignment => true,
            Some(byte) if mode.depth == 0 => word_break(byte),
            Some(byte) => byte == b'}',
        };
        if !ends_prefix {
            return Ok(false);
        }

        let mut named;
        let home = if len == 0 {
            self.expansion.variables.view().value(b"HOME")
        } else if let Some(lookup) = self.expansion.user_home {
            named = [0; MAX_LINE];
            lookup(&tail[..len], &mut named)?.map(|len| &named[..len])
        } else {
            None
        };
        let Some(home) = home else { return Ok(false); };
        let home = if next == Some(b'/') { home.strip_suffix(b"/").unwrap_or(home) } else { home };
        let end = self.used + home.len();
        data.get_mut(self.used..end).ok_or(Error::Limit)?.copy_from_slice(home);
        self.used = end;
        self.at += len;
        Ok(true)
    }
}
