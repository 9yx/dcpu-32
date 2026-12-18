//! The shell parser is independent of process and file descriptor operations.
extern crate alloc;
use alloc::{borrow::Cow, vec::Vec};

mod arithmetic;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub(super) mod alias;
mod case;
use super::{ifs::{self, Ifs}, parameters::{Expansion, LocaleLookup, LocaleUse, SCALAR_BYTES}, variables::{name_byte, valid_name, WriteError}};
mod conditional;
mod defaults;
mod dollar_quote;
mod for_loop;
mod here;
pub(super) use here::Here;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none"), test))]
pub(super) use here::Documents;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub(super) use for_loop::{ForItems, ForLoop};
pub(super) mod pattern;
mod substring;
mod substitution;
mod source_lines;
pub(super) use source_lines::SourceLines;
mod tilde;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none"), test))]
mod path_arguments;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none"), test))]
pub(super) use path_arguments::PathLookup;
pub(super) use pattern::PatternLocale;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub(super) use pattern::Pattern;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub(super) use case::CaseArms;

use conditional::Keyword;
use substring::parameter_len;
pub(super) use conditional::MAX_COMPOUND_DEPTH;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none"), test))]
pub(super) use conditional::Compound;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub(super) use conditional::LoopLists;

pub const MAX_LINE: usize = 1024;
pub(super) const REDIRECT_FDS: usize = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Syntax,
    BadCharacter,
    BadValue,
    CommandSubstitution,
    Arithmetic,
    Capture,
    Interrupted,
    Parameter,
    Readonly,
    Limit,
    Unsupported,
    Incomplete,
    EscapedNewline,
    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
    Alias,
}

