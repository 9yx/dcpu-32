//! VT510 function-key decoding and the shared Curses input queue.

const KEY_DOWN: i32 = 0x102;
const KEY_UP: i32 = 0x103;
const KEY_LEFT: i32 = 0x104;
const KEY_RIGHT: i32 = 0x105;
const KEY_HOME: i32 = 0x106;
const KEY_BACKSPACE: i32 = 0x107;
const KEY_F0: i32 = 0x108;
const KEY_DC: i32 = 0x14a;
const KEY_IC: i32 = 0x14b;
const KEY_NPAGE: i32 = 0x152;
const KEY_PPAGE: i32 = 0x153;
const KEY_ENTER: i32 = 0x157;
const KEY_BTAB: i32 = 0x161;
const KEY_END: i32 = 0x168;

// The longest VT510 sequence decoded here is ESC [ D D ~.
const MAX_SEQUENCE: usize = 5;

pub struct Input {
    pending: [i32; 32],
    count: usize,
}

impl Input {
    pub const fn new() -> Self {
        Self { pending: [0; 32], count: 0 }
    }

    pub fn push(&mut self, value: i32) -> bool {
        if self.count == self.pending.len() {
            return false;
        }
        self.pending[self.count] = value;
        self.count += 1;
        true
    }

    pub fn read(
        &mut self,
        keypad: bool,
        timeout: i32,
        escape_timeout: i32,
        mut read: impl FnMut(i32) -> Option<u8>,
    ) -> Option<i32> {
        if self.count != 0 {
            self.count -= 1;
            return Some(self.pending[self.count]);
        }
        let first = read(timeout)?;
        if !keypad {
            return Some(i32::from(first));
        }
        if matches!(first, 8 | 127) {
            return Some(KEY_BACKSPACE);
        }

        let mut bytes = [first; MAX_SEQUENCE];
        let mut length = 1;
        loop {
            match classify(&bytes[..length]) {
                Sequence::Key(key) => return Some(key),
                Sequence::Invalid => break,
                Sequence::Prefix => {
                    let Some(slot) = bytes.get_mut(length) else { break };
                    let Some(next) = read(escape_timeout) else { break };
                    *slot = next;
                    length += 1;
                }
            }
        }
        for &byte in bytes[1..length].iter().rev() {
            self.push(i32::from(byte));
        }
        Some(i32::from(first))
    }
}

enum Sequence {
    Key(i32),
    Prefix,
    Invalid,
}

fn classify(bytes: &[u8]) -> Sequence {
    use Sequence::{Invalid, Key, Prefix};
    let (ss3, suffix) = match bytes {
        [27] => return Prefix,
        [27, b'[', tail @ ..] | [0x9b, tail @ ..] => (false, tail),
        [27, b'O', tail @ ..] | [0x8f, tail @ ..] => (true, tail),
        _ => return Invalid,
    };
    match suffix {
        [] => Prefix,
        [b'A'] => Key(KEY_UP),
        [b'B'] => Key(KEY_DOWN),
        [b'C'] => Key(KEY_RIGHT),
        [b'D'] => Key(KEY_LEFT),
        [b'H'] => Key(KEY_HOME),
        [b'F'] => Key(KEY_END),
        [n @ b'P'..=b'S'] if ss3 => Key(KEY_F0 + i32::from(n - b'P' + 1)),
        [b'M'] if ss3 => Key(KEY_ENTER),
        [n @ b'p'..=b'y'] if ss3 => Key(i32::from(n - b'p' + b'0')),
        [b'l'] if ss3 => Key(i32::from(b',')),
        [b'm'] if ss3 => Key(i32::from(b'-')),
        [b'n'] if ss3 => Key(i32::from(b'.')),
        [b'Z'] if !ss3 => Key(KEY_BTAB),
        [b'0'..=b'9'] | [b'0'..=b'9', b'0'..=b'9'] if !ss3 => Prefix,
        [n @ b'1'..=b'6', b'~'] if !ss3 => Key(
            [KEY_HOME, KEY_IC, KEY_DC, KEY_END, KEY_PPAGE, KEY_NPAGE][usize::from(n - b'1')],
        ),
        [a @ b'0'..=b'9', b @ b'0'..=b'9', b'~'] if !ss3 => {
            const VT_FUNCTIONS: [u8; 20] = [
                11, 12, 13, 14, 15, 17, 18, 19, 20, 21, 23, 24, 25, 26, 28, 29, 31, 32, 33, 34,
            ];
            let number = (a - b'0') * 10 + b - b'0';
            match VT_FUNCTIONS.iter().position(|&code| code == number) {
                Some(index) => Key(KEY_F0 + index as i32 + 1),
                None => Invalid,
            }
        }
        _ => Invalid,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognized_vt_keys_and_unrecognized_input_keep_their_order() {
        let mut input = Input::new();
        let mut bytes = b"\x1b[A\x8fS\x9b34~\x1b[99~x\x1b".iter().copied();
        let events = core::iter::from_fn(|| input.read(true, -1, 100, |_| bytes.next()));
        let mut events = events.zip([KEY_UP, KEY_F0 + 4, KEY_F0 + 20, 27, 91, 57, 57, 126, 120, 27]);
        for (actual, expected) in &mut events {
            assert_eq!(actual, expected);
        }
        assert!(bytes.next().is_none());
        assert_eq!(input.count, 0);
    }

    #[test]
    fn first_and_escape_timeouts_are_distinct_and_pushback_is_literal() {
        let mut input = Input::new();
        let mut timeouts = [5, 100].into_iter();
        assert_eq!(input.read(true, 5, 100, |timeout| {
            assert_eq!(Some(timeout), timeouts.next());
            (timeout == 5).then_some(27)
        }), Some(27));
        assert!(timeouts.next().is_none());
        assert!(input.push(KEY_UP));
        assert!(input.push(27));
        assert_eq!(input.read(true, 0, -1, |_| panic!()), Some(27));
        assert_eq!(input.read(false, 0, 100, |_| panic!()), Some(KEY_UP));
    }
}
