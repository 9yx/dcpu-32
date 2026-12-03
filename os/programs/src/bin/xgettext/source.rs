//! Extract literal arguments from C tokens, without running a preprocessor.
use alloc::{vec, vec::Vec};

#[derive(Clone, Copy)]
pub(super) struct Keyword<'a> {
    pub name: &'a [u8],
    pub singular: usize,
    pub plural: Option<usize>,
}

pub(super) struct Message {
    pub line: usize,
    pub singular: Vec<u8>,
    pub plural: Option<Vec<u8>>,
}

#[derive(Clone, Copy)]
enum Token<'a> {
    Name(&'a [u8]),
    String(&'a [u8], usize),
    Punctuation(u8),
    Other,
}

type Result<T> = core::result::Result<T, &'static [u8]>;

pub(super) fn identifier(name: &[u8]) -> bool {
    name.first().is_some_and(|&byte| name_start(byte)) && name.iter().copied().all(name_byte)
}

fn name_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_'
}

fn name_byte(byte: u8) -> bool {
    name_start(byte) || byte.is_ascii_digit()
}

pub(super) fn extract(
    input: &[u8], keywords: &[Keyword<'_>], all: bool, mut emit: impl FnMut(Message),
) -> Result<()> {
    // Translation phase 2 joins logical lines before lexing. Preserve physical line numbers.
    let mut source = Vec::new();
    let mut breaks = Vec::new();
    let mut input = input;
    while let Some((&byte, rest)) = input.split_first() {
        let splice = rest.strip_prefix(b"\n").or_else(|| rest.strip_prefix(b"\r\n"));
        if let (b'\\', Some(after)) = (byte, splice) {
            breaks.push(source.len());
            input = after;
            continue;
        }
        source.push(byte);
        if byte == b'\n' {
            breaks.push(source.len());
        }
        input = rest;
    }
    let tokens = tokenize(&source, &breaks)?;
    let mut position = 0;
    while position < tokens.len() {
        match tokens[position] {
            Token::String(..) if all => {
                let (line, singular) = literal_run(&tokens[position..])?.unwrap();
                emit(Message { line, singular, plural: None });
                while matches!(tokens.get(position), Some(Token::String(..))) {
                    position += 1;
                }
                continue;
            }
            Token::Name(name) if !all && matches!(tokens.get(position + 1), Some(Token::Punctuation(b'('))) => {
                for keyword in keywords.iter().filter(|keyword| keyword.name == name) {
                    if let Some(message) = call(&tokens[position + 2..], keyword)? {
                        emit(message);
                    }
                }
            }
            _ => {}
        }
        position += 1;
    }
    Ok(())
}

fn tokenize<'a>(source: &'a [u8], breaks: &[usize]) -> Result<Vec<Token<'a>>> {
    let mut tokens = Vec::new();
    let mut input = source;
    let mut line_start = true;
    let mut directive = false;
    while let Some((&byte, rest)) = input.split_first() {
        if byte.is_ascii_whitespace() {
            if byte == b'\n' {
                line_start = true;
                directive = false;
            }
            input = rest;
            continue;
        }
        if input.starts_with(b"//") {
            input = &input[input.iter().position(|&byte| byte == b'\n').unwrap_or(input.len())..];
            continue;
        }
        if let Some(comment) = input.strip_prefix(b"/*") {
            let end = comment.windows(2).position(|pair| pair == b"*/").ok_or(b"unterminated comment".as_slice())?;
            line_start |= comment[..end].contains(&b'\n');
            input = &comment[end + 2..];
            continue;
        }
        if line_start && byte == b'#' && !directive {
            directive = true;
            tokens.push(Token::Other);
        }
        line_start = false;
        let offset = source.len() - input.len();
        if name_start(byte) || byte.is_ascii_digit() {
            let len = input.iter().copied().take_while(|&byte| name_byte(byte)).count();
            let word = &input[..len];
            input = &input[len..];
            if !matches!(word, b"L" | b"u" | b"U" | b"u8")
                || !matches!(input.first(), Some(b'"' | b'\''))
            {
                if !directive {
                    tokens.push(Token::Name(word));
                }
                continue;
            }
        }
        let (&byte, rest) = input.split_first().unwrap();
        input = rest;
        if matches!(byte, b'"' | b'\'') {
            let contents = input;
            while let Some((&next, tail)) = input.split_first() {
                if next == byte { break; }
                if next == b'\n' { return Err(b"newline in C literal"); }
                input = if next == b'\\' {
                    tail.get(1..).ok_or(b"unfinished escape".as_slice())?
                } else {
                    tail
                };
            }
            let length = contents.len() - input.len();
            input = input.get(1..).ok_or(b"unterminated C literal".as_slice())?;
            if directive {
                continue;
            }
            tokens.push(if byte == b'"' {
                Token::String(&contents[..length], breaks.partition_point(|&end| end <= offset) + 1)
            } else {
                Token::Other
            });
        } else if !directive {
            tokens.push(Token::Punctuation(byte));
        }
    }
    Ok(tokens)
}

