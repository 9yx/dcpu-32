//! Expand the SCCS identification keywords in a retrieved revision.
use alloc::{format, vec::Vec};

use super::{newline, report::Date};

pub(in super::super) struct Context<'a> {
    pub name: &'a [u8],
    pub path: &'a [u8],
    pub now: Option<Date>,
}

pub(super) struct Expansion<'a> {
    id: &'a [u8],
    sid: [&'a [u8]; 4],
    module: &'a [u8],
    kind: &'a [u8],
    custom: &'a [u8],
    context: &'a Context<'a>,
    now: Option<[[u8; 8]; 3]>,
    latest: Option<[[u8; 8]; 3]>,
}

impl<'a> Expansion<'a> {
    pub(super) fn new(
        id: &'a [u8], module: &'a [u8], kind: &'a [u8], custom: &'a [u8],
        context: &'a Context<'a>, latest: Option<Date>,
    ) -> Self {
        let mut sid = [b"0".as_slice(); 4];
        for (field, part) in sid.iter_mut().zip(id.split(|&byte| byte == b'.')) { *field = part; }
        Self { id, sid, module, kind, custom, context, now: context.now.map(Date::keyword_parts),
            latest: latest.map(Date::keyword_parts) }
    }

    pub(super) fn render(&self, raw: &[u8]) -> Vec<u8> {
        let mut output = Vec::with_capacity(raw.len());
        for (index, line) in raw.split_inclusive(newline).enumerate() {
            self.append_line(&mut output, line, index + 1);
        }
        output
    }

    pub(super) fn append_line(&self, output: &mut Vec<u8>, mut line: &[u8], number: usize) {
        while let Some((&byte, rest)) = line.split_first() {
            let value = match line {
                [b'%', keyword, b'%', ..] => match keyword {
                    b'I' => Some(self.id),
                    b'R' => Some(self.sid[0]),
                    b'L' => Some(self.sid[1]),
                    b'B' => Some(self.sid[2]),
                    b'S' => Some(self.sid[3]),
                    b'M' => Some(self.module),
                    b'Y' => Some(self.kind),
                    b'Q' => Some(self.custom),
                    b'F' => Some(self.context.name),
                    b'P' => Some(self.context.path),
                    b'D' => self.now.as_ref().map(|parts| parts[0].as_slice()),
                    b'H' => self.now.as_ref().map(|parts| parts[1].as_slice()),
                    b'T' => self.now.as_ref().map(|parts| parts[2].as_slice()),
                    b'E' => self.latest.as_ref().map(|parts| parts[0].as_slice()),
                    b'G' => self.latest.as_ref().map(|parts| parts[1].as_slice()),
                    b'U' => self.latest.as_ref().map(|parts| parts[2].as_slice()),
                    b'C' => {
                        output.extend_from_slice(format!("{number}").as_bytes());
                        Some(b"".as_slice())
                    }
                    b'Z' => Some(b"@(#)".as_slice()),
                    b'W' => {
                        output.extend_from_slice(b"@(#)");
                        output.extend_from_slice(self.module);
                        output.push(b'\t');
                        Some(self.id)
                    }
                    b'A' => {
                        for part in [b"@(#)".as_slice(), self.kind, self.module, self.id] {
                            output.extend_from_slice(part);
                        }
                        Some(b"@(#)".as_slice())
                    }
                    _ => None,
                },
                _ => None,
            };
            if let Some(value) = value {
                output.extend_from_slice(value);
                line = &line[3..];
            } else {
                output.push(byte);
                line = rest;
            }
        }
    }
}