impl From<WriteError> for Error {
    fn from(error: WriteError) -> Self {
        match error {
            WriteError::Readonly => Self::Readonly,
            WriteError::Limit => Self::Limit,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Word {
    start: usize,
    end: usize,
}

impl Word {
    pub(super) fn get(self, text: &[u8]) -> &[u8] {
        &text[self.start..self.end]
    }
}

#[derive(Clone, Copy)]
struct Stage {
    first: usize,
    end: usize,
    first_redirect: usize,
    end_redirect: usize,
    compound: (usize, usize),
    function: (usize, usize),
    source: (usize, usize),
    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
    command_start: usize,
    #[cfg_attr(not(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none"), test)), allow(dead_code))]
    first_assignment: usize,
    end_assignment: usize,
    capture_status: Option<u8>,
}

impl Stage {
    const EMPTY: Self = Self { first: 0, end: 0, first_redirect: 0, end_redirect: 0, compound: (0, 0), function: (0, 0), source: (0, 0),
        #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))] command_start: 0, first_assignment: 0, end_assignment: 0, capture_status: None };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RedirectKind {
    Input,
    Output,
    Clobber,
    Append,
    ReadWrite,
    DuplicateInput,
    DuplicateOutput,
    HereDocument,
    HereDocumentTabs,
}

#[derive(Clone, Copy)]
struct RedirectWord {
    fd: i32,
    kind: RedirectKind,
    operand: Word,
    source: Word,
    document: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Redirection<'a> {
    pub fd: i32,
    pub kind: RedirectKind,
    pub operand: &'a [u8],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Link {
    End,
    Sequence,
    Background,
    And,
    Or,
}

impl Link {
    pub(super) fn conditional(self) -> bool {
        matches!(self, Self::And | Self::Or)
    }

    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
    pub(super) fn allows(self, status: u8) -> bool {
        match self {
            Self::And => status == 0,
            Self::Or => status != 0,
            _ => true,
        }
    }
}

pub(super) struct Boundary {
    #[cfg_attr(not(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none"), test)), allow(dead_code))]
    pub end: usize,
    pub next: usize,
    pub link: Link,
    #[cfg_attr(not(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none"), test)), allow(dead_code))]
    present: bool,
}

impl Boundary {
    pub(super) fn ends_line(&self, line: &[u8], here: Option<Here<'_>>) -> Result<bool, Error> {
        if self.link.conditional() {
            return Ok(false);
        }
        let at = if self.link == Link::End { self.next } else { here::layout(here, line, self.next)? };
        if at == line.len() {
            if let Some(here) = here {
                here.end(line, at)?;
            }
            Ok(true)
        } else {
            Ok(self.link == Link::End)
        }
    }
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none"), test))]
#[derive(Clone, Copy)]
pub(super) struct Clause {
    start: usize,
    end: usize,
    pub link: Link,
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none"), test))]
impl Clause {
    pub(super) fn text(self, line: &[u8]) -> &[u8] {
        &line[self.start..self.end]
    }

    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
    pub(super) fn through(self, last: Self, line: &[u8]) -> &[u8] {
        &line[self.start..last.end]
    }
}

// Walk the validated source instead of retaining a worst-case clause array
// on the guest stack for each nested compound command.
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none"), test))]
#[derive(Clone, Copy)]
pub(super) struct CommandList<'a> {
    source: &'a [u8],
    here: Option<Here<'a>>,
    at: usize,
    previous: Link,
    finished: bool,
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none"), test))]
impl<'a> CommandList<'a> {
    pub(super) fn new(source: &'a [u8], here: Option<Here<'a>>) -> Self {
        Self { source, here, at: 0, previous: Link::End, finished: false }
    }

    pub(super) fn validate(mut self) -> Result<(), Error> {
        while self.next()?.is_some() {}
        Ok(())
    }

    pub(super) fn next(&mut self) -> Result<Option<Clause>, Error> {
        if self.finished {
            return Ok(None);
        }
        let start = self.at;
        let tail = &self.source[start..];
        // Only selected clauses perform real expansions.
        let boundary = Pipeline::validated_boundary(tail, 0, 0, self.here)?;
        if !boundary.present {
            if self.previous.conditional() {
                return Err(Error::Incomplete);
            }
            self.finished = true;
            return Ok(None);
        }
        self.at += boundary.next;
        self.previous = boundary.link;
        self.finished = boundary.ends_line(tail, self.here)?;
        Ok(Some(Clause {
            start,
            end: start + boundary.end,
            link: boundary.link,
        }))
    }
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub(super) fn validate_input(source: &[u8]) -> Result<(), Error> {
    if may_have_here_documents(source) {
        validate_input_documents(source)
    } else {
        CommandList::new(source, None).validate()
    }
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub(super) fn may_have_here_documents(source: &[u8]) -> bool {
    source.iter().enumerate().any(|(at, &byte)| {
        if byte != b'<' {
            return false;
        }
        let tail = &source[at + 1..];
        tail.get(continued_prefix(tail, |_| false)) == Some(&b'<')
    })
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
#[inline(never)]
fn validate_input_documents(source: &[u8]) -> Result<(), Error> {
    let documents = Documents::new(source);
    CommandList::new(source, Some(documents.root())).validate()
}

pub struct Pipeline {
    text: Vec<u8>,
    quoted: Vec<u8>,
    words: Vec<Word>,
    redirects: Vec<RedirectWord>,
    assignments: Vec<(usize, usize)>,
    stages: Vec<Stage>,
    background_end: Option<usize>,
    negated: bool,
}

impl Pipeline {
    pub(super) const fn empty() -> Self {
        Self {
            text: Vec::new(),
            quoted: Vec::new(),
            words: Vec::new(),
            redirects: Vec::new(),
            assignments: Vec::new(),
            stages: Vec::new(),
            background_end: None,
            negated: false,
        }
    }

    pub fn parse(line: &[u8], status: u8) -> Result<Self, Error> {
        Self::parse_with_background(line, status, None)
    }

    pub(super) fn parse_with_background(
        line: &[u8], status: u8, last_background: Option<i32>,
    ) -> Result<Self, Error> {
        let mut pipeline = Self::empty();
        pipeline.load_single(line, &mut Expansion::new(status, last_background))?;
        Ok(pipeline)
    }

    pub(super) fn load_single(
        &mut self, line: &[u8], expansion: &mut Expansion<'_>,
    ) -> Result<(), Error> {
        let boundary = self.load_prefix(line, expansion).map_err(|error| {
            match error {
                Error::Incomplete | Error::EscapedNewline => Error::Syntax,
                error => error,
            }
        })?;
        if boundary.link == Link::End || (boundary.link == Link::Background && boundary.ends_line(line, expansion.here)?) {
            Ok(())
        } else {
            Err(Error::Unsupported)
        }
    }

    #[cfg(test)]
    pub(super) fn parse_prefix(
        line: &[u8], status: u8, last_background: Option<i32>,
    ) -> Result<(Self, Boundary), Error> {
        let mut pipeline = Self::empty();
        let boundary = pipeline.load_prefix(line, &mut Expansion::new(status, last_background))?;
        Ok((pipeline, boundary))
    }

    pub(super) fn load_prefix(
        &mut self, line: &[u8], expansion: &mut Expansion<'_>,
    ) -> Result<Boundary, Error> {
        self.parse_prefix_depth(line, expansion, 0)
    }

    #[inline(never)]
    fn validated_boundary(line: &[u8], depth: u8, command_depth: u8, here: Option<Here<'_>>) -> Result<Boundary, Error> {
        Self::empty().parse_prefix_depth(line, &mut Expansion::syntax_at(command_depth, here), depth)
    }

    #[inline(never)]
    fn parse_prefix_depth(
        &mut self, line: &[u8], expansion: &mut Expansion<'_>, depth: u8,
    ) -> Result<Boundary, Error> {
        self.stages.clear();
        self.words.clear();
        self.redirects.clear();
        self.assignments.clear();
        self.text.clear();
        self.quoted.clear();
        expansion.capture_status = None;
        let mut lexer = Lexer::new(line, 0, expansion, depth);
        lexer.at = here::layout(lexer.expansion.here, line, 0)?;
        self.negated = bang_at(line, lexer.at);
        lexer.at += usize::from(self.negated);
        let mut stage = Stage::EMPTY;
        if self.negated {
            stage.source.0 = lexer.at;
        }
        let mut present = false;
        let boundary = loop {
            lexer.at = if present || (self.negated && self.stages.is_empty()) {
                skip_layout(line, lexer.at, false)
            } else {
                here::layout(lexer.expansion.here, line, lexer.at)?
            };
            let compound = stage.compound.1 != 0;
            if !present {
                #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
                {
                    stage.command_start = lexer.at;
                    if let Some(number) = lexer.expansion.here.and_then(|here| here.line_number(line, lexer.at)) {
                        lexer.expansion.line_number = Some(number);
                    }
                }
                if bang_at(line, lexer.at) {
                    return Err(Error::Syntax);
                }
                let mut keyword = Keyword::at(line, lexer.at)?;
                if keyword.is_none() {
                    let start = lexer.at;
                    if let Some((name_end, after_header)) = function_header(line, start)? {
                        #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
                        if let Some(here) = lexer.expansion.here {
                            here.alias(line, start, name_end, true)?;
                        }
                        stage.function = (start, name_end);
                        lexer.at = here::layout(lexer.expansion.here, line, after_header)?;
                        if lexer.at == line.len() {
                            return Err(Error::Incomplete);
                        }
                        keyword = Keyword::at(line, lexer.at)?;
                        if keyword.is_none() {
                            return Err(Error::Syntax);
                        }
                    }
                }
                if let Some((keyword, after_word)) = keyword {
                    if !keyword.opens_compound() {
                        return Err(Error::Syntax);
                    }
                    if depth == MAX_COMPOUND_DEPTH || lexer.grammar_depth >= substitution::MAX_GRAMMAR_DEPTH {
                        return Err(Error::Limit);
                    }
                    let start = lexer.at;
                    lexer.at = conditional::end(line, keyword, after_word, depth + 1, lexer.expansion.command_depth, lexer.expansion.here)?;
                    stage.compound = (start, lexer.at);
                    present = true;
                    continue;
                }
            }
            if !compound && stage.first == stage.end
                && assignment_name(&line[lexer.at..]).is_some()
            {
                let start = lexer.at;
                lexer.at = checked_assignment(&line[start..], lexer.grammar_depth, lexer.expansion.here)? + start;
                self.assignments.try_reserve(1).map_err(|_| Error::Limit)?;
                self.assignments.push((start, lexer.at));
                stage.end_assignment = self.assignments.len();
                present = true;
                continue;
            }
            let declaration = !compound && declaration_command(
                self.words[stage.first..stage.end].iter().map(|word| word.get(&self.text)),
            );
            let assignment = declaration.then(|| assignment_name(&line[lexer.at..])).flatten();
            #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
            let token_start = lexer.at;
            let token = if let Some(name_len) = assignment {
                lexer.declaration_assignment(&mut Output(&mut self.text), &mut Output(&mut self.quoted), name_len)?
            } else if depth != 0 && (lexer.peek() == Some(b')')
                || (compound && Keyword::at(line, lexer.at)?.is_some_and(|(word, _)| !word.opens_compound())))
            {
                // A closing parenthesis delimits an ordinary command, too.
                // The enclosing list validates and consumes the delimiter.
                Token::Boundary(Link::End, lexer.at)
            } else {
                let mut bits = Output(&mut self.quoted);
                let quoted = (!lexer.expansion.checking && !lexer.expansion.noglob).then_some(&mut bits);
                lexer.next_token(&mut Output(&mut self.text), Some(&mut self.words), quoted, stage.function.1 != 0)?
            };
            #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
            if !compound && matches!(token, Token::Word(_) | Token::Words | Token::Absent) {
                if let Some(here) = lexer.expansion.here {
                    here.alias(line, token_start, lexer.at, stage.first == stage.end)?;
                }
            }
            match token {
                Token::Words | Token::Absent if compound => return Err(Error::Syntax),
                Token::Word(word) => {
                    self.words.try_reserve(1).map_err(|_| Error::Limit)?;
                    self.words.push(word);
                    stage.end = self.words.len();
                }
                Token::Words => {
                    stage.end = self.words.len();
                    present = true;
                }
                Token::Absent => present = true,
                Token::Redirect { fd, kind } => {
                    lexer.at = skip_layout(line, lexer.at, false);
                    let start = lexer.at;
                    let (operand, document) = if matches!(kind, RedirectKind::HereDocument | RedirectKind::HereDocumentTabs) {
                        let here = lexer.expansion.here.ok_or(Error::Unsupported)?;
                        let at = lexer.at;
                        let (delimiter, literal) = lexer.here_delimiter(&mut Output(&mut self.text))?;
                        let key = here.register(line, at, delimiter.get(&self.text), literal, kind == RedirectKind::HereDocumentTabs)?;
                        (delimiter, Some(key))
                    } else {
                        let defer = lexer.expansion.defer_redirections || stage.function.1 != 0;
                        let Token::Word(operand) = lexer.next_token(&mut Output(&mut self.text), None, None, defer)? else {
                            return Err(Error::Syntax);
                        };
                        #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
                        if let Some(here) = lexer.expansion.here {
                            here.alias(line, start, lexer.at, false)?;
                        }
                        (operand, None)
                    };
                    self.redirects.try_reserve(1).map_err(|_| Error::Limit)?;
                    self.redirects.push(RedirectWord {
                        fd, kind, operand, source: Word { start, end: lexer.at }, document,
                    });
                    stage.end_redirect = self.redirects.len();
                    present = true;
                }
                token @ (Token::Pipe(end) | Token::Boundary(_, end)) => {
                    if present {
                        stage.source.1 = end;
                        stage.capture_status = lexer.expansion.capture_status.take();
                        self.stages.try_reserve(1).map_err(|_| Error::Limit)?;
                        self.stages.push(stage);
                    } else if matches!(token, Token::Boundary(Link::End, _)) {
                        if !self.stages.is_empty() {
                            return Err(Error::Incomplete);
                        }
                        if self.negated {
                            return Err(Error::Syntax);
                        }
                    } else {
                        return Err(Error::Syntax);
                    }
                    match token {
                        Token::Boundary(link, end) => {
                            self.background_end = (link == Link::Background).then_some(end);
                            break Boundary { end, next: lexer.at, link, present: !self.stages.is_empty() };
                        }
                        _ => {
                            stage = Stage {
                                first: self.words.len(), end: self.words.len(),
                                first_redirect: stage.end_redirect, end_redirect: stage.end_redirect,
                                compound: (0, 0),
                                function: (0, 0),
                                source: (lexer.at, 0),
                                #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
                                command_start: 0,
                                first_assignment: stage.end_assignment,
                                end_assignment: stage.end_assignment,
                                capture_status: None,
                            };
                            present = false;
                        }
                    }
                }
            }
        };
        Ok(boundary)
    }

    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none"), test))]
    pub(super) fn is_negated(&self) -> bool {
        self.negated
    }

    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none"), test))]
    pub(super) fn expand_paths(
        &mut self, lookup: PathLookup, variables: super::variables::View<'_>, locale: LocaleLookup,
    ) -> Result<(), Error> {
        let end = self.stages.last().map_or(0, |stage| stage.end);
        if !path_arguments::has_patterns(&self.text, &self.quoted, &self.words[..end]) {
            return Ok(());
        }
        self.repack_paths(lookup, locale(variables, LocaleUse::Pattern))
    }

    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none"), test))]
    #[inline(never)]
    fn repack_paths(
        &mut self, lookup: PathLookup, locale: PatternLocale<'static>,
    ) -> Result<(), Error> {
        let mut text = Vec::new();
        let mut words = Vec::new();
        let mut output = path_arguments::Output::new(Output(&mut text), &mut words);
        for stage in &mut self.stages {
            let previous = stage.first..stage.end;
            stage.first = output.len();
            output.extend(&self.text, &self.quoted, &self.words[previous], lookup, locale)?;
            stage.end = output.len();
            for redirect in &mut self.redirects[stage.first_redirect..stage.end_redirect] {
                redirect.operand = output.store(redirect.operand.get(&self.text))?;
            }
        }
        self.text = text;
        self.words = words;
        Ok(())
    }

    pub fn len(&self) -> usize {
        self.stages.len()
    }

    pub fn is_empty(&self) -> bool {
        self.stages.is_empty()
    }

    pub fn is_background(&self) -> bool {
        self.background_end.is_some()
    }

    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none"), test))]
    pub(super) fn stage_source<'a>(&self, index: usize, line: &'a [u8]) -> &'a [u8] {
        let (start, end) = self.stages[index].source;
        &line[start..end]
    }

    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
    pub(super) fn stage_line(&self, index: usize, source: &[u8], here: Option<Here<'_>>) -> Option<u32> {
        here?.line_number(source, self.stages[index].command_start)
    }

    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none"), test))]
    pub(super) fn compound<'a>(&self, index: usize, source: &'a [u8]) -> Option<&'a [u8]> {
        let (start, end) = self.stages[index].compound;
        (end != 0).then(|| &source[start..end])
    }

    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none"), test))]
    pub(super) fn function<'a>(&self, index: usize, source: &'a [u8]) -> Option<(&'a [u8], &'a [u8])> {
        let stage = self.stages[index];
        let (name, name_end) = stage.function;
        (name_end != 0).then(|| (
            &source[name..name_end],
            &source[stage.compound.0..stage.source.1],
        ))
    }

    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none"), test))]
    pub(super) fn assignments<'a>(
        &'a self, index: usize, source: &'a [u8],
    ) -> impl ExactSizeIterator<Item = &'a [u8]> + 'a {
        let stage = self.stages[index];
        self.assignments[stage.first_assignment..stage.end_assignment].iter().map(move |&(start, end)| {
            &source[start..end]
        })
    }

    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
    pub(super) fn capture_status(&self, index: usize) -> Option<u8> {
        self.stages[index].capture_status
    }

    pub fn args(&self, index: usize) -> impl ExactSizeIterator<Item = &[u8]> + Clone {
        let stage = self.stages[index];
        self.words[stage.first..stage.end].iter().map(|word| word.get(&self.text))
    }

    /// The first plain stdin redirect, if present. Use redirections to see
    /// the full sequence, including changes to the same descriptor.
    pub fn input(&self, index: usize) -> Option<&[u8]> {
        self.redirections(index)
            .find(|redirect| redirect.fd == 0 && redirect.kind == RedirectKind::Input)
            .map(|redirect| redirect.operand)
    }

    pub fn redirections(&self, index: usize) -> impl Iterator<Item = Redirection<'_>> {
        self.redirects(index, None).map(|(redirect, _)| redirect)
    }

    pub(super) fn redirects<'a>(
        &'a self, index: usize, line: Option<&'a [u8]>,
    ) -> impl Iterator<Item = (Redirection<'a>, Option<usize>)> {
        let stage = self.stages[index];
        self.redirects[stage.first_redirect..stage.end_redirect].iter().map(move |redirect| {
            let operand = match (line, redirect.document) {
                (Some(line), None) => redirect.source.get(line),
                _ => redirect.operand.get(&self.text),
            };
            (Redirection { fd: redirect.fd, kind: redirect.kind, operand }, redirect.document)
        })
    }
}

pub(super) fn descriptor_number(word: &[u8]) -> Option<i32> {
    if word.is_empty() {
        return None;
    }
    let fd = word.iter().try_fold(0i32, |value, &digit| {
        if !digit.is_ascii_digit() {
            return None;
        }
        value.checked_mul(10)?.checked_add(i32::from(digit - b'0'))
    })?;
    (fd < REDIRECT_FDS as i32).then_some(fd)
}

enum Token {
    Word(Word),
    Words,
    Absent,
    Pipe(usize),
    Boundary(Link, usize),
    Redirect { fd: i32, kind: RedirectKind },
}

struct Lexer<'line, 'borrow, 'env> {
    line: &'line [u8],
    at: usize,
    used: usize,
    grammar_depth: u8,
    expansion: &'borrow mut Expansion<'env>,
}

