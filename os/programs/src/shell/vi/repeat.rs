//! Repeatable changes keep their command and insert input, independent of the edited line.

use super::{replace, Action, Character, Find, Line, Mode, Vec, ENOMEM};

#[derive(Clone, Copy)]
pub(super) enum Motion {
    Key(u8),
    Find(Find),
}

#[derive(Clone, Copy)]
pub(super) enum Edit {
    Key(u8),
    Operator(u8, Motion),
    Replace(Character),
}

#[derive(Clone, Copy)]
pub(super) enum Input {
    Character(Character),
    Erase,
    EraseWord,
    Kill,
}

pub(super) struct Repeat {
    edit: Edit,
    count: Option<usize>,
    input: Vec<Input>,
}

impl Line<'_> {
    pub(super) fn edit(&mut self, edit: Edit, count: Option<usize>, previous: &[u8]) -> Result<Action, u32> {
        let action = self.perform_edit(edit, count, previous)?;
        if action != Action::Alert {
            let record = Repeat { edit, count, input: Vec::new() };
            if self.inserting() {
                self.insertion = Some(record);
            } else {
                self.saved.repeat = Some(record);
            }
        }
        Ok(action)
    }

    pub(super) fn record_input(&mut self, input: Input) -> Result<(), u32> {
        if let Some(record) = &mut self.insertion {
            record.input.try_reserve(1).map_err(|_| ENOMEM)?;
            record.input.push(input);
        }
        Ok(())
    }

    pub(super) fn finish_insertion(&mut self) -> Result<(), u32> {
        if let Some(record) = self.insertion.take() {
            let more = insert_count(record.edit, record.count.unwrap_or(1)) - 1;
            self.replay_input(&record.input, more)?;
            self.saved.repeat = Some(record);
        }
        Ok(())
    }

    pub(super) fn repeat_edit(&mut self, count: Option<usize>, previous: &[u8]) -> Result<Action, u32> {
        let Some(mut record) = self.saved.repeat.take() else { return Ok(Action::Alert) };
        if let Some(count) = count {
            record.count = Some(count);
        }
        let action = (|| {
            let action = self.perform_edit(record.edit, record.count, previous)?;
            if self.inserting() {
                self.replay_input(&record.input, insert_count(record.edit, record.count.unwrap_or(1)))?;
                self.leave_insert();
            }
            Ok(action)
        })();
        self.saved.repeat = Some(record);
        action
    }

    fn replay_input(&mut self, input: &[Input], repetitions: usize) -> Result<(), u32> {
        if input.is_empty() || repetitions == 0 {
            return Ok(());
        }
        let bytes = input.iter().try_fold(0usize, |total, input| {
            let additional = match input {
                Input::Character(character) => character.bytes().len(),
                _ => 0,
            };
            total.checked_add(additional).ok_or(ENOMEM)
        })?;
        self.text.try_reserve(bytes.checked_mul(repetitions).ok_or(ENOMEM)?).map_err(|_| ENOMEM)?;
        for _ in 0..repetitions {
            let previous_len = self.text.len();
            for input in input {
                match *input {
                    Input::Character(character) => self.insert(character.bytes())?,
                    Input::Erase => self.erase()?,
                    Input::EraseWord => self.erase_word()?,
                    Input::Kill => self.kill()?,
                };
            }
            if bytes == 0 && previous_len == self.text.len() {
                break;
            }
        }
        Ok(())
    }

    fn perform_edit(&mut self, edit: Edit, count: Option<usize>, previous: &[u8]) -> Result<Action, u32> {
        let times = count.unwrap_or(1);
        match edit {
            Edit::Replace(character) => return self.replace_character(character.bytes(), times),
            Edit::Operator(op, Motion::Find(find)) => return self.find(find, times, Some(op)),
            Edit::Operator(op, Motion::Key(key)) => {
                if key == op {
                    return self.operate(op, 0..self.text.len());
                }
                let Some(end) = self.motion(key, times) else { return Ok(Action::Alert) };
                return self.operate_motion(op, end, matches!(key, b'$' | b'e' | b'E') && end >= self.cursor);
            }
            Edit::Key(b'C') => return self.operate(b'c', self.cursor..self.text.len()),
            Edit::Key(b'D') => return self.operate(b'd', self.cursor..self.text.len()),
            Edit::Key(b'Y') => return self.operate(b'y', self.cursor..self.text.len()),
            Edit::Key(b'S') => return self.operate(b'c', 0..self.text.len()),
            Edit::Key(b'~') => return self.toggle_case(times),
            Edit::Key(b'_') => return self.insert_previous_word(previous, count),
            Edit::Key(key @ (b'x' | b's' | b'X')) => {
                let mut end = self.cursor;
                for _ in 0..times.min(self.text.len()) {
                    end = if key == b'X' { self.previous(end) } else { self.next(end) };
                }
                return self.operate(if key == b's' { b'c' } else { b'd' }, end.min(self.cursor)..end.max(self.cursor));
            }
            Edit::Key(key @ (b'i' | b'a' | b'I' | b'A' | b'R')) => {
                self.checkpoint()?;
                self.cursor = match key {
                    b'a' => self.next(self.cursor),
                    b'A' => self.text.len(),
                    b'I' => 0,
                    _ => self.cursor,
                };
                self.mode = if key == b'R' { Mode::Replace } else { Mode::Insert };
            }
            Edit::Key(key @ (b'p' | b'P')) if !self.saved.yank.is_empty() => {
                let start = if key == b'p' { self.next(self.cursor) } else { self.cursor };
                self.checkpoint()?;
                replace(&mut self.text, start..start, &self.saved.yank, times)?;
                self.cursor = self.previous(start + self.saved.yank.len() * times);
                self.modified = true;
            }
            Edit::Key(_) => return Ok(Action::Alert),
        }
        Ok(Action::Redraw)
    }
}

fn insert_count(edit: Edit, times: usize) -> usize {
    match edit {
        Edit::Key(b'i' | b'a' | b'I' | b'A' | b'R') => times,
        _ => 1,
    }
}
