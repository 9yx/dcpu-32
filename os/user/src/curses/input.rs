//! VT510 function-key decoding and the shared Curses input queue.

const KEY_DOWN: i32 = 0x102;
const KEY_UP: i32 = 0x103;
pub(super) const KEY_LEFT: i32 = 0x104;
const KEY_RIGHT: i32 = 0x105;
const KEY_HOME: i32 = 0x106;
pub(super) const KEY_BACKSPACE: i32 = 0x107;
pub(super) const KEY_F0: i32 = 0x108;
const KEY_DC: i32 = 0x14a;
const KEY_IC: i32 = 0x14b;
const KEY_NPAGE: i32 = 0x152;
const KEY_PPAGE: i32 = 0x153;
pub(super) const KEY_ENTER: i32 = 0x157;
const KEY_BTAB: i32 = 0x161;
const KEY_END: i32 = 0x168;

// Keep enough lookahead to replay an entire rejected sequence.
const MAX_SEQUENCE: usize = 32;
const MAX_BINDINGS: usize = 64 + NAMED_KEYS.len(); // KEY_F(0..=63) and named keys.

#[derive(Clone, Copy)]
struct Binding {
    key: i32,
    bytes: [u8; MAX_SEQUENCE],
    length: usize,
}

pub struct KeyMap {
    bindings: [Binding; MAX_BINDINGS],
    length: usize,
}

impl KeyMap {
    pub fn from_capabilities<'a>(
        names: &[&[u8]], mut capability: impl FnMut(usize) -> Option<&'a [u8]>,
    ) -> Self {
        let empty = Binding { key: 0, bytes: [0; MAX_SEQUENCE], length: 0 };
        let mut map = Self { bindings: [empty; MAX_BINDINGS], length: 0 };
        for (index, name) in names.iter().enumerate() {
            let Some(key) = code(name) else { continue };
            let Some(bytes) = capability(index).filter(|bytes| (1..=MAX_SEQUENCE).contains(&bytes.len())) else {
                continue;
            };
            let Some(binding) = map.bindings.get_mut(map.length) else { break };
            binding.key = key;
            binding.length = bytes.len();
            binding.bytes[..bytes.len()].copy_from_slice(bytes);
            map.length += 1;
        }
        map
    }

    fn classify(&self, bytes: &[u8]) -> (Option<i32>, bool) {
        let mut exact = None;
        let mut longer = false;
        for binding in &self.bindings[..self.length] {
            if binding.length == bytes.len() && binding.bytes[..binding.length] == *bytes {
                exact = Some(binding.key);
            } else if binding.length > bytes.len() && binding.bytes[..binding.length].starts_with(bytes) {
                longer = true;
            }
        }
        (exact, longer)
    }
}

const NAMED_KEYS: &[(&[u8], i32, &[u8])] = &[
    (b"kcud1", KEY_DOWN, b"KEY_DOWN\0"),
    (b"kcuu1", KEY_UP, b"KEY_UP\0"),
    (b"kcub1", KEY_LEFT, b"KEY_LEFT\0"),
    (b"kcuf1", KEY_RIGHT, b"KEY_RIGHT\0"),
    (b"khome", KEY_HOME, b"KEY_HOME\0"),
    (b"kbs", KEY_BACKSPACE, b"KEY_BACKSPACE\0"),
    (b"kdch1", KEY_DC, b"KEY_DC\0"),
    (b"kich1", KEY_IC, b"KEY_IC\0"),
    (b"knp", KEY_NPAGE, b"KEY_NPAGE\0"),
    (b"kpp", KEY_PPAGE, b"KEY_PPAGE\0"),
    (b"kent", KEY_ENTER, b"KEY_ENTER\0"),
    (b"kcbt", KEY_BTAB, b"KEY_BTAB\0"),
    (b"kend", KEY_END, b"KEY_END\0"),
];

