//! Here-document source ranges shared by syntax checks and selected commands.
use core::cell::RefCell;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
use super::Fields;
use super::{comment_end, skip_layout, word_break, Error, Lexer, Output, Vec, Word};

#[derive(Clone, Copy)]
struct Range {
    start: usize,
    end: usize,
}

impl Range {
    fn get(self, bytes: &[u8]) -> &[u8] {
        &bytes[self.start..self.end]
    }
}

#[derive(Clone, Copy)]
struct Entry {
    key: usize,
    scope: usize,
    delimiter: Range,
    literal: bool,
    tabs: bool,
    body: Option<Range>,
    newline: usize,
    next: usize,
    delimiter_newline: bool,
}

struct Registry {
    entries: Vec<Entry>,
    delimiters: Vec<u8>,
}

pub(in crate::shell) struct Documents<'a> {
    source: &'a [u8],
    registry: RefCell<Registry>,
    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
    alias_probe: Option<&'a super::alias::Probe<'a>>,
    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
    lines: Option<&'a super::SourceLines>,
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none"), test))]
impl<'a> Documents<'a> {
    pub(in crate::shell) fn new(source: &'a [u8]) -> Self {
        Self { source, #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))] alias_probe: None,
            #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))] lines: None, registry: RefCell::new(Registry {
            entries: Vec::new(), delimiters: Vec::new(),
        }) }
    }

    pub(in crate::shell) fn root(&self) -> Here<'_> {
        Here { documents: self, scope: 0 }
    }

    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
    pub(super) fn with_alias_probe(source: &'a [u8], probe: &'a super::alias::Probe<'a>) -> Self {
        Self { alias_probe: Some(probe), ..Self::new(source) }
    }

    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
    pub(in crate::shell) fn with_lines(source: &'a [u8], lines: &'a super::SourceLines) -> Self {
        Self { lines: Some(lines), ..Self::new(source) }
    }
}

#[derive(Clone, Copy)]
pub(in crate::shell) struct Here<'a> {
    documents: &'a Documents<'a>,
    scope: usize,
}

impl<'a> Here<'a> {
    fn offset(self, line: &[u8]) -> usize {
        line.as_ptr() as usize - self.documents.source.as_ptr() as usize
    }

    pub(super) fn nested(self, line: &[u8], start: usize) -> Self {
        Self { scope: self.offset(line) + start, ..self }
    }

    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
    pub(in crate::shell) fn line_number(self, source: &[u8], at: usize) -> Option<u32> {
        let lines = self.documents.lines?;
        let start = (source.as_ptr() as usize).checked_sub(self.documents.source.as_ptr() as usize)?;
        let position = start.checked_add(at)?;
        (position <= self.documents.source.len()).then(|| lines.number(position))
    }

    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
    pub(in crate::shell) fn source_lines(self, source: &[u8]) -> Result<Option<super::SourceLines>, Error> {
        self.documents.lines.map(|lines| {
            let start = self.offset(source);
            lines.slice(start..start + source.len())
        }).transpose()
    }

    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
    pub(super) fn alias(self, line: &[u8], start: usize, end: usize, command: bool) -> Result<(), Error> {
        let Some(probe) = self.documents.alias_probe else { return Ok(()) };
        let base = self.offset(line);
        probe.token(self.documents.source, base + start..base + end, command)
    }

    pub(super) fn register(
        self, line: &[u8], at: usize, delimiter: &[u8], literal: bool, tabs: bool,
    ) -> Result<usize, Error> {
        let key = self.offset(line) + at;
        let mut registry = self.documents.registry.borrow_mut();
        if registry.entries.iter().any(|entry| entry.key == key) {
            return Ok(key);
        }
        registry.entries.try_reserve(1).map_err(|_| Error::Limit)?;
        registry.delimiters.try_reserve(delimiter.len()).map_err(|_| Error::Limit)?;
        let start = registry.delimiters.len();
        registry.delimiters.extend_from_slice(delimiter);
        let end = registry.delimiters.len();
        registry.entries.push(Entry {
            key, scope: self.scope, delimiter: Range { start, end }, literal, tabs,
            body: None, newline: 0, next: 0, delimiter_newline: false,
        });
        Ok(key)
    }

