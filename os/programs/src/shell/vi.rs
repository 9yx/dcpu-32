//! Terminal-independent vi command-line editing.

extern crate alloc;
use alloc::vec::Vec;
use core::ops::Range;
use dcpu32_user::{encoding::conversion::LocaleCodeset, ENOMEM};

pub(super) mod search;
use search::Direction;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Insert,
    Replace,
    Command,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Redraw,
    Alert,
    Accept,
    Older(usize),
    Newer(usize),
    History(Option<usize>),
    Search(Direction),
    RepeatSearch(bool),
}

pub(super) struct Line<'a> {
    pub(super) text: Vec<u8>,
    pub(super) cursor: usize,
    pub(super) multibyte: bool,
    mode: Mode,
    pending: Option<(u8, usize)>,
    count: Option<usize>,
    saved: &'a mut Vec<u8>,
    undo: Option<(Vec<u8>, usize)>,
    original: Vec<u8>,
    pub(super) modified: bool,
}

impl<'a> Line<'a> {
    pub(super) fn new(multibyte: bool, saved: &'a mut Vec<u8>) -> Self {
        Self {
            text: Vec::new(), cursor: 0, multibyte, mode: Mode::Insert, pending: None,
            count: None, saved, undo: Some((Vec::new(), 0)), original: Vec::new(), modified: false,
        }
    }

    pub(super) fn inserting(&self) -> bool {
        self.mode != Mode::Command
    }

    pub(super) fn load(&mut self, text: &[u8]) -> Result<(), u32> {
        let next = copy(text)?;
        let original = copy(text)?;
        self.text = next;
        self.original = original;
        self.cursor = 0;
        self.undo = None;
        self.modified = false;
        Ok(())
    }

    fn checkpoint(&mut self) -> Result<(), u32> {
        self.undo = Some((copy(&self.text)?, self.cursor));
        Ok(())
    }

    pub(super) fn insert(&mut self, key: &[u8]) -> Result<Action, u32> {
        if key.contains(&0) {
            return Ok(Action::Alert);
        }
        let end = if self.mode == Mode::Replace { self.next(self.cursor) } else { self.cursor };
        replace(&mut self.text, self.cursor..end, key, 1)?;
        self.cursor += key.len();
        self.modified = true;
        Ok(Action::Redraw)
    }

    pub(super) fn erase(&mut self) -> Action {
        if self.cursor == 0 {
            return Action::Alert;
        }
        let from = self.previous(self.cursor);
        self.text.drain(from..self.cursor);
        self.cursor = from;
        self.modified = true;
        Action::Redraw
    }

    pub(super) fn kill(&mut self) -> Action {
        self.modified |= !self.text.is_empty();
        self.text.clear();
        self.cursor = 0;
        Action::Redraw
    }

    pub(super) fn erase_word(&mut self) -> Action {
        let mut from = self.cursor;
        while from != 0 && self.class(self.previous(from), false) != 1 {
            from = self.previous(from);
        }
        while from != 0 && self.class(self.previous(from), false) == 1 {
            from = self.previous(from);
        }
        self.modified |= from != self.cursor;
        self.text.drain(from..self.cursor);
        self.cursor = from;
        Action::Redraw
    }

