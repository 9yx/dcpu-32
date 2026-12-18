//! Grammar and source ranges for compound commands.
use super::{case::CaseArms, continued_prefix, for_loop::ForLoop, here, word_break, Error, Here, Link, Pipeline};

pub(in crate::shell) const MAX_COMPOUND_DEPTH: u8 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Keyword {
    If,
    Then,
    Elif,
    Else,
    Fi,
    While,
    Until,
    Do,
    Done,
    Case,
    In,
    Esac,
    For,
    OpenBrace,
    CloseBrace,
    OpenParen,
    CloseParen,
}

impl Keyword {
    pub(super) fn opens_compound(self) -> bool {
        matches!(self, Self::If | Self::While | Self::Until | Self::Case | Self::For | Self::OpenBrace | Self::OpenParen)
    }

    // The caller has already positioned the lexer at the start of a word.
    pub(super) fn at(line: &[u8], at: usize) -> Result<Option<(Self, usize)>, Error> {
        let tail = &line[at..];
        match tail.first() {
            Some(b'(') => return Ok(Some((Self::OpenParen, at + 1))),
            Some(b')') => return Ok(Some((Self::CloseParen, at + 1))),
            Some(b'{' | b'}' | b'i' | b'f' | b't' | b'e' | b'c' | b'w' | b'u' | b'd') => (),
            _ => return Ok(None),
        }
        let mut name = [0; 5];
        let mut len = 0;
        let mut end = 0;
        loop {
            end += continued_prefix(&tail[end..], |_| false);
            let Some(&byte) = tail.get(end).filter(|&&byte| !word_break(byte)) else { break; };
            if byte == b'\\' && end + 1 == tail.len() {
                return Err(Error::EscapedNewline);
            }
            if len == name.len() || !matches!(byte, b'a'..=b'z' | b'{' | b'}') {
                return Ok(None);
            }
            name[len] = byte;
            len += 1;
            end += 1;
        }
        let keyword = match &name[..len] {
            b"if" => Self::If,
            b"then" => Self::Then,
            b"elif" => Self::Elif,
            b"else" => Self::Else,
            b"fi" => Self::Fi,
            b"while" => Self::While,
            b"until" => Self::Until,
            b"do" => Self::Do,
            b"done" => Self::Done,
            b"case" => Self::Case,
            b"in" => Self::In,
            b"esac" => Self::Esac,
            b"for" => Self::For,
            b"{" => Self::OpenBrace,
            b"}" => Self::CloseBrace,
            _ => return Ok(None),
        };
        Ok(Some((keyword, at + end)))
    }
}

#[cfg_attr(not(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none"), test)), allow(dead_code))]
pub(in crate::shell) struct Branch<'a> {
    pub condition: Option<&'a [u8]>,
    pub consequent: &'a [u8],
}