    pub(super) fn end(self, line: &[u8], at: usize) -> Result<(), Error> {
        let end = self.offset(line) + at;
        let registry = self.documents.registry.borrow();
        if registry.entries.iter().any(|entry| {
            entry.scope == self.scope && entry.body.is_none() && entry.key < end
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
        for index in 0..registry.entries.len() {
            let entry = registry.entries[index];
            if entry.scope != self.scope || entry.key >= newline {
                continue;
            }
            if entry.body.is_some() {
                if entry.newline == newline {
                    after = entry.next;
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
            registry.entries[index].body = Some(Range { start, end });
            registry.entries[index].newline = newline;
            registry.entries[index].next = next;
            registry.entries[index].delimiter_newline = terminated;
            after = next;
            another_line = terminated;
        }
        Ok((after - base).min(line.len()))
    }

    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none"), test))]
    pub(in crate::shell) fn body(self, key: usize) -> Option<Body<'a>> {
        let registry = self.documents.registry.borrow();
        let entry = registry.entries.iter().find(|entry| entry.key == key)?;
        Some(Body {
            bytes: entry.body?.get(self.documents.source), literal: entry.literal, tabs: entry.tabs,
        })
    }

    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
    pub(in crate::shell) fn append_function_documents(
        self, command: &[u8], output: &mut Vec<u8>,
    ) -> Result<(), Error> {
        let start = self.offset(command);
        let end = start + command.len();
        let registry = self.documents.registry.borrow();
        let mut wrote_separator = false;
        for entry in &registry.entries {
            if !(start..end).contains(&entry.key) {
                continue;
            }
            let body = entry.body.ok_or(Error::Incomplete)?;
            if body.start < end {
                continue;
            }
            let raw = &self.documents.source[body.start..entry.next];
            output.try_reserve(raw.len() + usize::from(!wrote_separator)).map_err(|_| Error::Limit)?;
            if !wrote_separator {
                output.push(b'\n');
                wrote_separator = true;
            }
            output.extend_from_slice(raw);
        }
        Ok(())
    }
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none"), test))]
pub(in crate::shell) struct Body<'a> {
    bytes: &'a [u8],
    pub literal: bool,
    tabs: bool,
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none"), test))]
impl Body<'_> {
    pub(in crate::shell) fn normalize(&self) -> Result<Vec<u8>, Error> {
        let mut at = 0;
        let mut output = Vec::new();
        output.try_reserve_exact(self.bytes.len()).map_err(|_| Error::Limit)?;
        while at < self.bytes.len() {
            let (_, newline) = logical_line(self.bytes, &mut at, self.literal, self.tabs, |_, byte| output.push(byte))?;
            if newline {
                output.push(b'\n');
            }
        }
        Ok(output)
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
        at = skip_layout(line, at, false);
        match line.get(at) {
            Some(b'\n') => at = newline(here, line, at + 1)?,
            Some(b'#') => at = comment_end(line, at),
            _ => return Ok(at),
        }
    }
}

fn logical_line(
    bytes: &[u8], at: &mut usize, literal: bool, tabs: bool, mut emit: impl FnMut(usize, u8),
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
            emit(used, byte);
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
    loop {
        let start = at;
        let mut matches = true;
        let (len, newline) = logical_line(bytes, &mut at, literal, tabs, |index, byte| {
            matches &= delimiter.get(index) == Some(&byte);
        })?;
        if matches && len == delimiter.len() {
            return Ok((start, at, newline));
        }
        if !newline {
            return Err(Error::Incomplete);
        }
    }
}

impl Lexer<'_, '_, '_> {
    pub(super) fn here_delimiter(&mut self, data: &mut Output<'_>) -> Result<(Word, bool), Error> {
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
                b'$' if quote == 0 && self.line.get(self.after_line_continuations(self.at)) == Some(&b'\'') => {
                    self.dollar_quote(Some(data))?;
                    literal = true;
                }
                b'$' if quote != b'\'' => {
                    self.skip_line_continuations();
                    let opener = self.at;
                    match self.peek() {
                        Some(b'{') => {
                            self.at += 1;
                            self.skip_replacement(b'}', quote != 0, 1)?;
                        }
                        Some(b'(') if self.has_arithmetic_open() => self.arithmetic_body(None, 1)?,
                        Some(b'(') => { self.command_source()?; }
                        _ => (),
                    }
                    Self::push(data, &mut self.used, b'$')?;
                    for &byte in &self.line[opener..self.at] {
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
        Ok((Word { start, end: self.used }, literal))
    }

    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
    pub(super) fn here_body(&mut self, data: &mut Output<'_>) -> Result<usize, Error> {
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
