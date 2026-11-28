//! The shell parser is independent of process and file descriptor operations.
pub const MAX_LINE: usize = 1024;
pub const MAX_STAGES: usize = 6;
pub(super) const MAX_ARGS: usize = 64;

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
    input: Option<Word>,
}

impl Stage {
    const EMPTY: Self = Self { first: 0, end: 0, input: None };
}

pub struct Pipeline {
    text: [u8; MAX_LINE],
    words: [Word; MAX_ARGS],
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
            stages: [Stage::EMPTY; MAX_STAGES],
            len: 0,
        };
        let mut lexer = Lexer { line, at: 0, used: 0, status };
        let mut args = 0;
        let mut stage = Stage::EMPTY;
        loop {
            match lexer.next(&mut pipeline.text)? {
                Token::Word(word) => {
                    *pipeline.words.get_mut(args).ok_or(Error::Limit)? = word;
                    args += 1;
                    stage.end = args;
                }
                Token::Input if stage.input.is_none() => {
                    let Token::Word(path) = lexer.next(&mut pipeline.text)? else {
                        return Err(Error::Syntax);
                    };
                    stage.input = Some(path);
                }
                Token::Input => return Err(Error::Unsupported),
                token @ (Token::Pipe | Token::End) => {
                    if stage.first == stage.end {
                        if matches!(token, Token::End) && pipeline.len == 0 && stage.input.is_none() {
                            break;
                        }
                        return Err(Error::Syntax);
                    }
                    *pipeline.stages.get_mut(pipeline.len).ok_or(Error::Limit)? = stage;
                    pipeline.len += 1;
                    if matches!(token, Token::End) {
                        break;
                    }
                    stage = Stage { first: args, end: args, input: None };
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

    pub fn input(&self, index: usize) -> Option<&[u8]> {
        self.stages[index].input.map(|word| word.get(&self.text))
    }
}

enum Token {
    Word(Word),
    Pipe,
    Input,
    End,
}

struct Lexer<'a> {
    line: &'a [u8],
    at: usize,
    used: usize,
    status: u8,
}

impl Lexer<'_> {
    fn next(&mut self, data: &mut [u8]) -> Result<Token, Error> {
        while matches!(self.peek(), Some(b' ' | b'\t')) {
            self.at += 1;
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
            Some(b'<') => {
                self.at += 1;
                if matches!(self.peek(), Some(b'<' | b'&' | b'>')) {
                    return Err(Error::Unsupported);
                }
                return Ok(Token::Input);
            }
            _ => (),
        }
        let start = self.used;
        let mut quote = 0;
        while let Some(byte) = self.peek() {
            if byte == 0 {
                return Err(Error::Syntax);
            }
            if quote == 0 && matches!(byte, b' ' | b'\t' | b'|' | b'<') {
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
                b'>' | b';' | b'&' | b'(' | b')' | b'*' | b'?' | b'['
                    if quote == 0 => return Err(Error::Unsupported),
                _ => self.push(data, byte)?,
            }
        }
        if quote != 0 {
            return Err(Error::Syntax);
        }
        Ok(Token::Word(Word { start, end: self.used }))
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
        for line in [b"|a".as_slice(), b"a|", b"a| |b", b"a<", b"<x", b"a 'b", b"a\\", b"a\0b"] {
            assert_eq!(Pipeline::parse(line, 0).err(), Some(Error::Syntax));
        }
        assert_eq!(Pipeline::parse(b"a|b|c|d|e|f|g", 0).err(), Some(Error::Limit));
        assert_eq!(Pipeline::parse(b"a||b", 0).err(), Some(Error::Unsupported));
        assert_eq!(Pipeline::parse(b"a > b", 0).err(), Some(Error::Unsupported));
        assert!(Pipeline::parse(b"\t # comment", 0).unwrap().is_empty());
    }
}
