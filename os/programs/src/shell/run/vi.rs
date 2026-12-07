//! Read and display an edited command line using the guest terminal API.

mod completion;

use super::{alloc::vec::IntoIter, lookup_pattern_locale, Shell, Vec};
use crate::{io::{number, write_all}, shell::{parameters::LocaleUse, vi::{search::Direction, Action, Completion, Draft, Line, Saved}}};
use dcpu32_user::{
    encoding::{case::CaseMapping, conversion::LocaleCodeset}, ffi::unicode_columns, isatty, tcgetattr, tcgetwinsize, tcsetattr,
    termios::{Termios, ECHO, ECHONL, ICANON, IEXTEN, ISIG, IXON, TCSANOW, VEOF, VERASE, VKILL, VLNEXT, VMIN, VTIME, VWERASE, VEOL},
    ENOMEM, EINTR,
};

struct ModeGuard {
    fd: i32,
    original: Termios,
    editing: Termios,
    active: bool,
}

impl ModeGuard {
    fn enter(fd: i32, original: Termios) -> Result<Self, u32> {
        let mut editing = original;
        editing.c_lflag &= !(ICANON | ECHO | ECHONL | IEXTEN);
        editing.c_cc[VMIN] = 1;
        editing.c_cc[VTIME] = 0;
        set_modes(fd, &editing)?;
        Ok(Self { fd, original, editing, active: true })
    }

    fn read_key(&self, shell: &mut Shell<'_>, keys: &mut KeyInput, multibyte: bool, quoted: bool) -> Result<Option<Key>, u32> {
        if quoted {
            let mut literal = self.editing;
            literal.c_lflag &= !ISIG;
            literal.c_iflag &= !IXON;
            set_modes(self.fd, &literal)?;
        }
        let result = Key::read(multibyte, &mut keys.pending, || {
            while let Some(frame) = keys.macros.last_mut() {
                if let Some(byte) = frame.bytes.next() {
                    return Ok(Some(byte));
                }
                keys.macros.pop();
            }
            shell.input_byte(self.fd)
        });
        if quoted {
            set_modes(self.fd, &self.editing)?;
        }
        result
    }

    fn restore(&mut self) -> Result<(), u32> {
        set_modes(self.fd, &self.original)?;
        self.active = false;
        Ok(())
    }
}

impl Drop for ModeGuard {
    fn drop(&mut self) {
        if self.active {
            let _ = self.restore();
        }
    }
}

fn set_modes(fd: i32, modes: &Termios) -> Result<(), u32> {
    loop {
        match tcsetattr(fd, TCSANOW, modes) {
            Err(EINTR) => (),
            result => return result,
        }
    }
}

struct Key {
    bytes: [u8; 4],
    len: usize,
}

// Keep an exhausted frame until its last key has been handled so a
// recursive expansion at the end of an alias still sees that alias active.
struct MacroFrame {
    letter: u8,
    bytes: IntoIter<u8>,
}

#[derive(Default)]
struct KeyInput {
    pending: Option<u8>,
    macros: Vec<MacroFrame>,
    budget: usize,
}

impl KeyInput {
    fn expand(&mut self, letter: u8, value: &[u8]) -> Result<bool, u32> {
        const MAX_MACRO_BYTES: usize = 4096;
        if value.is_empty() {
            return Ok(true);
        }
        if self.macros.is_empty() {
            self.budget = MAX_MACRO_BYTES;
        }
        if value.len() > self.budget || self.macros.iter().any(|frame| frame.letter == letter) {
            return Ok(false);
        }
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(value.len()).map_err(|_| ENOMEM)?;
        bytes.extend_from_slice(value);
        self.macros.try_reserve(1).map_err(|_| ENOMEM)?;
        self.macros.push(MacroFrame { letter, bytes: bytes.into_iter() });
        self.budget -= value.len();
        Ok(true)
    }
}

enum Input {
    Edit(Action),
    Quote,
    Eof,
}

pub(super) enum EditedLine {
    Input(Vec<u8>),
    External(Vec<u8>),
}