pub(super) fn key_label(value: i32) -> Option<&'static [u8]> {
    NAMED_KEYS.iter().find(|(_, key, _)| *key == value).map(|&(_, _, label)| label)
}

fn code(name: &[u8]) -> Option<i32> {
    if let Some((_, key, _)) = NAMED_KEYS.iter().find(|(terminal, _, _)| *terminal == name) {
        return Some(*key);
    }
    Some(match name {
        [b'k', b'f', a @ b'0'..=b'9'] => KEY_F0 + i32::from(a - b'0'),
        [b'k', b'f', a @ b'1'..=b'6', b @ b'0'..=b'9'] => {
            let number = (a - b'0') * 10 + b - b'0';
            if number > 63 { return None; }
            KEY_F0 + i32::from(number)
        }
        _ => return None,
    })
}

pub struct Input {
    pending: [i32; MAX_SEQUENCE],
    count: usize,
    lookahead: [u8; MAX_SEQUENCE],
    lookahead_count: usize,
}

impl Input {
    pub const fn new() -> Self {
        Self {
            pending: [0; MAX_SEQUENCE], count: 0,
            lookahead: [0; MAX_SEQUENCE], lookahead_count: 0,
        }
    }

    pub fn push(&mut self, value: i32) -> bool {
        if self.count == self.pending.len() {
            return false;
        }
        self.pending[self.count] = value;
        self.count += 1;
        true
    }

    pub fn push_bytes(&mut self, bytes: &[u8]) -> bool {
        if bytes.len() > self.pending.len() - self.count {
            return false;
        }
        let end = self.count + bytes.len();
        for (slot, &byte) in self.pending[self.count..end].iter_mut().zip(bytes.iter().rev()) {
            *slot = i32::from(byte);
        }
        self.count = end;
        true
    }

    pub fn discard(&mut self) {
        self.count = 0;
        self.lookahead_count = 0;
    }

    fn next_byte(&mut self, timeout: i32, read: &mut impl FnMut(i32) -> Option<u8>) -> Option<u8> {
        if self.lookahead_count != 0 {
            self.lookahead_count -= 1;
            return Some(self.lookahead[self.lookahead_count]);
        }
        read(timeout)
    }

    pub fn read_continuation(&mut self, timeout: i32, mut read: impl FnMut(i32) -> Option<u8>) -> Option<u8> {
        if self.count != 0 {
            let value = self.pending[self.count - 1];
            if !(0x80..=0xbf).contains(&value) {
                return None;
            }
            self.count -= 1;
            return Some(value as u8);
        }
        let byte = self.next_byte(timeout, &mut read)?;
        if (0x80..=0xbf).contains(&byte) {
            return Some(byte);
        }
        // The next key must still go through keypad and newline processing.
        self.lookahead[self.lookahead_count] = byte;
        self.lookahead_count += 1;
        None
    }

    pub fn read(
        &mut self,
        keypad: bool,
        key_map: Option<&KeyMap>,
        timeout: i32,
        escape_timeout: i32,
        newline: bool,
        mut read: impl FnMut(i32) -> Option<u8>,
    ) -> Option<i32> {
        if self.count != 0 {
            self.count -= 1;
            return Some(self.pending[self.count]);
        }
        let character = |byte| i32::from(if newline && byte == b'\r' { b'\n' } else { byte });
        let first = self.next_byte(timeout, &mut read)?;
        if !keypad {
            return Some(character(first));
        }

        let mut bytes = [first; MAX_SEQUENCE];
        let mut length = 1;
        let mut matched = None;
        loop {
            let prefix = &bytes[..length];
            let (exact, longer) = match key_map {
                Some(map) => map.classify(prefix),
                None => match classify_vt510(prefix) {
                    Sequence::Key(key) => (Some(key), false),
                    Sequence::Prefix => (None, true),
                    Sequence::Invalid => (None, false),
                },
            };
            if let Some(key) = exact {
                matched = Some((key, length));
            }
            if !longer || length == bytes.len() {
                break;
            }
            let Some(next) = self.next_byte(escape_timeout, &mut read) else { break };
            bytes[length] = next;
            length += 1;
        }
        if let Some((key, matched_length)) = matched {
            for &byte in bytes[matched_length..length].iter().rev() {
                // Lookahead is consumed before reading the TTY. Replaying a
                // suffix cannot exceed the queue's original capacity.
                self.lookahead[self.lookahead_count] = byte;
                self.lookahead_count += 1;
            }
            Some(key)
        } else {
            for &byte in bytes[1..length].iter().rev() {
                self.push(character(byte));
            }
            Some(character(first))
        }
    }
}

