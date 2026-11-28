//! The shell parser is independent of process and file descriptor operations.
mod case;
mod conditional;
#[cfg(any(target_arch = "dcpu32", test))]
mod pattern;
#[cfg(target_arch = "dcpu32")]
pub(super) use case::CaseArms;

use conditional::{Keyword, MAX_COMPOUND_DEPTH};
#[cfg(any(target_arch = "dcpu32", test))]
pub(super) use conditional::Compound;
#[cfg(target_arch = "dcpu32")]
pub(super) use conditional::LoopLists;

pub const MAX_LINE: usize = 1024;
pub const MAX_STAGES: usize = 6;
pub(super) const MAX_ARGS: usize = 64;
const MAX_REDIRECTIONS: usize = 32;
pub(super) const REDIRECT_FDS: usize = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Syntax,
    Limit,
    Unsupported,
    Incomplete,
    EscapedNewline,
}

#[derive(Clone, Copy)]
struct Word {
    start: usize,
    end: usize,
}

impl Word {
    const EMPTY: Self = Self { start: 0, end: 0 };

    fn get(self, text: &[u8]) -> &[u8] {
        &text[self.start..self.end]
    }
}

#[derive(Clone, Copy)]
struct Stage {
    first: usize,
    end: usize,
    first_redirect: usize,
    end_redirect: usize,
    compound: (u16, u16),
}

impl Stage {
    const EMPTY: Self = Self { first: 0, end: 0, first_redirect: 0, end_redirect: 0, compound: (0, 0) };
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
}

#[derive(Clone, Copy)]
struct RedirectWord {
    fd: i32,
    kind: RedirectKind,
    operand: Word,
}

impl RedirectWord {
    const EMPTY: Self = Self { fd: 0, kind: RedirectKind::Input, operand: Word::EMPTY };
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

    #[cfg(target_arch = "dcpu32")]
    pub(super) fn allows(self, status: u8) -> bool {
        match self {
            Self::And => status == 0,
            Self::Or => status != 0,
            _ => true,
        }
    }
}

pub(super) struct Boundary {
    #[cfg_attr(not(any(target_arch = "dcpu32", test)), allow(dead_code))]
    pub end: usize,
    pub next: usize,
    pub link: Link,
    #[cfg_attr(not(any(target_arch = "dcpu32", test)), allow(dead_code))]
    present: bool,
}

impl Boundary {
    pub(super) fn ends_line(&self, line: &[u8]) -> bool {
        if self.link == Link::End {
            return true;
        }
        !self.link.conditional() && skip_layout(line, self.next, true) == line.len()
    }
}

#[cfg(any(target_arch = "dcpu32", test))]
#[derive(Clone, Copy)]
pub(super) struct Clause {
    start: u16,
    end: u16,
    pub link: Link,
}

#[cfg(any(target_arch = "dcpu32", test))]
impl Clause {
    pub(super) fn text(self, line: &[u8]) -> &[u8] {
        &line[self.start as usize..self.end as usize]
    }

    #[cfg(target_arch = "dcpu32")]
    pub(super) fn through(self, last: Self, line: &[u8]) -> &[u8] {
        &line[self.start as usize..last.end as usize]
    }
}

// Walk the validated source instead of retaining a worst-case clause array
// on the guest stack for each nested compound command.
#[cfg(any(target_arch = "dcpu32", test))]
#[derive(Clone, Copy)]
pub(super) struct CommandList<'a> {
    source: &'a [u8],
    at: usize,
    previous: Link,
    finished: bool,
}

#[cfg(any(target_arch = "dcpu32", test))]
impl<'a> CommandList<'a> {
    pub(super) fn new(source: &'a [u8]) -> Self {
        Self { source, at: 0, previous: Link::End, finished: false }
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
        let boundary = Pipeline::validated_boundary(tail, 0)?;
        if !boundary.present {
            if self.previous.conditional() {
                return Err(Error::Incomplete);
            }
            self.finished = true;
            return Ok(None);
        }
        self.at += boundary.next;
        self.previous = boundary.link;
        self.finished = boundary.ends_line(tail);
        Ok(Some(Clause {
            start: start as u16,
            end: (start + boundary.end) as u16,
            link: boundary.link,
        }))
    }
}

pub struct Pipeline {
    text: [u8; MAX_LINE],
    words: [Word; MAX_ARGS],
    redirects: [RedirectWord; MAX_REDIRECTIONS],
    stages: [Stage; MAX_STAGES],
    len: usize,
    background_end: Option<usize>,
}