fn edit_key(line: &mut Line<'_>, key: &[u8], controls: &[u8], quoted: bool, previous: &[u8]) -> Result<Input, u32> {
    let byte = key[0];
    let matches_control = |index: usize| byte != 0 && byte == controls[index];
    let action = if quoted {
        line.insert(key)?
    } else if key == b"\n" || matches_control(VEOL) {
        line.accept()?
    } else if line.inserting() && matches_control(VEOF) {
        if line.text.is_empty() { return Ok(Input::Eof); }
        Action::Alert
    } else if line.inserting() && matches_control(VERASE) {
        line.erase()?
    } else if line.inserting() && matches_control(VKILL) {
        line.kill()?
    } else if line.inserting() && (key == b"\x17" || matches_control(VWERASE)) {
        line.erase_word()?
    } else if line.inserting() && (key == b"\x16" || matches_control(VLNEXT)) {
        return Ok(Input::Quote);
    } else {
        line.key(key, previous)?
    };
    Ok(Input::Edit(action))
}

impl Key {
    fn read(multibyte: bool, pending: &mut Option<u8>, mut read: impl FnMut() -> Result<Option<u8>, u32>) -> Result<Option<Self>, u32> {
        let Some(first) = pending.take().map_or_else(&mut read, |byte| Ok(Some(byte)))? else {
            return Ok(None);
        };
        let width = match (multibyte, first) {
            (true, 0xc2..=0xdf) => 2,
            (true, 0xe0..=0xef) => 3,
            (true, 0xf0..=0xf4) => 4,
            _ => 1,
        };
        let mut key = Self { bytes: [first, 0, 0, 0], len: 1 };
        for index in 1..width {
            match read()? {
                Some(byte @ 0x80..=0xbf) => {
                    key.bytes[index] = byte;
                    key.len += 1;
                }
                other => {
                    *pending = other;
                    break;
                }
            }
        }
        Ok(Some(key))
    }
}

