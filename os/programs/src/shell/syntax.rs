//! The shell parser is independent of process and file descriptor operations.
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
}

impl Stage {
    const EMPTY: Self = Self { first: 0, end: 0, first_redirect: 0, end_redirect: 0 };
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
}

impl Boundary {
    pub(super) fn ends_line(&self, line: &[u8]) -> bool {
        if self.link == Link::End {
            return true;
        }
        let tail = line[self.next..].trim_ascii_start();
        !self.link.conditional() && (tail.is_empty() || tail.starts_with(b"#"))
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
    const EMPTY: Self = Self { start: 0, end: 0, link: Link::End };

    pub(super) fn text(self, line: &[u8]) -> &[u8] {
        &line[self.start as usize..self.end as usize]
    }

    #[cfg(target_arch = "dcpu32")]
    pub(super) fn through(self, last: Self, line: &[u8]) -> &[u8] {
        &line[self.start as usize..last.end as usize]
    }
}

// The shortest list has one byte per command and one per separator.
#[cfg(any(target_arch = "dcpu32", test))]
const MAX_CLAUSES: usize = MAX_LINE.div_ceil(2);

#[cfg(any(target_arch = "dcpu32", test))]
pub(super) struct CommandList {
    clauses: [Clause; MAX_CLAUSES],
    len: usize,
}

#[cfg(any(target_arch = "dcpu32", test))]
impl CommandList {
    pub(super) fn parse(line: &[u8]) -> Result<Self, Error> {
        if line.len() > MAX_LINE {
            return Err(Error::Limit);
        }
        let mut list = Self { clauses: [Clause::EMPTY; MAX_CLAUSES], len: 0 };
        let mut start = 0;
        loop {
            let tail = &line[start..];
            // The structural pass uses non-empty placeholders. Real
            // expansions belong to the command selected for execution.
            let (pipeline, boundary) = Pipeline::parse_prefix(tail, 0, Some(1))?;
            if pipeline.is_empty() {
                if list.len != 0 {
                    return Err(Error::Incomplete);
                }
                return Ok(list);
            }
            *list.clauses.get_mut(list.len).ok_or(Error::Limit)? = Clause {
                start: start as u16,
                end: (start + boundary.end) as u16,
                link: boundary.link,
            };
            list.len += 1;
            if boundary.ends_line(tail) {
                return Ok(list);
            }
            start += boundary.next;
        }
    }

