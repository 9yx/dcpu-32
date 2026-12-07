//! Terminal-independent vi command-line editing.

extern crate alloc;
use alloc::vec::Vec;
use core::ops::Range;
use dcpu32_user::{encoding::{case::CaseMapping, conversion::LocaleCodeset}, ENOMEM};

pub(super) mod search;
mod repeat;
use repeat::{Edit, Input, Motion, Repeat};
use search::Direction;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Insert,
    Replace,
    Command,
}

#[derive(Clone, Copy)]
enum Pending {
    Operator(u8, usize),
    Argument { command: u8, count: usize, operator: Option<u8> },
    Macro,
}

#[derive(Clone, Copy)]
struct Character {
    bytes: [u8; 4],
    len: usize,
}

impl Character {
    fn new(input: &[u8]) -> Option<Self> {
        if input.is_empty() || input.len() > 4 || input.contains(&0) {
            return None;
        }
        let mut bytes = [0; 4];
        bytes[..input.len()].copy_from_slice(input);
        Some(Self { bytes, len: input.len() })
    }

    fn bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}

#[derive(Clone, Copy)]
struct Find {
    character: Character,
    forward: bool,
    till: bool,
}

#[derive(Default)]
pub(super) struct Saved {
    yank: Vec<u8>,
    find: Option<Find>,
    repeat: Option<Repeat>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Completion {
    List,
    Prefix,
    All,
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
    Complete(Completion),
    ExternalEditor(Option<usize>),
    Macro(u8),
}

pub(super) struct Line<'a> {
    pub(super) text: Vec<u8>,
    pub(super) cursor: usize,
    pub(super) case: CaseMapping,
    mode: Mode,
    pending: Option<Pending>,
    count: Option<usize>,
    saved: &'a mut Saved,
    undo: Option<(Vec<u8>, usize)>,
    original: Vec<u8>,
    insertion: Option<Repeat>,
    pub(super) modified: bool,
}

#[derive(Default)]
pub(super) struct Draft {
    text: Vec<u8>,
    undo: Option<(Vec<u8>, usize)>,
    original: Vec<u8>,
}