fn call(tokens: &[Token<'_>], keyword: &Keyword<'_>) -> Result<Option<Message>> {
    let mut stack = Vec::new();
    let mut start = 0;
    let mut index = 1;
    let mut singular = None;
    let mut plural = None;
    for (position, token) in tokens.iter().copied().enumerate() {
        let Token::Punctuation(byte) = token else { continue; };
        match byte {
            b'(' => stack.push(b')'),
            b'[' => stack.push(b']'),
            b'{' => stack.push(b'}'),
            b')' | b']' | b'}' if !stack.is_empty() => {
                if stack.pop() != Some(byte) { return Ok(None); }
            }
            b',' | b')' if stack.is_empty() => {
                let argument = &tokens[start..position];
                if argument.iter().all(is_string) {
                    if index == keyword.singular {
                        singular = literal_run(argument)?;
                    }
                    if Some(index) == keyword.plural {
                        plural = literal_run(argument)?.map(|(_, value)| value);
                    }
                }
                if byte == b')' || index == keyword.singular.max(keyword.plural.unwrap_or(0)) {
                    break;
                }
                index += 1;
                start = position + 1;
            }
            _ => {}
        }
    }
    Ok(singular.filter(|_| plural.is_some() || keyword.plural.is_none())
        .map(|(line, singular)| Message { line, singular, plural }))
}

fn is_string(token: &Token<'_>) -> bool {
    matches!(token, Token::String(..))
}

fn literal_run(tokens: &[Token<'_>]) -> Result<Option<(usize, Vec<u8>)>> {
    let Some(Token::String(_, line)) = tokens.first() else { return Ok(None); };
    let mut value = vec![];
    for token in tokens {
        let Token::String(mut contents, _) = *token else { break; };
        while let Some((&byte, rest)) = contents.split_first() {
            contents = rest;
            if byte == b'\\' {
                if let Some((&kind @ (b'u' | b'U'), digits)) = contents.split_first() {
                    let count = if kind == b'u' { 4 } else { 8 };
                    let digits = digits.get(..count).ok_or(b"short universal character name".as_slice())?;
                    let code = core::str::from_utf8(digits).ok()
                        .filter(|digits| digits.bytes().all(|digit| digit.is_ascii_hexdigit()))
                        .and_then(|digits| u32::from_str_radix(digits, 16).ok())
                        .and_then(char::from_u32).ok_or(b"invalid universal character name".as_slice())?;
                    value.extend_from_slice(code.encode_utf8(&mut [0; 4]).as_bytes());
                    contents = &contents[count + 1..];
                } else {
                    value.push(super::c_escape::byte(&mut contents)?);
                }
            } else {
                value.push(byte);
            }
        }
    }
    if let Some(nul) = value.iter().position(|&byte| byte == 0) {
        value.truncate(nul);
    }
    Ok(Some((*line, value)))
}