    pub(super) fn clauses(&self) -> &[Clause] {
        &self.clauses[..self.len]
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
    pub fn parse(line: &[u8], status: u8) -> Result<Self, Error> {
        Self::parse_with_background(line, status, None)
    }

    pub(super) fn parse_with_background(
        line: &[u8], status: u8, last_background: Option<i32>,
    ) -> Result<Self, Error> {
        let (pipeline, boundary) = Self::parse_prefix(line, status, last_background).map_err(|error| {
            match error {
                Error::Incomplete | Error::EscapedNewline => Error::Syntax,
                error => error,
            }
        })?;
        if boundary.link == Link::End || (boundary.link == Link::Background && boundary.ends_line(line)) {
            Ok(pipeline)
        } else {
            Err(Error::Unsupported)
        }
    }

    pub(super) fn parse_prefix(
        line: &[u8], status: u8, last_background: Option<i32>,
    ) -> Result<(Self, Boundary), Error> {
        if line.len() > MAX_LINE {
            return Err(Error::Limit);
        }
        let mut pipeline = Self {
            text: [0; MAX_LINE],
            words: [Word::EMPTY; MAX_ARGS],
            redirects: [RedirectWord::EMPTY; MAX_REDIRECTIONS],
            stages: [Stage::EMPTY; MAX_STAGES],
            len: 0,
            background_end: None,
        };
        let mut lexer = Lexer { line, at: 0, used: 0, status, last_background };
        let mut args = 0;
        let mut stage = Stage::EMPTY;
        let mut present = false;
        let boundary = loop {
            match lexer.next(&mut pipeline.text, true, !present)? {
                Token::Word(word) => {
                    *pipeline.words.get_mut(args).ok_or(Error::Limit)? = word;
                    args += 1;
                    stage.end = args;
                    present = true;
                }
                Token::Absent => present = true,
                Token::Redirect { fd, kind } => {
                    let Token::Word(operand) = lexer.next(&mut pipeline.text, false, false)? else {
                        return Err(Error::Syntax);
                    };
                    *pipeline.redirects.get_mut(stage.end_redirect).ok_or(Error::Limit)? =
                        RedirectWord { fd, kind, operand };
                    stage.end_redirect += 1;
                    present = true;
                }
                token @ (Token::Pipe | Token::Boundary(_, _)) => {
                    if present {
                        *pipeline.stages.get_mut(pipeline.len).ok_or(Error::Limit)? = stage;
                        pipeline.len += 1;
                    } else if matches!(token, Token::Boundary(Link::End, _)) {
                        if pipeline.len != 0 {
                            return Err(Error::Incomplete);
                        }
                    } else {
                        return Err(Error::Syntax);
                    }
                    match token {
                        Token::Boundary(link, end) => {
                            pipeline.background_end = (link == Link::Background).then_some(end);
                            break Boundary { end, next: lexer.at, link };
                        }
                        _ => {
                            stage = Stage {
                                first: args, end: args,
                                first_redirect: stage.end_redirect, end_redirect: stage.end_redirect,
                            };
                            present = false;
                        }
                    }
                }
            }
        };
        Ok((pipeline, boundary))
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

impl Lexer<'_> {
    fn next(
        &mut self, data: &mut [u8], allow_fd_prefix: bool, allow_linebreak: bool,
    ) -> Result<Token, Error> {
        loop {
            while matches!(self.peek(), Some(b' ' | b'\t')) {
                self.at += 1;
            }
            if !allow_linebreak {
                break;
            }
            if self.peek() == Some(b'#') {
                while !matches!(self.peek(), None | Some(b'\n')) {
                    self.at += 1;
                }
            }
            if self.peek() != Some(b'\n') {
                break;
            }
            self.at += 1;
        }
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
            None | Some(b'#' | b'\n') => return Ok(Token::Boundary(Link::End, end)),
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
        let start = self.used;
        let mut quote = 0;
        let mut quoted = false;
        while let Some(byte) = self.peek() {
            if byte == 0 {
                return Err(Error::Syntax);
            }
            if quote == 0 && matches!(byte, b' ' | b'\t' | b'\n' | b'|' | b'&' | b';' | b'<' | b'>') {
                break;
            }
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
                b'(' | b')' | b'*' | b'?' if quote == 0 => return Err(Error::Unsupported),
                // A lone '[' is an ordinary shell word, including the test
                // command name. Bracket patterns still require globbing.
                b'[' if quote == 0 && !matches!(self.peek(),
                    None | Some(b' ' | b'\t' | b'\n' | b'|' | b'&' | b';' | b'<' | b'>'))
                    && self.line.get(self.at..) != Some(b"\\".as_slice()) => return Err(Error::Unsupported),
                _ => self.push(data, byte)?,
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
        let list = CommandList::parse(line).unwrap();
        let actual = list.clauses().iter()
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
            assert_eq!(CommandList::parse(line).err(), Some(Error::Syntax));
        }
        assert_eq!(CommandList::parse(b": &&").err(), Some(Error::Incomplete));
        assert_eq!(CommandList::parse(b": || # comment").err(), Some(Error::Incomplete));
        assert!(CommandList::parse(b": && :;").is_ok());
        assert!(CommandList::parse(b": & cat >$!").is_ok());
        assert!(CommandList::parse(b": || cat >$!").is_ok());
        assert!(CommandList::parse(b": & # comment").is_ok());
    }

    #[test]
    fn multiline_lexing_keeps_quoted_newlines_and_skips_operator_linebreaks() {
        let pipeline = Pipeline::parse(b"cat 'first\\\nsecond' \"line\nbreak\" | # comment\n\n wc -c", 0).unwrap();
        assert!(pipeline.args(0).eq([b"cat".as_slice(), b"first\\\nsecond", b"line\nbreak"]));
        assert!(pipeline.args(1).eq([b"wc".as_slice(), b"-c"]));
        assert!(CommandList::parse(b": && # comment\\\n\n# another comment\n:").is_ok());
        assert_eq!(Pipeline::parse_prefix(b"cat | # comment", 0, None).err(), Some(Error::Incomplete));
        assert_eq!(Pipeline::parse_prefix(b"cat 'unterminated", 0, None).err(), Some(Error::Incomplete));
        assert_eq!(Pipeline::parse_prefix(b"cat >\n", 0, None).err(), Some(Error::Syntax));
        assert_eq!(Pipeline::parse_prefix(b"cat $\\", 0, None).err(), Some(Error::EscapedNewline));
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
