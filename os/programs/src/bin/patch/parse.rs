//! Parse the textual patch formats without accessing the target filesystem.
use alloc::vec::Vec;
use dcpu32_user::{EINVAL, ENOMEM, EOVERFLOW};

pub(super) fn push<T>(vec: &mut Vec<T>, value: T) -> Result<(), u32> {
    vec.try_reserve(1).map_err(|_| ENOMEM)?;
    vec.push(value);
    Ok(())
}

pub(super) fn extend(vec: &mut Vec<u8>, bytes: &[u8]) -> Result<(), u32> {
    vec.try_reserve(bytes.len()).map_err(|_| ENOMEM)?;
    vec.extend_from_slice(bytes);
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Format { Unified, Context, Normal, Ed }

#[derive(Clone, Copy)]
pub(super) struct Row<'a> {
    pub(super) bytes: &'a [u8],
    pub(super) context: bool,
}

pub(super) struct Hunk<'a> {
    pub(super) old: usize,
    pub(super) new: usize,
    pub(super) before: Vec<Row<'a>>,
    pub(super) after: Vec<Row<'a>>,
}

pub(super) enum Ed<'a> {
    Edit { at: usize, remove: usize, rows: Vec<&'a [u8]> },
    Dot { line: Option<usize> },
}

pub(super) struct Section<'a> {
    pub(super) paths: [Option<&'a [u8]>; 2],
    pub(super) index: Option<&'a [u8]>,
    pub(super) hunks: Vec<Hunk<'a>>,
    pub(super) ed: Vec<Ed<'a>>,
}

pub(super) fn parse(data: &[u8], forced: Option<Format>) -> Result<Vec<Section<'_>>, u32> {
    let mut raw = Vec::new();
    for line in data.split_inclusive(|&byte| byte == b'\n') {
        push(&mut raw, line)?;
    }
    let indent = raw.iter().find_map(|line| {
        let start = line.iter().take_while(|&&byte| matches!(byte, b' ' | b'\t')).count();
        let body = &line[start..];
        (body.starts_with(b"--- ") || body.starts_with(b"*** ") || body.starts_with(b"Index:")
            || body.starts_with(b"@@ ") || normal_header(body).is_ok() || ed_header(body).is_ok())
            .then_some(&line[..start])
    }).unwrap_or(b"");
    for line in &mut raw {
        *line = line.strip_prefix(indent).unwrap_or(line);
    }
    let mut reader = Reader { raw: &raw, at: 0 };
    let mut sections = Vec::new();
    let mut index = None;
    while let Some(line) = reader.peek() {
        let pair = if line.starts_with(b"--- ") && reader.peek_next().is_some_and(|s| s.starts_with(b"+++ ")) {
            Some(Format::Unified)
        } else if line.starts_with(b"*** ") && reader.peek_next().is_some_and(|s| s.starts_with(b"--- ")) {
            Some(Format::Context)
        } else {
            None
        };
        let detected = if pair.is_some() {
            pair
        } else if line.starts_with(b"@@ ") { Some(Format::Unified) }
        else if line == b"***************\n" { Some(Format::Context) }
        else if normal_header(line).is_ok() { Some(Format::Normal) }
        else if ed_header(line).is_ok() { Some(Format::Ed) }
        else { None };
        let Some(format) = detected else {
            if let Some(value) = line.strip_prefix(b"Index:") {
                index = Some(value.trim_ascii());
            } else if let Some(value) = line.strip_prefix(b"diff ") {
                index = value.split(|byte| byte.is_ascii_whitespace()).filter(|part| !part.is_empty()).rev().nth(1);
            }
            reader.at += 1;
            continue;
        };
        if forced.is_some_and(|forced| format != forced) {
            return Err(EINVAL);
        }
        let paths = if pair.is_some() {
            [Some(path(reader.take()?)?), Some(path(reader.take()?)?)]
        } else { [None, None] };
        let mut section = Section { paths, index: index.take(), hunks: Vec::new(), ed: Vec::new() };
        match format {
            Format::Unified => {
                while reader.peek().is_some_and(|line| line.starts_with(b"@@ ")) {
                    push(&mut section.hunks, reader.unified()?)?;
                }
            }
            Format::Context => {
                while reader.peek() == Some(b"***************\n") {
                    push(&mut section.hunks, reader.context()?)?;
                }
            }
            Format::Normal => {
                while reader.peek().is_some_and(|line| normal_header(line).is_ok()) {
                    push(&mut section.hunks, reader.normal()?)?;
                }
            }
            Format::Ed => reader.ed(&mut section.ed)?,
        }
        if section.hunks.is_empty() && section.ed.is_empty() {
            return Err(EINVAL);
        }
        if section.hunks.windows(2).any(|pair| pair[0].old > pair[1].old) {
            return Err(EINVAL);
        }
        push(&mut sections, section)?;
    }
    if sections.is_empty() { Err(EINVAL) } else { Ok(sections) }
}

