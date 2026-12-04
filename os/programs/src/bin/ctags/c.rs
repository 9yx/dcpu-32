//! Collect C definitions while preserving the original source-line coordinates.
use alloc::{vec, vec::Vec};

#[derive(Clone, Copy)]
pub(super) struct Definition<'a> {
    pub name: &'a [u8],
    pub line: usize,
}

#[derive(Clone, Copy)]
struct Token<'a> {
    word: &'a [u8],
    symbol: u8,
    line: usize,
}

fn name_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn skip_gap(mut text: &[u8]) -> &[u8] {
    loop {
        text = text.trim_ascii_start();
        if let Some(rest) = text.strip_prefix(b"\\\n") {
            text = rest;
        } else if let Some(rest) = text.strip_prefix(b"/*") {
            let Some(end) = rest.windows(2).position(|pair| pair == b"*/") else { return b"" };
            text = &rest[end + 2..];
        } else {
            return text;
        }
    }
}

fn macro_name(mut line: &[u8]) -> Option<&[u8]> {
    line = skip_gap(line).strip_prefix(b"define")?;
    if line.first().is_some_and(|&byte| name_byte(byte)) {
        return None;
    }
    line = skip_gap(line);
    if !line.first().is_some_and(|byte| byte.is_ascii_alphabetic() || *byte == b'_') {
        return None;
    }
    let end = line.iter().take_while(|&&b| name_byte(b)).count();
    (end != 0 && line.get(end) == Some(&b'(')).then_some(&line[..end])
}

fn tokens<'a>(source: &'a [u8], definitions: &mut Vec<Definition<'a>>) -> Vec<Token<'a>> {
    let mut result = Vec::new();
    let mut at = 0;
    let mut line = 1;
    let mut start = true;
    while let Some(&byte) = source.get(at) {
        let begin = at;
        at += 1;
        match byte {
            b'\n' => {
                line += 1;
                start = true;
            }
            b'\\' if source.get(at) == Some(&b'\n') => {
                at += 1;
                line += 1;
            }
            byte if byte.is_ascii_whitespace() => (),
            b'#' if start => {
                let first_line = line;
                let mut end = at;
                while let Some(&b) = source.get(end) {
                    if b == b'\n' {
                        if source.get(end.wrapping_sub(1)) != Some(&b'\\') {
                            break;
                        }
                        line += 1;
                    }
                    end += 1;
                }
                if let Some(name) = macro_name(&source[at..end]) {
                    definitions.push(Definition { name, line: first_line });
                }
                at = end;
            }
            b'/' if source.get(at) == Some(&b'/') => {
                while let Some(&b) = source.get(at) {
                    if b == b'\n' && source.get(at - 1) != Some(&b'\\') {
                        break;
                    }
                    line += usize::from(b == b'\n');
                    at += 1;
                }
            }
            b'/' if source.get(at) == Some(&b'*') => {
                at += 1;
                while let Some(&b) = source.get(at) {
                    at += 1;
                    if b == b'*' && source.get(at) == Some(&b'/') {
                        at += 1;
                        break;
                    }
                    if b == b'\n' {
                        line += 1;
                        start = true;
                    }
                }
            }
            b'"' | b'\'' => {
                result.push(Token { word: b"", symbol: 0, line });
                start = false;
                while let Some(&b) = source.get(at) {
                    at += 1;
                    if b == byte {
                        break;
                    }
                    if b == b'\\' {
                        line += usize::from(source.get(at) == Some(&b'\n'));
                        at = (at + 1).min(source.len());
                    } else {
                        line += usize::from(b == b'\n');
                    }
                }
            }
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                while source.get(at).is_some_and(|&b| name_byte(b)) {
                    at += 1;
                }
                result.push(Token { word: &source[begin..at], symbol: 0, line });
                start = false;
            }
            _ => {
                result.push(Token { word: b"", symbol: byte, line });
                start = false;
            }
        }
    }
    result
}

