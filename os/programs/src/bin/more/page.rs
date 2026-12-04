//! Terminal display rows and navigation, independent of file and terminal I/O.
use alloc::{vec, vec::Vec};

#[derive(Clone, Copy)]
struct Glyph {
    byte: u8,
    style: u8,
    offset: usize,
}

pub(super) struct FoldedRow {
    pub text: Vec<u8>,
    pub offset: usize,
}

pub(super) fn fold(line: &[u8], columns: usize, literal: bool, styling: bool) -> Vec<FoldedRow> {
    let mut glyphs: Vec<Glyph> = Vec::new();
    let mut backspace = false;
    let line = if literal { line } else { line.strip_suffix(b"\r").unwrap_or(line) };
    for (offset, &byte) in line.iter().enumerate() {
        if backspace {
            backspace = false;
            if let Some(previous) = glyphs.last_mut() {
                if byte >= b' ' && byte != 127 && previous.byte == byte {
                    previous.style = 1;
                    continue;
                }
                if byte >= b' ' && byte != 127 && (previous.byte == b'_' || byte == b'_') {
                    if byte != b'_' {
                        previous.byte = byte;
                    }
                    previous.style = 4;
                    continue;
                }
                glyphs.pop();
            }
        }
        match byte {
            8 if !literal => backspace = true,
            b'\t' => {
                let count = 8 - (glyphs.len() % columns) % 8;
                glyphs.extend((0..count.min(columns - glyphs.len() % columns)).map(|_| Glyph { byte: b' ', style: 0, offset }));
            }
            0..=31 | 127 => {
                glyphs.push(Glyph { byte: b'^', style: 0, offset });
                glyphs.push(Glyph { byte: byte ^ 64, style: 0, offset });
            }
            _ => glyphs.push(Glyph { byte, style: 0, offset }),
        }
    }
    if backspace {
        glyphs.pop();
    }
    if glyphs.is_empty() {
        return vec![FoldedRow { text: Vec::new(), offset: 0 }];
    }
    glyphs.chunks(columns).map(|row| {
        let mut bytes = Vec::new();
        let mut style = 0;
        for glyph in row {
            if styling && glyph.style != style {
                style = glyph.style;
                bytes.extend_from_slice(match style {
                    1 => b"\x1b[1m",
                    4 => b"\x1b[4m",
                    _ => b"\x1b[0m",
                });
            }
            bytes.push(glyph.byte);
        }
        if style != 0 {
            bytes.extend_from_slice(b"\x1b[0m");
        }
        FoldedRow { text: bytes, offset: row[0].offset }
    }).collect()
}

pub(super) struct Screen {
    pub top: usize,
    pub height: usize,
    pub end: usize,
    half: Option<usize>,
    previous: usize,
    marks: [Option<usize>; 26],
}

impl Screen {
    pub fn new(height: usize) -> Self {
        Self { top: 0, height, end: 0, half: None, previous: 0, marks: [None; 26] }
    }

    pub fn target(&mut self, command: u8, count: Option<usize>) -> Option<usize> {
        let forward = |lines| self.top.saturating_add(lines);
        let back = |lines| self.top.saturating_sub(lines);
        let visible = self.end.saturating_sub(self.top);
        let page = if visible == 0 { self.height } else { visible };
        Some(match command {
            b'f' | 6 | b' ' => forward(count.unwrap_or(page)),
            b'b' | 2 => back(count.unwrap_or(self.height)),
            b'\r' | b'\n' | b'j' => forward(count.unwrap_or(1)),
            b'k' => back(count.unwrap_or(1)),
            b's' => self.end.saturating_add(count.unwrap_or(1).saturating_sub(1)),
            b'g' | b'G' if command == b'g' || count.is_some() => count.unwrap_or(1).saturating_sub(1),
            b'd' | 4 | b'u' | 21 => {
                if let Some(count) = count {
                    self.half = Some(count);
                }
                let half = self.half.unwrap_or_else(|| (self.height / 2).max(1));
                if matches!(command, b'd' | 4) { forward(half) } else { back(half) }
            }
            b'r' | 12 => self.top,
            _ => return None,
        })
    }

    pub fn move_to(&mut self, row: usize) {
        if self.top.abs_diff(row) > self.height {
            self.previous = self.top;
        }
        self.top = row;
    }

    pub fn remap(&mut self, row: impl Fn(usize) -> usize) {
        self.top = row(self.top);
        self.previous = row(self.previous);
        for mark in self.marks.iter_mut().flatten() {
            *mark = row(*mark);
        }
    }

    pub fn mark(&mut self, key: u8) {
        if key.is_ascii_lowercase() {
            self.marks[usize::from(key - b'a')] = Some(self.top);
        }
    }

    pub fn marked(&self, key: u8) -> Option<usize> {
        match key {
            b'\'' => Some(self.previous),
            b'a'..=b'z' => self.marks[usize::from(key - b'a')],
            _ => None,
        }
    }
}