    pub(super) fn key(&mut self, key: &[u8]) -> Result<Action, u32> {
        if key == b"\n" {
            return Ok(Action::Accept);
        }
        if self.inserting() {
            if key == b"\x1b" {
                self.mode = Mode::Command;
                self.cursor = self.previous(self.cursor);
                return Ok(Action::Redraw);
            }
            return self.insert(key);
        }
        if let Some((b'r', count)) = self.pending.take_if(|(op, _)| *op == b'r') {
            if self.text.is_empty() || key == b"\x1b" || key.contains(&0) {
                return Ok(Action::Alert);
            }
            let mut end = self.cursor;
            let mut replaced = 0;
            while replaced < count && end < self.text.len() {
                end = self.next(end);
                replaced += 1;
            }
            self.checkpoint()?;
            replace(&mut self.text, self.cursor..end, key, replaced)?;
            self.cursor += (replaced - 1) * key.len();
            self.modified = true;
            return Ok(Action::Redraw);
        }
        let [key] = key else {
            self.pending = None;
            self.count = None;
            return Ok(Action::Alert);
        };
        let key = *key;
        if key.is_ascii_digit() && (key != b'0' || self.count.is_some()) {
            self.count = Some(self.count.unwrap_or(0).saturating_mul(10).saturating_add(usize::from(key - b'0')));
            return Ok(Action::Redraw);
        }
        let count = self.count.take();
        let times = count.unwrap_or(1);
        if let Some((op, previous)) = self.pending.take() {
            let range = if key == op {
                0..self.text.len()
            } else if let Some(end) = self.motion(key, previous.saturating_mul(times)) {
                let end = if matches!(key, b'$' | b'e' | b'E') && end >= self.cursor {
                    self.next(end)
                } else {
                    end
                };
                self.cursor.min(end)..self.cursor.max(end)
            } else {
                return Ok(Action::Alert);
            };
            return self.operate(op, range);
        }
        match key {
            b'\x1b' | b'\x0c' => (),
            b'k' | b'-' => return Ok(Action::Older(times)),
            b'j' | b'+' => return Ok(Action::Newer(times)),
            b'G' => return Ok(Action::History(count)),
            b'/' => return Ok(Action::Search(Direction::Older)),
            b'?' => return Ok(Action::Search(Direction::Newer)),
            b'n' | b'N' => return Ok(Action::RepeatSearch(key == b'N')),
            b'#' => {
                replace(&mut self.text, 0..0, b"#", 1)?;
                return Ok(Action::Accept);
            }
            b'd' | b'c' | b'y' | b'r' => self.pending = Some((key, times)),
            b'C' | b'D' | b'Y' => {
                return self.operate(key.to_ascii_lowercase(), self.cursor..self.text.len());
            }
            b'S' => return self.operate(b'c', 0..self.text.len()),
            b'x' | b's' | b'X' => {
                let mut end = self.cursor;
                for _ in 0..times.min(self.text.len()) {
                    end = if key == b'X' { self.previous(end) } else { self.next(end) };
                }
                return self.operate(if key == b's' { b'c' } else { b'd' }, end.min(self.cursor)..end.max(self.cursor));
            }
            b'i' | b'a' | b'I' | b'A' | b'R' => {
                self.checkpoint()?;
                self.cursor = match key {
                    b'a' => self.next(self.cursor),
                    b'A' => self.text.len(),
                    b'I' => 0,
                    _ => self.cursor,
                };
                self.mode = if key == b'R' { Mode::Replace } else { Mode::Insert };
            }
            b'p' | b'P' if !self.saved.is_empty() => {
                let start = if key == b'p' { self.next(self.cursor) } else { self.cursor };
                self.checkpoint()?;
                replace(&mut self.text, start..start, self.saved, times)?;
                self.cursor = self.previous(start + self.saved.len() * times);
                self.modified = true;
            }
            b'u' => {
                let Some((text, cursor)) = self.undo.take() else { return Ok(Action::Alert) };
                self.text = text;
                self.cursor = cursor.min(self.last());
                self.modified = true;
            }
            b'U' => {
                self.checkpoint()?;
                self.text = copy(&self.original)?;
                self.cursor = 0;
                self.modified = true;
            }
            _ => {
                let Some(cursor) = self.motion(key, times) else { return Ok(Action::Alert) };
                let cursor = cursor.min(self.last());
                if cursor == self.cursor && !matches!(key, b'0' | b'^' | b'$' | b'|') {
                    return Ok(Action::Alert);
                }
                self.cursor = cursor;
            }
        }
        Ok(Action::Redraw)
    }

    fn operate(&mut self, op: u8, span: Range<usize>) -> Result<Action, u32> {
        if span.is_empty() && op != b'c' {
            return Ok(Action::Alert);
        }
        if op == b'd' || op == b'y' {
            let selection = copy(&self.text[span.clone()])?;
            *self.saved = selection;
        }
        if op != b'y' {
            self.checkpoint()?;
            self.cursor = span.start;
            self.text.drain(span);
            self.modified = true;
            if op == b'c' {
                self.mode = Mode::Insert;
            } else {
                self.cursor = self.cursor.min(self.last());
            }
        }
        Ok(Action::Redraw)
    }

