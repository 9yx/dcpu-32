//! Incremental ECMA-48 lexer. Only short control headers and the decoded
//! tab stops from DECRSPS are retained.
use crate::screen::{TabStops, MAX_COLUMNS};

#[derive(Clone, Copy)]
pub(super) struct Command {
    pub private: u8,
    pub intermediates: [u8; 2],
    pub final_byte: u8,
    values: [u16; 16],
    len: usize,
}
impl Command {
    fn new() -> Self {
        Self {
            private: 0,
            intermediates: [0; 2],
            final_byte: 0,
            values: [0; 16],
            len: 1,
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
    StatusRequest([u8; 8], usize),
    RestoreTabs,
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
    nums: bool,
    ignored: bool,
    string_kind: u8,
    string_esc: bool,
    string: [u8; 8],
    length: usize,
    restore: Option<TabRestore>,
}
impl Default for Parser {
    fn default() -> Self {
        Self {
            state: State::Ground,
            command: Command::new(),
            nums: false,
            ignored: false,
            string_kind: 0,
            string_esc: false,
            string: [0; 8],
            length: 0,
            restore: None,
        }
    }
}
impl Parser {
    fn start(&mut self, state: State) {
        self.state = state;
        self.command = Command::new();
        self.nums = false;
        self.ignored = false;
        self.string_esc = false;
        self.length = 0;
        self.restore = None;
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
        let request = self.string_kind == 0x90
            && !self.ignored
            && self.string[..self.length].starts_with(b"$q");
        request.then_some(Event::StatusRequest(self.string, self.length))
    }

    pub fn take_tab_stops(&mut self) -> TabStops {
        self.restore.take().expect("restore event requires decoded tabs").stops
    }

    pub fn push(&mut self, byte: u8, width: usize) -> Option<Event> {
        if matches!(byte, 0x18 | 0x1a) {
            self.start(State::Ground);
            return (byte == 0x1a).then_some(Event::Control(byte));
        }
        if self.state == State::String {
            if byte == 0x9c
                || (self.string_esc && byte == b'\\')
                || (byte == 7 && self.string_kind == 0x9d)
            {
                return self.end_string();
            }
            if self.string_esc {
                self.ignored = true;
            }
            self.string_esc = byte == 0x1b;
            if !self.string_esc && self.string_kind == 0x90 && !self.ignored {
                if let Some(restore) = &mut self.restore {
                    self.ignored = !restore.push(byte, width);
                } else if self.length < self.string.len() {
                    self.string[self.length] = byte;
                    self.length += 1;
                    if self.string[..self.length].strip_suffix(b"2$t")
                        .is_some_and(|prefix| prefix.iter().all(|&b| b == b'0'))
                    {
                        self.restore = Some(TabRestore::new());
                    }
                } else {
                    self.ignored = true;
                }
            }
            return None;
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
        if byte == 0x7f {
            return None;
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
                self.nums = true;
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
                self.nums = true;
            }
            b'<'..=b'?' if !self.nums && self.command.private == 0 => self.command.private = byte,
            _ => self.ignored = true,
        }
        None
    }
}