#[cfg_attr(not(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none"), test)), allow(dead_code))]
pub(in crate::shell) struct LoopLists<'a> {
    pub condition: &'a [u8],
    pub body: &'a [u8],
    pub until: bool,
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none"), test))]
pub(in crate::shell) enum Compound<'a> {
    If(IfBranches<'a>),
    Loop(LoopLists<'a>),
    Case(CaseArms<'a>),
    For(ForLoop<'a>),
    Group(&'a [u8]),
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none"), test))]
impl<'a> Compound<'a> {
    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
    pub(in crate::shell) fn requires_subshell(source: &[u8]) -> bool {
        matches!(Keyword::at(source, 0), Ok(Some((Keyword::OpenParen, _))))
    }

    pub(in crate::shell) fn parse(source: &'a [u8], here: Option<Here<'a>>) -> Result<Self, Error> {
        let (word, at) = Keyword::at(source, 0)?.ok_or(Error::Syntax)?;
        let mut lists = Lists { line: source, at, depth: 1, command_depth: 0, here };
        match word {
            Keyword::If => Ok(Self::If(IfBranches::new(lists))),
            Keyword::While | Keyword::Until => Ok(Self::Loop(lists.loop_lists(word)?)),
            Keyword::Case => Ok(Self::Case(CaseArms::new(lists)?)),
            Keyword::For => Ok(Self::For(ForLoop::parse(&mut lists)?)),
            Keyword::OpenBrace | Keyword::OpenParen => Ok(Self::Group(lists.group(word)?)),
            _ => Err(Error::Syntax),
        }
    }
}

pub(super) fn substitution(
    line: &[u8], at: usize, command_depth: u8, here: Option<Here<'_>>,
) -> Result<usize, Error> {
    let here = here.map(|here| here.nested(line, at));
    let start = here::layout(here, line, at)?;
    if line.get(start) == Some(&b')') {
        return Ok(start + 1);
    }
    let mut lists = Lists { line, at, depth: 1, command_depth, here };
    lists.group(Keyword::OpenParen)?;
    if let Some(here) = here {
        here.end(line, lists.at)?;
    }
    Ok(lists.at)
}

pub(super) fn end(
    line: &[u8], word: Keyword, at: usize, depth: u8, command_depth: u8, here: Option<Here<'_>>,
) -> Result<usize, Error> {
    let mut lists = Lists { line, at, depth, command_depth, here };
    match word {
        Keyword::If => {
            let mut branches = IfBranches::new(lists);
            while branches.next()?.is_some() {}
            Ok(branches.lists.at)
        }
        Keyword::While | Keyword::Until => {
            lists.loop_lists(word)?;
            Ok(lists.at)
        }
        Keyword::Case => {
            let mut case = CaseArms::new(lists)?;
            while case.next()?.is_some() {}
            Ok(case.end())
        }
        Keyword::For => {
            ForLoop::parse(&mut lists)?;
            Ok(lists.at)
        }
        Keyword::OpenBrace | Keyword::OpenParen => {
            lists.group(word)?;
            Ok(lists.at)
        }
        _ => Err(Error::Syntax),
    }
}

pub(in crate::shell) struct IfBranches<'a> {
    lists: Lists<'a>,
    next: Keyword,
}

impl<'a> IfBranches<'a> {
    fn new(lists: Lists<'a>) -> Self {
        Self { lists, next: Keyword::If }
    }

    pub(in crate::shell) fn next(&mut self) -> Result<Option<Branch<'a>>, Error> {
        use Keyword::*;
        match self.next {
            If | Elif => {
                let (condition, _) = self.lists.take(&[Then])?;
                let (consequent, next) = self.lists.take(&[Elif, Else, Fi])?;
                self.next = next;
                Ok(Some(Branch { condition: Some(condition), consequent }))
            }
            Else => {
                let (consequent, next) = self.lists.take(&[Fi])?;
                self.next = next;
                Ok(Some(Branch { condition: None, consequent }))
            }
            Fi => Ok(None),
            _ => unreachable!(),
        }
    }
}

pub(super) struct Lists<'a> {
    pub(super) line: &'a [u8],
    pub(super) at: usize,
    depth: u8,
    command_depth: u8,
    pub(super) here: Option<Here<'a>>,
}

pub(super) enum ListEnd {
    Word(Keyword),
    Arm { fall_through: bool },
}

fn terminator(line: &[u8]) -> Option<(ListEnd, usize)> {
    let tail = line.strip_prefix(b";")?;
    let at = continued_prefix(tail, |_| false);
    let fall_through = match tail.get(at) {
        Some(b';') => false,
        Some(b'&') => true,
        _ => return None,
    };
    Some((ListEnd::Arm { fall_through }, at + 2))
}

impl<'a> Lists<'a> {
    pub(super) fn grammar_depth(&self) -> u8 {
        self.command_depth + self.depth
    }

    fn group(&mut self, opening: Keyword) -> Result<&'a [u8], Error> {
        let close = if opening == Keyword::OpenParen { Keyword::CloseParen } else { Keyword::CloseBrace };
        self.take(&[close]).map(|(body, _)| body)
    }

    fn loop_lists(&mut self, word: Keyword) -> Result<LoopLists<'a>, Error> {
        let (condition, _) = self.take(&[Keyword::Do])?;
        let (body, _) = self.take(&[Keyword::Done])?;
        Ok(LoopLists { condition, body, until: word == Keyword::Until })
    }

    pub(super) fn take(&mut self, stops: &[Keyword]) -> Result<(&'a [u8], Keyword), Error> {
        let (source, end) = self.scan(stops, false)?;
        let ListEnd::Word(word) = end else { unreachable!() };
        Ok((source, word))
    }

    pub(super) fn arm(&mut self) -> Result<(&'a [u8], ListEnd), Error> {
        self.scan(&[Keyword::Esac], true)
    }

    fn scan(&mut self, stops: &[Keyword], case_arm: bool) -> Result<(&'a [u8], ListEnd), Error> {
        let start = self.at;
        let mut has_command = false;
        let mut needs_command = false;
        loop {
            self.at = here::layout(self.here, self.line, self.at)?;
            if self.at == self.line.len() {
                return Err(Error::Incomplete);
            }
            let tail = &self.line[self.at..];
            if case_arm {
                if let Some((end, length)) = terminator(tail) {
                    if needs_command {
                        return Err(Error::Syntax);
                    }
                    let list = &self.line[start..if has_command { self.at } else { start }];
                    self.at += length;
                    return Ok((list, end));
                }
            }
            if let Some((word, end)) = Keyword::at(self.line, self.at)? {
                if !word.opens_compound() {
                    if (!has_command && !case_arm) || needs_command || !stops.contains(&word) {
                        return Err(Error::Syntax);
                    }
                    let list = &self.line[start..if has_command { self.at } else { start }];
                    self.at = end;
                    return Ok((list, ListEnd::Word(word)));
                }
            }

            let boundary = Pipeline::validated_boundary(tail, self.depth, self.command_depth, self.here)?;
            if case_arm && boundary.link == Link::Sequence {
                if let Some((end, length)) = terminator(&tail[boundary.end..]) {
                    let body_end = self.at + boundary.end;
                    self.at = body_end + length;
                    return Ok((&self.line[start..body_end], end));
                }
            }
            self.at += boundary.next;
            has_command = true;
            needs_command = boundary.link.conditional();
        }
    }
}
