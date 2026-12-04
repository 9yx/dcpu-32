//! Here-document source ranges shared by syntax checks and selected commands.
use core::cell::RefCell;
#[cfg(target_arch = "dcpu32")]
use super::Fields;
use super::{comment_end, skip_layout, word_break, Error, Lexer, Word, MAX_LINE, MAX_REDIRECTIONS};

#[derive(Clone, Copy)]
struct Range {
    start: u16,
    end: u16,
}

impl Range {
    const EMPTY: Self = Self { start: 0, end: 0 };
    fn get(self, bytes: &[u8]) -> &[u8] {
        &bytes[usize::from(self.start)..usize::from(self.end)]
    }
}

#[derive(Clone, Copy)]
struct Entry {
    key: u16,
    scope: u16,
    delimiter: Range,
    literal: bool,
    tabs: bool,
    body: Option<Range>,
    newline: u16,
    next: u16,
    delimiter_newline: bool,
}

impl Entry {
    const EMPTY: Self = Self {
        key: 0, scope: 0, delimiter: Range::EMPTY, literal: false, tabs: false,
        body: None, newline: 0, next: 0, delimiter_newline: false,
    };
}

struct Registry {
    entries: [Entry; MAX_REDIRECTIONS],
    count: usize,
    delimiters: [u8; MAX_LINE],
    used: usize,
}

pub(in crate::shell) struct Documents<'a> {
    source: &'a [u8],
    registry: RefCell<Registry>,
}

#[cfg(any(target_arch = "dcpu32", test))]
impl<'a> Documents<'a> {
    pub(in crate::shell) fn new(source: &'a [u8]) -> Self {
        Self { source, registry: RefCell::new(Registry {
            entries: [Entry::EMPTY; MAX_REDIRECTIONS], count: 0, delimiters: [0; MAX_LINE], used: 0,
        }) }
    }

    pub(in crate::shell) fn root(&self) -> Here<'_> {
        Here { documents: self, scope: 0 }
    }
}

#[derive(Clone, Copy)]
pub(in crate::shell) struct Here<'a> {
    documents: &'a Documents<'a>,
    scope: u16,
}

impl<'a> Here<'a> {
    fn offset(self, line: &[u8]) -> usize {
        line.as_ptr() as usize - self.documents.source.as_ptr() as usize
    }

    pub(super) fn nested(self, line: &[u8], start: usize) -> Self {
        Self { scope: (self.offset(line) + start) as u16, ..self }
    }

    pub(super) fn register(
        self, line: &[u8], at: usize, delimiter: &[u8], literal: bool, tabs: bool,
    ) -> Result<u16, Error> {
        let key = (self.offset(line) + at) as u16;
        let mut registry = self.documents.registry.borrow_mut();
        if registry.entries[..registry.count].iter().any(|entry| entry.key == key) {
            return Ok(key);
        }
        let start = registry.used;
        let end = start + delimiter.len();
        let count = registry.count;
        if count == registry.entries.len() {
            return Err(Error::Limit);
        }
        registry.delimiters.get_mut(start..end).ok_or(Error::Limit)?.copy_from_slice(delimiter);
        registry.entries[count] = Entry {
            key, scope: self.scope, delimiter: Range { start: start as u16, end: end as u16 },
            literal, tabs, ..Entry::EMPTY
        };
        registry.used = end;
        registry.count += 1;
        Ok(key)
    }

    pub(super) fn end(self, line: &[u8], at: usize) -> Result<(), Error> {
        let end = self.offset(line) + at;
        let registry = self.documents.registry.borrow();
        if registry.entries[..registry.count].iter().any(|entry| {
            entry.scope == self.scope && entry.body.is_none() && usize::from(entry.key) < end
        }) {
            Err(Error::Incomplete)
        } else {
            Ok(())
        }
    }