#[derive(Clone, Copy)]
struct WordMode {
    depth: u8,
    // A replacement word inherits its enclosing double quotes.
    inherited_quote: bool,
    replacement: bool,
    assignment: bool,
}

impl WordMode {
    const TOKEN: Self = Self { depth: 0, inherited_quote: false, replacement: false, assignment: false };
    const ASSIGNMENT: Self = Self { assignment: true, ..Self::TOKEN };
}

struct Fields<'a> {
    arguments: Option<&'a mut Vec<Word>>,
    count: usize,
    start: usize,
    keep_empty: bool,
    whitespace: bool,
}

impl Fields<'_> {
    fn flush(&mut self, end: usize) -> Result<(), Error> {
        if self.keep_empty || end != self.start {
            let args = self.arguments.as_deref_mut().unwrap();
            args.try_reserve(1).map_err(|_| Error::Limit)?;
            args.push(Word { start: self.start, end });
            self.count += 1;
        }
        self.start = end;
        self.keep_empty = false;
        self.whitespace = false;
        Ok(())
    }

    fn finish(mut self, end: usize) -> Result<Token, Error> {
        if self.arguments.is_some() {
            self.flush(end)?;
            Ok(if self.count == 0 { Token::Absent } else { Token::Words })
        } else if end != self.start || self.keep_empty {
            Ok(Token::Word(Word { start: self.start, end }))
        } else {
            Ok(Token::Absent)
        }
    }
}

fn declaration_command<'a>(words: impl Iterator<Item = &'a [u8]>) -> bool {
    let mut words = words.peekable();
    loop {
        match words.next() {
            Some(b"export" | b"readonly") => return true,
            Some(b"command") => {
                while let Some(option) = words.next_if(|word| word.len() > 1 && word[0] == b'-') {
                    if option == b"--" {
                        break;
                    }
                    if !option[1..].iter().all(|&flag| flag == b'p') {
                        return false;
                    }
                }
            }
            _ => return false,
        }
    }
}

fn assignment_name(source: &[u8]) -> Option<usize> {
    let len = name_end(source)?;
    (source.get(len) == Some(&b'=')).then_some(len)
}

fn name_end(source: &[u8]) -> Option<usize> {
    let (&first, tail) = source.split_first()?;
    name_byte(first, true).then(|| 1 + continued_prefix(tail, |byte| name_byte(byte, false)))
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub(super) fn assignment_key(source: &[u8]) -> Result<Cow<'_, [u8]>, Error> {
    let end = assignment_name(source).ok_or(Error::Syntax)?;
    joined_name(&source[..end])
}

fn function_header(line: &[u8], start: usize) -> Result<Option<(usize, usize)>, Error> {
    let Some(len) = name_end(&line[start..]) else { return Ok(None); };
    let end = start + len;
    let open = skip_layout(line, end, false);
    if line.get(open) != Some(&b'(') {
        return Ok(None);
    }
    let close = skip_layout(line, open + 1, false);
    match line.get(close) {
        Some(b')') => Ok(Some((end, close + 1))),
        Some(_) => Err(Error::Syntax),
        None => Err(Error::Incomplete),
    }
}

/// Expansion can rewind its write position after evaluating a temporary operand.
pub(super) struct Output<'a>(pub(super) &'a mut Vec<u8>);

impl Output<'_> {
    fn bytes(&self) -> &[u8] {
        self.0
    }

    pub(super) fn slot(&mut self, start: usize, len: usize) -> Result<&mut [u8], Error> {
        let end = start.checked_add(len).ok_or(Error::Limit)?;
        if end > self.0.len() {
            self.0.try_reserve(end - self.0.len()).map_err(|_| Error::Limit)?;
            self.0.resize(end, 0);
        }
        Ok(&mut self.0[start..end])
    }

    pub(super) fn write(&mut self, start: usize, value: &[u8]) -> Result<(), Error> {
        self.slot(start, value.len())?.copy_from_slice(value);
        Ok(())
    }
}

#[inline(never)]
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub(super) fn expand_here(
    body: &[u8], expansion: &mut Expansion<'_>,
) -> Result<Vec<u8>, Error> {
    let mut output = Vec::new();
    let len = Lexer::new(body, 0, expansion, 0).here_body(&mut Output(&mut output))?;
    output.truncate(len);
    Ok(output)
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub(super) fn expand_redirection(source: &[u8], expansion: &mut Expansion<'_>) -> Result<Vec<u8>, Error> {
    let mut output = Vec::new();
    let mut lexer = Lexer::new(source, 0, expansion, 0);
    let Token::Word(word) = lexer.next(&mut Output(&mut output), None, None)? else {
        return Err(Error::Syntax);
    };
    output.truncate(word.end);
    Ok(output)
}

#[inline(never)]
fn checked_assignment(source: &[u8], depth: u8, here: Option<Here<'_>>) -> Result<usize, Error> {
    let mut output = Vec::new();
    assignment(source, &mut Expansion::syntax_at(depth, here), &mut output).map(|(_, _, end)| end)
}

pub(super) fn assignment<'a, 'b>(
    source: &'a [u8], expansion: &mut Expansion<'_>, output: &'b mut Vec<u8>,
) -> Result<(Cow<'a, [u8]>, &'b [u8], usize), Error> {
    let end = assignment_name(source).ok_or(Error::Syntax)?;
    output.clear();
    let mut lexer = Lexer::new(source, end + 1, expansion, 0);
    lexer.word_until(&mut Output(output), None, None, WordMode::ASSIGNMENT)?;
    Ok((joined_name(&source[..end])?, &output[..lexer.used], lexer.at))
}

fn mark_quoted(bits: &mut Output<'_>, positions: core::ops::Range<usize>) -> Result<(), Error> {
    if !positions.is_empty() {
        let start = positions.start / 8;
        let bytes = bits.slot(start, positions.end.div_ceil(8) - start)?;
        for at in positions {
            bytes[at / 8 - start] |= 1 << (at % 8);
        }
    }
    Ok(())
}

fn word_break(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'|' | b'&' | b';' | b'<' | b'>' | b'(' | b')')
}

fn continued_prefix(bytes: &[u8], accepts: impl Fn(u8) -> bool) -> usize {
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        if byte == b'\\' && bytes.get(at + 1) == Some(&b'\n') {
            at += 2;
        } else if accepts(byte) {
            at += 1;
        } else {
            break;
        }
    }
    at
}

pub(super) fn joined_name(raw: &[u8]) -> Result<Cow<'_, [u8]>, Error> {
    if !raw.contains(&b'\\') {
        return Ok(Cow::Borrowed(raw));
    }
    // Name scanners admit backslashes and newlines only as continuation pairs.
    let mut joined = Vec::new();
    joined.try_reserve_exact(raw.len()).map_err(|_| Error::Limit)?;
    joined.extend(raw.iter().copied().filter(|byte| !matches!(byte, b'\\' | b'\n')));
    Ok(Cow::Owned(joined))
}

