//! Search saved command lines using the shell's string pattern rules.

use super::Vec;
use crate::shell::{
    Error,
    syntax::pattern::{self, Pattern, PatternLocale},
};
use dcpu32_user::ENOMEM;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::shell) enum Direction {
    Older,
    Newer,
}

impl Direction {
    pub(in crate::shell) fn delimiter(self) -> u8 {
        match self {
            Self::Older => b'/',
            Self::Newer => b'?',
        }
    }

    fn reversed(self) -> Self {
        match self {
            Self::Older => Self::Newer,
            Self::Newer => Self::Older,
        }
    }
}

pub(in crate::shell) struct Search {
    pattern: Option<(Vec<u8>, Vec<u8>)>,
    direction: Direction,
}

impl Search {
    pub(in crate::shell) const fn new() -> Self {
        Self { pattern: None, direction: Direction::Older }
    }

    pub(in crate::shell) fn set(&mut self, query: &[u8], direction: Direction) -> Result<(), u32> {
        if !query.is_empty() {
            let capacity = query.len().checked_add(2).ok_or(ENOMEM)?;
            let mut pattern = Vec::new();
            pattern.try_reserve_exact(capacity).map_err(|_| ENOMEM)?;
            let mut quoted = Vec::new();
            quoted.try_reserve_exact(capacity.div_ceil(8)).map_err(|_| ENOMEM)?;
            quoted.resize(capacity.div_ceil(8), 0);
            let body = if let Some(body) = query.strip_prefix(b"^") {
                body
            } else {
                pattern.push(b'*');
                query
            };
            let mut bytes = body.iter().copied();
            while let Some(byte) = bytes.next() {
                if byte == b'\\' {
                    if let Some(literal) = bytes.next() {
                        let at = pattern.len();
                        quoted[at / 8] |= 1 << (at % 8);
                        pattern.push(literal);
                        continue;
                    }
                }
                pattern.push(byte);
            }
            pattern.push(b'*');
            self.pattern = Some((pattern, quoted));
        }
        self.direction = direction;
        Ok(())
    }

    pub(in crate::shell) fn find<'a>(
        &self, cursor: usize, end: usize, reverse: bool,
        command: impl Fn(usize) -> Option<&'a [u8]>, locale: &PatternLocale<'_>,
    ) -> Result<Option<usize>, Error> {
        let Some((bytes, quoted)) = &self.pattern else { return Ok(None) };
        let pattern = Pattern::new(bytes, quoted);
        let direction = if reverse { self.direction.reversed() } else { self.direction };
        let mut candidates = match direction {
            Direction::Older => 0..cursor,
            Direction::Newer => cursor.saturating_add(1)..end,
        };
        while let Some(index) = match direction {
            Direction::Older => candidates.next_back(),
            Direction::Newer => candidates.next(),
        } {
            if let Some(text) = command(index) {
                if pattern::matches(pattern, text, locale)? {
                    return Ok(Some(index));
                }
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn searches_adjacent_entries_and_reverses_without_changing_the_saved_direction() {
        let entries = [b"printf /one".as_slice(), b"echo /two", b"printf /three", b"echo /four"];
        let command = |index| entries.get(index).copied();
        let mut search = Search::new();
        let locale = &PatternLocale::PORTABLE;
        search.set(b"^printf */*", Direction::Older).unwrap();
        assert_eq!(search.find(4, 4, false, command, locale), Ok(Some(2)));
        assert_eq!(search.find(2, 4, false, command, locale), Ok(Some(0)));
        assert_eq!(search.find(0, 4, true, command, locale), Ok(Some(2)));
        assert_eq!(search.find(0, 4, false, command, locale), Ok(None));
        search.set(b"", Direction::Newer).unwrap();
        assert_eq!(search.find(0, 4, false, command, locale), Ok(Some(2)));
    }

    #[test]
    fn distinguishes_escaped_metacharacters_from_shell_pattern_operators() {
        let entries = [b"echo /a*".as_slice(), b"echo /ab", b"echo /a/b"];
        let command = |index| entries.get(index).copied();
        let mut search = Search::new();
        let locale = &PatternLocale::PORTABLE;
        search.set(b"/a\\*", Direction::Older).unwrap();
        assert_eq!(search.find(3, 3, false, command, locale), Ok(Some(0)));
        search.set(b"/a?b", Direction::Older).unwrap();
        assert_eq!(search.find(3, 3, false, command, locale), Ok(Some(2)));
        search.set(b"^/a?b", Direction::Older).unwrap();
        assert_eq!(search.find(3, 3, false, command, locale), Ok(None));
    }
}