impl Shell<'_> {
    pub(super) fn vi_line(&mut self, fd: i32, name: &[u8], default: &[u8], previous: &[u8]) -> Option<Result<Option<EditedLine>, u32>> {
        if !isatty(2).unwrap_or(false) {
            return None;
        }
        let original = tcgetattr(fd).ok()?;
        Some(self.read_vi_line(fd, original, name, default, previous))
    }

    fn read_vi_line(&mut self, fd: i32, original: Termios, name: &[u8], default: &[u8], previous: &[u8]) -> Result<Option<EditedLine>, u32> {
        let mut prompt = Vec::new();
        let mut reserve = Ok(());
        self.with_prompt(name, default, None, |value| {
            reserve = prompt.try_reserve_exact(value.len());
            if reserve.is_ok() {
                prompt.extend_from_slice(value);
            }
        });
        reserve.map_err(|_| ENOMEM)?;
        self.initialize_history();
        let case = lookup_pattern_locale(self.variables.view(), LocaleUse::Characters).ctype.case_mapping();
        let mut modes = ModeGuard::enter(fd, original)?;
        let mut saved = core::mem::take(&mut self.vi_saved);
        let result = (|| {
            write_all(2, &prompt)?;
            let tail = prompt.rsplit(|&byte| byte == b'\n').next().unwrap_or(&[]);
            let mut screen = Screen { prompt: tail, start: 0 };
            let line = Line::new(case, &mut saved);
            self.edit_vi_line(&modes, &mut screen, line, previous)
        })();
        self.vi_saved = saved;
        modes.restore()?;
        result
    }

    fn edit_vi_line(&mut self, modes: &ModeGuard, screen: &mut Screen<'_>, mut line: Line<'_>, previous: &[u8]) -> Result<Option<EditedLine>, u32> {
        let history_end = self.history.len();
        let mut history_at = history_end;
        let mut draft = Draft::default();
        let mut keys = KeyInput::default();
        let mut quoted = false;
        loop {
            let Some(key) = modes.read_key(self, &mut keys, line.case.is_utf8(), quoted)? else {
                line.accept()?;
                return Ok((!line.text.is_empty()).then_some(EditedLine::Input(line.text)));
            };
            let action = match edit_key(&mut line, &key.bytes[..key.len], &modes.original.c_cc, core::mem::take(&mut quoted), previous)? {
                Input::Edit(action) => action,
                Input::Eof => return Ok(None),
                Input::Quote => {
                    quoted = true;
                    continue;
                }
            };
            let selected = match action {
                Action::Accept => {
                    write_all(2, b"\n")?;
                    return Ok(Some(EditedLine::Input(line.text)));
                }
                Action::ExternalEditor(number) => {
                    if let Some(number) = number {
                        let Some(command) = self.history.command_index(number).and_then(|index| self.history.command(index)) else {
                            write_all(2, b"\x07")?;
                            continue;
                        };
                        line.text.clear();
                        line.text.try_reserve_exact(command.len()).map_err(|_| ENOMEM)?;
                        line.text.extend_from_slice(command);
                    }
                    write_all(2, b"\n")?;
                    return Ok(Some(EditedLine::External(line.text)));
                }
                Action::Alert => {
                    write_all(2, b"\x07")?;
                    continue;
                }
                Action::Macro(letter) => {
                    let value = self.aliases.value(&[b'_', letter]).unwrap_or_default();
                    if !keys.expand(letter, value)? {
                        write_all(2, b"\x07")?;
                    }
                    continue;
                }
                Action::Redraw => {
                    if line.modified {
                        history_at = history_end;
                    }
                    screen.draw(modes.fd, &line)?;
                    continue;
                }
                Action::Older(count) => history_at.checked_sub(count),
                Action::Newer(count) => {
                    let next = history_at.saturating_add(count);
                    if next > history_end { write_all(2, b"\x07")?; }
                    Some(next.min(history_end))
                }
                Action::History(Some(serial)) => self.history.command_index(serial),
                Action::History(None) => (history_end != 0).then_some(0),
                Action::Search(direction) => {
                    let Some(query) = self.read_vi_query(modes, &mut keys, line.case, direction)? else {
                        screen.draw(modes.fd, &line)?;
                        continue;
                    };
                    self.vi_search.set(&query, direction)?;
                    self.find_vi_history(history_at, history_end, false)
                }
                Action::RepeatSearch(reverse) => self.find_vi_history(history_at, history_end, reverse),
                Action::Complete(action) => {
                    if action == Completion::List {
                        // Word expansions can invoke commands that inherit this terminal.
                        set_modes(modes.fd, &modes.original)?;
                    }
                    let result = completion::apply(self, &mut line, action);
                    if action == Completion::List && result.is_ok() {
                        set_modes(modes.fd, &modes.editing)?;
                    }
                    if result? {
                        if line.modified {
                            history_at = history_end;
                        }
                        screen.draw(modes.fd, &line)?;
                    } else {
                        write_all(2, b"\x07")?;
                    }
                    continue;
                }
            };
            let Some(selected) = selected else {
                write_all(2, b"\x07")?;
                if matches!(action, Action::Search(_)) {
                    screen.draw(modes.fd, &line)?;
                }
                continue;
            };
            if selected == history_at {
                continue;
            }
            if selected == history_end {
                line.restore_draft(core::mem::take(&mut draft));
            } else {
                let Some(command) = self.history.command(selected) else {
                    write_all(2, b"\x07")?;
                    continue;
                };
                if history_at == history_end {
                    draft = line.take_draft();
                }
                line.load(command)?;
            }
            history_at = selected;
            screen.draw(modes.fd, &line)?;
        }
    }

    fn find_vi_history(&self, cursor: usize, end: usize, reverse: bool) -> Option<usize> {
        let locale = lookup_pattern_locale(self.variables.view(), LocaleUse::Pattern);
        self.vi_search.find(cursor, end, reverse, |index| self.history.command(index), &locale).ok().flatten()
    }

    fn read_vi_query(
        &mut self, modes: &ModeGuard, keys: &mut KeyInput, case: CaseMapping, direction: Direction,
    ) -> Result<Option<Vec<u8>>, u32> {
        let delimiter = [direction.delimiter()];
        let mut screen = Screen { prompt: &delimiter, start: 0 };
        let mut saved = Saved::default();
        let mut query = Line::new(case, &mut saved);
        let mut quoted = false;
        write_all(2, b"\n")?;
        write_all(2, &delimiter)?;
        let result = loop {
            let Some(key) = modes.read_key(self, keys, case.is_utf8(), quoted)? else { break None };
            let key = &key.bytes[..key.len];
            if !quoted && key == b"\x1b" {
                break None;
            }
            match edit_key(&mut query, key, &modes.original.c_cc, core::mem::take(&mut quoted), b"")? {
                Input::Eof => break None,
                Input::Quote => quoted = true,
                Input::Edit(Action::Accept) => break Some(query.text),
                Input::Edit(Action::Redraw) => screen.draw(modes.fd, &query)?,
                Input::Edit(_) => write_all(2, b"\x07")?,
            }
        };
        write_all(2, b"\n")?;
        Ok(result)
    }
}

