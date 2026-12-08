//! Terminal display rows and navigation, independent of file and terminal I/O.
use super::display::wide_character;
use alloc::vec::Vec;
use dcpu32_user::ffi::wcwidth;

struct Glyph<'a> {
    text: &'a [u8],
    width: usize,
    style: u8,
    offset: usize,
}

pub(super) struct FoldedRow {
    pub text: Vec<u8>,
    pub offset: usize,
}

pub(super) fn fold(line: &[u8], columns: usize, literal: bool, styling: bool) -> Vec<FoldedRow> {
    let line = if literal { line } else { line.strip_suffix(b"\r").unwrap_or(line) };
    let mut glyphs: Vec<Glyph<'_>> = Vec::new();
    let mut offset = 0;
    while offset < line.len() {
        let backspaces = if literal { 0 } else {
            line[offset..].iter().take_while(|&&byte| byte == 8).count()
        };
        offset += backspaces;
        if offset == line.len() {
            glyphs.truncate(glyphs.len().saturating_sub(backspaces));
            break;
        }

        let byte = line[offset];
        let (value, len) = if byte.is_ascii() {
            (u32::from(byte), 1)
        } else {
            wide_character(&line[offset..]).unwrap_or((u32::MAX, 1))
        };
        let width = wcwidth(value as i32);
        let mut glyph = Glyph {
            text: &line[offset..offset + len],
            width: usize::try_from(width).unwrap_or(1),
            style: 0,
            offset,
        };
        offset += len;
        if backspaces != 0 {
            if width > 0 {
                if let Some(previous) = glyphs.last_mut().filter(|previous| previous.width == backspaces) {
                    if previous.text == glyph.text {
                        previous.style = 1;
                        continue;
                    }
                    if byte == b'_' {
                        let underscores = line[glyph.offset..].iter().take_while(|&&byte| byte == b'_').count();
                        if underscores >= backspaces {
                            previous.style = 4;
                            offset = glyph.offset + backspaces;
                            continue;
                        }
                    }
                }
                if backspaces == glyph.width {
                    if let Some(first) = glyphs.len().checked_sub(backspaces) {
                        if glyphs[first..].iter().all(|glyph| glyph.text == b"_") {
                            glyph.offset = glyphs[first].offset;
                            glyph.style = 4;
                        }
                    }
                }
            }
            glyphs.truncate(glyphs.len().saturating_sub(backspaces));
        }
        glyphs.push(glyph);
    }

    let mut rows = Vec::new();
    let mut row = FoldedRow { text: Vec::new(), offset: 0 };
    let mut style = 0;
    let mut column = 0;
    let mut emit = |text: &[u8], width: usize, next_style: u8, offset: usize, column: &mut usize| {
        if width != 0 && *column != 0 && width > columns.saturating_sub(*column) {
            if style != 0 {
                row.text.extend_from_slice(b"\x1b[0m");
                style = 0;
            }
            rows.push(core::mem::replace(&mut row, FoldedRow { text: Vec::new(), offset }));
            *column = 0;
        }
        if row.text.is_empty() {
            row.offset = offset;
        }
        if styling && next_style != style {
            if style != 0 {
                row.text.extend_from_slice(b"\x1b[0m");
            }
            style = next_style;
            match style {
                1 => row.text.extend_from_slice(b"\x1b[1m"),
                4 => row.text.extend_from_slice(b"\x1b[4m"),
                _ => (),
            }
        }
        row.text.extend_from_slice(text);
        *column += width;
    };
    for glyph in glyphs {
        match glyph.text {
            b"\t" => {
                let start = if column >= columns { 0 } else { column };
                let count = (8 - start % 8).min(columns - start);
                emit(&b"        "[..count], count, 0, glyph.offset, &mut column);
            }
            [byte @ (0..=31 | 127)] => {
                emit(b"^", 1, 0, glyph.offset, &mut column);
                emit(&[byte ^ 64], 1, 0, glyph.offset, &mut column);
            }
            _ => emit(glyph.text, glyph.width, glyph.style, glyph.offset, &mut column),
        }
    }
    if style != 0 {
        row.text.extend_from_slice(b"\x1b[0m");
    }
    rows.push(row);
    rows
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
