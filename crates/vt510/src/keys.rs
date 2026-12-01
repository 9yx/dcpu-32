//! DEC VT keyboard sequences. Printable input follows the selected supplemental character set.
use crate::Terminal;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Character(char),
    Up,
    Down,
    Left,
    Right,
    Return,
    Backspace,
    Break,
    Tab,
    Escape,
    Delete,
    Insert,
    Home,
    End,
    PageUp,
    PageDown,
    Function(u8),
    Keypad(char),
    Pf(u8),
}

impl Terminal {
    pub fn encode_key(&self, key: Key) -> Vec<u8> {
        self.encode_modified_key(key, false, false, false)
    }

    pub fn encode_modified_key(&self, key: Key, shift: bool, alt: bool, control: bool) -> Vec<u8> {
        use Key::*;
        if self.keyboard_locked {
            return Vec::new();
        }
        let csi: &[u8] = if self.sends_eight_bit_controls() {
            b"\x9b"
        } else {
            b"\x1b["
        };
        let ss3: &[u8] = if self.sends_eight_bit_controls() {
            b"\x8f"
        } else {
            b"\x1bO"
        };
        let vt52 = self.vt52.is_some();
        let cursor: &[u8] = if vt52 {
            b"\x1b"
        } else if self.application_cursor {
            ss3
        } else {
            csi
        };
        let function = |code: u8, modifier: u8| {
            let mut data = csi.to_vec();
            data.extend_from_slice(code.to_string().as_bytes());
            if modifier > 1 {
                data.extend_from_slice(&[b';', b'0' + modifier]);
            }
            data.push(b'~');
            data
        };
        let mods = |use_shift: bool| {
            1 + u8::from(use_shift && shift) + 2 * u8::from(alt) + 4 * u8::from(control)
        };
        match key {
            Character(ch) => {
                let Some(mut b) = self.keyboard_byte(ch) else {
                    return Vec::new();
                };
                if control {
                    b = match b {
                        b' ' | b'2' => 0,
                        b'3'..=b'7' => b - b'3' + 27,
                        b'8' | b'?' => 127,
                        b'@'..=b'_' | b'a'..=b'z' => b & 31,
                        _ => b,
                    };
                }
                if alt {
                    vec![27, b]
                } else {
                    vec![b]
                }
            }
            Return => {
                if self.newline {
                    b"\r\n".to_vec()
                } else {
                    vec![13]
                }
            }
            Break if control => self.answerback_bytes().collect(),
            Break => Vec::new(),
            Backspace => vec![if self.backarrow_bs { 8 } else { 127 }],
            Tab if shift && !vt52 => [csi, b"Z"].concat(),
            Tab => vec![9],
            Escape => vec![27],
            Up | Down | Right | Left => {
                let (suffix, code) = match key {
                    Up => (b'A', 9),
                    Down => (b'B', 8),
                    Right => (b'C', 10),
                    _ => (b'D', 7),
                };
                if alt && !vt52 {
                    function(code, mods(false))
                } else {
                    [cursor, &[suffix]].concat()
                }
            }
            Delete if vt52 => vec![127],
            Home | Insert | Delete | End | PageUp | PageDown if !vt52 => {
                let code = match key {
                    Home => 1,
                    Insert => 2,
                    Delete => 3,
                    End => 4,
                    PageUp => 5,
                    _ => 6,
                };
                function(code, mods(false))
            }
            Function(n @ 1..=4) | Pf(n @ 1..=4) if vt52 => vec![27, b'P' + n - 1],
            Function(n @ 1..=20) if !vt52 => {
                const CODES: [u8; 20] = [
                    11, 12, 13, 14, 15, 17, 18, 19, 20, 21, 23, 24, 25, 26, 28, 29, 31, 32, 33, 34,
                ];
                function(CODES[n as usize - 1], mods(true))
            }
            Pf(n @ 1..=4) => [ss3, &[b'P' + n - 1]].concat(),
            Keypad(ch) => {
                let suffix = match ch {
                    '0'..='9' => b'p' + (ch as u8 - b'0'),
                    '+' | ',' => b'l',
                    '-' => b'm',
                    '.' => b'n',
                    '\r' => b'M',
                    _ => return Vec::new(),
                };
                if self.application_keypad {
                    let prefix = if vt52 { b"\x1b?" } else { ss3 };
                    [prefix, &[suffix]].concat()
                } else if ch == '\r' {
                    self.encode_key(Return)
                } else {
                    vec![ch as u8]
                }
            }
            _ => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cyrillic_keyboard_and_display_agree() {
        let mut t = Terminal::default();
        assert!(t.encode_key(Key::Character('Я')).is_empty());
        t.feed(b"\x1b.L");
        let bytes = t.encode_key(Key::Character('Я'));
        assert_eq!(bytes, [0xcf]);
        t.feed(&bytes);
        assert_eq!(t.screen().cell(0, 0).unwrap().ch, 'Я');
    }

    #[test]
    fn keyboard_tracks_host_modes_and_modifier_tables() {
        let mut t = Terminal::default();
        assert_eq!(t.encode_key(Key::Up), b"\x1b[A");
        assert_eq!(t.encode_key(Key::Home), b"\x1b[1~");
        assert_eq!(t.encode_key(Key::Return), b"\r");
        assert_eq!(t.encode_key(Key::Keypad('7')), b"7");
        assert_eq!(t.encode_key(Key::Backspace), [127]);
        t.feed(b"\x1b[?1h\x1b=\x1b[20h\x1b[?67h");
        assert_eq!(t.encode_key(Key::Left), b"\x1bOD");
        assert_eq!(t.encode_key(Key::Keypad('7')), b"\x1bOw");
        assert_eq!(t.encode_key(Key::Return), b"\r\n");
        assert_eq!(t.encode_key(Key::Backspace), [8]);
        assert_eq!(
            t.encode_modified_key(Key::Function(12), true, false, true),
            b"\x1b[24;6~"
        );
        assert_eq!(
            t.encode_modified_key(Key::Character('c'), false, false, true),
            [3]
        );
        t.feed(b"\x1b G");
        assert_eq!(t.encode_key(Key::Pf(2)), [0x8f, b'Q']);
        t.feed(b"\x1b[2h");
        assert!(t.encode_key(Key::Return).is_empty());
    }
}