struct Screen<'a> {
    prompt: &'a [u8],
    start: usize,
}

impl Screen<'_> {
    fn draw(&mut self, fd: i32, line: &Line<'_>) -> Result<(), u32> {
        let columns = tcgetwinsize(fd).map_or(80, |size| usize::from(size.ws_col)).max(2);
        let prompt_width = prompt_columns(self.prompt, line.case.is_utf8());
        let capacity = columns.saturating_sub(prompt_width + 1).max(1);
        if self.start > line.cursor || line.cursor - self.start > capacity.saturating_mul(4) {
            self.start = line.cursor;
        }
        // The text may have been changed by a delete that crosses the old viewport.
        if self.start != 0 && line.case.is_utf8() && line.text.get(self.start).is_some_and(|byte| matches!(byte, 0x80..=0xbf)) {
            self.start = line.cursor;
        }
        while columns_in(&line.text[self.start..line.cursor], line.case.is_utf8()) >= capacity && self.start < line.cursor {
            self.start = line.next(self.start);
        }
        let mut frame = Vec::new();
        frame.try_reserve_exact(self.prompt.len() + capacity * 4 + 24).map_err(|_| ENOMEM)?;
        frame.push(b'\r');
        frame.extend_from_slice(self.prompt);
        let mut used = 0;
        let mut before_cursor = 0;
        let mut at = self.start;
        while at < line.text.len() {
            let end = line.next(at);
            let glyph = glyph(&line.text[at..end], line.case.is_utf8());
            if used + glyph.width > capacity {
                break;
            }
            frame.try_reserve(glyph.len + 24).map_err(|_| ENOMEM)?;
            frame.extend_from_slice(&glyph.bytes[..glyph.len]);
            used += glyph.width;
            if at < line.cursor {
                before_cursor = used;
            }
            at = end;
        }
        frame.extend_from_slice(b"\x1b[K");
        if used > before_cursor {
            frame.extend_from_slice(b"\x1b[");
            let mut digits = [0; 20];
            frame.extend_from_slice(number((used - before_cursor) as u64, &mut digits));
            frame.push(b'D');
        }
        write_all(2, &frame)
    }
}

struct Glyph {
    bytes: [u8; 4],
    len: usize,
    width: usize,
}

fn glyph(unit: &[u8], multibyte: bool) -> Glyph {
    let first = unit[0];
    if first < b' ' || first == 0x7f {
        return Glyph { bytes: [b'^', first ^ 0x40, 0, 0], len: 2, width: 2 };
    }
    let character = if multibyte {
        core::str::from_utf8(unit).ok().and_then(|text| text.chars().next())
    } else {
        Some(char::from(first))
    };
    if let Some(width) = character.and_then(unicode_columns) {
        let mut bytes = [0; 4];
        bytes[..unit.len()].copy_from_slice(unit);
        Glyph { bytes, len: unit.len(), width }
    } else {
        Glyph { bytes: [b'?', 0, 0, 0], len: 1, width: 1 }
    }
}

fn columns_in(mut bytes: &[u8], multibyte: bool) -> usize {
    let mut width = 0;
    while !bytes.is_empty() {
        let len = if multibyte { LocaleCodeset::UTF8.first_character_width(bytes) } else { 1 };
        width += glyph(&bytes[..len], multibyte).width;
        bytes = &bytes[len..];
    }
    width
}

fn prompt_columns(mut bytes: &[u8], multibyte: bool) -> usize {
    let mut width = 0;
    while !bytes.is_empty() {
        if let Some(rest) = bytes.strip_prefix(b"\x1b[") {
            if let Some(end) = rest.iter().position(|byte| matches!(byte, 0x40..=0x7e)) {
                bytes = &rest[end + 1..];
                continue;
            }
        }
        let len = if multibyte { LocaleCodeset::UTF8.first_character_width(bytes) } else { 1 };
        width += glyph(&bytes[..len], multibyte).width;
        bytes = &bytes[len..];
    }
    width
}