    #[inline(never)]
    fn collect(self, line: &[u8], at: usize) -> Result<usize, Error> {
        let base = self.offset(line);
        let newline = base + at;
        let mut registry = self.documents.registry.borrow_mut();
        let mut after = newline;
        let mut another_line = true;
        for index in 0..registry.count {
            let entry = registry.entries[index];
            if entry.scope != self.scope || usize::from(entry.key) >= newline {
                continue;
            }
            if entry.body.is_some() {
                if usize::from(entry.newline) == newline {
                    after = usize::from(entry.next);
                    another_line = entry.delimiter_newline;
                }
                continue;
            }
            if !another_line {
                return Err(Error::Incomplete);
            }
            let delimiter = entry.delimiter.get(&registry.delimiters);
            let start = after;
            let (end, next, terminated) = find_delimiter(self.documents.source, start, delimiter, entry.literal, entry.tabs)?;
            registry.entries[index].body = Some(Range { start: start as u16, end: end as u16 });
            registry.entries[index].newline = newline as u16;
            registry.entries[index].next = next as u16;
            registry.entries[index].delimiter_newline = terminated;
            after = next;
            another_line = terminated;
        }
        Ok((after - base).min(line.len()))
    }

    #[cfg(any(target_arch = "dcpu32", test))]
    pub(in crate::shell) fn body(self, key: u16) -> Option<Body<'a>> {
        let registry = self.documents.registry.borrow();
        let entry = registry.entries[..registry.count].iter().find(|entry| entry.key == key)?;
        Some(Body {
            bytes: entry.body?.get(self.documents.source), literal: entry.literal, tabs: entry.tabs,
        })
    }

    #[cfg(target_arch = "dcpu32")]
    pub(in crate::shell) fn append_function_documents(
        self, command: &[u8], output: &mut [u8],
    ) -> Result<usize, Error> {
        let start = self.offset(command);
        let end = start + command.len();
        let registry = self.documents.registry.borrow();
        let mut written = 0;
        for entry in &registry.entries[..registry.count] {
            if !(start..end).contains(&usize::from(entry.key)) {
                continue;
            }
            let body = entry.body.ok_or(Error::Incomplete)?;
            if usize::from(body.start) < end {
                continue;
            }
            if written == 0 {
                *output.first_mut().ok_or(Error::Limit)? = b'\n';
                written = 1;
            }
            let raw = &self.documents.source[usize::from(body.start)..usize::from(entry.next)];
            let next = written + raw.len();
            output.get_mut(written..next).ok_or(Error::Limit)?.copy_from_slice(raw);
            written = next;
        }
        Ok(written)
    }
}

#[cfg(any(target_arch = "dcpu32", test))]
pub(in crate::shell) struct Body<'a> {
    bytes: &'a [u8],
    pub literal: bool,
    tabs: bool,
}

#[cfg(any(target_arch = "dcpu32", test))]
impl Body<'_> {
    pub(in crate::shell) fn normalize(&self, output: &mut [u8]) -> Result<usize, Error> {
        let mut at = 0;
        let mut used = 0;
        while at < self.bytes.len() {
            let (len, newline) = logical_line(self.bytes, &mut at, &mut output[used..], self.literal, self.tabs)?;
            used += len;
            if newline {
                *output.get_mut(used).ok_or(Error::Limit)? = b'\n';
                used += 1;
            }
        }
        Ok(used)
    }
}

pub(super) fn newline(here: Option<Here<'_>>, line: &[u8], at: usize) -> Result<usize, Error> {
    match here {
        Some(here) => here.collect(line, at),
        None => Ok(at),
    }
}

pub(super) fn layout(here: Option<Here<'_>>, line: &[u8], mut at: usize) -> Result<usize, Error> {
    if here.is_none() {
        return Ok(skip_layout(line, at, true));
    }
    loop {
        match line.get(at) {
            Some(b' ' | b'\t') => at += 1,
            Some(b'\n') => at = newline(here, line, at + 1)?,
            Some(b'#') => at = comment_end(line, at),
            _ => return Ok(at),
        }
    }
}

fn logical_line(
    bytes: &[u8], at: &mut usize, output: &mut [u8], literal: bool, tabs: bool,
) -> Result<(usize, bool), Error> {
    let mut used = 0;
    let mut escaped = false;
    while let Some(&byte) = bytes.get(*at) {
        *at += 1;
        if byte == b'\n' {
            return Ok((used, true));
        }
        if !literal && !escaped && byte == b'\\' && bytes.get(*at) == Some(&b'\n') {
            *at += 1;
            if *at == bytes.len() {
                return Err(Error::Incomplete);
            }
            continue;
        }
        if !(tabs && used == 0 && byte == b'\t') {
            *output.get_mut(used).ok_or(Error::Limit)? = byte;
            used += 1;
        }
        escaped = !escaped && byte == b'\\';
    }
    Ok((used, false))
}

