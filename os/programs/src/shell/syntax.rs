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

pub struct Pipeline {
    text: [u8; MAX_LINE],
    words: [Word; MAX_ARGS],
    redirects: [RedirectWord; MAX_REDIRECTIONS],
    stages: [Stage; MAX_STAGES],
    len: usize,
}

impl Pipeline {
    pub fn parse(line: &[u8], status: u8) -> Result<Self, Error> {
        if line.len() > MAX_LINE {
            return Err(Error::Limit);
        }
        let mut pipeline = Self {
            text: [0; MAX_LINE],
            words: [Word::EMPTY; MAX_ARGS],
            redirects: [RedirectWord::EMPTY; MAX_REDIRECTIONS],
            stages: [Stage::EMPTY; MAX_STAGES],
            len: 0,
        };
        let mut lexer = Lexer { line, at: 0, used: 0, status };
        let mut args = 0;
        let mut stage = Stage::EMPTY;
        loop {
            match lexer.next(&mut pipeline.text, true)? {
                Token::Word(word) => {
                    *pipeline.words.get_mut(args).ok_or(Error::Limit)? = word;
                    args += 1;
                    stage.end = args;
                }
                Token::Redirect { fd, kind } => {
                    let Token::Word(operand) = lexer.next(&mut pipeline.text, false)? else {
                        return Err(Error::Syntax);
                    };
                    *pipeline.redirects.get_mut(stage.end_redirect).ok_or(Error::Limit)? =
                        RedirectWord { fd, kind, operand };
                    stage.end_redirect += 1;
                }
                token @ (Token::Pipe | Token::End) => {
                    if stage.first == stage.end && stage.first_redirect == stage.end_redirect {
                        if matches!(token, Token::End) && pipeline.len == 0 {
                            break;
                        }
                        return Err(Error::Syntax);
                    }
                    *pipeline.stages.get_mut(pipeline.len).ok_or(Error::Limit)? = stage;
                    pipeline.len += 1;
                    if matches!(token, Token::End) {
                        break;
                    }
                    stage = Stage {
                        first: args, end: args,
                        first_redirect: stage.end_redirect, end_redirect: stage.end_redirect,
                    };
                }
            }
        }
        Ok(pipeline)
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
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
    Pipe,
    Redirect { fd: i32, kind: RedirectKind },
    End,
}

struct Lexer<'a> {
    line: &'a [u8],
    at: usize,
    used: usize,
    status: u8,
}

impl Lexer<'_> {
    fn next(&mut self, data: &mut [u8], allow_fd_prefix: bool) -> Result<Token, Error> {
        while matches!(self.peek(), Some(b' ' | b'\t')) {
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
        match self.peek() {
            None | Some(b'#') => return Ok(Token::End),
            Some(b'|') => {
                self.at += 1;
                if self.peek() == Some(b'|') {
                    return Err(Error::Unsupported);
                }
                return Ok(Token::Pipe);
            }
            Some(operator @ (b'<' | b'>')) => return self.redirect(operator, fd),
            _ => (),
        }
        let start = self.used;
        let mut quote = 0;
        while let Some(byte) = self.peek() {
            if byte == 0 {
                return Err(Error::Syntax);
            }
            if quote == 0 && matches!(byte, b' ' | b'\t' | b'|' | b'<' | b'>') {
                break;
            }
            self.at += 1;
            match byte {
                b'\'' | b'"' if quote == 0 => quote = byte,
                b'\'' | b'"' if quote == byte => quote = 0,
                b'\\' if quote != b'\'' => {
                    let escaped = self.peek().ok_or(Error::Syntax)?;
                    if escaped == 0 {
                        return Err(Error::Syntax);
                    }
                    if quote == 0 || matches!(escaped, b'"' | b'\\' | b'$' | b'`') {
                        self.at += 1;
                        self.push(data, escaped)?;
                    } else {
                        self.push(data, byte)?;
                    }
                }
                b'$' if quote != b'\'' => {
                    if self.peek() != Some(b'?') {
                        return Err(Error::Unsupported);
                    }
                    self.at += 1;
                    self.expand_status(data)?;
                }
                b'`' if quote != b'\'' => return Err(Error::Unsupported),
                b';' | b'&' | b'(' | b')' | b'*' | b'?' | b'['
                    if quote == 0 => return Err(Error::Unsupported),
                _ => self.push(data, byte)?,
            }
        }
        if quote != 0 {
            return Err(Error::Syntax);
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