impl Pipeline {
    pub(super) const fn empty() -> Self {
        Self {
            text: [0; MAX_LINE],
            words: [Word::EMPTY; MAX_ARGS],
            redirects: [RedirectWord::EMPTY; MAX_REDIRECTIONS],
            stages: [Stage::EMPTY; MAX_STAGES],
            len: 0,
            background_end: None,
        }
    }

    pub fn parse(line: &[u8], status: u8) -> Result<Self, Error> {
        Self::parse_with_background(line, status, None)
    }

    pub(super) fn parse_with_background(
        line: &[u8], status: u8, last_background: Option<i32>,
    ) -> Result<Self, Error> {
        let mut pipeline = Self::empty();
        pipeline.load_single(line, status, last_background)?;
        Ok(pipeline)
    }

    pub(super) fn load_single(
        &mut self, line: &[u8], status: u8, last_background: Option<i32>,
    ) -> Result<(), Error> {
        let boundary = self.load_prefix(line, status, last_background).map_err(|error| {
            match error {
                Error::Incomplete | Error::EscapedNewline => Error::Syntax,
                error => error,
            }
        })?;
        if boundary.link == Link::End || (boundary.link == Link::Background && boundary.ends_line(line)) {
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
        let boundary = pipeline.load_prefix(line, status, last_background)?;
        Ok((pipeline, boundary))
    }

    pub(super) fn load_prefix(
        &mut self, line: &[u8], status: u8, last_background: Option<i32>,
    ) -> Result<Boundary, Error> {
        self.parse_prefix_depth(line, status, last_background, 0)
    }

    #[inline(never)]
    fn validated_boundary(line: &[u8], depth: u8) -> Result<Boundary, Error> {
        Self::empty().parse_prefix_depth(line, 0, Some(1), depth)
    }

    #[inline(never)]
    fn parse_prefix_depth(
        &mut self, line: &[u8], status: u8, last_background: Option<i32>, depth: u8,
    ) -> Result<Boundary, Error> {
        if line.len() > MAX_LINE {
            return Err(Error::Limit);
        }
        self.len = 0;
        let mut lexer = Lexer { line, at: 0, used: 0, status, last_background };
        let mut args = 0;
        let mut stage = Stage::EMPTY;
        let mut present = false;
        let boundary = loop {
            lexer.at = skip_layout(line, lexer.at, !present);
            let compound = stage.compound.1 != 0;
            if !present {
                if let Some((keyword, after_word)) = Keyword::at(line, lexer.at) {
                    if !keyword.opens_compound() {
                        return Err(Error::Syntax);
                    }
                    if depth == MAX_COMPOUND_DEPTH {
                        return Err(Error::Limit);
                    }
                    let start = lexer.at;
                    lexer.at = conditional::end(line, keyword, after_word, depth + 1)?;
                    stage.compound = (start as u16, lexer.at as u16);
                    present = true;
                    continue;
                }
            }
            let token = if compound && depth != 0
                && Keyword::at(line, lexer.at).is_some_and(|(word, _)| !word.opens_compound())
            {
                // A nested compound command can end just before its parent's reserved word.
                Token::Boundary(Link::End, lexer.at)
            } else {
                lexer.next(&mut self.text, true)?
            };
            match token {
                Token::Word(_) | Token::Absent if compound => return Err(Error::Syntax),
                Token::Word(word) => {
                    *self.words.get_mut(args).ok_or(Error::Limit)? = word;
                    args += 1;
                    stage.end = args;
                    present = true;
                }
                Token::Absent => present = true,
                Token::Redirect { fd, kind } => {
                    lexer.at = skip_layout(line, lexer.at, false);
                    let Token::Word(operand) = lexer.next(&mut self.text, false)? else {
                        return Err(Error::Syntax);
                    };
                    *self.redirects.get_mut(stage.end_redirect).ok_or(Error::Limit)? =
                        RedirectWord { fd, kind, operand };
                    stage.end_redirect += 1;
                    present = true;
                }
                token @ (Token::Pipe | Token::Boundary(_, _)) => {
                    if present {
                        *self.stages.get_mut(self.len).ok_or(Error::Limit)? = stage;
                        self.len += 1;
                    } else if matches!(token, Token::Boundary(Link::End, _)) {
                        if self.len != 0 {
                            return Err(Error::Incomplete);
                        }
                    } else {
                        return Err(Error::Syntax);
                    }
                    match token {
                        Token::Boundary(link, end) => {
                            self.background_end = (link == Link::Background).then_some(end);
                            break Boundary { end, next: lexer.at, link, present: self.len != 0 };
                        }
                        _ => {
                            stage = Stage {
                                first: args, end: args,
                                first_redirect: stage.end_redirect, end_redirect: stage.end_redirect,
                                compound: (0, 0),
                            };
                            present = false;
                        }
                    }
                }
            }
        };
        Ok(boundary)
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn is_background(&self) -> bool {
        self.background_end.is_some()
    }

    #[cfg(any(target_arch = "dcpu32", test))]
    pub(super) fn compound<'a>(&self, index: usize, source: &'a [u8]) -> Option<&'a [u8]> {
        let (start, end) = self.stages[index].compound;
        (end != 0).then(|| &source[usize::from(start)..usize::from(end)])
    }

