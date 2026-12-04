//! POSIX ctags records consumed by the pager.
use alloc::vec::Vec;
use dcpu32_programs::io::input;
use dcpu32_user::{EINVAL, ENOENT};

use super::{lines::LineReader, positive};

pub(super) struct Tag {
    pub path: Vec<u8>,
    pub address: Address,
}

pub(super) enum Address {
    Line(usize),
    Pattern { text: Vec<u8>, start: bool, end: bool },
}

pub(super) fn find(name: &[u8]) -> Result<Tag, u32> {
    if name.is_empty() {
        return Err(EINVAL);
    }
    input(b"tags", |fd| {
        let mut reader = LineReader::new();
        while let Some(record) = reader.next(fd)? {
            let mut fields = record.splitn(3, |&byte| byte == b'\t');
            if fields.next() != Some(name) {
                continue;
            }
            let path = fields.next().filter(|path| !path.is_empty()).ok_or(EINVAL)?;
            let address = Address::parse(fields.next().ok_or(EINVAL)?)?;
            return Ok(Tag { path: path.to_vec(), address });
        }
        Err(ENOENT)
    })
}

impl Address {
    fn parse(bytes: &[u8]) -> Result<Self, u32> {
        if let Some(line) = positive(bytes) {
            return Ok(Self::Line(line));
        }
        let (&delimiter, rest) = bytes.split_first().ok_or(EINVAL)?;
        if !matches!(delimiter, b'/' | b'?') {
            return Err(EINVAL);
        }
        let pattern = rest.strip_suffix(&[delimiter]).ok_or(EINVAL)?;
        let start = pattern.starts_with(b"^");
        let body = &pattern[usize::from(start)..];
        let end = body.ends_with(b"$");
        let mut body = body[..body.len() - usize::from(end)].iter().copied();
        let mut text = Vec::new();
        while let Some(byte) = body.next() {
            if byte == b'\\' {
                let escaped = body.next().ok_or(EINVAL)?;
                if escaped != delimiter && escaped != b'\\' {
                    return Err(EINVAL);
                }
                text.push(escaped);
            } else if byte == delimiter {
                return Err(EINVAL);
            } else {
                text.push(byte);
            }
        }
        Ok(Self::Pattern { text, start, end })
    }

    pub fn offset(&self, line: &[u8], number: usize, insensitive: bool) -> Option<usize> {
        let Self::Pattern { text, start, end } = self else {
            return matches!(self, Self::Line(target) if *target == number).then_some(0);
        };
        let last = line.len().checked_sub(text.len())?;
        let first = if *end { last } else { 0 };
        let last = if *start { 0 } else { last };
        (first..=last).find(|&at| {
            let candidate = &line[at..at + text.len()];
            if insensitive { candidate.eq_ignore_ascii_case(text) } else { candidate == text }
        })
    }
}
