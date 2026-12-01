//! VT52 compatibility within the DEC terminal model.
use crate::{Charsets, Set, StatusType, Terminal};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Emulation {
    Level4,
    Vt100,
    Vt52,
}

#[derive(Clone, Copy, Default)]
enum State {
    #[default]
    Ground,
    Escape,
    Row,
    Column(u8),
}

#[derive(Default)]
pub(super) struct Vt52 {
    state: State,
    graphics: bool,
}

impl Terminal {
    pub(super) fn select_emulation(&mut self, mode: Emulation, reset: bool) {
        if reset {
            self.soft_reset();
        }
        self.eight_bit_controls = false;
        if mode == Emulation::Level4 {
            if self.conformance != 64 {
                self.status.set_type(StatusType::Indicator, &mut self.screen);
            }
            self.conformance = 64;
        } else {
            self.conformance = 61;
            self.status.set_type(StatusType::Hidden, &mut self.screen);
        }
        self.vt52 = (mode == Emulation::Vt52).then(Vt52::default);
    }

    pub(super) fn vt52_byte(&mut self, byte: u8, out: &mut Vec<u8>) {
        let Some(vt52) = &mut self.vt52 else { return };
        match byte {
            0x1b => vt52.state = State::Escape,
            0x18 | 0x1a => vt52.state = State::Ground,
            5 => out.extend_from_slice(&self.answerback),
            7..=13 => self.control(byte),
            0x20..=0x7f => match std::mem::take(&mut vt52.state) {
                State::Ground if byte < 0x7f => {
                    let mut sets = Charsets::default();
                    if vt52.graphics {
                        sets.g[0] = Set::Graphics;
                    }
                    if let Some(glyph) = sets.map(byte, self.preferred, false) {
                        self.screen.put_glyph(glyph);
                    }
                }
                State::Escape => match byte {
                    b'A' => self.screen.move_by(-1, 0),
                    b'B' => self.screen.move_by(1, 0),
                    b'C' => self.screen.move_by(0, 1),
                    b'D' => self.screen.move_by(0, -1),
                    b'F' | b'G' => vt52.graphics = byte == b'F',
                    b'H' => self.screen.home(),
                    b'I' => self.screen.ri(),
                    b'J' => self.screen.erase_display(0, false),
                    b'K' => self.screen.erase_line(0, false),
                    b'Y' => vt52.state = State::Row,
                    b'Z' => out.extend_from_slice(b"\x1b/Z"),
                    b'=' | b'>' => self.application_keypad = byte == b'=',
                    b'<' => self.select_emulation(Emulation::Vt100, true),
                    _ => {}
                },
                State::Row => vt52.state = State::Column(byte),
                State::Column(row) => {
                    let row = usize::from(row - 0x20);
                    if row < self.screen.rows() {
                        self.screen.row(row + 1);
                    }
                    self.screen.column(usize::from(byte - 0x20) + 1);
                }
                _ => {}
            },
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Key;

    #[test]
    fn addresses_and_erases_cells_across_uart_fragments() {
        let mut terminal = Terminal::default();
        terminal.feed(b"hold\x1b[?2l\x1bY");
        terminal.feed(b"\"");
        terminal.feed(b"$XYZ\x1bD\x1bK");
        assert_eq!(terminal.screen().cursor(), (2, 6));
        assert_eq!(terminal.screen().cell(2, 4).unwrap().ch, 'X');
        assert_eq!(terminal.screen().cell(2, 5).unwrap().ch, 'Y');
        assert_eq!(terminal.screen().cell(2, 6).unwrap().ch, ' ');
        assert_eq!(terminal.screen().cell(0, 0).unwrap().ch, 'h');

        terminal.feed(b"\x1bY~z");
        assert_eq!(terminal.screen().cursor(), (2, 79));
        terminal.feed(b"\x1bY \x18\x1bH\x1bA\x1bD\x1bI");
        assert_eq!(terminal.screen().cursor(), (0, 0));
        assert_eq!(terminal.screen().cell(1, 0).unwrap().ch, 'h');
        terminal.feed(b"\x1bJ\x1bFq\x1bGq\x9b");
        assert_eq!(terminal.screen().cell(1, 0).unwrap().ch, ' ');
        assert_eq!(terminal.screen().cell(0, 0).unwrap().ch, '─');
        assert_eq!(terminal.screen().cell(0, 1).unwrap().ch, 'q');
        assert_eq!(terminal.screen().cursor(), (0, 2));
    }

    #[test]
    fn switches_modes_and_preserves_vt100_settings_on_decanm_entry() {
        let mut terminal = Terminal::default();
        terminal.feed(b"\x1b[2 ~\x1b=\x1b[?2l");
        assert_eq!(terminal.encode_key(Key::Up), b"\x1bA");
        assert_eq!(terminal.encode_key(Key::Keypad('7')), b"\x1b?w");
        assert_eq!(terminal.encode_key(Key::Pf(2)), b"\x1bQ");
        assert_eq!(terminal.encode_key(Key::Function(4)), b"\x1bS");
        assert_eq!(terminal.encode_key(Key::Delete), b"\x7f");
        assert!(terminal.encode_key(Key::Home).is_empty());
        assert!(terminal.encode_key(Key::Character('é')).is_empty());
        terminal.feed(b"\x1b>");
        assert_eq!(terminal.encode_key(Key::Keypad('7')), b"7");
        assert_eq!(terminal.display().display_rows(), 24);

        assert_eq!(
            terminal.feed(b"\x1bZ\x1b<\x1b[c\x1b[?2$p"),
            b"\x1b/Z\x1b[?1;0c\x1b[?2;1$y"
        );
        assert_eq!(terminal.encode_key(Key::Up), b"\x1b[A");
        terminal.feed(b"\x1b=");
        assert_eq!(terminal.feed(b"\x1b[3 ~\x1bZ"), b"\x1b/Z");
        assert_eq!(terminal.encode_key(Key::Keypad('7')), b"7");
        assert_eq!(
            terminal.feed(b"\x1b<\x1b[ ~\x1b[c"),
            b"\x1b[?64;1;6;21;42c"
        );
        assert_eq!(terminal.display().display_rows(), 25);
        assert_eq!(terminal.feed(b"\x1b[4 ~\x1b[c"), b"\x1b[?64;1;6;21;42c");
    }
}
