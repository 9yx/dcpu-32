//! Syntax and lazy arm selection for the case compound command.
use super::{
    conditional::{Keyword, ListEnd, Lists},
    here, skip_layout, word_break, Error, Expansion, Here, Lexer, MAX_LINE,
};
#[cfg(any(target_arch = "dcpu32", test))]
use super::pattern;

#[cfg_attr(not(any(target_arch = "dcpu32", test)), allow(dead_code))]
pub(in crate::shell) struct CaseArm<'a> {
    patterns: &'a [u8],
    pub body: &'a [u8],
    pub fall_through: bool,
}

pub(in crate::shell) struct CaseArms<'a> {
    lists: Lists<'a>,
    #[cfg_attr(not(any(target_arch = "dcpu32", test)), allow(dead_code))]
    subject: &'a [u8],
    finished: bool,
}

impl<'a> CaseArms<'a> {
    pub(super) fn new(mut lists: Lists<'a>) -> Result<Self, Error> {
        let begin = skip_layout(lists.line, lists.at, false);
        let end = scan_word(lists.line, begin, lists.grammar_depth(), lists.here)?;
        let at = here::layout(lists.here, lists.line, end)?;
        let subject = &lists.line[begin..end];
        lists.at = match Keyword::at(lists.line, at) {
            Some((Keyword::In, next)) => next,
            _ if at == lists.line.len() => return Err(Error::Incomplete),
            _ => return Err(Error::Syntax),
        };
        Ok(Self { lists, subject, finished: false })
    }

    pub(super) fn end(&self) -> usize {
        self.lists.at
    }

    pub(in crate::shell) fn next(&mut self) -> Result<Option<CaseArm<'a>>, Error> {
        if self.finished {
            return Ok(None);
        }
        let line = self.lists.line;
        let mut at = here::layout(self.lists.here, line, self.lists.at)?;
        if let Some((Keyword::Esac, end)) = Keyword::at(line, at) {
            self.lists.at = end;
            self.finished = true;
            return Ok(None);
        }
        if at == line.len() {
            return Err(Error::Incomplete);
        }
        if line[at] == b'(' {
            at = skip_layout(line, at + 1, false);
        }
        let begin = at;
        let patterns = loop {
            at = skip_layout(line, scan_word(line, at, self.lists.grammar_depth(), self.lists.here)?, false);
            match line.get(at) {
                Some(b')') => break &line[begin..at],
                Some(b'|') => at = skip_layout(line, at + 1, false),
                _ => return Err(Error::Syntax),
            }
        };
        self.lists.at = at + 1;
        let (body, end) = self.lists.arm()?;
        let fall_through = match end {
            ListEnd::Arm { fall_through } => fall_through,
            ListEnd::Word(_) => {
                self.finished = true;
                false
            }
        };
        Ok(Some(CaseArm { patterns, body, fall_through }))
    }

    #[cfg(any(target_arch = "dcpu32", test))]
    pub(in crate::shell) fn expand_subject(
        &self, expansion: &mut Expansion<'_>, subject: &mut [u8],
    ) -> Result<usize, Error> {
        decode(self.subject, 0, expansion, subject, None).map(|(_, length)| length)
    }

    #[cfg(any(target_arch = "dcpu32", test))]
    #[inline(never)]
    pub(in crate::shell) fn select(
        &mut self, subject: &[u8], expansion: &mut Expansion<'_>,
    ) -> Result<Option<CaseArm<'a>>, Error> {
        let mut bytes = [0; MAX_LINE];
        let mut quoted = [0; MAX_LINE.div_ceil(8)];
        while let Some(arm) = self.next()? {
            let mut at = 0;
            while at < arm.patterns.len() {
                quoted.fill(0);
                let (end, used) = decode(arm.patterns, at, expansion, &mut bytes, Some(&mut quoted))?;
                let pattern = pattern::Pattern::new(&bytes[..used], &quoted);
                let locale = if pattern.might_expand() {
                    expansion.pattern_locale()
                } else {
                    pattern::PatternLocale::PORTABLE
                };
                if pattern::matches(pattern, subject, &locale)? {
                    return Ok(Some(arm));
                }
                let separator = skip_layout(arm.patterns, end, false);
                if separator == arm.patterns.len() {
                    break;
                }
                at = skip_layout(arm.patterns, separator + 1, false);
            }
        }
        Ok(None)
    }
}

#[inline(never)]
fn scan_word(line: &[u8], at: usize, depth: u8, here: Option<Here<'_>>) -> Result<usize, Error> {
    let mut bytes = [0; MAX_LINE];
    decode(line, at, &mut Expansion::syntax_at(depth, here), &mut bytes, None).map(|(end, _)| end)
}

fn decode(
    line: &[u8], at: usize, expansion: &mut Expansion<'_>,
    output: &mut [u8], quoted: Option<&mut [u8]>,
) -> Result<(usize, usize), Error> {
    if line.get(at).is_none_or(|&byte| word_break(byte) || byte == b'#') {
        return Err(Error::Syntax);
    }
    let mut lexer = Lexer::new(line, at, expansion, 0);
    let mut quotes = quoted.map(super::Output::Fixed);
    lexer.word(&mut super::Output::Fixed(output), quotes.as_mut(), None)?;
    Ok((lexer.at, lexer.used))
}