#[inline(never)]
fn find_delimiter(
    bytes: &[u8], mut at: usize, delimiter: &[u8], literal: bool, tabs: bool,
) -> Result<(usize, usize, bool), Error> {
    let mut output = [0; MAX_LINE];
    loop {
        let start = at;
        let (len, newline) = logical_line(bytes, &mut at, &mut output, literal, tabs)?;
        if &output[..len] == delimiter {
            return Ok((start, at, newline));
        }
        if !newline {
            return Err(Error::Incomplete);
        }
    }
}

impl Lexer<'_, '_, '_> {
    pub(super) fn here_delimiter(&mut self, data: &mut [u8]) -> Result<(Word, bool), Error> {
        if self.peek() == Some(b'#') {
            return Err(Error::Syntax);
        }
        let start = self.used;
        let mut quote = 0;
        let mut literal = false;
        while let Some(byte) = self.peek() {
            if quote == 0 && word_break(byte) {
                break;
            }
            let before = self.at;
            self.at += 1;
            match byte {
                0 => return Err(Error::Syntax),
                b'\'' | b'"' if quote == byte => quote = 0,
                b'\'' | b'"' if quote == 0 => {
                    literal = true;
                    quote = byte;
                }
                b'\\' if quote != b'\'' => {
                    let next = self.peek().ok_or(Error::EscapedNewline)?;
                    if next == b'\n' {
                        self.at += 1;
                    } else if quote == 0 || matches!(next, b'\\' | b'$' | b'"' | b'`') {
                        literal = true;
                        self.at += 1;
                        Self::push(data, &mut self.used, next)?;
                    } else {
                        Self::push(data, &mut self.used, byte)?;
                    }
                }
                b'$' if quote == 0 && self.peek() == Some(b'\'') => {
                    self.dollar_quote(Some(data))?;
                    literal = true;
                }
                b'$' if quote != b'\'' => {
                    match self.peek() {
                        Some(b'{') => {
                            self.at += 1;
                            self.skip_replacement(b'}', quote != 0, 1)?;
                        }
                        Some(b'(') if self.line[self.at..].starts_with(b"((") => self.arithmetic_body(None, 1)?,
                        Some(b'(') => { self.command_source()?; }
                        _ => (),
                    }
                    for &byte in &self.line[before..self.at] {
                        Self::push(data, &mut self.used, byte)?;
                    }
                }
                b'`' if quote != b'\'' => {
                    self.backquote_source(None, quote != 0)?;
                    for &byte in &self.line[before..self.at] {
                        Self::push(data, &mut self.used, byte)?;
                    }
                }
                _ => Self::push(data, &mut self.used, byte)?,
            }
        }
        if quote != 0 {
            return Err(Error::Incomplete);
        }
        if self.used == start && !literal {
            return Err(if self.peek().is_none() { Error::Incomplete } else { Error::Syntax });
        }
        Ok((Word { start: start as u16, end: self.used as u16 }, literal))
    }

    #[cfg(target_arch = "dcpu32")]
    pub(super) fn here_body(&mut self, data: &mut [u8]) -> Result<usize, Error> {
        let mut fields = Fields { arguments: None, count: 0, start: 0, keep_empty: false, whitespace: false };
        while let Some(mut byte) = self.peek() {
            self.at += 1;
            match byte {
                b'$' => {
                    self.parameter(data, None, &mut fields, true, 0)?;
                    continue;
                }
                b'`' => {
                    self.backquote(data, &mut fields, true)?;
                    continue;
                }
                b'\\' if self.peek().is_some_and(|next| matches!(next, b'$' | b'`' | b'\\')) => {
                    byte = self.peek().unwrap();
                    self.at += 1;
                }
                _ => (),
            }
            Self::push(data, &mut self.used, byte)?;
        }
        Ok(self.used)
    }
}