fn path(line: &[u8]) -> Result<&[u8], u32> {
    let rest = line.get(4..).ok_or(EINVAL)?;
    let name = if let Some(index) = rest.iter().position(|&b| b == b'\t') { &rest[..index] }
        else { rest.split(|byte| byte.is_ascii_whitespace()).next().unwrap_or(b"") };
    if name.is_empty() { Err(EINVAL) } else { Ok(name) }
}

struct Reader<'a, 'r> {
    raw: &'r [&'a [u8]],
    at: usize,
}

impl<'a> Reader<'a, '_> {
    fn peek(&self) -> Option<&'a [u8]> { self.raw.get(self.at).copied() }
    fn peek_next(&self) -> Option<&'a [u8]> { self.raw.get(self.at + 1).copied() }
    fn take(&mut self) -> Result<&'a [u8], u32> {
        let line = self.peek().ok_or(EINVAL)?;
        self.at += 1;
        Ok(line)
    }

    fn content(&mut self, data: &'a [u8]) -> &'a [u8] {
        if self.peek().is_some_and(|line| line.starts_with(b"\\ No newline")) {
            self.at += 1;
            data.strip_suffix(b"\n").unwrap_or(data)
        } else {
            data
        }
    }

    fn unified(&mut self) -> Result<Hunk<'a>, u32> {
        let mut header = self.take()?.strip_prefix(b"@@ -").ok_or(EINVAL)?;
        let (old, n) = unified_range(&mut header)?;
        header = header.strip_prefix(b" +").ok_or(EINVAL)?;
        let (new, m) = unified_range(&mut header)?;
        if !header.starts_with(b" @@") {
            return Err(EINVAL);
        }
        let mut hunk = Hunk { old, new, before: Vec::new(), after: Vec::new() };
        while hunk.before.len() != n || hunk.after.len() != m {
            let (&mark, data) = self.take()?.split_first().ok_or(EINVAL)?;
            let bytes = self.content(data);
            let row = Row { bytes, context: mark == b' ' };
            match mark {
                b'-' | b'+' | b' ' => {
                    if mark != b'+' { push(&mut hunk.before, row)?; }
                    if mark != b'-' { push(&mut hunk.after, row)?; }
                }
                b'\n' if data.is_empty() => {
                    let row = Row { bytes: b"\n", context: true };
                    push(&mut hunk.before, row)?;
                    push(&mut hunk.after, row)?;
                }
                _ => return Err(EINVAL),
            }
            if hunk.before.len() > n || hunk.after.len() > m {
                return Err(EINVAL);
            }
        }
        Ok(hunk)
    }

    fn context(&mut self) -> Result<Hunk<'a>, u32> {
        self.take()?;
        let (old, n) = context_range(self.take()?, b"*** ", b" ****")?;
        let mut before = self.context_rows(n, b'-')?;
        let (new, m) = context_range(self.take()?, b"--- ", b" ----")?;
        let mut after = self.context_rows(m, b'+')?;
        if before.is_empty() && n != 0 {
            for &row in after.iter().filter(|row| row.context) { push(&mut before, row)?; }
        }
        if after.is_empty() && m != 0 {
            for &row in before.iter().filter(|row| row.context) { push(&mut after, row)?; }
        }
        if before.len() != n || after.len() != m {
            return Err(EINVAL);
        }
        if before.iter().filter(|row| row.context).count() != after.iter().filter(|row| row.context).count() {
            return Err(EINVAL);
        }
        Ok(Hunk { old, new, before, after })
    }

    fn context_rows(&mut self, count: usize, changed: u8) -> Result<Vec<Row<'a>>, u32> {
        let mut rows = Vec::new();
        while rows.len() < count {
            let Some(line) = self.peek() else { break };
            if line.len() < 2 || line[1] != b' ' || !matches!(line[0], b' ' | b'!') && line[0] != changed {
                break;
            }
            self.at += 1;
            push(&mut rows, Row { bytes: self.content(&line[2..]), context: line[0] == b' ' })?;
        }
        Ok(rows)
    }

    fn normal(&mut self) -> Result<Hunk<'a>, u32> {
        let (old, n, new, m) = normal_header(self.take()?)?;
        let mut before = Vec::new();
        let mut after = Vec::new();
        for _ in 0..n {
            let data = self.take()?.strip_prefix(b"< ").ok_or(EINVAL)?;
            push(&mut before, Row { bytes: self.content(data), context: false })?;
        }
        if n != 0 && m != 0 && self.take()? != b"---\n" {
            return Err(EINVAL);
        }
        for _ in 0..m {
            let data = self.take()?.strip_prefix(b"> ").ok_or(EINVAL)?;
            push(&mut after, Row { bytes: self.content(data), context: false })?;
        }
        Ok(Hunk { old, new, before, after })
    }

    fn ed(&mut self, edits: &mut Vec<Ed<'a>>) -> Result<(), u32> {
        while let Some(line) = self.peek() {
            if let Ok((address, count, command)) = ed_header(line) {
                self.at += 1;
                let mut rows = Vec::new();
                if command != b'd' {
                    loop {
                        let line = self.take()?;
                        if line == b".\n" {
                            break;
                        }
                        push(&mut rows, line)?;
                    }
                }
                push(edits, Ed::Edit { at: address, remove: count, rows })?;
            } else if line == b"s/.//\n" {
                self.at += 1;
                push(edits, Ed::Dot { line: None })?;
            } else if let Some(prefix) = line.strip_suffix(b"s/^\\.\\.$/./\n") {
                let mut prefix = prefix;
                let number = number(&mut prefix)?;
                if !prefix.is_empty() {
                    return Err(EINVAL);
                }
                self.at += 1;
                push(edits, Ed::Dot { line: Some(number) })?;
            } else if line == b"a\n" {
                self.at += 1;
                let mut rows = Vec::new();
                loop {
                    let line = self.take()?;
                    if line == b".\n" { break; }
                    push(&mut rows, line)?;
                }
                push(edits, Ed::Edit { at: usize::MAX, remove: 0, rows })?;
            } else {
                break;
            }
        }
        Ok(())
    }
}