impl<'a> Line<'a> {
    pub(super) fn new(case: CaseMapping, saved: &'a mut Saved) -> Self {
        Self {
            text: Vec::new(), cursor: 0, case, mode: Mode::Insert, pending: None,
            count: None, saved, undo: Some((Vec::new(), 0)), original: Vec::new(),
            insertion: None, modified: false,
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

    pub(super) fn take_draft(&mut self) -> Draft {
        Draft {
            text: core::mem::take(&mut self.text),
            undo: self.undo.take(),
            original: core::mem::take(&mut self.original),
        }
    }

    pub(super) fn restore_draft(&mut self, draft: Draft) {
        self.text = draft.text;
        self.undo = draft.undo;
        self.original = draft.original;
        self.cursor = 0;
        self.modified = false;
    }

    fn checkpoint(&mut self) -> Result<(), u32> {
        self.undo = Some((copy(&self.text)?, self.cursor));
        Ok(())
    }

    pub(super) fn insert(&mut self, key: &[u8]) -> Result<Action, u32> {
        let Some(character) = Character::new(key) else { return Ok(Action::Alert) };
        self.record_input(Input::Character(character))?;
        let end = if self.mode == Mode::Replace { self.next(self.cursor) } else { self.cursor };
        replace(&mut self.text, self.cursor..end, key, 1)?;
        self.cursor += key.len();
        self.modified = true;
        Ok(Action::Redraw)
    }

    pub(super) fn erase(&mut self) -> Result<Action, u32> {
        if self.cursor == 0 {
            return Ok(Action::Alert);
        }
        self.record_input(Input::Erase)?;
        let from = self.previous(self.cursor);
        self.text.drain(from..self.cursor);
        self.cursor = from;
        self.modified = true;
        Ok(Action::Redraw)
    }

    pub(super) fn kill(&mut self) -> Result<Action, u32> {
        if !self.text.is_empty() {
            self.record_input(Input::Kill)?;
            self.modified = true;
        }
        self.text.clear();
        self.cursor = 0;
        Ok(Action::Redraw)
    }

    pub(super) fn erase_word(&mut self) -> Result<Action, u32> {
        let mut from = self.cursor;
        while from != 0 && self.class(self.previous(from), false) != 1 {
            from = self.previous(from);
        }
        while from != 0 && self.class(self.previous(from), false) == 1 {
            from = self.previous(from);
        }
        if from != self.cursor {
            self.record_input(Input::EraseWord)?;
            self.modified = true;
        }
        self.text.drain(from..self.cursor);
        self.cursor = from;
        Ok(Action::Redraw)
    }

    pub(super) fn word_at_cursor(&self) -> Option<Range<usize>> {
        let mut start = 0;
        let mut quote = 0;
        let mut escaped = false;
        for (index, &byte) in self.text.iter().enumerate() {
            if core::mem::take(&mut escaped) {
                continue;
            }
            match byte {
                b'\\' if quote != b'\'' => escaped = true,
                b'\'' | b'"' if quote == 0 => quote = byte,
                byte if byte == quote => quote = 0,
                b' ' | b'\t' | b'\n' if quote == 0 => {
                    if (start..index).contains(&self.cursor) {
                        return Some(start..index);
                    }
                    start = index + 1;
                }
                _ => (),
            }
        }
        (start..self.text.len()).contains(&self.cursor).then_some(start..self.text.len())
    }

    pub(super) fn replace_word(&mut self, span: Range<usize>, value: &[u8]) -> Result<(), u32> {
        self.checkpoint()?;
        let start = span.start;
        replace(&mut self.text, span, value, 1)?;
        self.cursor = start + value.len();
        self.mode = Mode::Insert;
        self.modified = true;
        Ok(())
    }

    pub(super) fn key(&mut self, key: &[u8], previous: &[u8]) -> Result<Action, u32> {
        if key == b"\n" {
            return self.accept();
        }
        if self.inserting() {
            if key == b"\x1b" {
                self.finish_insertion()?;
                self.leave_insert();
                return Ok(Action::Redraw);
            }
            return self.insert(key);
        }
        if matches!(self.pending, Some(Pending::Macro)) {
            self.pending = None;
            return Ok(match key {
                [letter] if letter.is_ascii_alphabetic() => Action::Macro(*letter),
                _ => Action::Redraw,
            });
        }
        if let Some(Pending::Argument { command, count, operator }) = self.pending {
            self.pending = None;
            if key == b"\x1b" {
                return Ok(Action::Alert);
            }
            let Some(character) = Character::new(key) else { return Ok(Action::Alert) };
            if command == b'r' {
                return self.edit(Edit::Replace(character), Some(count), previous);
            }
            let find = Find {
                character,
                forward: command.is_ascii_lowercase(),
                till: matches!(command, b't' | b'T'),
            };
            self.saved.find = Some(find);
            return self.apply_find(find, count, operator);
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
        let (operator, prefix_count) = match self.pending.take() {
            Some(Pending::Operator(op, count)) => (Some(op), count),
            _ => (None, 1),
        };
        let times = prefix_count.saturating_mul(count.unwrap_or(1));
        if matches!(key, b'f' | b'F' | b't' | b'T') {
            self.pending = Some(Pending::Argument { command: key, count: times, operator });
            return Ok(Action::Redraw);
        }
        if matches!(key, b';' | b',') {
            let Some(mut find) = self.saved.find else { return Ok(Action::Alert) };
            find.forward ^= key == b',';
            return self.apply_find(find, times, operator);
        }
        if let Some(op) = operator {
            return self.edit(Edit::Operator(op, Motion::Key(key)), Some(times), previous);
        }
        match key {
            b'\x1b' | b'\x0c' => (),
            b'k' | b'-' => return Ok(Action::Older(times)),
            b'j' | b'+' => return Ok(Action::Newer(times)),
            b'G' => return Ok(Action::History(count)),
            b'v' => return Ok(Action::ExternalEditor(count)),
            b'@' => self.pending = Some(Pending::Macro),
            b'/' => return Ok(Action::Search(Direction::Older)),
            b'?' => return Ok(Action::Search(Direction::Newer)),
            b'n' | b'N' => return Ok(Action::RepeatSearch(key == b'N')),
            b'.' => return self.repeat_edit(count, previous),
            b'=' => return Ok(Action::Complete(Completion::List)),
            b'\\' => return Ok(Action::Complete(Completion::Prefix)),
            b'*' => return Ok(Action::Complete(Completion::All)),
            b'#' => return self.comment_line(),
            b'd' | b'c' | b'y' => self.pending = Some(Pending::Operator(key, times)),
            b'r' => self.pending = Some(Pending::Argument { command: key, count: times, operator: None }),
            b'C' | b'D' | b'Y' | b'S' | b'x' | b's' | b'X' | b'i' | b'a' | b'I' | b'A' | b'R' | b'p' | b'P' | b'~' | b'_' => {
                return self.edit(Edit::Key(key), count, previous);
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

    pub(super) fn accept(&mut self) -> Result<Action, u32> {
        self.finish_insertion()?;
        Ok(Action::Accept)
    }

    fn comment_line(&mut self) -> Result<Action, u32> {
        // A quoted newline can put several physical lines in the edit buffer.
        // Prefix each one so the result stays a comment when read from history.
        let length = self.text.len();
        let prefixes = 1 + self.text.iter().filter(|&&byte| byte == b'\n').count();
        self.text.try_reserve(prefixes).map_err(|_| ENOMEM)?;
        let mut destination = length + prefixes;
        self.text.resize(destination, b'#');
        for source in (0..length).rev() {
            let byte = self.text[source];
            if byte == b'\n' {
                destination -= 1;
                self.text[destination] = b'#';
            }
            destination -= 1;
            self.text[destination] = byte;
        }
        self.text[0] = b'#';
        Ok(Action::Accept)
    }

    fn leave_insert(&mut self) {
        self.mode = Mode::Command;
        self.cursor = self.previous(self.cursor);
    }

    fn apply_find(&mut self, find: Find, count: usize, operator: Option<u8>) -> Result<Action, u32> {
        if let Some(operator) = operator {
            self.edit(Edit::Operator(operator, Motion::Find(find)), Some(count), b"")
        } else {
            self.find(find, count, None)
        }
    }

    fn insert_previous_word(&mut self, previous: &[u8], count: Option<usize>) -> Result<Action, u32> {
        let mut words = previous.split(|byte| matches!(byte, b' ' | b'\t' | b'\n'))
            .filter(|word| !word.is_empty());
        let word = match count {
            Some(count) => words.nth(count - 1),
            None => words.next_back(),
        };
        let Some(word) = word else { return Ok(Action::Alert) };
        let mut insertion = Vec::new();
        insertion.try_reserve_exact(word.len() + 1).map_err(|_| ENOMEM)?;
        insertion.push(b' ');
        insertion.extend_from_slice(word);
        let at = self.next(self.cursor);
        self.replace_word(at..at, &insertion)?;
        Ok(Action::Redraw)
    }

    fn toggle_case(&mut self, count: usize) -> Result<Action, u32> {
        if self.text.is_empty() {
            return Ok(Action::Alert);
        }
        let start = self.cursor;
        let mut end = start;
        let mut result = Vec::new();
        let mut last = 0;
        for _ in 0..count {
            if end == self.text.len() {
                break;
            }
            let next = self.next(end);
            let original = &self.text[end..next];
            let mut mapped = [0; 4];
            let replacement = self.case.toggle(original, &mut mapped)
                .filter(|bytes| !bytes.contains(&0)).unwrap_or(original);
            last = result.len();
            result.try_reserve(replacement.len()).map_err(|_| ENOMEM)?;
            result.extend_from_slice(replacement);
            end = next;
        }
        let cursor = start + if end == self.text.len() { last } else { result.len() };
        if self.text[start..end] != result {
            self.checkpoint()?;
            replace(&mut self.text, start..end, &result, 1)?;
            self.modified = true;
        }
        self.cursor = cursor;
        Ok(Action::Redraw)
    }

    fn replace_character(&mut self, key: &[u8], count: usize) -> Result<Action, u32> {
        if self.text.is_empty() {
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
        Ok(Action::Redraw)
    }

    fn find(&mut self, find: Find, mut count: usize, operator: Option<u8>) -> Result<Action, u32> {
        let mut at = self.cursor;
        loop {
            let next = if find.forward { self.next(at) } else { self.previous(at) };
            if at == next || next == self.text.len() {
                return Ok(Action::Alert);
            }
            at = next;
            if &self.text[at..self.next(at)] == find.character.bytes() {
                count -= 1;
                if count == 0 {
                    break;
                }
            }
        }
        if find.till {
            at = if find.forward { self.previous(at) } else { self.next(at) };
        }
        if let Some(op) = operator {
            return self.operate_motion(op, at, find.forward);
        }
        self.cursor = at;
        Ok(Action::Redraw)
    }

    fn operate_motion(&mut self, op: u8, end: usize, inclusive: bool) -> Result<Action, u32> {
        let end = if inclusive { self.next(end) } else { end };
        self.operate(op, self.cursor.min(end)..self.cursor.max(end))
    }

    fn operate(&mut self, op: u8, span: Range<usize>) -> Result<Action, u32> {
        if span.is_empty() && op != b'c' {
            return Ok(Action::Alert);
        }
        if op == b'd' || op == b'y' {
            let selection = copy(&self.text[span.clone()])?;
            self.saved.yank = selection;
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
            b'^' => {
                at = 0;
                while at < length && self.class(at, true) == 0 {
                    at = self.next(at);
                }
                return Some(if at < length { at } else { 0 });
            }
            b'$' => return Some(self.last()),
            b'|' if self.case.is_utf8() => return Some(LocaleCodeset::UTF8.byte_offset(&self.text, times - 1)),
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
        if at == self.text.len() {
            return 0;
        }
        let character = self.case.decode(&self.text[at..]).map(|(ch, _)| ch);
        if character.is_some_and(|ch| self.case.is_blank(ch)) {
            0
        } else if big || character.is_some_and(|ch| ch == '_' || self.case.is_alnum(ch)) {
            1
        } else {
            2
        }
    }

    pub(super) fn next(&self, at: usize) -> usize {
        let rest = &self.text[at..];
        at + if self.case.is_utf8() { LocaleCodeset::UTF8.first_character_width(rest) } else { usize::from(!rest.is_empty()) }
    }

    pub(super) fn previous(&self, at: usize) -> usize {
        if self.case.is_utf8() {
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
            assert_ne!(line.key(key, b""), Ok(Action::Alert));
        }
    }

    #[test]
    fn composed_edit_keeps_multibyte_character_boundaries() {
        let mut saved = Saved::default();
        let mut line = Line::new(CaseMapping::UTF8, &mut saved);
        input(&mut line, &[b"a", "中".as_bytes(), "é".as_bytes(), b"\x1b", b"h", b"x"]);
        assert_eq!(line.text, "aé".as_bytes());
        assert_eq!(line.cursor, 1);
        input(&mut line, &[b"u"]);
        assert_eq!(line.text, "a中é".as_bytes());
    }

    #[test]
    fn operator_counts_and_history_copy_use_the_same_edit_buffer() {
        let mut saved = Saved::default();
        let mut line = Line::new(CaseMapping::PORTABLE, &mut saved);
        input(&mut line, &[b"\x1b", b"k"]);
        line.load(b"one two three").unwrap();
        input(&mut line, &[b"2", b"d", b"w"]);
        assert_eq!(line.text, b"three");
        input(&mut line, &[b"P"]);
        assert_eq!(line.text, b"one two three");
        input(&mut line, &[b"U"]);
        assert_eq!(line.text, b"one two three");
    }

    #[test]
    fn find_repeat_uses_the_new_count_and_keeps_its_original_direction() {
        let mut saved = Saved::default();
        {
            let mut line = Line::new(CaseMapping::PORTABLE, &mut saved);
            line.load(b"a,b,c,d,e").unwrap();
            input(&mut line, &[b"\x1b", b"2", b"f", b","]);
            assert_eq!(line.cursor, 3);
            input(&mut line, &[b";"]);
            assert_eq!(line.cursor, 5);
            input(&mut line, &[b","]);
            assert_eq!(line.cursor, 3);
            input(&mut line, &[b"2", b";"]);
            assert_eq!(line.cursor, 7);
        }
        let mut line = Line::new(CaseMapping::PORTABLE, &mut saved);
        line.load(b"a,b").unwrap();
        input(&mut line, &[b"\x1b", b";"]);
        assert_eq!(line.cursor, 1);
        assert_eq!(line.key(b";", b""), Ok(Action::Alert));
        assert_eq!(line.cursor, 1);
    }

    #[test]
    fn find_motions_share_character_boundaries_with_operators() {
        let mut saved = Saved::default();
        let mut line = Line::new(CaseMapping::UTF8, &mut saved);
        line.load("aé中éz".as_bytes()).unwrap();
        input(&mut line, &[b"\x1b", b"d", b"2", b"f", "é".as_bytes()]);
        assert_eq!(line.text, b"z");
        input(&mut line, &[b"u"]);
        assert_eq!(line.text, "aé中éz".as_bytes());
        input(&mut line, &[b"d", b"t", "é".as_bytes()]);
        assert_eq!(line.text, "é中éz".as_bytes());
        input(&mut line, &[b"$", b"y", b"F", "中".as_bytes()]);
        assert_eq!(line.saved.yank, "中é".as_bytes());
        input(&mut line, &[b"T", "中".as_bytes()]);
        assert_eq!(&line.text[line.cursor..], "éz".as_bytes());
        input(&mut line, &[b"d", b"F"]);
        assert_eq!(line.key(b"x", b""), Ok(Action::Alert));
        assert_eq!(&line.text[line.cursor..], "éz".as_bytes());
    }

    #[test]
    fn completion_replaces_only_the_shell_word_at_the_cursor() {
        let mut saved = Saved::default();
        let mut line = Line::new(CaseMapping::PORTABLE, &mut saved);
        line.load(b"cat a\\ b 'x y' tail").unwrap();
        line.cursor = 7;
        let span = line.word_at_cursor().unwrap();
        assert_eq!(&line.text[span.clone()], b"a\\ b");
        line.replace_word(span, b"'/tmp/a b'").unwrap();
        assert_eq!(line.text, b"cat '/tmp/a b' 'x y' tail");
        assert_eq!(line.cursor, b"cat '/tmp/a b'".len());
        assert!(line.inserting());
        line.cursor = line.text.len() - b" y' tail".len();
        assert_eq!(&line.text[line.word_at_cursor().unwrap()], b"'x y'");
    }

    #[test]
    fn repeat_recalculates_an_operator_motion_and_can_be_undone_as_one_change() {
        let mut saved = Saved::default();
        let mut line = Line::new(CaseMapping::PORTABLE, &mut saved);
        line.load(b"one two three").unwrap();
        input(&mut line, &[b"\x1b", b"c", b"w", b"x", b" ", b"\x1b", b"w", b"."]);
        assert_eq!(line.text, b"x x three");
        input(&mut line, &[b"u"]);
        assert_eq!(line.text, b"x two three");
    }

    #[test]
    fn counted_insert_records_backspace_and_can_use_a_new_repeat_count() {
        let mut saved = Saved::default();
        let mut line = Line::new(CaseMapping::PORTABLE, &mut saved);
        line.load(b"base").unwrap();
        input(&mut line, &[b"\x1b", b"2", b"A", b"x", b"y"]);
        assert_eq!(line.erase(), Ok(Action::Redraw));
        input(&mut line, &[b"\x1b"]);
        assert_eq!(line.text, b"basexx");
        input(&mut line, &[b"3", b".", b"."]);
        assert_eq!(line.text, b"basexxxxxxxx");
    }

    #[test]
    fn repeat_keeps_replace_mode_and_multibyte_input_across_lines() {
        let mut saved = Saved::default();
        {
            let mut line = Line::new(CaseMapping::UTF8, &mut saved);
            line.load(b"abc").unwrap();
            input(&mut line, &[b"\x1b", b"R", "é".as_bytes(), "中".as_bytes(), b"\n"]);
            assert_eq!(line.text, "é中c".as_bytes());
        }
        let mut line = Line::new(CaseMapping::UTF8, &mut saved);
        line.load("xyé".as_bytes()).unwrap();
        input(&mut line, &[b"\x1b", b"."]);
        assert_eq!(line.text, "é中é".as_bytes());
    }

    #[test]
    fn case_toggle_counts_characters_and_keeps_the_cursor_on_the_last_character() {
        let mut saved = Saved::default();
        let mut line = Line::new(CaseMapping::UTF8, &mut saved);
        input(&mut line, &["ı".as_bytes(), b"!", "Ж".as_bytes(), b"\x1b", b"0", b"9", b"~"]);
        assert_eq!(line.text, "I!ж".as_bytes());
        assert_eq!(line.cursor, 2);
        input(&mut line, &[b"."]);
        assert_eq!(line.text, "I!Ж".as_bytes());
        input(&mut line, &[b"u"]);
        assert_eq!(line.text, "I!ж".as_bytes());
    }

    #[test]
    fn previous_word_repeat_uses_current_history_and_missing_words_leave_the_line_intact() {
        let mut saved = Saved::default();
        let mut line = Line::new(CaseMapping::UTF8, &mut saved);
        input(&mut line, &[b":", b"\x1b", b"9"]);
        assert_eq!(line.key(b"_", b"first last"), Ok(Action::Alert));
        assert_eq!(line.text, b":");
        assert_eq!(line.key(b"_", b"  first\tlast  "), Ok(Action::Redraw));
        assert!(line.inserting());
        input(&mut line, &[b"\x1b"]);
        assert_eq!(line.key(b".", "different новый".as_bytes()), Ok(Action::Redraw));
        assert_eq!(line.text, ": last новый".as_bytes());
        input(&mut line, &[b"u"]);
        assert_eq!(line.text, b": last");
    }

    #[test]
    fn alias_macros_accept_one_portable_letter_in_command_mode() {
        let mut saved = Saved::default();
        let mut line = Line::new(CaseMapping::UTF8, &mut saved);
        input(&mut line, &[b"@", b"x", b"\x1b", b"@"]);
        assert_eq!(line.key(b"A", b""), Ok(Action::Macro(b'A')));
        input(&mut line, &[b"@", "é".as_bytes()]);
        assert_eq!(line.text, b"@x");
        assert_eq!(line.key(b"x", b""), Ok(Action::Redraw));
        assert_eq!(line.text, b"@");
    }

    #[test]
    fn word_motions_respect_locale_letters_and_blanks() {
        let mut saved = Saved::default();
        let mut portable = Line::new(CaseMapping::PORTABLE, &mut saved);
        input(&mut portable, &[b"A", b"\xff", b"B", b"\x1b", b"0", b"w"]);
        assert_eq!(portable.cursor, 1);
        let mut utf8 = Line::new(CaseMapping::UTF8, &mut saved);
        input(&mut utf8, &["\u{2003}".as_bytes(), "я".as_bytes(), b"\x1b", b"^"]);
        assert_eq!(utf8.cursor, 3);
    }

    #[test]
    fn comment_prefixes_empty_and_nonempty_physical_lines() {
        let mut saved = Saved::default();
        let mut line = Line::new(CaseMapping::PORTABLE, &mut saved);
        for key in [b"\n", b"a", b"\n", b"\n"] {
            line.insert(key).unwrap();
        }
        input(&mut line, &[b"\x1b"]);
        assert_eq!(line.key(b"#", b""), Ok(Action::Accept));
        assert_eq!(line.text, b"#\n#a\n#\n#");
    }

    #[test]
    fn returning_to_the_draft_preserves_single_and_full_undo() {
        let mut saved = Saved::default();
        let mut line = Line::new(CaseMapping::PORTABLE, &mut saved);
        input(&mut line, &[b"\x1b"]);
        line.load(b"abc").unwrap();
        input(&mut line, &[b"$", b"x", b"r", b"B"]);
        let draft = line.take_draft();
        line.load(b"other command").unwrap();
        assert_eq!(line.key(b"u", b""), Ok(Action::Alert));
        line.restore_draft(draft);
        assert_eq!(line.text, b"aB");
        assert_eq!(line.cursor, 0);
        input(&mut line, &[b"u"]);
        assert_eq!(line.text, b"ab");
        input(&mut line, &[b"U"]);
        assert_eq!(line.text, b"abc");
    }
}