fn bang_at(line: &[u8], at: usize) -> bool {
    line.get(at) == Some(&b'!') && {
        let tail = &line[at + 1..];
        tail.get(continued_prefix(tail, |_| false)).is_none_or(|&byte| word_break(byte))
    }
}

fn skip_layout(line: &[u8], mut at: usize, linebreak: bool) -> usize {
    loop {
        match line.get(at) {
            Some(b' ' | b'\t') => at += 1,
            Some(b'\\') if line.get(at + 1) == Some(&b'\n') => at += 2,
            Some(b'\n') if linebreak => at += 1,
            Some(b'#') if linebreak => at = comment_end(line, at),
            _ => return at,
        }
    }
}

fn comment_end(line: &[u8], at: usize) -> usize {
    line[at..].iter().position(|&byte| byte == b'\n')
        .map_or(line.len(), |count| at + count)
}

impl<'line, 'borrow, 'env> Lexer<'line, 'borrow, 'env> {
    fn new(line: &'line [u8], at: usize, expansion: &'borrow mut Expansion<'env>, depth: u8) -> Self {
        Self { line, at, used: 0, grammar_depth: expansion.command_depth + depth, expansion }
    }

    fn next_token(
        &mut self, data: &mut Output<'_>, arguments: Option<&mut Vec<Word>>, quoted: Option<&mut Output<'_>>, defer: bool,
    ) -> Result<Token, Error> {
        if !defer {
            return self.next(data, arguments, quoted);
        }
        let checking = self.expansion.checking;
        self.expansion.checking = true;
        let result = self.next(data, arguments, quoted);
        self.expansion.checking = checking;
        result
    }

    fn next(
        &mut self, data: &mut Output<'_>, arguments: Option<&mut Vec<Word>>, quoted: Option<&mut Output<'_>>,
    ) -> Result<Token, Error> {
        let mut fd = None;
        if arguments.is_some() {
            let end = self.at + continued_prefix(&self.line[self.at..], |byte| byte.is_ascii_digit());
            if end != self.at && matches!(self.line.get(end), Some(b'<' | b'>')) {
                let digits = joined_name(&self.line[self.at..end])?;
                fd = Some(descriptor_number(&digits).ok_or(Error::Limit)?);
                self.at = end;
            }
        }
        let end = self.at;
        match self.peek() {
            None => {
                if let Some(here) = self.expansion.here {
                    here.end(self.line, end)?;
                }
                return Ok(Token::Boundary(Link::End, end));
            }
            Some(b'#' | b'\n') => {
                if self.peek() == Some(b'#') {
                    self.at = comment_end(self.line, self.at);
                }
                let link = if self.peek() == Some(b'\n') {
                    self.at = here::newline(self.expansion.here, self.line, self.at + 1)?;
                    Link::Sequence
                } else {
                    Link::End
                };
                return Ok(Token::Boundary(link, end));
            }
            Some(b';') => {
                self.at += 1;
                return Ok(Token::Boundary(Link::Sequence, end));
            }
            Some(symbol @ (b'|' | b'&')) => {
                self.at += 1;
                self.skip_line_continuations();
                if self.peek() == Some(symbol) {
                    self.at += 1;
                    let link = if symbol == b'&' { Link::And } else { Link::Or };
                    return Ok(Token::Boundary(link, end));
                }
                return Ok(if symbol == b'|' { Token::Pipe(end) } else { Token::Boundary(Link::Background, end) });
            }
            Some(operator @ (b'<' | b'>')) => return self.redirect(operator, fd),
            Some(b'(' | b')') => return Err(Error::Syntax),
            _ => (),
        }
        self.word(data, quoted, arguments)
    }

    fn word(
        &mut self, data: &mut Output<'_>, quoted_bits: Option<&mut Output<'_>>, arguments: Option<&mut Vec<Word>>,
    ) -> Result<Token, Error> {
        self.word_until(data, quoted_bits, arguments, WordMode::TOKEN)
    }

    fn declaration_assignment(
        &mut self, data: &mut Output<'_>, quoted: &mut Output<'_>, name_len: usize,
    ) -> Result<Token, Error> {
        let start = self.used;
        let end = self.at + name_len + 1;
        let prefix = joined_name(&self.line[self.at..end])?;
        data.write(start, &prefix)?;
        self.used += prefix.len();
        self.at = end;
        self.word_until(data, None, None, WordMode::ASSIGNMENT)?;
        mark_quoted(quoted, start..self.used)?;
        Ok(Token::Word(Word { start, end: self.used }))
    }

    fn word_until(
        &mut self, data: &mut Output<'_>, quoted_bits: Option<&mut Output<'_>>, arguments: Option<&mut Vec<Word>>,
        mode: WordMode,
    ) -> Result<Token, Error> {
        let mut fields = Fields { arguments, count: 0, start: self.used, keep_empty: false, whitespace: false };
        self.append_word(data, quoted_bits, &mut fields, mode)?;
        fields.finish(self.used)
    }

    #[inline(never)]
    fn append_word(
        &mut self, data: &mut Output<'_>, mut quoted_bits: Option<&mut Output<'_>>, fields: &mut Fields<'_>,
        mode: WordMode,
    ) -> Result<bool, Error> {
        let mut quote = 0;
        let mut quote_empty_at = false;
        let mut quote_content = false;
        let mut inherited_empty_at = false;
        let mut inherited_content = false;
        let mut tilde_prefix = true;
        while let Some(byte) = self.peek() {
            if quote != b'\'' && byte == b'\\' && self.line.get(self.at + 1) == Some(&b'\n') {
                self.at += 2;
                continue;
            }
            if byte == 0 {
                return Err(Error::Syntax);
            }
            if self.expansion.wordexp.is_some() && mode.depth == 0 && quote == 0
                && matches!(byte, b'\n' | b'|' | b'&' | b';' | b'<' | b'>' | b'(' | b')' | b'{' | b'}')
            {
                return Err(Error::BadCharacter);
            }
            let end = if mode.depth == 0 { word_break(byte) } else { byte == b'}' };
            if quote == 0 && end {
                break;
            }
            let quoted = quote != 0 || mode.inherited_quote;
            let opens_quote = quote == 0 && (byte == b'"' || (byte == b'\'' && !mode.inherited_quote));
            let dollar_quote = !quoted && byte == b'$'
                && self.line.get(self.after_line_continuations(self.at + 1)) == Some(&b'\'');
            let split = mode.replacement && !quoted && fields.arguments.is_some();
            if fields.whitespace && !matches!(byte, b'$' | b'`') && (!split || opens_quote || byte == b'\\') {
                fields.flush(self.used)?;
            }
            let first_output = self.used;
            self.at += 1;
            let tilde = tilde_prefix && !quoted && byte == b'~' && self.expand_tilde(data, mode)?;
            tilde_prefix = mode.assignment && !quoted && byte == b':';
            let literal = quoted || byte == b'\\' || tilde || dollar_quote;
            match byte {
                _ if tilde => {
                    if fields.whitespace {
                        fields.flush(first_output)?;
                    }
                    fields.keep_empty = true;
                    inherited_content = true;
                }
                _ if opens_quote => {
                    quote = byte;
                    quote_empty_at = false;
                    quote_content = false;
                }
                b'\'' | b'"' if quote == byte => {
                    quote = 0;
                    if !quote_empty_at || quote_content {
                        fields.keep_empty = true;
                        inherited_content = true;
                    } else {
                        inherited_empty_at = true;
                    }
                }
                b'\\' if quote != b'\'' => {
                    let escaped = self.peek().ok_or(Error::EscapedNewline)?;
                    if escaped == 0 {
                        return Err(Error::Syntax);
                    } else if !quoted || matches!(escaped, b'"' | b'\\' | b'$' | b'`')
                        || (mode.replacement && escaped == b'}')
                    {
                        let unit = self.expansion.ifs(split).unit(&self.line[self.at..]);
                        self.at += unit.len();
                        let end = self.used + unit.len();
                        data.write(self.used, unit)?;
                        self.used = end;
                    } else {
                        Self::push(data, &mut self.used, byte)?;
                    }
                }
                b'$' if dollar_quote => {
                    if fields.whitespace {
                        fields.flush(self.used)?;
                    }
                    self.dollar_quote(Some(data))?;
                    fields.keep_empty = true;
                    inherited_content = true;
                }
                b'$' if quote != b'\'' => {
                    let empty_at = self.parameter(data, quoted_bits.as_mut().map(|bits| &mut **bits), fields, quoted, mode.depth)?;
                    if quote != 0 {
                        quote_empty_at |= empty_at;
                        quote_content |= !empty_at;
                    }
                    inherited_empty_at |= empty_at;
                    inherited_content |= !empty_at;
                }
                b'`' if quote != b'\'' => {
                    self.backquote(data, fields, quoted)?;
                    quote_content |= quote != 0;
                    inherited_content = true;
                }
                _ if split => {
                    let ifs = self.expansion.ifs(true);
                    let unit = ifs.unit(&self.line[self.at - 1..]);
                    self.at += unit.len() - 1;
                    Self::value(data, &mut self.used, fields, unit, ifs)?;
                }
                _ => Self::push(data, &mut self.used, byte)?,
            }
            if self.used != first_output {
                quote_content |= quote != 0;
                inherited_content = true;
            }
            if literal {
                if let Some(bits) = quoted_bits.as_mut().map(|bits| &mut **bits) {
                    mark_quoted(bits, first_output..self.used)?;
                }
            }
        }
        if quote != 0 {
            return Err(Error::Incomplete);
        }
        Ok(inherited_empty_at && !inherited_content)
    }