pub(super) fn number(rest: &mut &[u8]) -> Result<usize, u32> {
    let original = rest.len();
    let mut number = 0usize;
    while let Some((&digit @ b'0'..=b'9', tail)) = rest.split_first() {
        number = number.checked_mul(10).and_then(|n| n.checked_add(usize::from(digit - b'0')))
            .ok_or(EOVERFLOW)?;
        *rest = tail;
    }
    if original == rest.len() { Err(EINVAL) } else { Ok(number) }
}

fn numbers(rest: &mut &[u8]) -> Result<(usize, usize), u32> {
    let first = number(rest)?;
    let last = if let Some(tail) = rest.strip_prefix(b",") {
        *rest = tail;
        number(rest)?
    } else { first };
    if first > last { Err(EINVAL) } else { Ok((first, last)) }
}

fn range(first: usize, last: usize) -> Result<(usize, usize), u32> {
    if first == 0 { Err(EINVAL) } else { Ok((first - 1, last - first + 1)) }
}

fn unified_range(rest: &mut &[u8]) -> Result<(usize, usize), u32> {
    let first = number(rest)?;
    let count = if let Some(tail) = rest.strip_prefix(b",") {
        *rest = tail;
        number(rest)?
    } else { 1 };
    if count == 0 { Ok((first, count)) }
    else { Ok((first.checked_sub(1).ok_or(EINVAL)?, count)) }
}

fn context_range(line: &[u8], marker: &[u8], tail: &[u8]) -> Result<(usize, usize), u32> {
    let mut data = line.strip_prefix(marker).ok_or(EINVAL)?;
    let (a, b) = numbers(&mut data)?;
    if data.trim_ascii_end() != tail {
        return Err(EINVAL);
    }
    if a == 0 && b == 0 { Ok((0, 0)) } else { range(a, b) }
}

fn normal_header(line: &[u8]) -> Result<(usize, usize, usize, usize), u32> {
    let mut rest = line.trim_ascii_end();
    let (a, b) = numbers(&mut rest)?;
    let (&verb, remaining) = rest.split_first().ok_or(EINVAL)?;
    rest = remaining;
    let (c, d) = numbers(&mut rest)?;
    if !rest.is_empty() {
        return Err(EINVAL);
    }
    let (old, n) = if verb == b'a' { (b, 0) } else { range(a, b)? };
    let (new, m) = if verb == b'd' { (d, 0) } else { range(c, d)? };
    if !matches!(verb, b'a' | b'c' | b'd') {
        return Err(EINVAL);
    }
    Ok((old, n, new, m))
}

fn ed_header(line: &[u8]) -> Result<(usize, usize, u8), u32> {
    let mut rest = line.trim_ascii_end();
    let (first, last) = numbers(&mut rest)?;
    let [verb @ (b'a' | b'c' | b'd')] = rest else { return Err(EINVAL) };
    let (at, count) = if *verb == b'a' { (last, 0) } else { range(first, last)? };
    Ok((at, count, *verb))
}
