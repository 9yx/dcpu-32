//! POSIX basic and extended regular expressions.

mod bracket;
#[cfg(any(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")), test))]
mod matcher;

pub use bracket::Bracket;
#[cfg(any(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")), test))]
pub use matcher::{CaptureError, CaptureMatcher, CaptureRegex, CompileError, MatchOptions, Matcher, Regex};

/// Largest count accepted inside a POSIX interval.
pub const RE_DUP_MAX: u16 = 255;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Syntax {
    Basic,
    Extended { minimal: bool },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Token {
    Literal(u8),
    Scalar(char),
    Any,
    Bracket(Bracket),
    Start,
    End,
    Open { group: usize },
    Close,
    BackReference(u8),
    Alternative,
    Repeat { min: u16, max: Option<u16>, shortest: bool },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ErrorKind {
    Nul,
    Encoding,
    Escape,
    Parenthesis,
    BackReference,
    Repetition,
    Interval,
    Brace,
    Alternative,
    Bracket,
    CharacterClass,
    CollatingElement,
    Range,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SyntaxError {
    pub offset: usize,
    pub kind: ErrorKind,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error<E> {
    Syntax(SyntaxError),
    Output(E),
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Tail {
    Empty,
    StartAnchor,
    Assertion,
    Atom,
    Repeated,
    Alternative,
}

/// Parse a pattern without a terminating NUL. The receiver gets tokens in
/// source order and may fail, for example when it cannot grow its storage.
/// On error it may already have received a prefix. On success the result is
/// the number of capture groups.
pub fn parse<E>(
    pattern: &[u8], syntax: Syntax, mut emit: impl FnMut(Token) -> Result<(), E>,
) -> Result<usize, Error<E>> {
    parse_with_brackets(pattern, syntax, false, &mut emit, |emit, token| emit(token), |emit, text, offset| {
        let (bracket, length) = bracket::parse(text, crate::pattern::portable_class)
            .map_err(|kind| Error::Syntax(SyntaxError { offset, kind }))?;
        emit(Token::Bracket(bracket)).map_err(Error::Output)?;
        Ok(length)
    })
}

fn parse_with_brackets<E, S>(
    pattern: &[u8], syntax: Syntax, utf8: bool, state: &mut S,
    mut emit: impl FnMut(&mut S, Token) -> Result<(), E>,
    mut bracket: impl FnMut(&mut S, &[u8], usize) -> Result<usize, Error<E>>,
) -> Result<usize, Error<E>> {
    let invalid = |offset, kind| Error::Syntax(SyntaxError { offset, kind });
    if let Some(offset) = pattern.iter().position(|&byte| byte == 0) {
        return Err(invalid(offset, ErrorKind::Nul));
    }

    let extended = matches!(syntax, Syntax::Extended { .. });
    let mut at = 0;
    let mut depth = 0;
    let mut groups = 0;
    // BRE references only the first nine groups. Record the depth of each
    // one while open; a closed group is marked with depth zero.
    let mut references = [None; 9];
    let mut tail = Tail::Empty;
    while let Some(&byte) = pattern.get(at) {
        let offset = at;
        at += 1;
        let (symbol, escaped) = if byte == b'\\' {
            let symbol = *pattern.get(at).ok_or_else(|| invalid(offset, ErrorKind::Escape))?;
            at += 1;
            (symbol, true)
        } else {
            (byte, false)
        };
        let token = match (symbol, escaped) {
            (b'(', quoted) if quoted != extended => {
                groups += 1;
                depth += 1;
                if let Some(reference) = references.get_mut(groups - 1) {
                    *reference = Some(depth);
                }
                Token::Open { group: groups }
            }
            (b')', quoted) if quoted != extended && (depth != 0 || !extended) => {
                if depth == 0 {
                    return Err(invalid(offset, ErrorKind::Parenthesis));
                }
                if tail == Tail::Alternative {
                    return Err(invalid(offset, ErrorKind::Alternative));
                }
                if let Some(reference) = references.iter_mut().find(|reference| **reference == Some(depth)) {
                    *reference = Some(0);
                }
                depth -= 1;
                Token::Close
            }
            (b'1'..=b'9', true) if !extended => {
                let group = symbol - b'0';
                if references[usize::from(group - 1)] != Some(0) {
                    return Err(invalid(offset, ErrorKind::BackReference));
                }
                Token::BackReference(group)
            }
            (b'[', false) => {
                at += bracket(state, &pattern[at..], offset)?;
                tail = Tail::Atom;
                continue;
            }
            (b'.', false) => Token::Any,
            (b'^', false) if extended || tail == Tail::Empty => Token::Start,
            (b'$', false) if extended || at == pattern.len() || (depth > 0 && pattern[at..].starts_with(br"\)")) => Token::End,
            (b'|', false) if extended => {
                if matches!(tail, Tail::Empty | Tail::Alternative) {
                    return Err(invalid(offset, ErrorKind::Alternative));
                }
                Token::Alternative
            }
            (b'*', false) if extended || !matches!(tail, Tail::Empty | Tail::StartAnchor) => {
                repetition(pattern, &mut at, syntax, tail, (0, None))
                    .map_err(|kind| invalid(offset, kind))?
            }
            (b'+' | b'?', false) if extended => {
                let interval = if symbol == b'+' { (1, None) } else { (0, Some(1)) };
                repetition(pattern, &mut at, syntax, tail, interval)
                    .map_err(|kind| invalid(offset, kind))?
            }
            (b'{', quoted) if quoted != extended => {
                let interval = interval(pattern, &mut at, quoted).map_err(|kind| invalid(offset, kind))?;
                repetition(pattern, &mut at, syntax, tail, interval)
                    .map_err(|kind| invalid(offset, kind))?
            }
            _ if utf8 && !symbol.is_ascii() => {
                let start = at - 1;
                let (character, width) = crate::encoding::conversion::decode_utf8(&pattern[start..])
                    .map_err(|_| invalid(start, ErrorKind::Encoding))?;
                at = start + width;
                Token::Scalar(character)
            }
            _ => Token::Literal(symbol),
        };
        tail = match token {
            Token::Open { .. } => Tail::Empty,
            Token::Start if tail == Tail::Empty => Tail::StartAnchor,
            Token::Start | Token::End => Tail::Assertion,
            Token::Alternative => Tail::Alternative,
            Token::Repeat { .. } => Tail::Repeated,
            _ => Tail::Atom,
        };
        emit(state, token).map_err(Error::Output)?;
    }
    if depth != 0 {
        return Err(invalid(at, ErrorKind::Parenthesis));
    }
    if tail == Tail::Alternative {
        return Err(invalid(at, ErrorKind::Alternative));
    }
    Ok(groups)
}

fn repetition(
    pattern: &[u8], at: &mut usize, syntax: Syntax, tail: Tail, (min, max): (u16, Option<u16>),
) -> Result<Token, ErrorKind> {
    if tail != Tail::Atom {
        return Err(ErrorKind::Repetition);
    }
    let shortest = match syntax {
        Syntax::Basic => false,
        Syntax::Extended { minimal } => {
            let modified = pattern.get(*at) == Some(&b'?');
            *at += usize::from(modified);
            minimal ^ modified
        }
    };
    Ok(Token::Repeat { min, max, shortest })
}

fn interval(pattern: &[u8], at: &mut usize, escaped: bool) -> Result<(u16, Option<u16>), ErrorKind> {
    let min = count(pattern, at)?.ok_or(ErrorKind::Interval)?;
    let max = if pattern.get(*at) == Some(&b',') {
        *at += 1;
        count(pattern, at)?
    } else {
        Some(min)
    };
    let close = if escaped { br"\}".as_slice() } else { b"}" };
    if !pattern[*at..].starts_with(close) {
        return Err(ErrorKind::Brace);
    }
    if max.is_some_and(|max| max < min) {
        return Err(ErrorKind::Interval);
    }
    *at += close.len();
    Ok((min, max))
}

fn count(pattern: &[u8], at: &mut usize) -> Result<Option<u16>, ErrorKind> {
    let start = *at;
    let mut count = 0;
    while let Some(&byte @ b'0'..=b'9') = pattern.get(*at) {
        count = count * 10 + u16::from(byte - b'0');
        if count > RE_DUP_MAX {
            return Err(ErrorKind::Interval);
        }
        *at += 1;
    }
    Ok((*at != start).then_some(count))
}

#[cfg(test)]
mod tests;
