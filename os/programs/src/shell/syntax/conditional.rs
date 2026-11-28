//! Grammar and source ranges for the branches of a shell if command.
use super::{skip_layout, Error, Pipeline};

pub(super) const MAX_IF_DEPTH: u8 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Keyword {
    If,
    Then,
    Elif,
    Else,
    Fi,
}

impl Keyword {
    // The caller has already positioned the lexer at the start of a word.
    pub(super) fn at(line: &[u8], at: usize) -> Option<(Self, usize)> {
        let tail = &line[at..];
        let len = match tail.first()? {
            b'i' | b'f' => 2,
            b't' | b'e' => 4,
            _ => return None,
        };
        if tail.get(len).is_some_and(|byte| !matches!(
            byte, b' ' | b'\t' | b'\n' | b';' | b'&' | b'|' | b'<' | b'>' | b'(' | b')'
        )) {
            return None;
        }
        let keyword = match tail.get(..len)? {
            b"if" => Self::If,
            b"then" => Self::Then,
            b"elif" => Self::Elif,
            b"else" => Self::Else,
            b"fi" => Self::Fi,
            _ => return None,
        };
        Some((keyword, at + len))
    }
}

#[cfg_attr(not(any(target_arch = "dcpu32", test)), allow(dead_code))]
pub(in crate::shell) struct Branch<'a> {
    pub condition: Option<&'a [u8]>,
    pub consequent: &'a [u8],
}

pub(in crate::shell) struct IfBranches<'a> {
    line: &'a [u8],
    at: usize,
    next: Keyword,
    depth: u8,
}

impl<'a> IfBranches<'a> {
    fn after_if(line: &'a [u8], at: usize, depth: u8) -> Self {
        Self { line, at, next: Keyword::If, depth }
    }

    #[cfg(any(target_arch = "dcpu32", test))]
    pub(in crate::shell) fn new(line: &'a [u8]) -> Self {
        debug_assert_eq!(Keyword::at(line, 0), Some((Keyword::If, 2)));
        Self::after_if(line, 2, 1)
    }

    pub(super) fn end(line: &'a [u8], after_if: usize, depth: u8) -> Result<usize, Error> {
        let mut branches = Self::after_if(line, after_if, depth);
        while branches.next()?.is_some() {}
        Ok(branches.at)
    }

    pub(in crate::shell) fn next(&mut self) -> Result<Option<Branch<'a>>, Error> {
        use Keyword::*;
        match self.next {
            If | Elif => {
                let (condition, _) = self.list_until(&[Then])?;
                let (consequent, next) = self.list_until(&[Elif, Else, Fi])?;
                self.next = next;
                Ok(Some(Branch { condition: Some(condition), consequent }))
            }
            Else => {
                let (consequent, next) = self.list_until(&[Fi])?;
                self.next = next;
                Ok(Some(Branch { condition: None, consequent }))
            }
            Fi => Ok(None),
            Then => unreachable!(),
        }
    }

    fn list_until(&mut self, stops: &[Keyword]) -> Result<(&'a [u8], Keyword), Error> {
        let start = self.at;
        let mut has_command = false;
        let mut needs_command = true;
        loop {
            self.at = skip_layout(self.line, self.at, true);
            if self.at == self.line.len() {
                return Err(Error::Incomplete);
            }
            if let Some((word, end)) = Keyword::at(self.line, self.at) {
                if word != Keyword::If {
                    if !has_command || needs_command || !stops.contains(&word) {
                        return Err(Error::Syntax);
                    }
                    let list = &self.line[start..self.at];
                    self.at = end;
                    return Ok((list, word));
                }
            }

            let boundary = Pipeline::validated_boundary(&self.line[self.at..], self.depth)?;
            self.at += boundary.next;
            has_command = true;
            needs_command = boundary.link.conditional();
        }
    }
}