    pub fn args(&self, index: usize) -> impl ExactSizeIterator<Item = &[u8]> {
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
        let stage = self.stages[index];
        self.redirects[stage.first_redirect..stage.end_redirect].iter().map(|redirect| Redirection {
            fd: redirect.fd,
            kind: redirect.kind,
            operand: redirect.operand.get(&self.text),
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
    Absent,
    Pipe,
    Boundary(Link, usize),
    Redirect { fd: i32, kind: RedirectKind },
}

struct Lexer<'a> {
    line: &'a [u8],
    at: usize,
    used: usize,
    status: u8,
    last_background: Option<i32>,
}

fn word_break(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'|' | b'&' | b';' | b'<' | b'>')
}

fn skip_layout(line: &[u8], mut at: usize, linebreak: bool) -> usize {
    loop {
        match line.get(at) {
            Some(b' ' | b'\t') => at += 1,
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

impl Lexer<'_> {
    fn next(&mut self, data: &mut [u8], allow_fd_prefix: bool) -> Result<Token, Error> {
        let mut fd = None;
        if allow_fd_prefix {
            let digits = self.line[self.at..].iter().take_while(|digit| digit.is_ascii_digit()).count();
            let end = self.at + digits;
            if digits != 0 && matches!(self.line.get(end), Some(b'<' | b'>')) {
                fd = Some(descriptor_number(&self.line[self.at..end]).ok_or(Error::Limit)?);
                self.at = end;
            }
        }
        let end = self.at;
        match self.peek() {
            None => return Ok(Token::Boundary(Link::End, end)),
            Some(b'#' | b'\n') => {
                if self.peek() == Some(b'#') {
                    self.at = comment_end(self.line, self.at);
                }
                let link = if self.peek() == Some(b'\n') {
                    self.at += 1;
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
                if self.peek() == Some(symbol) {
                    self.at += 1;
                    let link = if symbol == b'&' { Link::And } else { Link::Or };
                    return Ok(Token::Boundary(link, end));
                }
                return Ok(if symbol == b'|' { Token::Pipe } else { Token::Boundary(Link::Background, end) });
            }
            Some(operator @ (b'<' | b'>')) => return self.redirect(operator, fd),
            _ => (),
        }
        self.word::<false>(data, None)
    }

    fn word<const CASE: bool>(
        &mut self, data: &mut [u8], mut quoted_bits: Option<&mut [u8]>,
    ) -> Result<Token, Error> {
        let start = self.used;
        let mut quote = 0;
        let mut quoted = false;
        while let Some(byte) = self.peek() {
            if byte == 0 {
                return Err(Error::Syntax);
            }
            if quote == 0 && (word_break(byte) || (CASE && matches!(byte, b'(' | b')'))) {
                break;
            }
            let first_output = self.used;
            let literal = CASE && (quote != 0 || byte == b'\\');
            self.at += 1;
            match byte {
                b'\'' | b'"' if quote == 0 => {
                    quote = byte;
                    quoted = true;
                }
                b'\'' | b'"' if quote == byte => quote = 0,
                b'\\' if quote != b'\'' => {
                    let escaped = self.peek().ok_or(Error::EscapedNewline)?;
                    if escaped == b'\n' {
                        self.at += 1;
                    } else if escaped == 0 {
                        return Err(Error::Syntax);
                    } else if quote == 0 || matches!(escaped, b'"' | b'\\' | b'$' | b'`') {
                        self.at += 1;
                        self.push(data, escaped)?;
                    } else {
                        self.push(data, byte)?;
                    }
                }
                b'$' if quote != b'\'' => {
                    if self.line[self.at..] == *b"\\" {
                        return Err(Error::EscapedNewline);
                    }
                    let parameter = self.peek();
                    self.at += 1;
                    match parameter {
                        Some(b'?') => self.expand_status(data)?,
                        Some(b'!') => self.expand_background(data)?,
                        _ => return Err(Error::Unsupported),
                    }
                }
                b'`' if quote != b'\'' => return Err(Error::Unsupported),
                b'(' | b')' | b'*' | b'?' if quote == 0 && !CASE => return Err(Error::Unsupported),
                // A lone '[' is an ordinary shell word, including the test
                // command name. Bracket patterns still require globbing.
                b'[' if quote == 0 && !CASE && !matches!(self.peek(),
                    None | Some(b' ' | b'\t' | b'\n' | b'|' | b'&' | b';' | b'<' | b'>'))
                    && self.line.get(self.at..) != Some(b"\\".as_slice()) => return Err(Error::Unsupported),
                _ => self.push(data, byte)?,
            }
            if literal {
                if let Some(bits) = quoted_bits.as_deref_mut() {
                    for at in first_output..self.used {
                        bits[at / 8] |= 1 << (at % 8);
                    }
                }
            }
        }
        if quote != 0 {
            return Err(Error::Incomplete);
        }
        if self.used == start && !quoted {
            return Ok(Token::Absent);
        }
        Ok(Token::Word(Word { start, end: self.used }))
    }

    fn redirect(&mut self, operator: u8, fd: Option<i32>) -> Result<Token, Error> {
        use RedirectKind::*;
        self.at += 1;
        let kind = match (operator, self.peek()) {
            (b'<', Some(b'<')) => return Err(Error::Unsupported),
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
        let fd = fd.unwrap_or(i32::from(operator == b'>'));
        Ok(Token::Redirect { fd, kind })
    }

    fn peek(&self) -> Option<u8> {
        self.line.get(self.at).copied()
    }

    fn push(&mut self, data: &mut [u8], byte: u8) -> Result<(), Error> {
        *data.get_mut(self.used).ok_or(Error::Limit)? = byte;
        self.used += 1;
        Ok(())
    }

    fn expand_background(&mut self, data: &mut [u8]) -> Result<(), Error> {
        let Some(pid) = self.last_background else { return Ok(()); };
        let mut pid = pid as u32;
        let mut digits = [0; 10];
        let mut start = digits.len();
        loop {
            start -= 1;
            digits[start] = b'0' + (pid % 10) as u8;
            pid /= 10;
            if pid == 0 {
                break;
            }
        }
        for &digit in &digits[start..] {
            self.push(data, digit)?;
        }
        Ok(())
    }

    fn expand_status(&mut self, data: &mut [u8]) -> Result<(), Error> {
        if self.status >= 100 {
            self.push(data, b'0' + self.status / 100)?;
        }
        if self.status >= 10 {
            self.push(data, b'0' + self.status / 10 % 10)?;
        }
        self.push(data, b'0' + self.status % 10)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_list(line: &[u8]) -> Result<(), Error> {
        CommandList::new(line).validate()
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
        let p = Pipeline::parse(br#"cmd "$?" '$?' "\z" \$?"#, 127);
        assert_eq!(p.err(), Some(Error::Unsupported));
        let p = Pipeline::parse(br#"cmd "$?" '$?' "\z" "\$?""#, 127).unwrap();
        assert!(p.args(0).eq([b"cmd".as_slice(), b"127", b"$?", b"\\z", b"$?"]));
    }

    #[test]
    fn empty_stages_unfinished_quotes_and_unavailable_operators_are_rejected() {
        for line in [b"|a".as_slice(), b"a|", b"a| |b", b"a<", b"a> |b", b"a 'b", b"a\\", b"a\0b"] {
            assert_eq!(Pipeline::parse(line, 0).err(), Some(Error::Syntax));
        }
        assert_eq!(Pipeline::parse(b"a|b|c|d|e|f|g", 0).err(), Some(Error::Limit));
        assert_eq!(Pipeline::parse(b"a||b", 0).err(), Some(Error::Unsupported));
        assert_eq!(Pipeline::parse(b"a << b", 0).err(), Some(Error::Unsupported));
        assert_eq!(Pipeline::parse(b"a 10>file", 0).err(), Some(Error::Limit));
        assert!(Pipeline::parse(b"\t # comment", 0).unwrap().is_empty());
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
        let mut list = CommandList::new(line);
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
        let Compound::If(mut branches) = Compound::parse(pipeline.compound(0, source).unwrap()).unwrap()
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
        let Compound::Loop(lists) = Compound::parse(pipeline.compound(0, text).unwrap()).unwrap()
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
        let Compound::Case(mut case) = Compound::parse(pipeline.compound(0, source).unwrap()).unwrap()
            else { panic!("expected case stage"); };
        let arm = case.select(0, None).unwrap().unwrap();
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
