//! Incremental ECMA-48 lexer with bounded control-string storage.
use crate::screen::{TabStops, MAX_COLUMNS};

const SHORT_STRING_LEN: usize = 8;
const CURSOR_STRING_LEN: usize = 48;
const ANSWERBACK_LEN: usize = 30;
const STRING_LEN: usize = 2 + 2 * ANSWERBACK_LEN;

#[derive(Clone, Copy)]
pub(super) struct Command {
    pub private: u8,
    pub intermediates: [u8; 2],
    pub final_byte: u8,
    values: [u16; 16],
    len: usize,
    pub has_parameters: bool,
}
impl Command {
    fn new() -> Self {
        Self {
            private: 0,
            intermediates: [0; 2],
            final_byte: 0,
            values: [0; 16],
            len: 1,
            has_parameters: false,
        }
    }
    pub fn params(&self) -> &[u16] {
        &self.values[..self.len]
    }
    pub fn param(&self, i: usize) -> u16 {
        self.params().get(i).copied().unwrap_or(0)
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
enum State {
    #[default]
    Ground,
    Escape,
    Csi,
    String,
}

pub(super) enum Event {
    Graphic(u8),
    Control(u8),
    Escape(Command),
    Csi(Command),
    AssignSupplemental(bool, [u8; 2], usize),
    StatusRequest([u8; SHORT_STRING_LEN], usize),
    Answerback(Vec<u8>),
    RestoreTabs,
    RestoreCursor([u8; CURSOR_STRING_LEN], usize),
}

#[derive(Clone, Copy)]
struct TabRestore {
    stops: TabStops,
    column: Option<usize>,
}

impl TabRestore {
    fn new() -> Self {
        Self { stops: [false; MAX_COLUMNS], column: None }
    }

    fn push(&mut self, byte: u8, width: usize) -> bool {
        match byte {
            b'0'..=b'9' => {
                let column = self.column.unwrap_or(0) * 10 + usize::from(byte - b'0');
                self.column = Some(column);
                column <= width
            }
            b'/' => self.mark(),
            _ => false,
        }
    }

    fn mark(&mut self) -> bool {
        let Some(column) = self.column.take().filter(|&column| column != 0) else {
            return false;
        };
        self.stops[column - 1] = true;
        true
    }
}

#[derive(Clone, Copy)]
pub(super) struct Parser {
    state: State,
    command: Command,
    ignored: bool,
    string_kind: u8,
    string_esc: bool,
    string: [u8; STRING_LEN],
    length: usize,
    restore: Option<TabRestore>,
    cursor_payload: Option<usize>,
}
impl Default for Parser {
    fn default() -> Self {
        Self {
            state: State::Ground,
            command: Command::new(),
            ignored: false,
            string_kind: 0,
            string_esc: false,
            string: [0; STRING_LEN],
            length: 0,
            restore: None,
            cursor_payload: None,
        }
    }
}
impl Parser {
    fn start(&mut self, state: State) {
        self.state = state;
        self.command = Command::new();
        self.ignored = false;
        self.string_esc = false;
        self.length = 0;
        self.restore = None;
        self.cursor_payload = None;
    }
    fn string(&mut self, kind: u8) {
        self.start(State::String);
        self.string_kind = kind;
    }
    fn end_string(&mut self) -> Option<Event> {
        self.state = State::Ground;
        if let Some(restore) = &mut self.restore {
            if !self.ignored {
                restore.mark();
            }
            return Some(Event::RestoreTabs);
        }
        if self.string_kind != 0x90 || self.ignored {
            return None;
        }
        if let Some(start) = self.cursor_payload {
            self.string.copy_within(start..self.length, 0);
            return Some(Event::RestoreCursor(*self.string.first_chunk().unwrap(), self.length - start));
        }
        if let Some(hex) = self.string[..self.length].strip_prefix(b"1v") {
            if hex.len() % 2 != 0 {
                return None;
            }
            let message = hex.chunks_exact(2).map(|pair| {
                let hi = char::from(pair[0]).to_digit(16)?;
                let lo = char::from(pair[1]).to_digit(16)?;
                Some((hi * 16 + lo) as u8)
            }).collect::<Option<Vec<_>>>()?;
            return Some(Event::Answerback(message));
        }
        match &self.string[..self.length] {
            [b'0', b'!', b'u', first, second] => {
                return Some(Event::AssignSupplemental(false, [*first, *second], 2));
            }
            [b'1', b'!', b'u', code] => return Some(Event::AssignSupplemental(true, [*code, 0], 1)),
            _ => {}
        }
        let short = self.string.first_chunk::<SHORT_STRING_LEN>().unwrap();
        short[..self.length]
            .starts_with(b"$q")
            .then_some(Event::StatusRequest(*short, self.length))
    }

    pub fn take_tab_stops(&mut self) -> TabStops {
        self.restore.take().expect("restore event requires decoded tabs").stops
    }

    pub fn push(&mut self, byte: u8, width: usize) -> Option<Event> {
        if matches!(byte, 0x18 | 0x1a) {
            self.start(State::Ground);
            return (byte == 0x1a).then_some(Event::Control(byte));
        }
        if byte == 0x7f && self.state != State::Ground {
            return None;
        }
        if self.state == State::String {
            if self.string_esc {
                if byte == b'\\' {
                    return self.end_string();
                }
                // ESC starts a new escape sequence unless it forms ST.
                self.start(State::Escape);
            } else if byte == 0x9c || (byte == 7 && self.string_kind == 0x9d) {
                return self.end_string();
            } else if !(0x80..=0x9f).contains(&byte) {
                self.string_esc = byte == 0x1b;
                if !self.string_esc && self.string_kind == 0x90 && !self.ignored {
                    if let Some(restore) = &mut self.restore {
                        self.ignored = !restore.push(byte, width);
                    } else {
                        self.push_string_byte(byte);
                    }
                }
                return None;
            }
        }
        if byte == 0x1b {
            self.start(State::Escape);
            return None;
        }
        if byte < 0x20 {
            return Some(Event::Control(byte));
        }
        if (0x80..=0x9f).contains(&byte) {
            self.start(State::Ground);
            match byte {
                0x9b => self.start(State::Csi),
                0x90 | 0x98 | 0x9d..=0x9f => self.string(byte),
                _ => return Some(Event::Control(byte)),
            }
            return None;
        }
        if self.state == State::Ground {
            return Some(Event::Graphic(byte));
        }
        if (0x20..=0x2f).contains(&byte) {
            if let Some(slot) = self.command.intermediates.iter_mut().find(|i| **i == 0) {
                *slot = byte;
            } else {
                self.ignored = true;
            }
            return None;
        }
        if self.state == State::Escape {
            let plain = !self.ignored && self.command.intermediates[0] == 0;
            self.state = State::Ground;
            if plain && byte == b'[' {
                self.start(State::Csi);
                return None;
            }
            if plain && matches!(byte, b'P' | b'X' | b']'..=b'_') {
                self.string(byte + 0x40);
                return None;
            }
            self.command.final_byte = byte;
            return (!self.ignored && (0x30..=0x7e).contains(&byte))
                .then_some(Event::Escape(self.command));
        }
        if (0x40..=0x7e).contains(&byte) {
            self.state = State::Ground;
            self.command.final_byte = byte;
            return (!self.ignored).then_some(Event::Csi(self.command));
        }
        if self.ignored || self.command.intermediates[0] != 0 {
            self.ignored = true;
            return None;
        }
        match byte {
            b'0'..=b'9' => {
                self.command.has_parameters = true;
                let value = &mut self.command.values[self.command.len - 1];
                if let Some(n) = value
                    .checked_mul(10)
                    .and_then(|v| v.checked_add(u16::from(byte - b'0')))
                {
                    *value = n;
                } else {
                    self.ignored = true;
                }
            }
            b';' if self.command.len < 16 => {
                self.command.len += 1;
                self.command.has_parameters = true;
            }
            b'<'..=b'?' if !self.command.has_parameters && self.command.private == 0 => self.command.private = byte,
            _ => self.ignored = true,
        }
        None
    }

    fn push_string_byte(&mut self, byte: u8) {
        let limit = if self.cursor_payload.is_some() {
            CURSOR_STRING_LEN
        } else if self.string[..self.length].starts_with(b"1v") {
            STRING_LEN
        } else {
            SHORT_STRING_LEN
        };
        if self.length == limit {
            self.ignored = true;
            return;
        }
        self.string[self.length] = byte;
        self.length += 1;
        if self.cursor_payload.is_some() || byte != b't' {
            return;
        }
        let header = &self.string[..self.length];
        let leading_zeroes = header.iter().take_while(|&&b| b == b'0').count();
        match &header[leading_zeroes..] {
            b"1$t" => self.cursor_payload = Some(self.length),
            b"2$t" => self.restore = Some(TabRestore::new()),
            _ => {}
        }
    }
}