fn pairs(tokens: &[Token<'_>]) -> Vec<usize> {
    let mut result = vec![0; tokens.len()];
    let mut stack = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        match token.symbol {
            b'(' | b'[' | b'{' => stack.push(index),
            b')' | b']' | b'}' => {
                if let Some(first) = stack.pop() {
                    result[first] = index + 1;
                }
            }
            _ => (),
        }
    }
    result
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Derived {
    Function(usize),
    Pointer,
    Array,
}

fn declarator<'a>(
    tokens: &[Token<'a>], pairs: &[usize], at: usize, end: usize, depth: u8,
) -> Option<(Token<'a>, Option<Derived>)> {
    let (name, derived, next) = declarator_prefix(tokens, pairs, at, end, depth)?;
    (next == end).then_some((name, derived))
}

fn declarator_prefix<'a>(
    tokens: &[Token<'a>], pairs: &[usize], mut at: usize, end: usize, depth: u8,
) -> Option<(Token<'a>, Option<Derived>, usize)> {
    if depth == 32 || at >= end {
        return None;
    }
    let mut pointer = false;
    while at < end && tokens[at].symbol == b'*' {
        pointer = true;
        at += 1;
        while at < end && matches!(tokens[at].word, b"const" | b"restrict" | b"volatile" | b"_Atomic") {
            at += 1;
        }
    }
    if at == end {
        return None;
    }
    let token = tokens[at];
    let (name, mut derived) = if token.symbol == b'(' {
        let after = pairs[at];
        if after == 0 || after > end {
            return None;
        }
        let inner = declarator(tokens, pairs, at + 1, after - 1, depth + 1)?;
        at = after;
        inner
    } else if !token.word.is_empty() {
        at += 1;
        (token, None)
    } else {
        return None;
    };
    while at < end {
        let kind = match tokens[at].symbol {
            b'(' => Derived::Function(at),
            b'[' => Derived::Array,
            _ => break,
        };
        let next = pairs[at];
        if next == 0 || next > end {
            return None;
        }
        derived.get_or_insert(kind);
        at = next;
    }
    if pointer {
        derived.get_or_insert(Derived::Pointer);
    }
    Some((name, derived, at))
}

fn find_declarator<'a>(
    tokens: &[Token<'a>], pairs: &[usize], start: usize, end: usize,
) -> Option<(Token<'a>, Option<Derived>)> {
    declarator(tokens, pairs, declaration_start(tokens, pairs, start, end), end, 0)
}

fn declaration_start(tokens: &[Token<'_>], pairs: &[usize], mut start: usize, end: usize) -> usize {
    let mut typed = false;
    while start < end {
        match tokens[start].word {
            b"const" | b"restrict" | b"volatile" | b"extern" | b"static" | b"auto"
            | b"register" | b"typedef" | b"inline" | b"_Noreturn" | b"_Thread_local" => (),
            b"void" | b"char" | b"short" | b"int" | b"long" | b"float" | b"double"
            | b"signed" | b"unsigned" | b"_Bool" | b"_Complex" => typed = true,
            b"struct" | b"union" | b"enum" => {
                typed = true;
                start += 1;
                if start < end && !tokens[start].word.is_empty() {
                    start += 1;
                }
                if start < end && tokens[start].symbol == b'{' {
                    start = pairs[start].max(start + 1);
                }
                continue;
            }
            b"_Atomic" | b"_Alignas" => {
                if start + 1 < end && tokens[start + 1].symbol == b'(' {
                    typed |= tokens[start].word == b"_Atomic";
                    start = pairs[start + 1].max(start + 2);
                    continue;
                }
            }
            word if !typed && !word.is_empty() => typed = true,
            _ => break,
        }
        start += 1;
    }
    start
}

struct OldStyle<'a> {
    function: Token<'a>,
    remaining: Vec<&'a [u8]>,
}

impl<'a> OldStyle<'a> {
    fn start(tokens: &[Token<'a>], pairs: &[usize], start: usize, end: usize) -> Option<Self> {
        let start = declaration_start(tokens, pairs, start, end);
        let (function, Some(Derived::Function(open)), declaration) =
            declarator_prefix(tokens, pairs, start, end, 0)? else { return None };
        if declaration == end {
            return None;
        }
        let parameters = &tokens[open + 1..pairs[open] - 1];
        if parameters.len() % 2 == 0 {
            return None;
        }
        let mut remaining = Vec::new();
        for (index, token) in parameters.iter().enumerate() {
            if index % 2 == 0 {
                if token.word.is_empty() || remaining.contains(&token.word) {
                    return None;
                }
                remaining.push(token.word);
            } else if token.symbol != b',' {
                return None;
            }
        }
        let mut definition = Self { function, remaining };
        definition.parameters(tokens, pairs, declaration, end).then_some(definition)
    }

    fn parameters(&mut self, tokens: &[Token<'a>], pairs: &[usize], start: usize, end: usize) -> bool {
        let mut part = declaration_start(tokens, pairs, start, end);
        if part == start || part >= end {
            return false;
        }
        let mut at = part;
        loop {
            if at == end || tokens[at].symbol == b',' {
                let Some((parameter, _)) = declarator(tokens, pairs, part, at, 0) else { return false };
                let Some(index) = self.remaining.iter().position(|name| *name == parameter.word) else { return false };
                self.remaining.swap_remove(index);
                if at == end {
                    return true;
                }
                part = at + 1;
            }
            at = pairs[at].max(at + 1);
        }
    }
}

pub(super) fn scan(source: &[u8]) -> Vec<Definition<'_>> {
    let mut found = Vec::new();
    let tokens = tokens(source, &mut found);
    let pairs = pairs(&tokens);
    let mut declaration = 0;
    let mut old_style: Option<OldStyle<'_>> = None;
    let mut at = 0;
    while at < tokens.len() {
        match tokens[at].symbol {
            b';' => {
                if !old_style.as_mut().is_some_and(|definition| {
                    definition.parameters(&tokens, &pairs, declaration, at)
                }) {
                    old_style = OldStyle::start(&tokens, &pairs, declaration, at);
                }
                declaration = at + 1;
            }
            b'(' | b'[' => {
                at = pairs[at].max(at + 1);
                continue;
            }
            b'{' => {
                let end = pairs[at].max(at + 1);
                let old_name = old_style.as_ref().filter(|definition| {
                    declaration == at && definition.remaining.is_empty()
                }).map(|definition| definition.function);
                let name = old_name.or_else(|| {
                    match find_declarator(&tokens, &pairs, declaration, at) {
                        Some((name, Some(Derived::Function(_)))) => Some(name),
                        _ => None,
                    }
                });
                if let Some(name) = name {
                    found.push(Definition { name: name.word, line: name.line });
                    declaration = end;
                    old_style = None;
                }
                at = end;
                continue;
            }
            _ => (),
        }
        at += 1;
    }
    for (start, _) in tokens.iter().enumerate().filter(|(_, token)| token.word == b"typedef") {
        let mut part = start + 1;
        let mut first = true;
        let mut at = part;
        while at < tokens.len() {
            if matches!(tokens[at].symbol, b',' | b';') {
                let parsed = if first { find_declarator(&tokens, &pairs, part, at) }
                    else { declarator(&tokens, &pairs, part, at, 0) };
                if let Some((name, _)) = parsed {
                    found.push(Definition { name: name.word, line: name.line });
                }
                if tokens[at].symbol == b';' {
                    break;
                }
                part = at + 1;
                first = false;
            }
            at = pairs[at].max(at + 1);
        }
    }
    found
}