    fn redirect(&mut self, operator: u8, fd: Option<i32>) -> Result<Token, Error> {
        use RedirectKind::*;
        self.at += 1;
        self.skip_line_continuations();
        let kind = match (operator, self.peek()) {
            (b'<', Some(b'<')) => HereDocument,
            (b'<', Some(b'&')) => DuplicateInput,
            (b'<', Some(b'>')) => ReadWrite,
            (b'>', Some(b'&')) => DuplicateOutput,
            (b'>', Some(b'>')) => Append,
            (b'>', Some(b'|')) => Clobber,
            (b'<', _) => Input,
            _ => Output,
        };
        if !matches!(kind, Input | Output) {
            self.at += 1;
        }
        let kind = if kind == HereDocument {
            self.skip_line_continuations();
            if self.peek() == Some(b'-') {
                self.at += 1;
                HereDocumentTabs
            } else {
                kind
            }
        } else {
            kind
        };
        let fd = fd.unwrap_or(i32::from(operator == b'>'));
        Ok(Token::Redirect { fd, kind })
    }

    fn peek(&self) -> Option<u8> {
        self.line.get(self.at).copied()
    }

    fn skip_line_continuations(&mut self) {
        self.at = self.after_line_continuations(self.at);
    }

    fn after_line_continuations(&self, at: usize) -> usize {
        at + continued_prefix(&self.line[at..], |_| false)
    }

    fn push(data: &mut Output<'_>, used: &mut usize, byte: u8) -> Result<(), Error> {
        data.write(*used, &[byte])?;
        *used += 1;
        Ok(())
    }

    // Returns true when a double-quoted @ expands to no fields.
    fn parameter(
        &mut self, data: &mut Output<'_>, quoted_bits: Option<&mut Output<'_>>,
        fields: &mut Fields<'_>, quoted: bool, depth: u8,
    ) -> Result<bool, Error> {
        self.skip_line_continuations();
        if self.line[self.at..] == *b"\\" {
            return Err(Error::EscapedNewline);
        }
        match self.peek() {
            Some(b'{') => return self.braced_parameter(data, quoted_bits, fields, quoted, depth),
            Some(b'(') if self.has_arithmetic_open() => {
                return self.arithmetic(data, fields, quoted, depth);
            }
            Some(b'(') => return self.command(data, fields, quoted),
            _ => (),
        }
        let start = self.at;
        let len = parameter_len(&self.line[start..], false);
        if len == 0 {
            if fields.whitespace {
                fields.flush(self.used)?;
            }
            Self::push(data, &mut self.used, b'$')?;
            return Ok(false);
        }
        self.at += len;
        let key = joined_name(&self.line[start..self.at])?;
        self.parameter_value(&key, data, fields, quoted)
    }

    fn parameter_value(
        &mut self, parameter: &[u8], data: &mut Output<'_>, fields: &mut Fields<'_>, quoted: bool,
    ) -> Result<bool, Error> {
        let expansion = &*self.expansion;
        let split = !quoted && fields.arguments.is_some();
        let ifs = expansion.ifs(split);
        match parameter {
            b"@" | b"*" => {
                let separate = fields.arguments.is_some() && (!quoted || parameter == b"@");
                if separate && expansion.values.len() == 0 {
                    return Ok(true);
                }
                let separator = if separate || expansion.values.len() < 2 { &[] } else { expansion.ifs(true).first() };
                for index in 0..expansion.values.len() {
                    if index != 0 {
                        if separate {
                            fields.flush(self.used)?;
                        } else if !separator.is_empty() {
                            Self::value(data, &mut self.used, fields, separator, ifs)?;
                        }
                    }
                    let word = expansion.values.get(index).unwrap();
                    Self::value(data, &mut self.used, fields, word, ifs)?;
                    if quoted && separate {
                        fields.keep_empty = true;
                    }
                }
            }
            _ => {
                let mut buffer = [0; SCALAR_BYTES];
                if let Some(value) = expansion.required_scalar(parameter, &mut buffer)? {
                    Self::value(data, &mut self.used, fields, value, ifs)?;
                }
            }
        }
        Ok(false)
    }