enum Sequence {
    Key(i32),
    Prefix,
    Invalid,
}

fn classify_vt510(bytes: &[u8]) -> Sequence {
    use Sequence::{Invalid, Key, Prefix};
    let (ss3, suffix) = match bytes {
        [8 | 127] => return Key(KEY_BACKSPACE),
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
    fn named_keys_share_one_decoder_and_label_table() {
        for &(capability, key, label) in NAMED_KEYS {
            assert_eq!(code(capability), Some(key));
            assert_eq!(key_label(key), Some(label));
            assert!(label.starts_with(b"KEY_") && label.ends_with(&[0]));
        }
        assert_eq!(key_label(KEY_F0), None);
    }

    #[test]
    fn recognized_vt_keys_and_unrecognized_input_keep_their_order() {
        let mut input = Input::new();
        let mut bytes = b"\x1b[A\x8fS\x9b34~\x1b[99~x\x1b".iter().copied();
        let events = core::iter::from_fn(|| input.read(true, None, -1, 100, false, |_| bytes.next()));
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
        assert_eq!(input.read(true, None, 5, 100, false, |timeout| {
            assert_eq!(Some(timeout), timeouts.next());
            (timeout == 5).then_some(27)
        }), Some(27));
        assert!(timeouts.next().is_none());
        assert!(input.push(KEY_UP));
        assert!(input.push(27));
        assert_eq!(input.read(true, None, 0, -1, false, |_| panic!()), Some(27));
        assert_eq!(input.read(false, None, 0, 100, false, |_| panic!()), Some(KEY_UP));
    }

    #[test]
    fn loaded_keys_take_the_longest_match_and_replay_lookahead_as_input() {
        let map = KeyMap::from_capabilities(&[b"kcuu1", b"kcud1", b"kf63"], |index| {
            Some([b"\x1bOZ".as_slice(), b"\x1bOZ!", b"\x1b[85~"][index])
        });
        let mut bytes = b"\x1bOZ!\x1bOZ\x1b[85~\x1b[A".iter().copied();
        let mut input = Input::new();
        let mut read = || input.read(true, Some(&map), -1, 100, false, |_| bytes.next());
        for expected in [KEY_DOWN, KEY_UP, KEY_F0 + 63, 27, 91, 65] {
            assert_eq!(read(), Some(expected));
        }
        assert_eq!(read(), None);
    }

    #[test]
    fn rejects_overlong_bindings_and_retains_literal_input_when_keypad_is_off() {
        let map = KeyMap::from_capabilities(&[b"kf1", b"kf2", b"kf3"], |index| {
            Some([b"ab".as_slice(), &[b'c'; MAX_SEQUENCE + 1], b""][index])
        });
        let mut bytes = b"abcab".iter().copied();
        let mut input = Input::new();
        assert_eq!(input.read(false, Some(&map), 0, 100, false, |_| bytes.next()), Some(97));
        assert_eq!(input.read(true, Some(&map), 0, 100, false, |_| bytes.next()), Some(98));
        assert_eq!(input.read(true, Some(&map), 0, 100, false, |_| bytes.next()), Some(99));
        assert_eq!(input.read(true, Some(&map), 0, 100, false, |_| bytes.next()), Some(KEY_F0 + 1));
    }

}