    fn motion(&self, key: u8, times: usize) -> Option<usize> {
        let mut at = self.cursor;
        let big = matches!(key, b'W' | b'B' | b'E');
        let length = self.text.len();
        match key {
            b'0' => return Some(0),
            b'^' => return Some(self.text.iter().position(|byte| !matches!(byte, b' ' | b'\t')).unwrap_or(0)),
            b'$' => return Some(self.last()),
            b'|' if self.multibyte => return Some(LocaleCodeset::UTF8.byte_offset(&self.text, times - 1)),
            b'|' => return Some((times - 1).min(length)),
            b'h' | b'l' | b' ' | b'w' | b'W' | b'b' | b'B' | b'e' | b'E' => (),
            _ => return None,
        }
        for _ in 0..times.min(length) {
            let previous = at;
            match key {
                b'h' => at = self.previous(at),
                b'l' | b' ' => at = self.next(at),
                b'w' | b'W' => {
                    let class = self.class(at, big);
                    while at < length && self.class(at, big) == class {
                        at = self.next(at);
                    }
                    while at < length && self.class(at, big) == 0 {
                        at = self.next(at);
                    }
                }
                b'b' | b'B' => {
                    at = self.previous(at);
                    while at != 0 && self.class(at, big) == 0 {
                        at = self.previous(at);
                    }
                    let class = self.class(at, big);
                    while at != 0 && self.class(self.previous(at), big) == class {
                        at = self.previous(at);
                    }
                }
                b'e' | b'E' => {
                    at = self.next(at);
                    while at < length && self.class(at, big) == 0 {
                        at = self.next(at);
                    }
                    let class = self.class(at, big);
                    while self.next(at) < length && self.class(self.next(at), big) == class {
                        at = self.next(at);
                    }
                }
                _ => unreachable!(),
            }
            if at == previous {
                break;
            }
        }
        Some(at)
    }

    fn class(&self, at: usize, big: bool) -> u8 {
        let Some(&byte) = self.text.get(at) else { return 0 };
        let ch = if self.multibyte {
            core::str::from_utf8(&self.text[at..self.next(at)]).ok()
                .and_then(|text| text.chars().next()).unwrap_or(char::from(byte))
        } else {
            char::from(byte)
        };
        if matches!(ch, ' ' | '\t') {
            0
        } else if big || ch == '_' || ch.is_alphanumeric() {
            1
        } else {
            2
        }
    }

    pub(super) fn next(&self, at: usize) -> usize {
        let rest = &self.text[at..];
        at + if self.multibyte { LocaleCodeset::UTF8.first_character_width(rest) } else { usize::from(!rest.is_empty()) }
    }

    pub(super) fn previous(&self, at: usize) -> usize {
        if self.multibyte {
            for start in at.saturating_sub(4)..at {
                if LocaleCodeset::UTF8.first_character_width(&self.text[start..at]) == at - start {
                    return start;
                }
            }
        }
        at.saturating_sub(1)
    }

    fn last(&self) -> usize {
        self.previous(self.text.len())
    }
}

fn replace(text: &mut Vec<u8>, span: Range<usize>, value: &[u8], times: usize) -> Result<(), u32> {
    let inserted = value.len().checked_mul(times).ok_or(ENOMEM)?;
    let end = span.start.checked_add(inserted).ok_or(ENOMEM)?;
    let extra = inserted.saturating_sub(span.len());
    text.try_reserve(extra).map_err(|_| ENOMEM)?;
    let old_len = text.len();
    text.resize(old_len + extra, 0);
    text.copy_within(span.end..old_len, end);
    text.truncate(end + old_len - span.end);
    if !value.is_empty() {
        for chunk in text[span.start..end].chunks_exact_mut(value.len()) {
            chunk.copy_from_slice(value);
        }
    }
    Ok(())
}

fn copy(bytes: &[u8]) -> Result<Vec<u8>, u32> {
    let mut buffer = Vec::new();
    buffer.try_reserve_exact(bytes.len()).map_err(|_| ENOMEM)?;
    buffer.extend_from_slice(bytes);
    Ok(buffer)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(line: &mut Line<'_>, keys: &[&[u8]]) {
        for key in keys {
            assert_ne!(line.key(key), Ok(Action::Alert));
        }
    }

    #[test]
    fn composed_edit_keeps_multibyte_character_boundaries() {
        let mut saved = Vec::new();
        let mut line = Line::new(true, &mut saved);
        input(&mut line, &[b"a", "中".as_bytes(), "é".as_bytes(), b"\x1b", b"h", b"x"]);
        assert_eq!(line.text, "aé".as_bytes());
        assert_eq!(line.cursor, 1);
        input(&mut line, &[b"u"]);
        assert_eq!(line.text, "a中é".as_bytes());
    }

    #[test]
    fn operator_counts_and_history_copy_use_the_same_edit_buffer() {
        let mut saved = Vec::new();
        let mut line = Line::new(false, &mut saved);
        input(&mut line, &[b"\x1b", b"k"]);
        line.load(b"one two three").unwrap();
        input(&mut line, &[b"2", b"d", b"w"]);
        assert_eq!(line.text, b"three");
        input(&mut line, &[b"P"]);
        assert_eq!(line.text, b"one two three");
        input(&mut line, &[b"U"]);
        assert_eq!(line.text, b"one two three");
    }
}