    fn value(
        data: &mut Output<'_>, used: &mut usize, fields: &mut Fields<'_>, mut value: &[u8], ifs: Ifs<'_>,
    ) -> Result<(), Error> {
        if ifs.is_empty() {
            if !value.is_empty() && fields.whitespace {
                fields.flush(*used)?;
            }
            let end = *used + value.len();
            data.write(*used, value)?;
            *used = end;
            return Ok(());
        }
        while !value.is_empty() {
            let unit = ifs.unit(value);
            if ifs.contains(unit) {
                if ifs::whitespace(unit) {
                    fields.whitespace = true;
                } else {
                    fields.keep_empty = true;
                    fields.flush(*used)?;
                }
            } else {
                if fields.whitespace {
                    fields.flush(*used)?;
                }
                let end = *used + unit.len();
                data.write(*used, unit)?;
                *used = end;
            }
            value = &value[unit.len()..];
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::variables::{Bindings, Edits};

    fn parse_list(line: &[u8]) -> Result<(), Error> {
        CommandList::new(line, None).validate()
    }

    #[test]
    fn quoted_parts_and_input_are_preserved_without_spurious_arguments() {
        let p = Pipeline::parse(br#"cat 'two words' a\|b x"" z\# "" '"quoted"'|wc -l <'file name' # comment"#, 0).unwrap();
        let args: [&[u8]; 7] = [b"cat", b"two words", b"a|b", b"x", b"z#", b"", b"\"quoted\""];
        assert_eq!(p.len(), 2);
        assert!(p.args(0).eq(args));
        assert!(p.args(1).eq([b"wc".as_slice(), b"-l"]));
        assert_eq!(p.input(1), Some(b"file name".as_slice()));
    }

    #[test]
    fn status_expansion_and_quotes_respect_their_context() {
        let p = Pipeline::parse(br#"cmd "$?" '$?' "\z" \$?"#, 127).unwrap();
        assert!(p.args(0).eq([b"cmd".as_slice(), b"127", b"$?", b"\\z", b"$?"]));
        let p = Pipeline::parse(br#"cmd "$?" '$?' "\z" "\$?""#, 127).unwrap();
        assert!(p.args(0).eq([b"cmd".as_slice(), b"127", b"$?", b"\\z", b"$?"]));
    }

    #[test]
    fn dollar_single_quotes_decode_literal_bytes() {
        let line = br#"cmd $'two\twords' pre$'\x2a\101\'\cA\c\\'post $'' "$'a'" $'a\0ignored'b"#;
        let parsed = Pipeline::parse(line, 0).unwrap();
        let expected: [&[u8]; 6] = [b"cmd", b"two\twords", b"pre*A'\x01\x1cpost", b"", b"$'a'", b"ab"];
        assert!(parsed.args(0).eq(expected));
        assert_eq!(parse_list(br#"cmd $'unclosed\'"#), Err(Error::Incomplete));
    }

    #[test]
    fn empty_stages_unfinished_quotes_and_unavailable_operators_are_rejected() {
        for line in [b"|a".as_slice(), b"a|", b"a| |b", b"a<", b"a> |b", b"a 'b", b"a\\", b"a\0b"] {
            assert_eq!(Pipeline::parse(line, 0).err(), Some(Error::Syntax));
        }
        assert_eq!(Pipeline::parse(b"a|b|c|d|e|f|g", 0).unwrap().len(), 7);
        assert_eq!(Pipeline::parse(b"a||b", 0).err(), Some(Error::Unsupported));
        assert_eq!(Pipeline::parse(b"a << b", 0).err(), Some(Error::Unsupported));
        assert_eq!(Pipeline::parse(b"a 10>file", 0).err(), Some(Error::Limit));
        assert!(Pipeline::parse(b"\t # comment", 0).unwrap().is_empty());
    }

    #[test]
    fn keyword_continuations_preserve_quoting_and_word_boundaries() {
        for (line, word) in [(b"i\\f".as_slice(), b"if".as_slice()), (b"'if'", b"if"), (b"i\\\nfx", b"ifx")] {
            let pipeline = Pipeline::parse(line, 0).unwrap();
            assert!(pipeline.args(0).eq([word]));
        }
    }

    #[test]
    fn function_definitions_have_a_literal_name_and_deferred_body() {
        let source = br#"work ( ) { echo "$1"; } >"${missing:?call only}""#;
        let parsed = Pipeline::parse(source, 0).unwrap();
        assert_eq!(parsed.function(0, source), Some((b"work".as_slice(), &source[9..])));
        assert!(parsed.args(0).next().is_none());
        assert_eq!(parse_list(b"work()"), Err(Error::Incomplete));
        assert_eq!(parse_list(b"work()\n{ :; }"), Ok(()));
        for invalid in [b"'work'() { :; }".as_slice(), b"work() echo no", b"work(x) { :; }"] {
            assert_eq!(parse_list(invalid), Err(Error::Syntax));
        }
    }

    #[test]
    fn negation_is_reserved_only_at_the_start_of_a_pipeline() {
        let line = b"! : ! | wc";
        let parsed = Pipeline::parse(line, 0).unwrap();
        assert!(parsed.is_negated());
        assert!(parsed.args(0).eq([b":".as_slice(), b"!"]));
        assert_eq!(parsed.stage_source(0, line), b" : ! ");
        assert!(Pipeline::parse(b"! ( : )", 0).unwrap().is_negated());
        for word in [b"'!'".as_slice(), b"\\!", b"!text", b"!#"] {
            let parsed = Pipeline::parse(word, 0).unwrap();
            assert!(!parsed.is_negated());
        }
        for invalid in [b"!".as_slice(), b"! ! :", b": | ! :", b"! # comment\n:"] {
            assert_eq!(parse_list(invalid), Err(Error::Syntax));
        }
    }

    #[test]
    fn background_marker_is_unquoted_and_last_and_pid_expands_as_a_word() {
        let command = br#"cat '&' "$!" | wc 2>&1& # later"#;
        let parsed = Pipeline::parse_with_background(command, 0, Some(2_147_483_647)).unwrap();
        assert!(parsed.is_background());
        assert!(parsed.args(0).eq([b"cat".as_slice(), b"&", b"2147483647"]));
        let absent = Pipeline::parse(br#"echo $! "$!" x$!"#, 0).unwrap();
        assert!(absent.args(0).eq([b"echo".as_slice(), b"", b"x"]));
        assert!(!Pipeline::parse(br#"echo \&"#, 0).unwrap().is_background());
        assert_eq!(Pipeline::parse(b"&", 0).err(), Some(Error::Syntax));
        assert_eq!(Pipeline::parse(b"a | &", 0).err(), Some(Error::Syntax));
        assert_eq!(Pipeline::parse(b"a & b", 0).err(), Some(Error::Unsupported));
        assert_eq!(Pipeline::parse(b"a&&b", 0).err(), Some(Error::Unsupported));
    }

    #[test]
    fn command_list_preserves_pipeline_and_redirection_syntax() {
        let line = br#": || c 2>&1|d >&-&& e "&;" & wait $!; : # comment"#;
        let mut list = CommandList::new(line, None);
        let actual = core::iter::from_fn(|| list.next().unwrap())
            .map(|clause| (clause.text(line).trim_ascii(), clause.link));
        assert!(actual.eq([
            (b":".as_slice(), Link::Or),
            (b"c 2>&1|d >&-".as_slice(), Link::And),
            (br#"e "&;""#.as_slice(), Link::Background),
            (b"wait $!".as_slice(), Link::Sequence),
            (b":".as_slice(), Link::End),
        ]));
    }

    #[test]
    fn lists_validate_all_clauses_and_allow_trailing_separators() {
        for line in [b";ls".as_slice(), b":;;ls", b":; : || cat >", b"a|&b"] {
            assert_eq!(parse_list(line).err(), Some(Error::Syntax));
        }
        assert_eq!(parse_list(b": &&").err(), Some(Error::Incomplete));
        assert_eq!(parse_list(b": || # comment").err(), Some(Error::Incomplete));
        assert!(parse_list(b": && :;").is_ok());
        assert!(parse_list(b": & cat >$!").is_ok());
        assert!(parse_list(b": || cat >$!").is_ok());
        assert!(parse_list(b": & # comment").is_ok());
    }

    #[test]
    fn multiline_lexing_keeps_quoted_newlines_and_skips_operator_linebreaks() {
        let pipeline = Pipeline::parse(b"cat 'first\\\nsecond' \"line\nbreak\" | # comment\n\n wc -c", 0).unwrap();
        assert!(pipeline.args(0).eq([b"cat".as_slice(), b"first\\\nsecond", b"line\nbreak"]));
        assert!(pipeline.args(1).eq([b"wc".as_slice(), b"-c"]));
        assert!(parse_list(b": && # comment\\\n\n# another comment\n:").is_ok());
        assert_eq!(Pipeline::parse_prefix(b"cat | # comment", 0, None).err(), Some(Error::Incomplete));
        assert_eq!(Pipeline::parse_prefix(b"cat 'unterminated", 0, None).err(), Some(Error::Incomplete));
        assert_eq!(Pipeline::parse_prefix(b"cat >\n", 0, None).err(), Some(Error::Syntax));
        assert_eq!(Pipeline::parse_prefix(b"cat $\\", 0, None).err(), Some(Error::EscapedNewline));
    }

    #[test]
    fn if_branches_reserve_keywords_only_at_command_boundaries() {
        let source = b"if test ''; then 'fi'; elif :; then if :; then pwd; fi fi >out | wc";
        let pipeline = Pipeline::parse(source, 0).unwrap();
        assert_eq!(pipeline.len(), 2);
        assert_eq!(pipeline.redirections(0).next().unwrap().operand, b"out");
        let Compound::If(mut branches) = Compound::parse(pipeline.compound(0, source).unwrap(), None).unwrap()
            else { panic!("expected if stage"); };
        let first = branches.next().unwrap().unwrap();
        assert_eq!(first.condition.unwrap().trim_ascii(), b"test '';");
        assert_eq!(first.consequent.trim_ascii(), b"'fi';");
        let second = branches.next().unwrap().unwrap();
        assert_eq!(second.consequent.trim_ascii(), b"if :; then pwd; fi");
        assert!(branches.next().unwrap().is_none());
        for line in [b"cat if then elif else fi".as_slice(), b"'if' then", br"i\f then", b"ifname"] {
            assert!(Pipeline::parse(line, 0).unwrap().compound(0, line).is_none());
        }
    }

    #[test]
    fn incomplete_and_malformed_if_are_distinct_before_any_execution() {
        assert_eq!(parse_list(b":; if :; then pwd").err(), Some(Error::Incomplete));
        assert_eq!(parse_list(b"if :; then\n# comment\nfi").err(), Some(Error::Syntax));
        assert_eq!(parse_list(b"if : &&\nthen :; fi").err(), Some(Error::Syntax));
        assert_eq!(parse_list(b"if :; then :; else :; elif :; then :; fi").err(), Some(Error::Syntax));
        assert_eq!(parse_list(b"if :; then :; fi cat").err(), Some(Error::Syntax));
        let mut nested = [0; MAX_LINE];
        let mut len = 0;
        for _ in 0..=MAX_COMPOUND_DEPTH {
            nested[len..len + 11].copy_from_slice(b"if :; then ");
            len += 11;
        }
        nested[len] = b':';
        len += 1;
        for _ in 0..=MAX_COMPOUND_DEPTH {
            nested[len..len + 4].copy_from_slice(b"; fi");
            len += 4;
        }
        assert_eq!(parse_list(&nested[..len]).err(), Some(Error::Limit));
    }

    #[test]
    fn loops_share_compound_lists_and_leave_quoted_delimiters_as_words() {
        let text = b"until test ''; do if :; then cat 'done'; fi done <input | wc";
        let pipeline = Pipeline::parse(text, 0).unwrap();
        let Compound::Loop(lists) = Compound::parse(pipeline.compound(0, text).unwrap(), None).unwrap()
            else { panic!("expected loop stage"); };
        assert!(lists.until);
        assert_eq!(lists.condition.trim_ascii(), b"test '';");
        assert_eq!(lists.body.trim_ascii(), b"if :; then cat 'done'; fi");
        assert_eq!(pipeline.input(0), Some(b"input".as_slice()));
        assert!(Pipeline::parse(b"'while' do done", 0).is_ok());
        assert_eq!(parse_list(b"while :\ndo\npwd").err(), Some(Error::Incomplete));
        assert_eq!(parse_list(b"until :; do done").err(), Some(Error::Syntax));
        assert_eq!(parse_list(b"while : &&\ndo pwd; done").err(), Some(Error::Syntax));
        assert_eq!(parse_list(b"while :; do if :; then pwd; done").err(), Some(Error::Syntax));
    }

    #[test]
    fn case_selects_an_arm_and_keeps_layout_and_fall_through_separate() {
        let source = br#"case 'a*' in (nope|a"*") pwd ;& never) :; esac >out | wc"#;
        let pipeline = Pipeline::parse(source, 0).unwrap();
        let Compound::Case(mut case) = Compound::parse(pipeline.compound(0, source).unwrap(), None).unwrap()
            else { panic!("expected case stage"); };
        let mut expansion = Expansion::new(0, None);
        let subject = case.expand_subject(&mut expansion).unwrap();
        let arm = case.select(&subject, &mut expansion).unwrap().unwrap();
        assert_eq!(arm.body.trim_ascii(), b"pwd");
        assert!(arm.fall_through);
        let arm = case.next().unwrap().unwrap();
        assert_eq!(arm.body.trim_ascii(), b":;");
        assert!(!arm.fall_through);
        assert!(case.next().unwrap().is_none());
        assert_eq!(pipeline.redirections(0).next().unwrap().operand, b"out");
        assert!(parse_list(b"case x\nin\nx) :\nesac").is_ok());
        assert_eq!(parse_list(b"case x in x) :;;").err(), Some(Error::Incomplete));
        assert_eq!(parse_list(b"case x in x|\ny) :;; esac").err(), Some(Error::Syntax));
        assert_eq!(parse_list(b"case x in x) : && ;; esac").err(), Some(Error::Syntax));
        assert_eq!(parse_list(b"pwd;;").err(), Some(Error::Syntax));
    }

    #[test]
    fn positional_expansion_preserves_quoted_fields_and_splits_default_ifs() {
        use super::super::parameters::Values;
        let values: &[&[u8]] = &[b"", b"a b", b"c", b""];
        let mut context = Expansion { values: Values::Initial(values), ..Expansion::new(0, None) };
        let mut pipeline = Pipeline::empty();
        pipeline.load_single(br#"prog pre"$@"post "$*" $@ "${02}" $31"#, &mut context).unwrap();
        assert!(pipeline.args(0).eq([
            b"prog".as_slice(), b"pre", b"a b", b"c", b"post", b" a b c ", b"a", b"b", b"c", b"a b", b"c1",
        ]));
        pipeline.load_single(br#"prog "$@" ""$@ pre"${@}"post "$*" "$9" $9"#, &mut Expansion::new(0, None)).unwrap();
        assert!(pipeline.args(0).eq([b"prog".as_slice(), b"", b"prepost", b"", b""]));
        pipeline.load_single(br#"prog ${#} "$-" "$$" "$1" >"$2""#,
            &mut Expansion { noclobber: true, interactive: true, pid: 75, ..context }).unwrap();
        assert!(pipeline.args(0).eq([b"prog".as_slice(), b"4", b"Ci", b"75", b""]));
        assert_eq!(pipeline.input(0), None);
        assert_eq!(pipeline.redirections(0).next().unwrap().operand, b"a b");
    }

    #[test]
    fn substring_expansion_honors_pattern_quoting_and_cardinality() {
        use super::super::{parameters::Values, variables::Variables};
        let mut edited = Edits::new();
        let mut vars = Variables::new(&[], &mut edited);
        for (name, value) in [
            (b"FILE".as_slice(), b"/one/two/file.tar.gz".as_slice()),
            (b"STAR", b"*head"),
            (b"BRACE", b"a}b"),
            (b"PREFIX", b"pre-*"),
            (b"ITEM", b"pre-value"),
            (b"FIELDS", b"prefix:a::b"),
            (b"IFS", b":"),
        ] {
            assert!(vars.assign(name, value, false).is_ok());
        }
        let parameters: &[&[u8]] = &[b"".as_slice(); 10];
        let mut context = Expansion {
            variables: Bindings::Read(vars.view()), values: Values::Initial(parameters), ..Expansion::new(42, None)
        };
        let mut pipeline = Pipeline::empty();
        pipeline.load_single(
            br#"prog "${#FILE}" "${FILE#*/}" "${FILE##*/}" "${FILE%.*}" "${FILE%%.*}" "${#10}" "${#?}" "${#UNSET}""#,
            &mut context,
        ).unwrap();
        assert!(pipeline.args(0).eq([
            b"prog".as_slice(), b"20", b"one/two/file.tar.gz", b"file.tar.gz", b"/one/two/file.tar",
            b"/one/two/file", b"0", b"2", b"0",
        ]));
        pipeline.load_single(
            br#"prog "${STAR#*}" "${STAR#"*"}" "${STAR##*}" "${BRACE#*\}}" "${BRACE#'a}'}" "${BRACE#}" "${ITEM#${PREFIX%?}}" ${FIELDS#*:}"#,
            &mut context,
        ).unwrap();
        assert!(pipeline.args(0).eq([
            b"prog".as_slice(), b"*head", b"head", b"", b"b", b"b", b"a}b", b"value", b"a", b"", b"b",
        ]));
        assert!(matches!(
            pipeline.load_prefix(b"prog ${ITEM#${PREFIX%?}", &mut context),
            Err(Error::Incomplete),
        ));
    }

    #[test]
    fn default_parameter_words_choose_lazily_and_keep_quoted_fields() {
        use super::super::{parameters::Values, variables::Variables};
        let mut edited = Edits::new();
        let mut vars = Variables::new(&[], &mut edited);
        assert!(vars.assign(b"SET", b"green", false).is_ok());
        assert!(vars.assign(b"EMPTY", b"", false).is_ok());
        assert!(vars.assign(b"IFS", b" ,", false).is_ok());
        let values: &[&[u8]] = &[b"", b"two words"];
        let mut context = Expansion { variables: Bindings::Read(vars.view()), values: Values::Initial(values),
            ..Expansion::new(0, None) };
        let mut pipeline = Pipeline::empty();
        pipeline.load_single(
            br#"prog "${U-f}" "${EMPTY-f}" "${EMPTY:-f}" "${SET:-f}" "${U+other}" "${EMPTY+other}" "${EMPTY:+other}" "${2:+other}" "${1-word}" "${1:-word}""#,
            &mut context,
        ).unwrap();
        assert!(pipeline.args(0).eq([
            b"prog".as_slice(), b"f", b"", b"f", b"green", b"", b"other", b"", b"other", b"", b"word",
        ]));
        pipeline.load_single(
            br#"prog "${SET:-$(printf '%s' '}')}" "${U:+$((1+2))}" "x${U:-${SET}}y" "${U:-a\}b}" pre${U:-left , right}post ${U:-"keep,as one"} ${U:-''} "${U:-$@}""#,
            &mut context,
        ).unwrap();
        assert!(pipeline.args(0).eq([
            b"prog".as_slice(), b"green", b"", b"xgreeny", b"a}b", b"preleft", b"rightpost",
            b"keep,as one", b"", b"", b"two words",
        ]));
        pipeline.load_single(
            br#"prog before ${U:-${V:-"$@"}} after"#,
            &mut Expansion::new(0, None),
        ).unwrap();
        assert!(pipeline.args(0).eq([b"prog".as_slice(), b"before", b"after"]));
        assert!(matches!(
            pipeline.load_prefix(br#"prog ${SET:-${U:-foo}"#, &mut context),
            Err(Error::Incomplete),
        ));
        assert_eq!(pipeline.load_single(b"prog ${U:-$(echo nope)}", &mut context), Err(Error::Parameter));
    }

    #[test]
    fn here_documents_stay_with_their_redirections_across_command_boundaries() {
        let source = b"cat <<A; cat 3<<-$\\\n'B' <&3\nfirst\nA\n\t$literal\n\tB\ncat";
        let documents = Documents::new(source);
        let here = Some(documents.root());
        CommandList::new(source, here).validate().unwrap();
        let mut list = CommandList::new(source, here);
        let mut pipeline = Pipeline::empty();
        for (value, literal, fd) in [(b"first\n".as_slice(), false, 0), (b"$literal\n", true, 3)] {
            let command = list.next().unwrap().unwrap().text(source);
            pipeline.load_single(command, &mut Expansion::syntax_at(0, here)).unwrap();
            let (redirect, key) = pipeline.redirects(0, None).next().unwrap();
            assert_eq!(redirect.fd, fd);
            let body = here.unwrap().body(key.unwrap()).unwrap();
            assert_eq!(body.literal, literal);
            assert_eq!(body.normalize().unwrap(), value);
        }
        assert_eq!(list.next().unwrap().unwrap().text(source), b"cat");
        assert!(list.next().unwrap().is_none());
        for (source, error) in [
            (b"cat <<EOF\nnot yet".as_slice(), Error::Incomplete),
            (b"cat <<A <<''\nA", Error::Incomplete),
            (b"cat <<# comment", Error::Syntax),
        ] {
            let documents = Documents::new(source);
            assert_eq!(CommandList::new(source, Some(documents.root())).validate(), Err(error));
        }
        let source = b"cat <<A <<''\nA\n";
        let documents = Documents::new(source);
        assert_eq!(CommandList::new(source, Some(documents.root())).validate(), Ok(()));
    }

    #[test]
    fn command_substitution_uses_shell_grammar_and_tracks_status() {
        use crate::shell::parameters::{CaptureContext, CommandCapture};
        struct Stub;
        impl CommandCapture for Stub {
            fn run(&mut self, _: CaptureContext<'_, '_>, source: &[u8], output: &mut Output<'_>) -> Result<(usize, u8), Error> {
                match source.trim_ascii() {
                    b"case x in x) :;; esac" => {
                        output.write(0, b"a b")?;
                        Ok((3, 7))
                    }
                    b"test $value" => {
                        output.write(0, b"q")?;
                        Ok((1, 9))
                    }
                    _ => panic!("unexpected source: {source:?}"),
                }
            }
        }
        let mut stub = Stub;
        let mut context = Expansion { capture: Some(&mut stub), ..Expansion::new(0, None) };
        let mut pipeline = Pipeline::empty();
        pipeline.load_single(br#"prog "$(case x in x) :;; esac)" "`test \$value`""#,
                             &mut context).unwrap();
        assert!(pipeline.args(0).eq([b"prog".as_slice(), b"a b", b"q"]));
        assert_eq!(pipeline.stages[0].capture_status, Some(9));
        assert_eq!(parse_list(b"prog $(case x in x) :;; esac"), Err(Error::Incomplete));
        assert_eq!(parse_list(b"prog $(test (x))"), Err(Error::Syntax));
        assert_eq!(parse_list(b"prog $(A=$(A=$(A=$(A=$(A=$(A=$(:)))))))"), Err(Error::Limit));
    }

    #[test]
    fn tilde_keeps_paths_literal_and_uses_assignment_boundaries() {
        use super::super::variables::Variables;
        let mut edited = Edits::new();
        let mut vars = Variables::new(&[], &mut edited);
        assert!(vars.assign(b"HOME", b"/home space/*/", false).is_ok());
        let mut context = Expansion {
            variables: Bindings::Read(vars.view()),
            user_home: Some(|login, output| {
                if login != b"builder" {
                    return Ok(None);
                }
                let path = b"/usr/home space";
                output[..path.len()].copy_from_slice(path);
                Ok(Some(path.len()))
            }),
            ..Expansion::new(0, None)
        };
        let mut pipeline = Pipeline::empty();
        pipeline.load_single(
            br#"prog ~ ~/x "~" \~ ~builder ~unknown ~"builder" mid:~ ${U:-~} "${U:-~}""#,
            &mut context,
        ).unwrap();
        assert!(pipeline.args(0).eq([
            b"prog".as_slice(), b"/home space/*/", b"/home space/*/x", b"~", b"~",
            b"/usr/home space", b"~unknown", b"~builder", b"mid:~", b"/home space/*/", b"~",
        ]));
        let mut output = Vec::new();
        let (_, value, _) = assignment(br#"V=~:~builder/x:"~":p\:~"#, &mut context, &mut output).unwrap();
        assert_eq!(value, b"/home space/*/:/usr/home space/x:~:p:~");
        pipeline.load_single(b"export V=~:~builder/x", &mut context).unwrap();
        let value = pipeline.stages[0].end - 1;
        let word = pipeline.words[value];
        assert!((word.start..word.end)
            .all(|at| pipeline.quoted[at / 8] & (1 << (at % 8)) != 0));
        assert!(pipeline.args(0).eq([b"export".as_slice(), b"V=/home space/*/:/usr/home space/x"]));
    }

    #[test]
    fn default_assignments_store_unsplit_values_and_update_later_expansions() {
        use super::super::variables::Variables;
        let mut edited = Edits::new();
        let mut vars = Variables::new(&[], &mut edited);
        assert!(vars.assign(b"IFS", b":", false).is_ok());
        let mut context = Expansion {
            variables: vars.writable(None),
            ..Expansion::new(0, None)
        };
        let mut pipeline = Pipeline::empty();
        pipeline.load_single(
            br#"prog ${U:="a:b"} "$U" "${X:=left ${Y:=right}}" "$Y" ${Z=""} "${Z+set}""#,
            &mut context,
        ).unwrap();
        assert!(pipeline.args(0).eq([b"prog".as_slice(), b"a", b"b", b"a:b", b"left right", b"right", b"set"]));
        assert_eq!(vars.view().value(b"Z"), Some(b"".as_slice()));
    }

    #[test]
    fn required_parameters_expand_only_the_selected_diagnostic() {
        use super::super::variables::Variables;
        let mut edited = Edits::new();
        let mut vars = Variables::new(&[], &mut edited);
        assert!(vars.assign(b"VALUE", b"red", false).is_ok());
        assert!(vars.assign(b"EMPTY", b"", false).is_ok());
        assert!(vars.assign(b"IFS", b": ", false).is_ok());
        let mut context = Expansion {
            variables: Bindings::Read(vars.view()),
            parameter_error: Some(|name, message| {
                assert_eq!(name, b"MISSING");
                assert_eq!(message, b"missing: red *");
            }),
            ..Expansion::new(0, None)
        };
        let mut pipeline = Pipeline::empty();
        pipeline.load_single(br#"prog "${EMPTY?unexpected}" ${VALUE:?$(unsupported)}"#, &mut context).unwrap();
        assert!(pipeline.args(0).eq([b"prog".as_slice(), b"", b"red"]));
        assert_eq!(
            pipeline.load_single(br#"prog ${MISSING:?missing: ${VALUE} "*"}"#, &mut context),
            Err(Error::Parameter),
        );
        let source = br#"prog 'a | b' | prog "${MISSING:?\}}" "#;
        pipeline.load_single(source, &mut Expansion::syntax()).unwrap();
        assert_eq!(pipeline.stage_source(0, source).trim_ascii(), br#"prog 'a | b'"#);
        assert_eq!(pipeline.stage_source(1, source).trim_ascii(), br#"prog "${MISSING:?\}}""#);
    }

    #[test]
    fn assignments_and_expanded_fields_keep_their_processing_context() {
        use super::super::variables::Variables;
        let mut edited = Edits::new();
        let mut vars = Variables::new(&[], &mut edited);
        assert!(vars.assign(b"M", b" a , ,b , ", false).is_ok());
        assert!(vars.assign(b"IFS", b" ,", false).is_ok());
        let mut context = Expansion { variables: Bindings::Read(vars.view()), ..Expansion::new(0, None) };
        let mut pipeline = Pipeline::empty();
        let text = br#"A=$M B="a b" export NAME=$M"$A" C=plain"#;
        pipeline.load_single(text, &mut context).unwrap();
        assert!(pipeline.assignments(0, text).eq([b"A=$M".as_slice(), br#"B="a b""#]));
        assert!(pipeline.args(0).eq([b"export".as_slice(), b"NAME= a , ,b , ", b"C=plain"]));
        pipeline.load_single(b"prog $M pre${M}post", &mut context).unwrap();
        assert!(pipeline.args(0).eq([
            b"prog".as_slice(), b"a", b"", b"b", b"pre", b"a", b"", b"b", b"post",
        ]));
        let text = b"A=literal* B=$M 2>/errors | C=next";
        pipeline.load_single(text, &mut context).unwrap();
        assert!(pipeline.args(0).next().is_none());
        assert!(pipeline.assignments(1, text).eq([b"C=next".as_slice()]));
        let mut output = Vec::new();
        let (_, value, _) = assignment(b"B=$M", &mut context, &mut output).unwrap();
        assert_eq!(value, b" a , ,b , ");
    }

    #[test]
    fn for_header_and_expanded_items_follow_their_distinct_rules() {
        use super::super::parameters::Values;
        use for_loop::ForItems;
        let text = b"for item\nin one '' \"$@\"; do pwd\ndone >output";
        let pipeline = Pipeline::parse(text, 0).unwrap();
        let Compound::For(spec) = Compound::parse(pipeline.compound(0, text).unwrap(), None).unwrap()
            else { panic!("expected for stage"); };
        assert_eq!(spec.name, b"item");
        assert_eq!(spec.body.trim_ascii(), b"pwd");
        let mut items = ForItems::new();
        let mut context = Expansion {
            values: Values::Initial(&[b"two words", b""]), ..Expansion::new(0, None)
        };
        items.load(spec.words, &mut context, None).unwrap();
        assert!(items.values().eq([b"one".as_slice(), b"", b"two words", b""]));
        assert_eq!(pipeline.redirections(0).next().unwrap().operand, b"output");
        assert!(parse_list(b"for item do :; done").is_ok());
        assert!(parse_list(b"for item in ; do :; done").is_ok());
        assert!(parse_list(b"for item in words # comment\ndo :; done").is_ok());
        assert_eq!(parse_list(b"for item in words").err(), Some(Error::Incomplete));
        assert_eq!(parse_list(b"for item\n; do :; done").err(), Some(Error::Syntax));
        assert_eq!(parse_list(b"for 'item' in words; do :; done").err(), Some(Error::Syntax));
        assert_eq!(parse_list(b"for item in a | b; do :; done").err(), Some(Error::Syntax));
        let values = [&b""[..]; 128];
        let mut context = Expansion { values: Values::Initial(&values), ..context };
        items.load(None, &mut context, None).unwrap();
        assert_eq!(items.values().count(), 128);
        items.load(Some(br#""$@""#), &mut context, None).unwrap();
        assert_eq!(items.values().count(), 128);
    }

    #[test]
    fn braces_and_parentheses_use_different_delimiter_rules() {
        let source = br#"(test ")") | { cat; } >output"#;
        let pipeline = Pipeline::parse(source, 0).unwrap();
        assert_eq!(pipeline.len(), 2);
        let Compound::Group(body) = Compound::parse(pipeline.compound(0, source).unwrap(), None).unwrap()
            else { panic!("expected subshell stage"); };
        assert_eq!(body, br#"test ")""#);
        let Compound::Group(body) = Compound::parse(pipeline.compound(1, source).unwrap(), None).unwrap()
            else { panic!("expected brace stage"); };
        assert_eq!(body.trim_ascii(), b"cat;");
        assert_eq!(pipeline.redirections(1).next().unwrap().operand, b"output");
        assert!(parse_list(b"{ if :; then :; fi }").is_ok());
        assert!(parse_list(b"case yes in yes) (pwd);; esac").is_ok());
        assert!(parse_list(b"(test [)").is_ok());
        assert!(Pipeline::parse(b"cat {name} '}'", 0).unwrap().args(0).eq([b"cat".as_slice(), b"{name}", b"}"]));
        assert_eq!(parse_list(b"{ pwd }").err(), Some(Error::Incomplete));
        assert_eq!(parse_list(b"(pwd").err(), Some(Error::Incomplete));
        for line in [b"()".as_slice(), b"{ }", b"pwd)", b"(cat | )", b"{ (pwd; }", b"(pwd && )"] {
            assert_eq!(parse_list(line).err(), Some(Error::Syntax));
        }
        assert!(parse_list(b"cat $(pwd)").is_ok());
    }

    #[test]
    fn redirections_preserve_order_and_only_take_adjacent_unquoted_fd_prefixes() {
        use RedirectKind::*;
        let shorthand = |fd, kind, operand| Redirection { fd, kind, operand };
        let p = Pipeline::parse(br#"a 2 >/tmp/first '2'>/tmp/second \2>/tmp/third 2>&1>>file|3<>in <&3 >&- >|out"#, 0).unwrap();
        assert!(p.args(0).eq([b"a".as_slice(), b"2", b"2", b"2"]));
        assert!(p.args(1).next().is_none());
        assert!(p.redirections(0).eq([
            shorthand(1, Output, b"/tmp/first".as_slice()),
            shorthand(1, Output, b"/tmp/second"),
            shorthand(1, Output, b"/tmp/third"),
            shorthand(2, DuplicateOutput, b"1"),
            shorthand(1, Append, b"file"),
        ]));
        assert!(p.redirections(1).eq([
            shorthand(3, ReadWrite, b"in"),
            shorthand(0, DuplicateInput, b"3"),
            shorthand(1, DuplicateOutput, b"-"),
            shorthand(1, Clobber, b"out"),
        ]));
        assert_eq!(descriptor_number(b"0009"), Some(9));
        assert_eq!(descriptor_number(b"42949672960"), None);
        assert_eq!(descriptor_number(b""), None);
    }
}
