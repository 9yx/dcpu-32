//! Stateful byte-oriented DEC VT510 text terminal. The UART, renderer and
//! keyboard frontend live outside the protocol and page model.
#![forbid(unsafe_code)]
mod checksum;
mod keys;
mod parser;
mod nrc;
mod presentation;
pub mod screen;
mod status;
mod vt52;
pub use keys::Key;
use parser::{Command, Event, Parser};
use screen::Glyph;
pub use screen::{Cell, CursorStyle, LineSize, Rendition, Screen};
pub use status::Display;
mod supplemental;
use supplemental::*;
use status::{StatusLine, StatusType};
use vt52::{Emulation, Vt52};

#[derive(Clone, Copy, PartialEq)]
enum Set {
    Ascii,
    British,
    Nrc(&'static str, &'static [(u8, char)]),
    Graphics,
    DecSupplemental,
    DecTechnical,
    DecNational(&'static str, &'static [char; 96], &'static [u8; 94]),
    Preferred(bool),
    Latin1,
    Supplemental(u8, &'static [char; 96]),
}

impl Set {
    fn supports_nrc_mode(self) -> bool {
        matches!(self, Self::Ascii | Self::British | Self::Nrc(..) | Self::Graphics)
    }

    fn has_96_positions(self) -> bool {
        matches!(self, Self::Latin1 | Self::Preferred(true) | Self::Supplemental(..))
    }

    fn designate(wide: bool, code: &[u8]) -> Option<Self> {
        Some(match (wide, code) {
            (_, b"<") => Self::Preferred(wide),
            (false, b"B") => Self::Ascii,
            (false, b"A") => Self::British,
            (false, b"0") => Self::Graphics,
            (false, b">") => Self::DecTechnical,
            (false, b"%5") => Self::DecSupplemental,
            (false, b"&4") => Self::DecNational("&4", DEC_CYRILLIC, DEC_CYRILLIC_MEMORY),
            (false, b"\"?") => Self::DecNational("\"?", DEC_GREEK, DEC_GREEK_MEMORY),
            (false, b"\"4") => Self::DecNational("\"4", DEC_HEBREW, DEC_HEBREW_MEMORY),
            (false, b"%0") => Self::DecNational("%0", DEC_TURKISH, DEC_TURKISH_MEMORY),
            (true, b"A") => Self::Latin1,
            (true, b"B") => Self::Supplemental(b'B', LATIN2),
            (true, b"F") => Self::Supplemental(b'F', GREEK),
            (true, b"H") => Self::Supplemental(b'H', HEBREW),
            (true, b"L") => Self::Supplemental(b'L', CYRILLIC),
            (true, b"M") => Self::Supplemental(b'M', LATIN5),
            (false, code) => {
                let (designator, replacements) = nrc::designate(code)?;
                Self::Nrc(designator, replacements)
            }
            _ => return None,
        })
    }
}

#[derive(Clone, Copy)]
struct Charsets {
    g: [Set; 4],
    gl: usize,
    gr: usize,
    single: Option<usize>,
}
impl Default for Charsets {
    fn default() -> Self {
        Self {
            g: [Set::Ascii, Set::Ascii, Set::Latin1, Set::Latin1],
            gl: 0,
            gr: 2,
            single: None,
        }
    }
}

impl Charsets {
    /// DECRC with no preceding DECSC invokes DEC Supplemental in GR.
    fn unsaved_cursor() -> Self {
        let mut sets = Self::default();
        sets.g[sets.gr] = Set::DecSupplemental;
        sets
    }

    fn map(&mut self, b: u8, preferred: Set, nrc_mode: bool) -> Option<Glyph> {
        let index = self
            .single
            .unwrap_or(if b < 128 { self.gl } else { self.gr });
        let mut designation = self.g[index];
        if nrc_mode && !designation.supports_nrc_mode() {
            designation = Set::Ascii;
        }
        let set = match designation {
            Set::Preferred(_) => preferred,
            set => set,
        };
        let c = b & 127;
        if c == 0x7f && !(designation.has_96_positions() && set.has_96_positions()) {
            return None;
        }
        self.single = None;
        if matches!(set, Set::Ascii) {
            let code = if b == 0xa0 { 0x1b } else { c };
            return Some(Glyph { ch: char::from(c), code });
        }
        let ch = match (set, c) {
            (Set::Latin1 | Set::Preferred(_), _) => Some(char::from(c | 128)),
            (Set::Supplemental(_, table) | Set::DecNational(_, table, _), 32..=127) => Some(table[usize::from(c - 32)]),
            (Set::DecTechnical, 0x20..=0x7e) => Some(DEC_TECHNICAL[usize::from(c - 0x20)]),
            (Set::DecSupplemental, 0x20) => Some(' '),
            (Set::DecSupplemental, _) => Some(match c {
                0x28 => '¤',
                0x57 => 'Œ',
                0x5d => 'Ÿ',
                0x5f => '_',
                0x77 => 'œ',
                0x7d => 'ÿ',
                0x24 | 0x26 | 0x2c..=0x2f | 0x34 | 0x38 | 0x3e | 0x50 | 0x5e | 0x70 | 0x7e =>
                    char::REPLACEMENT_CHARACTER,
                _ => char::from(c | 128),
            }),
            (Set::British, b'#') => Some('£'),
            (Set::Nrc(_, replacements), _) => replacements
                .iter()
                .find_map(|&(byte, ch)| (byte == c).then_some(ch))
                .or_else(|| Some(char::from(c))),
            (Set::Graphics, 0x5f..=0x7e) => " ◆▒␉␌␍␊°±␤␋┘┐┌└┼⎺⎻─⎼⎽├┤┴┬│≤≥π≠£·"
                .chars()
                .nth((c - 0x5f) as usize),
            _ => Some(char::from(c)),
        }?;
        Some(Glyph { ch, code: checksum::memory_code(set, b) })
    }
}

pub struct Terminal {
    pub screen: Screen,
    pub application_cursor: bool,
    pub application_keypad: bool,
    pub newline: bool,
    pub eight_bit_controls: bool,
    nrc_mode: bool,
    shown_controls: Option<Vec<u8>>,
    pub backarrow_bs: bool,
    pub keyboard_locked: bool,
    /// Number of BEL events over the lifetime of this terminal, wrapping at u64::MAX.
    pub bell_count: u64,
    terminal_id: Option<u16>,
    integrity_reported: bool,
    answerback: Vec<u8>,
    parser: Parser,
    charsets: Charsets,
    saved_charsets: Charsets,
    preferred: Set,
    last_glyph: Option<Glyph>,
    conformance: u16,
    vt52: Option<Vt52>,
    rectangular: bool,
    status: StatusLine,
}

impl Default for Terminal {
    fn default() -> Self {
        let mut screen = Screen::default();
        screen.reserve_status_line(true);
        let status = StatusLine::new(&screen);
        Self {
            screen,
            application_cursor: false,
            application_keypad: false,
            newline: false,
            eight_bit_controls: false,
            nrc_mode: false,
            shown_controls: None,
            backarrow_bs: false,
            keyboard_locked: false,
            bell_count: 0,
            terminal_id: None,
            integrity_reported: false,
            answerback: Vec::new(),
            parser: Parser::default(),
            charsets: Charsets::default(),
            saved_charsets: Charsets::unsaved_cursor(),
            preferred: Set::DecSupplemental,
            last_glyph: None,
            conformance: 64,
            vt52: None,
            rectangular: false,
            status,
        }
    }
}

impl Terminal {
    pub fn screen(&self) -> &Screen {
        &self.screen
    }

    fn editor(&mut self) -> &mut Screen {
        if self.status.selected { &mut self.status.editor } else { &mut self.screen }
    }

    fn tabs(&mut self, edit: impl FnOnce(&mut Screen)) {
        let (active, other) = if self.status.selected {
            (&mut self.status.editor, &mut self.screen)
        } else {
            (&mut self.screen, &mut self.status.editor)
        };
        edit(active);
        other.copy_tabs_from(active);
    }

    /// Encode typed text using national replacements in GL, then the active GR set.
    pub(crate) fn keyboard_byte(&self, ch: char) -> Option<u8> {
        if ch.is_ascii() {
            return Some(ch as u8);
        }
        if self.vt52.is_some() || ch == char::REPLACEMENT_CHARACTER {
            return None;
        }
        match self.charsets.g[self.charsets.gl] {
            Set::British if ch == '£' => return Some(b'#'),
            Set::Nrc(_, replacements) => {
                if let Some(byte) = replacements.iter().find_map(|&(byte, mapped)| (mapped == ch).then_some(byte)) {
                    return Some(byte);
                }
            }
            _ => {}
        }
        if self.seven_bit_characters() {
            return None;
        }
        let mut sets = self.charsets;
        sets.single = None;
        (0xa0..=0xff).find(|&code| sets.map(code, self.preferred, false).is_some_and(|glyph| glyph.ch == ch))
    }

    /// Enable the local Set-Up option for displaying received control bytes.
    pub fn show_controls(&mut self) {
        self.shown_controls = Some(Vec::new());
    }

    /// Display a buffered prefix when the sender has finished.
    pub fn finish_control_display(&mut self) {
        if let Some(mut pending) = self.shown_controls.take() {
            for byte in pending.drain(..) {
                self.print_control_picture(byte);
            }
            self.shown_controls = Some(pending);
        }
    }

    fn show_received_byte(&mut self, byte: u8, out: &mut Vec<u8>) {
        let pending = self.shown_controls.as_mut().unwrap();
        pending.push(byte);
        let payload = pending.strip_prefix(b"\x1b[").or_else(|| pending.strip_prefix(b"\x9b"));
        if pending == b"\x1b" {
            return;
        }
        if let Some(payload) = payload {
            let digits = payload.iter().take_while(|byte| byte.is_ascii_digit()).count();
            if digits <= 5 {
                match &payload[digits..] {
                    b"" | b"+" => return,
                    b"+p" if self.vt52.is_none() => {
                        let number = payload[..digits].iter()
                            .fold(0u32, |value, byte| value * 10 + u32::from(byte - b'0'));
                        if number <= 16383 {
                            self.confirm_reset((digits != 0).then_some(number as u16), out);
                            return;
                        }
                    }
                    _ => {}
                }
            }
        }
        let mut pending = std::mem::take(pending);
        let restart = pending.len() > 1 && matches!(byte, 0x1b | 0x9b);
        if restart {
            pending.pop();
        }
        for byte in pending.drain(..) {
            self.print_control_picture(byte);
        }
        if restart {
            pending.push(byte);
        }
        self.shown_controls = Some(pending);
    }

    fn print_control_picture(&mut self, byte: u8) {
        let ch = match byte {
            0x00..=0x1f | 0x80..=0x9f => char::from_u32(0x2400 + u32::from(byte & 0x1f)).unwrap(),
            0x7f => '␡',
            _ => {
                let mut sets = Charsets::default();
                sets.g[2] = self.preferred;
                sets.map(byte, self.preferred, false).map_or('�', |glyph| glyph.ch)
            }
        };
        let screen = self.editor();
        let autowrap = screen.autowrap;
        let inverse = screen.rendition.inverse;
        screen.autowrap = true;
        screen.rendition.inverse ^= (0x80..=0x9f).contains(&byte);
        screen.put_glyph(Glyph { ch, code: byte });
        screen.autowrap = autowrap;
        screen.rendition.inverse = inverse;
        if matches!(byte, 10..=12) {
            screen.cr();
            screen.lf();
        }
    }

    /// Feed an arbitrary UART fragment. Replies have the selected 7- or
    /// 8-bit C1 encoding, ready to send back to the host in order.
    pub fn feed(&mut self, input: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        for &byte in input {
            let byte = byte & self.character_mask();
            if self.shown_controls.is_some() {
                self.show_received_byte(byte, &mut out);
                continue;
            }
            if self.vt52.is_some() {
                self.vt52_byte(byte, &mut out);
                continue;
            }
            match self.parser.push(byte, self.screen.cols()) {
                Some(Event::Graphic(b)) => {
                    if let Some(glyph) = self.charsets.map(b, self.preferred, self.seven_bit_characters()) {
                        self.editor().put_glyph(glyph);
                        self.last_glyph = Some(glyph);
                    }
                }
                Some(Event::Control(5)) => out.extend(self.answerback_bytes()),
                Some(Event::Answerback(message)) => self.answerback = message,
                Some(Event::Control(b)) => self.control(b),
                Some(Event::Escape(command)) => self.escape(command, &mut out),
                Some(Event::Csi(command)) => self.csi(command, &mut out),
                Some(Event::AssignSupplemental(wide, code, len)) if self.conformance == 64 => {
                    let set = Set::designate(wide, &code[..len]);
                    if let Some(set @ (Set::Latin1 | Set::Supplemental(..) | Set::DecSupplemental | Set::DecNational(..))) = set {
                        self.preferred = set;
                    }
                }
                Some(Event::AssignSupplemental(..)) => {}
                Some(Event::StatusRequest(bytes, n)) => self.status_string(&bytes[2..n], &mut out),
                Some(Event::RestoreTabs) => {
                    let stops = self.parser.take_tab_stops();
                    if self.conformance == 64 {
                        self.tabs(|screen| screen.restore_tab_stops(&stops));
                    }
                }
                Some(Event::RestoreCursor(bytes, n)) if self.conformance == 64 => {
                    self.restore_cursor_report(&bytes[..n]);
                }
                Some(Event::RestoreCursor(..)) => {}
                None => {}
            }
        }
        out
    }

    fn control(&mut self, b: u8) {
        match b {
            7 => self.bell_count = self.bell_count.wrapping_add(1),
            8 => self.editor().bs(),
            9 => self.editor().tab(),
            10..=12 => {
                if self.newline {
                    self.editor().cr();
                }
                self.editor().lf();
            }
            13 => self.editor().cr(),
            14 => self.charsets.gl = 1,
            15 => self.charsets.gl = 0,
            0x1a => self.editor().put('⸮'),
            0x84 => self.editor().lf(),
            0x85 => {
                self.editor().cr();
                self.editor().lf();
            }
            0x88 => self.tabs(Screen::set_tab),
            0x8d => self.editor().ri(),
            0x8e | 0x8f => self.charsets.single = Some(usize::from(b - 0x8c)),
            _ => {}
        }
    }

    fn save(&mut self) {
        self.editor().save_cursor();
        if self.status.selected {
            self.status.saved_charsets = self.charsets;
        } else {
            self.saved_charsets = self.charsets;
        }
    }

    fn restore(&mut self) {
        self.editor().restore_cursor();
        if self.status.selected {
            self.screen.autowrap = self.status.editor.autowrap;
            self.charsets = self.status.saved_charsets;
        } else {
            self.status.editor.autowrap = self.screen.autowrap;
            self.charsets = self.saved_charsets;
        }
    }

    fn escape(&mut self, c: Command, out: &mut Vec<u8>) {
        let f = c.final_byte;
        match (c.intermediates, f) {
            ([0, 0], b'7') => self.save(),
            ([0, 0], b'8') => self.restore(),
            ([0, 0], b'6') if self.conformance == 64 => self.editor().back_index(),
            ([0, 0], b'9') if self.conformance == 64 => self.editor().forward_index(),
            ([0, 0], b'=' | b'>') => self.application_keypad = f == b'=',
            ([0, 0], b'Z') => self.identify(0, out),
            ([0, 0], b'c') => {
                out.push(0x13); // XOFF
                self.hard_reset();
                out.push(0x11); // XON
            }
            ([0, 0], b'n' | b'o') => self.charsets.gl = usize::from(f - b'l'),
            ([0, 0], b'~') => self.charsets.gr = 1,
            ([0, 0], b'}') => self.charsets.gr = 2,
            ([0, 0], b'|') => self.charsets.gr = 3,
            ([0, 0], 0x40..=0x5f) => self.control(f + 0x40),
            ([b' ', 0], b'F' | b'G') => self.eight_bit_controls = f == b'G' && self.conformance != 61,
            ([b'#', 0], b'3') => self.editor().set_line_size(LineSize::DoubleHeightTop),
            ([b'#', 0], b'4') => self.editor().set_line_size(LineSize::DoubleHeightBottom),
            ([b'#', 0], b'5') => self.editor().set_line_size(LineSize::Single),
            ([b'#', 0], b'6') => self.editor().set_line_size(LineSize::DoubleWidth),
            ([b'#', 0], b'8') => self.editor().alignment_test(),
            ([slot @ (b'('..=b'+' | b'-'..=b'/'), intermediate], _) => {
                let wide = slot >= b'-';
                let index = usize::from(slot - if wide { b',' } else { b'(' });
                let code = [intermediate, f];
                if let Some(set) = Set::designate(wide, &code[usize::from(intermediate == 0)..]) {
                    self.charsets.g[index] = set;
                }
            }
            _ => {}
        }
    }

    fn confirm_reset(&mut self, number: Option<u16>, out: &mut Vec<u8>) {
        self.hard_reset();
        if let Some(number) = number {
            self.reply(&format!("{number}*q"), out);
        }
    }

    fn hard_reset(&mut self) {
        *self = Self { bell_count: self.bell_count, ..Self::default() };
    }

    fn soft_reset(&mut self) {
        self.nrc_mode = false;
        self.screen.soft_reset();
        self.status.editor.soft_reset();
        self.status.selected = false;
        self.charsets = Charsets::default();
        self.preferred = Set::DecSupplemental;
        self.saved_charsets = Charsets::unsaved_cursor();
        self.status.saved_charsets = self.saved_charsets;
        self.application_cursor = false;
        self.application_keypad = false;
        self.keyboard_locked = false;
        self.rectangular = false;
        self.last_glyph = None;
    }

    fn seven_bit_characters(&self) -> bool {
        self.conformance == 61 || self.nrc_mode
    }

    fn character_mask(&self) -> u8 {
        if self.seven_bit_characters() { 0x7f } else { 0xff }
    }

    fn answerback_bytes(&self) -> impl Iterator<Item = u8> + '_ {
        let mask = self.character_mask();
        self.answerback.iter().map(move |byte| *byte & mask)
    }

    fn sends_eight_bit_controls(&self) -> bool {
        self.eight_bit_controls && !self.seven_bit_characters()
    }

    fn prefix(&self, c1: u8, out: &mut Vec<u8>) {
        if self.sends_eight_bit_controls() {
            out.push(c1);
        } else {
            out.extend([0x1b, c1 - 0x40]);
        }
    }
    fn reply(&self, text: &str, out: &mut Vec<u8>) {
        self.prefix(0x9b, out);
        out.extend(text.as_bytes());
    }
    fn string_reply(&self, text: &str, out: &mut Vec<u8>) {
        self.prefix(0x90, out);
        out.extend(text.as_bytes());
        self.prefix(0x9c, out);
    }

    fn tab_stop_report(&self, out: &mut Vec<u8>) {
        use std::fmt::Write;

        let mut data = String::from("2$u");
        for column in self.screen.tab_stops() {
            if data.len() > 3 {
                data.push('/');
            }
            write!(data, "{column}").expect("writing to a String");
        }
        self.string_reply(&data, out);
    }
    fn identify(&self, prefix: u8, out: &mut Vec<u8>) {
        match prefix {
            0 => match self.terminal_id {
                Some(0) => out.extend_from_slice(b"\x1b[?1;2c"),
                Some(1) => out.extend_from_slice(b"\x1b[?1;0c"),
                Some(2) => out.extend_from_slice(b"\x1b[?6c"),
                Some(5) => self.reply("?62;1;2;7;8;9c", out),
                Some(7) => self.reply("?63;1;2;7;8;9c", out),
                Some(9) => self.reply("?64;1;2;7;8;9;15;18;21c", out),
                None if self.conformance == 61 => self.reply("?1;0c", out),
                _ => self.reply("?64;1;6;21;42c", out),
            },
            b'>' => self.reply(">61;10;1c", out),
            b'=' if self.conformance == 64 => self.string_reply("!|00000000", out),
            _ => {}
        }
    }

    fn csi(&mut self, c: Command, out: &mut Vec<u8>) {
        let p = c.param(0);
        let n = usize::from(p.max(1));
        let lr_mode = self.screen.lr_mode;
        let s = if self.status.selected { &mut self.status.editor } else { &mut self.screen };
        match (c.private, c.intermediates, c.final_byte) {
            (0, [0, 0], b'A') => s.move_by(-(n as isize), 0),
            (0, [0, 0], b'B' | b'e') => s.move_by(n as isize, 0),
            (0, [0, 0], b'C' | b'a') => s.move_by(0, n as isize),
            (0, [0, 0], b'D') => s.move_by(0, -(n as isize)),
            (0, [0, 0], b'E' | b'F') => {
                s.cr();
                s.move_by(
                    if c.final_byte == b'E' {
                        n as isize
                    } else {
                        -(n as isize)
                    },
                    0,
                );
            }
            (0, [0, 0], b'G' | b'`') => s.column(n),
            (0, [0, 0], b'd') => s.row(n),
            (0, [0, 0], b'H' | b'f') => s.cup(n, usize::from(c.param(1).max(1))),
            (0, [0, 0], b'I') => {
                for _ in 0..n.min(s.cols()) {
                    s.tab();
                }
            }
            (0, [0, 0], b'Z') => {
                for _ in 0..n.min(s.cols()) {
                    s.back_tab();
                }
            }
            (0, [0, 0], b'g') => self.tabs(|screen| screen.clear_tabs(p)),
            (b'?', [0, 0], b'W') if p == 5 => self.tabs(Screen::reset_tabs),
            (0 | b'?', [0, 0], b'J') if c.private == 0 || self.conformance == 64 => s.erase_display(p, c.private == b'?'),
            (0 | b'?', [0, 0], b'K') if c.private == 0 || self.conformance == 64 => s.erase_line(p, c.private == b'?'),
            (0, [0, 0], b'X') => s.erase_chars(n),
            (0, [0, 0], b'@') => s.insert_chars(n),
            (0, [0, 0], b'P') => s.delete_chars(n),
            (0, [0, 0], b'L') => s.insert_lines(n),
            (0, [0, 0], b'M') => s.delete_lines(n),
            (0, [0, 0], b'S') => s.pan(n as isize),
            (0, [0, 0], b'T') => s.pan(-(n as isize)),
            (0, [b' ', 0], b'P') => s.select_page(n, false),
            (0, [b' ', 0], b'Q') => s.select_page(s.active_page() + n, false),
            (0, [b' ', 0], b'R') => s.select_page(s.active_page().saturating_sub(n), false),
            (0, [0, 0], b'U') => s.select_page(s.active_page() + n, true),
            (0, [0, 0], b'V') => s.select_page(s.active_page().saturating_sub(n), true),
            (0, [b' ', 0], b'@') => s.shift_left(n),
            (0, [b' ', 0], b'A') => s.shift_right(n),
            (0, [b'\'', 0], b'}') if self.conformance == 64 && c.params().len() == 1 => s.insert_columns(n),
            (0, [b'\'', 0], b'~') if self.conformance == 64 && c.params().len() == 1 => s.delete_columns(n),
            (0, [0, 0], b'r') => s.set_margins(n, usize::from(c.param(1))),
            (0, [0, 0], b's') if lr_mode => s.set_lr_margins(n, usize::from(c.param(1))),
            (0, [0, 0], b's') if p == 0 => self.save(),
            (0, [0, 0], b'u') if p == 0 => self.restore(),
            (0, [0, 0], b'b') => {
                if let Some(glyph) = self.last_glyph {
                    s.repeat_glyph(glyph, n);
                }
            }
            (0, [0, 0], b'm') => {
                for &attr in c.params() {
                    match attr {
                        0 => {
                            let protected = s.rendition.protected;
                            s.rendition = Rendition {
                                protected,
                                ..Default::default()
                            };
                        }
                        1 | 22 => s.rendition.bold = attr == 1,
                        4 | 24 => s.rendition.underline = attr == 4,
                        5 | 25 => s.rendition.blink = attr == 5,
                        7 | 27 => s.rendition.inverse = attr == 7,
                        8 | 28 => s.rendition.invisible = attr == 8,
                        _ => {}
                    }
                }
            }
            (0, [b'"', 0], b'q') if self.conformance == 64 && c.params().len() == 1 && p <= 2 => s.rendition.protected = p == 1,
            (0, [b' ', 0], b'q') if p <= 6 => {
                self.screen.cursor_blink = matches!(p, 0 | 1 | 3 | 5);
                self.screen.cursor_style = match p {
                    0..=2 => CursorStyle::Block,
                    3 | 4 => CursorStyle::Underline,
                    _ => CursorStyle::Bar,
                };
            }
            (0, [b'!', 0], b'p') => self.soft_reset(),
            (0, [b'+', 0], b'p') if c.params().len() == 1 && p <= 16383 => {
                self.confirm_reset(c.has_parameters.then_some(p), out);
            }
            (0, [b' ', 0], b'~') if c.params().len() == 1 => {
                let mode = match p {
                    0 | 1 => Emulation::Level4,
                    2 => Emulation::Vt100,
                    3 => Emulation::Vt52,
                    _ => return,
                };
                self.select_emulation(mode, true);
            }
            (0, [b'"', 0], b'p') if (61..=64).contains(&p) && c.params().len() <= 2 && c.param(1) <= 2 => {
                self.hard_reset();
                self.conformance = if p == 61 { 61 } else { 64 };
                self.eight_bit_controls = p != 61 && c.param(1) != 1;
                if p == 61 {
                    self.status.set_type(StatusType::Hidden, &mut self.screen);
                }
            }
            (0, [b'$', 0], b'~') if self.conformance == 64 && c.params().len() == 1 => {
                let mode = match p {
                    0 => StatusType::Hidden,
                    1 => StatusType::Indicator,
                    2 => StatusType::Host,
                    _ => return,
                };
                self.status.set_type(mode, &mut self.screen);
            }
            (0, [b'$', 0], b'}') if self.conformance == 64 && c.params().len() == 1 && p <= 1 => {
                self.status.selected = p == 1 && self.status.mode == StatusType::Host;
            }
            (0, [b'$', 0], b'|') if matches!(p, 0 | 80 | 132) => {
                let cols = if p == 132 { 132 } else { 80 };
                self.screen.resize(cols, self.screen.rows());
                self.status.editor.resize(cols, 1);
            }
            (0, [0, 0], b't') => self.screen.set_lines(usize::from(p)),
            (0, [b'*', 0], b'|') => self.screen.set_screen_lines(p.into()),
            (0, [b'*', 0], b'x') if self.conformance == 64 && p <= 2 => self.rectangular = p == 2,
            (0, [b'$', 0], b'z' | b'{') if self.conformance == 64 => s.erase_rect(rect(&c, 0), c.final_byte == b'{'),
            (0, [b'$', 0], b'x') if self.conformance == 64 && matches!(p, 32..=126 | 160..=255) => {
                let mut sets = self.charsets;
                sets.single = None;
                if let Some(glyph) = sets.map(p as u8, self.preferred, self.nrc_mode) {
                    s.fill_rect_glyph(rect(&c, 1), glyph);
                }
            }
            (0, [b'$', 0], b'v') if self.conformance == 64 => s.copy_rect_pages(
                rect(&c, 0),
                c.param(4).into(),
                c.param(5).into(),
                c.param(6).into(),
                c.param(7).into(),
            ),
            (0, [b'$', 0], b'r' | b't') if self.conformance == 64 => s.attribute_rect(
                rect(&c, 0),
                c.params().get(4..).unwrap_or(&[]),
                c.final_byte == b't',
                self.rectangular,
            ),
            (0 | b'?', [0, 0], b'h' | b'l') => {
                for &mode in c.params() {
                    self.set_mode(c.private, mode, c.final_byte == b'h');
                }
            }
            (0 | b'?', [b'$', 0], b'p') if c.params().len() == 1 => {
                let status = self.mode(c.private, p);
                let marker = if c.private == b'?' { "?" } else { "" };
                self.reply(&format!("{marker}{p};{status}$y"), out);
            }
            (0, [b'&', 0], b'u') if self.conformance == 64 && c.params() == [0] => {
                match self.preferred {
                    Set::Latin1 => self.string_reply("1!uA", out),
                    Set::Supplemental(code, _) => self.string_reply(&format!("1!u{}", char::from(code)), out),
                    Set::DecNational(code, ..) => self.string_reply(&format!("0!u{code}"), out),
                    _ => self.string_reply("0!u%5", out),
                }
            }
            (0, [b'$', 0], b'w') if self.conformance == 64 && c.params() == [2] => {
                self.tab_stop_report(out)
            }
            (0, [b'$', 0], b'w') if self.conformance == 64 && c.params() == [1] => {
                self.cursor_report(out)
            }
            (0, [b'*', 0], b'y') if self.conformance == 64 && c.params().len() <= 6 => {
                let sum = self.screen.checksum(c.param(1).into(), rect(&c, 2));
                self.string_reply(&format!("{p}!~{sum:04X}"), out);
            }
            (0, [b',', 0], b'q') if matches!(c.params(), [0..=2 | 5 | 7 | 9 | 10]) => {
                self.terminal_id = Some(p);
            }
            (0 | b'>' | b'=', [0, 0], b'c') if c.params() == [0] => self.identify(c.private, out),
            (0, [0, 0], b'n') if p == 5 => self.reply("0n", out),
            (0 | b'?', [0, 0], b'n') if c.params() == [6] && (c.private == 0 || self.conformance == 64) => {
                let (r, col) = s.reported_cursor();
                let position = if c.private == b'?' {
                    format!("{r};{col};{}R", s.active_page())
                } else {
                    format!("{r};{col}R")
                };
                self.reply(&position, out);
            }
            (0, [b'"', 0], b'v') if self.conformance == 64 && c.params() == [0] => {
                let s = &self.screen;
                let (rows, cols, top, page) = (
                    s.display_rows(),
                    s.cols(),
                    s.viewport_top() + 1,
                    s.displayed_page(),
                );
                self.reply(&format!("{rows};{cols};1;{top};{page};\"w"), out);
            }
            (b'?', [0, 0], b'n') if c.params() == [25] && self.conformance == 64 => self.reply("?21n", out),
            (b'?', [0, 0], b'n') if c.params() == [26] && self.conformance == 64 => {
                self.reply("?27;0;0;5n", out);
            }
            (b'?', [0, 0], b'n') if c.params() == [75] => {
                self.reply(if self.integrity_reported { "?70n" } else { "?73n" }, out);
                self.integrity_reported = true;
            }
            (b'?', [0, 0], b'n') if p == 15 => self.reply("?13n", out), // No printer.
            _ => {}
        }
    }

    fn set_mode(&mut self, private: u8, n: u16, on: bool) {
        match (private, n) {
            (0, 2) => self.keyboard_locked = on,
            (0, 4) => {
                self.screen.insert_mode = on;
                self.status.editor.insert_mode = on;
            }
            (0, 20) => self.newline = on,
            (b'?', 1) => self.application_cursor = on,
            (b'?', 2) if !on => self.select_emulation(Emulation::Vt52, self.conformance != 61),
            (b'?', 3) => {
                let cols = if on { 132 } else { 80 };
                self.screen.set_columns(cols);
                self.status.editor.set_columns(cols);
            }
            (b'?', 5) => self.screen.reverse_video = on,
            (b'?', 6) => self.editor().set_origin(on),
            (b'?', 7) => {
                self.screen.autowrap = on;
                self.status.editor.autowrap = on;
            }
            (b'?', 25) => self.screen.cursor_visible = on,
            (b'?', 42) if self.conformance == 64 => self.nrc_mode = on,
            (b'?', 61) if self.conformance == 64 => self.screen.set_vertical_coupled(on),
            (b'?', 64) if self.conformance == 64 => self.screen.set_page_coupled(on),
            (b'?', 66) => self.application_keypad = on,
            (b'?', 67) => self.backarrow_bs = on,
            (b'?', 69) => self.screen.set_lr_mode(on),
            (b'?', 95) => self.screen.preserve_on_column_change = on,
            _ => {}
        }
    }

    fn mode(&self, private: u8, n: u16) -> u16 {
        let set = match (private, n) {
            (0, 2) => self.keyboard_locked,
            (0, 4) => self.screen.insert_mode,
            (0, 20) => self.newline,
            (b'?', 1) => self.application_cursor,
            (b'?', 2) => self.vt52.is_none(),
            (b'?', 3) => self.screen.cols() == 132,
            (b'?', 5) => self.screen.reverse_video,
            (b'?', 6) if self.status.selected => self.status.editor.origin_mode,
            (b'?', 6) => self.screen.origin_mode,
            (b'?', 7) => self.screen.autowrap,
            (b'?', 25) => self.screen.cursor_visible,
            (b'?', 42) if self.conformance == 64 => self.nrc_mode,
            (b'?', 61) if self.conformance == 64 => self.screen.vertical_coupled,
            (b'?', 64) if self.conformance == 64 => self.screen.page_coupled,
            (b'?', 66) => self.application_keypad,
            (b'?', 67) => self.backarrow_bs,
            (b'?', 69) => self.screen.lr_mode,
            (b'?', 95) => self.screen.preserve_on_column_change,
            _ => return 0,
        };
        if set {
            1
        } else {
            2
        }
    }

    fn status_string(&self, request: &[u8], out: &mut Vec<u8>) {
        let s = if self.status.selected { &self.status.editor } else { &self.screen };
        let setting = match request {
            b"m" => {
                let r = &s.rendition;
                let mut attrs = String::from("0");
                for (set, token) in [
                    (r.bold, ";1"),
                    (r.underline, ";4"),
                    (r.blink, ";5"),
                    (r.inverse, ";7"),
                    (r.invisible, ";8"),
                ] {
                    if set {
                        attrs.push_str(token);
                    }
                }
                attrs.push('m');
                attrs
            }
            b"r" => {
                let (t, b) = s.margins();
                format!("{t};{b}r")
            }
            b"s" => {
                let (l, r) = s.lr_margins();
                format!("{l};{r}s")
            }
            b"$|" => format!("{}$|", self.screen.cols()),
            b"$}" if self.conformance == 64 => format!("{}$}}", u8::from(self.status.selected)),
            b"$~" if self.conformance == 64 => format!("{}$~", self.status.mode as u8),
            b"t" => format!("{}t", self.screen.rows()),
            b"\x2a|" => format!("{}*|", self.screen.screen_lines()),
            b"*x" if self.conformance == 64 => format!("{}*x", if self.rectangular { 2 } else { 1 }),
            b"\"q" if self.conformance == 64 => format!("{}\"q", u8::from(s.rendition.protected)),
            b"\"p" => format!(
                "{};{}\"p",
                self.conformance,
                if self.sends_eight_bit_controls() { 2 } else { 1 }
            ),
            b" q" => {
                let n = match self.screen.cursor_style {
                    CursorStyle::Block => 1,
                    CursorStyle::Underline => 3,
                    CursorStyle::Bar => 5,
                };
                format!("{} q", if self.screen.cursor_blink { n } else { n + 1 })
            }
            _ => {
                self.string_reply("1$r", out);
                return;
            }
        };
        self.string_reply(&format!("0$r{setting}"), out);
    }
}

fn rect(c: &Command, offset: usize) -> [usize; 4] {
    std::array::from_fn(|i| usize::from(c.param(offset + i)))
}

#[cfg(test)]
mod tests {
    #[test]
    fn answerback_survives_fragmentation_and_invalid_replacements() {
        let mut term = super::Terminal::default();
        assert!(term.feed(b"\x05").is_empty());
        for byte in b"\x1bP1v00fF41\x1b\\" {
            assert!(term.feed(&[*byte]).is_empty());
        }
        assert_eq!(term.encode_modified_key(super::Key::Break, false, false, true), [0, 255, 65]);
        for invalid in [b"\x901v4g\x9c".as_slice(), b"\x901v4\x9c", b"\x902v41\x9c", b"\x901v42\x18"] {
            term.feed(invalid);
            assert_eq!(term.feed(b"\x05"), [0, 255, 65]);
        }
        term.feed(b"\x901v");
        term.feed(&[b'1'; 60]);
        assert_eq!(term.feed(b"\x9c\x05"), [0x11; 30]);
        term.feed(b"\x901v");
        term.feed(&[b'2'; 62]);
        assert_eq!(term.feed(b"\x9c\x05"), [0x11; 30]);
        assert!(term.feed(b"\x901v\x9c\x05").is_empty());
    }

    use super::*;

    fn text(term: &Terminal, row: usize, n: usize) -> String {
        (0..n)
            .map(|c| term.screen.cell(row, c).unwrap().ch)
            .collect()
    }

    #[test]
    fn terminal_id_selection_changes_only_primary_identification() {
        let mut t = Terminal::default();
        for (id, reply) in [
            (0, "?1;2c"), (1, "?1;0c"), (2, "?6c"),
            (5, "?62;1;2;7;8;9c"), (7, "?63;1;2;7;8;9c"),
            (9, "?64;1;2;7;8;9;15;18;21c"), (10, "?64;1;6;21;42c"),
        ] {
            let cmd = format!("\x1b[{id},q\x1b[99,q\x1b[c\x1bZ");
            assert_eq!(t.feed(cmd.as_bytes()), format!("\x1b[{reply}\x1b[{reply}").as_bytes());
        }
        assert_eq!(t.feed(b"\x1b[2,q\x1b G\x9bc"), b"\x1b[?6c");
        assert_eq!(t.feed(b"\x9b5,q\x9bc\x9b>c"), b"\x9b?62;1;2;7;8;9c\x9b>61;10;1c");
        assert_eq!(t.feed(b"\x1bc\x1b[c"), b"\x13\x11\x1b[?64;1;6;21;42c");
    }

    #[test]
    fn ignored_delete_preserves_single_shift_until_a_graphic_is_written() {
        let mut t = Terminal::default();
        t.feed(b"\x1b*0\x1bN\x7f");
        assert_eq!(t.screen.cursor(), (0, 0));
        t.feed(b"qq");
        assert_eq!(text(&t, 0, 2), "─q");

        // A 96-character G3 maps DEL to its last character and consumes SS3.
        t.feed(b"\x1b/A\x1bO\x7fq");
        assert_eq!(text(&t, 0, 4), "─qÿq");
        // UPSS designated as a 94-character set also ignores DEL.
        t.feed(b"\x1bP1!uA\x1b\\\x1b*<\x1bN\x7fAA");
        assert_eq!(text(&t, 0, 6), "─qÿqÁA");
    }

    #[test]
    fn unit_id_report_follows_operating_level_and_control_encoding() {
        let mut t = Terminal::default();
        for level in [64, 63, 62, 61, 64] {
            for encoding in [1, 2] {
                t.feed(format!("\x1b[{level};{encoding}\"p\x1b[2,q").as_bytes());
                let expected: &[u8] = match (level, encoding) {
                    (62..=64, 1) => b"\x1bP!|00000000\x1b\\",
                    (62..=64, 2) => b"\x90!|00000000\x9c",
                    _ => b"",
                };
                assert_eq!(t.feed(b"\x1b[=c"), expected);
                assert_eq!(t.feed(b"\x1b[=0c"), expected);
            }
        }
    }

    #[test]
    fn data_integrity_report_tracks_hard_resets() {
        let mut t = Terminal::default();
        assert!(t.feed(b"\x1b[?75;1n\x1b[?75").is_empty());
        assert_eq!(t.feed(b"n\x1b[?75n"), b"\x1b[?73n\x1b[?70n");
        assert_eq!(t.feed(b"\x1b[!p\x1b G\x9b?75n"), b"\x9b?70n");
        assert_eq!(t.feed(b"\x1bc\x1b[?75n"), b"\x13\x11\x1b[?73n");
        assert_eq!(t.feed(b"\x1b[63;2\"p\x9b?75n"), b"\x9b?73n");
    }

    #[test]
    fn keyboard_report_matches_conformance_level() {
        let mut t = Terminal::default();
        for (level, expected) in [
            (61, &b""[..]),
            (62, b"\x1b[?27;0;0;5n"),
            (63, b"\x1b[?27;0;0;5n"),
            (64, b"\x1b[?27;0;0;5n"),
        ] {
            t.feed(format!("\x1b[{level};1\"p").as_bytes());
            assert_eq!(t.feed(b"\x1b[?26n"), expected);
            assert!(t.feed(b"\x1b[?26;1n").is_empty());
        }
        assert_eq!(t.feed(b"\x1b G\x9b?26n"), b"\x9b?27;0;0;5n");
    }

    #[test]
    fn programmable_key_lock_report_requires_level_four() {
        let mut t = Terminal::default();
        for level in 61..=64 {
            t.feed(format!("\x1b[{level};1\"p").as_bytes());
            let reply = t.feed(b"\x1b[?25n");
            if level != 61 {
                assert_eq!(reply, b"\x1b[?21n");
            } else {
                assert!(reply.is_empty());
            }
        }
    }

    #[test]
    fn rectangle_bounds_are_validated_before_clipping() {
        let mut t = Terminal::default();
        t.feed(b"\x1b[24;80HX");
        let cursor = t.screen.cursor();
        for edit in [
            &b"\x1b[65;26;80;25;80$x"[..],
            b"\x1b[24;82;24;81$z",
            b"\x1b[26;80;25;80;1;1;1;1$v",
            b"\x1b[24;82;24;81;7$r",
        ] {
            t.feed(edit);
            assert_eq!(t.screen.cell(23, 79).unwrap().ch, 'X');
            assert!(!t.screen.cell(23, 79).unwrap().rendition.inverse);
            assert_eq!(t.screen.cell(0, 0).unwrap().ch, ' ');
        }
        // Ordered oversized bounds still clip; omitted endpoints reach the edge.
        t.feed(b"\x1b[66;25;81;26;82$x");
        assert_eq!(t.screen.cell(23, 79).unwrap().ch, 'B');
        t.feed(b"\x1b[32;24;80$x");
        assert_eq!(t.screen.cell(23, 79).unwrap().ch, ' ');
        assert_eq!(t.screen.cursor(), cursor);
    }

    #[test]
    fn rectangular_editing_requires_level_four() {
        let edits: &[(&[u8], &str)] = &[
            (b"\x1b[90;1;1;1;1$x", "ZBCD"),
            (b"\x1b[1;1;1;1;1;1;2;1$v", "ZZCD"),
            (b"\x1b[1;1;1;1$z", " ZCD"),
            (b"\x1b[1;2;1;2${", "  CD"),
        ];
        for level in 61..=64 {
            let mut t = Terminal::default();
            t.feed(format!("\x1b[{level};1\"pABCD\x1b[2*x").as_bytes());
            for &(command, expected) in edits {
                t.feed(command);
                assert_eq!(text(&t, 0, 4), if level != 61 { expected } else { "ABCD" });
            }
            t.feed(b"\x1b[1;3;1;3;1$r\x1b[1;4;1;4;7$t");
            let report = t.feed(b"\x1bP$q*x\x1b\\");
            if level != 61 {
                assert_eq!(report, b"\x1bP0$r2*x\x1b\\");
                assert_eq!(text(&t, 0, 4), "  CD");
                assert!(t.screen.cell(0, 2).unwrap().rendition.bold);
                assert!(t.screen.cell(0, 3).unwrap().rendition.inverse);
            } else {
                assert_eq!(text(&t, 0, 4), "ABCD");
                assert!(!t.screen.cell(0, 2).unwrap().rendition.bold);
                assert!(!t.screen.cell(0, 3).unwrap().rendition.inverse);
                assert_eq!(report, b"\x1bP1$r\x1b\\");
            }
        }
    }

    #[test]
    fn host_status_writes_preserve_main_page_and_cursor() {
        let mut t = Terminal::default();
        t.feed(b"MAIN\x1b[4;7H\x1b[2$~\x1b[1$}\x1b[9;2HSTATUS\x1b[0$}");
        assert_eq!(t.screen.cursor(), (3, 6));
        assert_eq!(text(&t, 0, 4), "MAIN");
        assert_eq!(text(&t, 8, 8), "        ");
        assert_eq!(t.display().display_rows(), 25);
        assert_eq!(t.display().cell(24, 1).ch, 'S');
        assert_eq!(t.display().display_cursor(), (3, 6));
        assert_eq!(
            t.feed(b"\x1bP$q$~\x1b\\\x1b[1$}\x1bP$q$}\x1b\\"),
            b"\x1bP0$r2$~\x1b\\\x1bP0$r1$}\x1b\\",
        );
        assert_eq!(t.display().display_cursor(), (24, 7));
        t.feed(b"\x1b[1m\x1b7\x1b[30G\x1b[0m\x1b8Z\x1b[!p");
        assert!(t.display().cell(24, 7).rendition.bold);
        assert_eq!(t.display().display_cursor(), (3, 6));
        t.feed(b"\x1b[1$~\x1b[2$~");
        assert_eq!(t.display().cell(24, 1).ch, ' ');
    }

    #[test]
    fn tab_stop_report_can_restore_the_visible_ruler() {
        let mut t = Terminal::default();
        let original = t.feed(b"\x1b[2$w");
        assert_eq!(original, b"\x1bP2$u9/17/25/33/41/49/57/65/73\x1b\\");
        t.feed(b"\x1b[3g");
        assert_eq!(t.feed(b"\x1b[2$w"), b"\x1bP2$u\x1b\\");
        let mut restore = original.clone();
        restore[4] = b't';
        t.feed(&restore);
        assert_eq!(t.feed(b"\x1b[2$w"), original);
    }

    #[test]
    fn tab_restore_respects_fragmentation_bad_values_and_shared_tabs() {
        let restore = b"\x902$t4/12/80/81/16\x9c";
        for split in 0..=restore.len() {
            let mut t = Terminal::default();
            t.feed(b"\x1b G\x1b[2$~\x1b[1$}");
            t.feed(&restore[..split]);
            t.feed(&restore[split..]);
            assert_eq!(t.feed(b"\x9b2$w"), b"\x902$u4/12/80\x9c");
            t.feed(b"\tX\x1b[0$}\tY");
            assert_eq!(t.display().cell(24, 3).ch, 'X');
            assert_eq!(text(&t, 0, 4), "   Y");
        }

        let mut t = Terminal::default();
        t.feed(b"\x1b[132$|\x1b[98G\x1bH\x1b[80$|\x1bP2$t3/\x18\x1b\\");
        assert_eq!(t.feed(b"\x1b[2$w"), b"\x1bP2$u9/17/25/33/41/49/57/65/73\x1b\\");
        t.feed(b"\x1bP2$t2/0/70\x1b\\\x1b[132$|");
        assert_eq!(t.feed(b"\x1b[2$w"), b"\x1bP2$u2/81/89/97/98/105/113/121/129\x1b\\");
        t.feed(b"\x1b[61;1\"p\x1bP2$t18\x1b\\");
        assert!(t.feed(b"\x1b[2$w").is_empty());
        t.feed(b"\tR");
        assert_eq!(t.screen.cell(0, 8).unwrap().ch, 'R');
    }

    #[test]
    fn status_geometry_and_shared_tab_stops_follow_dec_controls() {
        let mut t = Terminal::default();
        t.feed(b"\x1b[72t\x1b[26*|\x1b[72;1H");
        assert_eq!((t.display().display_rows(), t.screen.display_rows()), (26, 25));
        t.feed(b"\x1b[0$~");
        assert_eq!((t.display().display_rows(), t.screen.display_rows()), (26, 26));
        t.feed(b"\x1b[3g\x1b[1;5H\x1bH\x1b[2$~\x1b[1$}\t\x1b(0q\x1b[7G\x1bH\x1b[0$}\r\t\tq");
        assert_eq!(t.display().cell(25, 4).ch, '─');
        assert_eq!(t.screen.cell(0, 6).unwrap().ch, '─');
        t.feed(b"\x1b[61;1\"p\x1b[2$~\x1b[1$}A");
        assert_eq!(t.display().display_rows(), 24);
        assert_eq!(t.screen.cell(0, 0).unwrap().ch, 'A');
    }

    #[test]
    fn repeat_matches_printing_across_margins_and_line_wraps() {
        for setup in [
            &b"\x1b[?7l\x1b[79G"[..],
            b"\x1b[?7h\x1b[24;80H",
            b"\x1b[?7h\x1b#6\x1b[40G",
            b"\x1b[4h\x1b[?69h\x1b[4;12s\x1b[?7h\x1b[2G",
            b"\x1b[4h\x1b[?69h\x1b[4;12s\x1b[?7l\x1b[14G",
        ] {
            let mut repeated = Terminal::default();
            let mut printed = Terminal::default();
            for terminal in [&mut repeated, &mut printed] {
                terminal.feed(b"abcdefghijklmnop");
                terminal.feed(setup);
                terminal.feed(b"\x1b(0\x1b[1mq");
            }
            repeated.feed(b"\x1b[173b");
            printed.feed(&[b'q'; 173]);
            let query = b"\x1b[1$w\x1b[1;1*y";
            assert_eq!(repeated.feed(query), printed.feed(query));
            assert_eq!(repeated.screen.cells(), printed.screen.cells());
        }
    }

    #[test]
    fn byte_fragmentation_preserves_page_effects_and_reply_order() {
        let seq=b"ab\x1b[2;10r\x1b[?6h\x1b[3;4H\x1b[1;4mX\x1b7\x1b)0\x0elqk\x0f\x1b8\x1b[6n\x1bP$qm\x1b\\";
        let mut whole = Terminal::default();
        let reply = whole.feed(seq);
        assert_eq!(reply, b"\x1b[3;5R\x1bP0$r0;1;4m\x1b\\");
        for cut in 0..=seq.len() {
            let mut t = Terminal::default();
            let mut bytes = t.feed(&seq[..cut]);
            bytes.extend(t.feed(&seq[cut..]));
            assert_eq!(t.screen.cells(), whole.screen.cells());
            assert_eq!(t.screen.cursor(), whole.screen.cursor());
            assert_eq!(bytes, reply);
        }
    }

    #[test]
    fn local_control_display_keeps_bytes_visible_until_a_fragmented_reset() {
        let mut t = Terminal::default();
        t.show_controls();
        assert!(t.feed(b"A\x00\x07\x1b[2J\x84\nB").is_empty());
        assert_eq!(text(&t, 0, 9), "A␀␇␛[2J␄␊");
        assert!(t.screen.cell(0, 7).unwrap().rendition.inverse);
        assert_eq!(text(&t, 1, 1), "B");
        assert_eq!(t.bell_count, 0);
        assert!(t.feed(b"\x1b").is_empty());
        assert!(t.feed(b"[17+").is_empty());
        assert_eq!(t.feed(b"pX\x1b[6n"), b"\x1b[17*q\x1b[1;2R");
        assert_eq!(text(&t, 0, 2), "X ");

        t.show_controls();
        t.feed(b"\x1b[16384+p\x1b");
        t.finish_control_display();
        assert_eq!(text(&t, 0, 12), "X␛[16384+p␛ ");
        assert_eq!(t.feed(b"\x9b0+p"), b"\x1b[0*q");
    }

    #[test]
    fn host_requested_reset_validates_and_echoes_an_optional_number() {
        let mut t = Terminal::default();
        t.feed(b"\x1b[2 P\x1b[2hSECRET");
        assert!(t.feed(b"\x1b[16384+p\x1b[1;2+p").is_empty());
        assert_eq!(text(&t, 0, 6), "SECRET");
        assert!(t.encode_key(Key::Up).is_empty());
        assert_eq!(t.feed(b"\x1b[0+p"), b"\x1b[0*q");
        assert_eq!(t.screen.active_page(), 1);
        assert_eq!(t.screen.cursor(), (0, 0));
        t.feed(b"\x1b[2 P");
        assert_eq!(text(&t, 0, 6), "      ");
        assert_eq!(t.encode_key(Key::Up), b"\x1b[A");
        assert!(t.feed(b"\x1b[+p").is_empty());
        assert_eq!(t.feed(b"\x1b[61\"p\x1b[16383+p"), b"\x1b[16383*q");
    }

    #[test]
    fn bell_events_survive_resets_between_frames() {
        let mut t = Terminal::default();
        t.feed(b"\x07\x1bc\x07\x1b[61\"p");
        assert_eq!(t.bell_count, 2);
        t.feed(b"\x1b[?2l\x07\x1b<\x1b[!p");
        assert_eq!(t.bell_count, 3);
    }

    #[test]
    fn strings_cancel_or_terminate_without_rendering_the_payload() {
        let mut t = Terminal::default();
        t.feed(b"A\x1b]0;ignored\x07B\x1b_not text\x1b\\C\x90a huge DCS");
        t.feed(&[b'x'; 32768]);
        t.feed(b"more\x9cD\x1b[42;\x18E\x98discard\x18F");
        assert_eq!(text(&t, 0, 6), "ABCDEF");
        assert_eq!(t.bell_count, 0);
        assert!(t.feed(b"\x1b[42949672960;2HZ").is_empty());
        assert_eq!(text(&t, 0, 7), "ABCDEFZ");
        assert!(t.feed(b"\x1b[6:4n").is_empty());
    }

    #[test]
    fn delete_is_ignored_in_dcs_payload_and_terminator_but_can_print_in_ground() {
        let mut t = Terminal::default();
        for byte in b"\x1bP1v4\x7f1\x1b\x7f\\" {
            assert!(t.feed(&[*byte]).is_empty());
        }
        assert_eq!(t.feed(b"\x05"), b"A");
        t.feed(b"\x1b(0\x7f\x1b.A\x1bn\x7f");
        assert_eq!(text(&t, 0, 2), "ÿ ");
    }

    #[test]
    fn interrupted_control_strings_resume_at_the_new_command() {
        for introducer in [b"\x1b[".as_slice(), b"\x9b"] {
            let mut t = Terminal::default();
            t.feed(b"A\x1bP$qm");
            let mut reply = Vec::new();
            for &byte in introducer.iter().chain(b"6nB") {
                reply.extend(t.feed(&[byte]));
            }
            assert_eq!(reply, b"\x1b[1;2R");
            assert_eq!(text(&t, 0, 2), "AB");
        }
        let mut t = Terminal::default();
        t.feed(b"\x9dignored\x901v4142\x1b");
        assert_eq!(t.feed(b"\\\x05"), b"AB");
    }

    #[test]
    fn designations_shifts_and_saved_mapping() {
        let mut t = Terminal::default();
        t.feed(b"\x1b)0\x0elqk\x0fB\x1b*A\x1bN#\x1b7\x1b(B\x1b)B\x1b8\x0em\x0f\x1b.A\xe9\x1b.L\xd0\x1b.B\xa1");
        assert_eq!(text(&t, 0, 9), "┌─┐B£└éаĄ");
    }

    #[test]
    fn selective_erasure_geometry_and_mode_queries() {
        let mut t = Terminal::default();
        t.feed(b"\x1b[1\"qP\x1b[0mQ\x1b[2\"qR\x1b[?2K");
        assert_eq!(text(&t, 0, 3), "PQ ");
        t.feed(b"\x1b[132$|");
        assert_eq!(t.screen.cols(), 132);
        assert_eq!(text(&t, 0, 2), "PQ");
        assert_eq!(
            t.feed(b"\x1b[?3$p\x1b[\"v"),
            b"\x1b[?3;1$y\x1b[24;132;1;1;1;\"w"
        );
        t.feed(b"\x1b[?3l");
        assert_eq!(t.screen.cols(), 80);
        assert_eq!(text(&t, 0, 2), "  ");
        t.feed(b"\x1b[?69h\x1b[3;10s\x1b[2;10r\x1b[?6h\x1b[2;3HZ");
        assert_eq!(t.screen.cell(2, 4).unwrap().ch, 'Z');
        assert_eq!(t.feed(b"\x1bP$qs\x1b\\"), b"\x1bP0$r3;10s\x1b\\");
    }

    #[test]
    fn vt100_uses_seven_bit_input_and_vt510_restores_the_full_byte() {
        let mut t = Terminal::default();
        t.feed(b"\x1b[61\"p\x1b(K\xdb");
        assert_eq!(text(&t, 0, 1), "Ä");
        assert_eq!(t.encode_key(Key::Character('Ä')), b"[");
        assert!(t.encode_key(Key::Character('é')).is_empty());
        assert_eq!(t.feed(b"\x9b\xdb6n"), b"\x1b[1;2R");
        t.feed(b"\x1b[64;1\"p\xe9");
        assert_eq!(text(&t, 0, 1), "é");
        assert_eq!(t.encode_key(Key::Character('é')), [0xe9]);
    }

    #[test]
    fn national_character_mode_strips_received_high_bits_and_restricts_transmission() {
        let mut t = Terminal::default();
        t.feed(b"\x1b G\x1b(K\x1bP1vC1\x1b\\");
        assert_eq!(t.feed(b"\x1b[?42$p"), b"\x9b?42;2$y");
        assert_eq!(t.feed(b"\x1b[?42h\xdb\x9b[?42$p"), b"\x1b[?42;1$y");
        assert_eq!(text(&t, 0, 1), "Ä");
        assert_eq!(t.encode_key(Key::Character('Ä')), b"[");
        assert!(t.encode_key(Key::Character('é')).is_empty());
        assert_eq!(t.encode_key(Key::Up), b"\x1b[A");
        assert_eq!(t.feed(b"\x05"), b"A");
        assert_eq!(t.encode_modified_key(Key::Break, false, false, true), b"A");
        assert_eq!(t.feed(b"\x1b[?42l\xe9\x9b?42$p"), b"\x9b?42;2$y");
        assert_eq!(text(&t, 0, 2), "Äé");
        assert_eq!(t.feed(b"\x1b[?42h\x1b[!p\x9b?42$p"), b"\x9b?42;2$y");
    }

    #[test]
    fn national_replacements_use_seven_bit_input_and_preserve_designators() {
        let mut t = Terminal::default();
        t.feed(b"\x1b)K\x0e[\\]");
        assert_eq!(t.encode_key(Key::Character('Ä')), b"[");
        t.feed(b"\x0f[\x1b)Q\x0e[");
        assert_eq!(text(&t, 0, 5), "ÄÖÜ[â");
        assert_eq!(t.encode_key(Key::Character('â')), b"[");
        assert!(t.feed(b"\x1b[1$w").ends_with(b"BQAA\x1b\\"));
        t.feed(b"\x1b(%6[");
        assert_eq!(text(&t, 0, 6), "ÄÖÜ[ââ");
        t.feed(b"\x0f[");
        assert_eq!(text(&t, 0, 7), "ÄÖÜ[ââÃ");
        assert_eq!(t.encode_key(Key::Character('Ã')), b"[");
    }

    #[test]
    fn technical_set_designation_shifts_and_reports() {
        let mut t = Terminal::default();
        t.feed(b"\x1b)>\x0e?B\x0fB\x1b*>\x1bNB");
        assert_eq!(text(&t, 0, 4), "∫∞B∞");
        assert_eq!(t.feed(b"\x1b[1;1;1;1;1;2*y"), b"\x1bP1!~FE29\x1b\\");
        assert!(t.feed(b"\x1b[1$w").ends_with(b"B>>A\x1b\\"));
    }

    #[test]
    fn dec_national_sets_work_in_reports_output_and_keyboard_input() {
        for (code, wire, glyph, checksum) in [
            ("&4", 0xf1, 'Я', "FFD0"),
            ("\"?", 0xc1, 'Α', "FF8A"),
            ("\"4", 0xe0, 'א', "FFAD"),
            ("%0", 0xd0, 'Ğ', "FFB2"),
        ] {
            let mut t = Terminal::default();
            let assignment = format!("\x1bP0!u{code}\x1b\\");
            t.feed(assignment.as_bytes());
            assert_eq!(t.feed(b"\x1b[&u"), assignment.as_bytes());
            t.feed(b"\x1b*<");
            t.feed(&[wire]);
            assert_eq!(t.screen.cell(0, 0).unwrap().ch, glyph);
            assert_eq!(t.encode_key(Key::Character(glyph)), [wire]);
            assert_eq!(
                t.feed(b"\x1b[1;1;1;1;1;1*y"),
                format!("\x1bP1!~{checksum}\x1b\\").as_bytes()
            );
            t.feed(format!("\x1b*{code}").as_bytes());
            let report = t.feed(b"\x1b[1$w");
            assert!(report.ends_with(format!("BB{code}A\x1b\\").as_bytes()));
        }
    }

    #[test]
    fn preferred_supplemental_set_round_trips_and_drives_input_and_output() {
        let mut t = Terminal::default();
        assert_eq!(t.feed(b"\x1b[&u"), b"\x1bP0!u%5\x1b\\");
        t.feed(b"\x1b*<\xd7\x1bP1!u");
        assert_eq!(t.feed(b"L\x1b\\\xcf\x1b[&u"), b"\x1bP1!uL\x1b\\");
        assert_eq!(text(&t, 0, 2), "ŒЯ");
        assert_eq!(t.encode_key(Key::Character('Я')), [0xcf]);
        assert_eq!(t.feed(b"\x901!u<\x9c\x1b G\x9b&u"), b"\x901!uL\x9c");
        assert_eq!(t.feed(b"\x1b[!p\x9b&u"), b"\x900!u%5\x9c");
    }

    #[test]
    fn unsaved_cursor_restores_dec_supplemental_independently_on_each_display() {
        let mut t = Terminal::default();
        t.feed(b"\x1b8\xd7");
        assert_eq!(text(&t, 0, 1), "Œ");
        assert_eq!(t.encode_key(Key::Character('Œ')), [0xd7]);

        t.feed(b"\x1b.A\x1b7\x1b[2$~\x1b[1$}\x1b8\xd7");
        assert_eq!(t.display().cell(24, 0).ch, 'Œ');
        t.feed(b"\x1b[0$}\x1b8\xd7");
        assert_eq!(text(&t, 0, 2), "Œ×");

        t.feed(b"\x1b[!p\x1b8\xd7");
        assert_eq!(t.encode_key(Key::Character('Œ')), [0xd7]);
        assert_eq!(text(&t, 0, 2), "Œ×");
    }

    #[test]
    fn column_commands_edit_only_the_level_four_scrolling_region() {
        for level in [61, 64] {
            let mut t = Terminal::default();
            t.feed(format!("\x1b[{level};1\"pABCDEFG\x1b[?69h\x1b[2;6s").as_bytes());
            for (command, expected, col) in [
                (&b"\x1b[2G\x1b6"[..], "A BCDEG", 2),
                (b"\x1b[6G\x1b9", "ABCDE G", 6),
                (b"\x1b[3G\x1b[2'}", "AB  CDG", 3),
                (b"\x1b[2'~", "ABCD  G", 3),
            ] {
                t.feed(command);
                assert_eq!(text(&t, 0, 7), if level == 64 { expected } else { "ABCDEFG" });
                assert_eq!(t.screen.reported_cursor(), (1, col));
            }
            t.feed(b"\x1b[4G\x1b6");
            assert_eq!(t.screen.reported_cursor(), (1, if level == 64 { 3 } else { 4 }));
            t.feed(b"\x1b[4G\x1b9");
            assert_eq!(t.screen.reported_cursor(), (1, if level == 64 { 5 } else { 4 }));
        }
    }

    #[test]
    fn protected_text_and_selective_erase_follow_the_operating_level() {
        let mut t = Terminal::default();
        for level in [61, 64] {
            t.feed(format!("\x1b[{level};1\"p").as_bytes());
            t.feed(b"\x1b[1\"qA\x1b7\x1b[0\"q\x1b8BCD");
            assert_eq!(t.screen.cell(0, 1).unwrap().rendition.protected, level == 64);
            t.feed(b"\x1b[0\"qE\x1b[?2K");
            assert_eq!(text(&t, 0, 5), if level == 64 { "ABCD " } else { "ABCDE" });
            t.feed(b"\x1b[2;1HF\x1b[?2J");
            assert_eq!(text(&t, 1, 1), if level == 64 { " " } else { "F" });
            t.feed(b"\x1b[2J");
            assert_eq!(text(&t, 0, 5), "     ");
        }
    }

    #[test]
    fn page_movement_coupling_and_position_reports() {
        let mut t = Terminal::default();
        assert_eq!(t.screen.page_count(), 3);
        t.feed(b"A\x1b[5;7H\x1b[2 P");
        assert_eq!(t.feed(b"\x1b[?6n"), b"\x1b[5;7;2R");
        t.feed(b"B\x1b[99 Q");
        assert_eq!(t.feed(b"\x1b[?6n"), b"\x1b[5;8;3R");
        t.feed(b"\x1b[99 R");
        assert_eq!(t.screen.active_page(), 1);
        assert_eq!(text(&t, 0, 1), "A");
        t.feed(b"\x1b[?64l\x1b[U");
        assert_eq!((t.screen.active_page(), t.screen.displayed_page()), (2, 1));
        assert!(!t.screen.cursor_is_visible());
        assert_eq!(
            t.feed(b"\x1b[?6n\x1b[\"v"),
            b"\x1b[1;1;2R\x1b[24;80;1;1;1;\"w"
        );
        t.feed(b"X\x1b[?64h");
        assert!(t.screen.cursor_is_visible());
        assert_eq!(text(&t, 0, 1), "X");
        assert_eq!(t.screen.cell(4, 6).unwrap().ch, 'B');
        t.feed(b"\x1b[2V");
        assert_eq!((t.screen.active_page(), t.screen.cursor()), (1, (0, 0)));
    }

    #[test]
    fn cross_page_rect_preserves_attributes_destination_line_size_and_cursor() {
        let mut t = Terminal::default();
        t.feed(b"\x1b[4mAB\x1b[2 P\x1b#6\x1b[3 P\x1b[7;8H");
        // Page numbers clamp to the last available. Default source page is 1.
        t.feed(b"\x1b[1;1;1;2;0;1;2;2$v\x1b[1;2;1;3;2;4;5;99$v");
        assert_eq!(t.screen.cursor(), (6, 7));
        let copied = t.screen.cell(3, 4).unwrap();
        assert_eq!(copied.ch, 'A');
        assert!(copied.rendition.underline);
        assert_eq!(t.screen.cell(3, 5).unwrap().ch, 'B');
        t.feed(b"\x1b[2 P");
        assert_eq!(t.screen.line_size(0), LineSize::DoubleWidth);
        assert_eq!(text(&t, 0, 3), " AB");
    }

    #[test]
    fn page_memory_capacity_reformat_and_full_clear() {
        let mut t = Terminal::default();
        t.feed(b"\x1b[2 P\x1b[2;1HX\x1b[25t");
        assert_eq!((t.screen.page_count(), t.screen.rows()), (2, 25));
        // Physical line 26, formerly row 2 of page 2, is now row 1 of page 2.
        assert_eq!(t.screen.cell(0, 0).unwrap().ch, 'X');
        t.feed(b"\x1b[26t");
        assert_eq!((t.screen.page_count(), t.screen.rows()), (2, 36));
        t.feed(b"\x1b[37t");
        assert_eq!((t.screen.page_count(), t.screen.rows()), (1, 41));
        let before = t.screen.cursor();
        t.feed(b"\x1b[V\x1b[U\x1b[8 P");
        assert_eq!(t.screen.cursor(), before);
        t.feed(b"\x1b[999t");
        assert_eq!((t.screen.page_count(), t.screen.rows()), (1, 72));
        t.feed(b"\x1b[0t\x1b[2 P");
        assert_eq!(t.screen.cell(1, 0).unwrap().ch, 'X');
        t.feed(b"\x1b[ P\x1b[?3h\x1b[2 P");
        assert_eq!(t.screen.cell(1, 0).unwrap().ch, ' ');
    }

    #[test]
    fn vt100_window_tracks_the_cursor_and_ignores_extent_requests() {
        let mut t = Terminal::default();
        t.feed(b"\x1b[61\"p\x1b[?61;64l\x1b[2 P");
        assert_eq!(t.screen.displayed_page(), 2);
        t.feed(b"\x1b[72t\x1b[72;1H");
        assert!(t.screen.cursor_is_visible());
        assert!(t.feed(b"\x1b[\"v").is_empty());

        t.feed(b"\x1b[64;1\"p\x1b[?61;64l\x1b[2 P");
        assert_eq!(t.screen.active_page(), 2);
        assert_eq!(t.feed(b"\x1b[\"v"), b"\x1b[24;80;1;1;1;\"w");
    }

    #[test]
    fn viewport_is_independent_of_physical_page_memory() {
        let mut t = Terminal::default();
        t.feed(b"\x1b[0$~\x1b[72t\x1b[1;1HA\x1b[27;1HB\x1b[72;1HC\x1b[26*|");
        assert_eq!(
            (
                t.screen.rows(),
                t.screen.display_rows(),
                t.screen.viewport_top()
            ),
            (72, 26, 46)
        );
        assert_eq!(t.screen.display_cursor(), (25, 1));
        assert_eq!(t.screen.display_cells()[25 * 80].ch, 'C');
        assert_eq!(t.feed(b"\x1b[\"v"), b"\x1b[26;80;1;47;1;\"w");
        assert_eq!(t.feed(b"\x1b G\x9b\"v\x1b F"), b"\x9b26;80;1;47;1;\"w");
        t.feed(b"\x1b[?61l\x1b[1;1H");
        assert_eq!(t.screen.viewport_top(), 46);
        assert!(!t.screen.cursor_is_visible());
        t.feed(b"\x1b[999T");
        assert_eq!(t.screen.viewport_top(), 0);
        assert_eq!(t.screen.display_cells()[0].ch, 'A');
        t.feed(b"\x1b[26S");
        assert_eq!(t.screen.display_cells()[0].ch, 'B');
        t.feed(b"\x1b[42*|\x1b[?61h");
        assert_eq!(t.screen.viewport_top(), 0);
        assert_eq!(
            t.feed(b"\x1bP$q*|\x1b\\\x1bP$qt\x1b\\"),
            b"\x1bP0$r42*|\x1b\\\x1bP0$r72t\x1b\\"
        );
        assert_eq!(t.screen.cell(71, 0).unwrap().ch, 'C');
        t.feed(b"\x1b[24t\x1b[53*|");
        assert_eq!((t.screen.page_count(), t.screen.display_rows()), (3, 24));
        t.feed(b"\x1b[3 P");
        assert_eq!(t.screen.cell(23, 0).unwrap().ch, 'C');
    }

    #[test]
    fn column_mode_preserves_page_memory_when_requested() {
        let mut t = Terminal::default();
        t.feed(b"A\x1b[2 P\x1b[1;80H\x1b[1mB\x1b[?69h\x1b[3;12s\x1b[2;10r");
        t.feed(b"\x1b[?95h\x1b[?3h");
        assert_eq!(t.screen.cols(), 132);
        assert_eq!(t.screen.cell(0, 79).unwrap().ch, 'B');
        assert!(t.screen.cell(0, 79).unwrap().rendition.bold);
        assert_eq!(t.screen.cell(0, 80).unwrap().ch, ' ');
        assert_eq!(t.screen.cursor(), (0, 0));
        assert_eq!(t.screen.lr_margins(), (1, 132));
        assert_eq!(t.screen.margins(), (1, t.screen.rows()));
        assert_eq!(t.feed(b"\x1b[?69$p\x1b[?95$p"), b"\x1b[?69;2$y\x1b[?95;1$y");
        t.feed(b"\x1b[1 P\x1b[?3l");
        assert_eq!(text(&t, 0, 1), "A");
        t.feed(b"\x1b[?95l\x1b[132$|");
        assert_eq!(text(&t, 0, 1), "A");
        t.feed(b"\x1b[?3l");
        assert_eq!(text(&t, 0, 1), " ");
        assert_eq!(t.feed(b"\x1b[?95$p"), b"\x1b[?95;2$y");
    }

    #[test]
    fn soft_reset_reenables_double_width_after_margin_mode() {
        let mut t = Terminal::default();
        t.feed(b"\x1b[?69h\x1b[4;12s\x1b#6");
        assert_eq!(t.screen.line_size(0), LineSize::Single);
        assert_eq!(t.feed(b"\x1b[!p\x1b[?69$p"), b"\x1b[?69;2$y");
        assert_eq!(t.screen.lr_margins(), (1, 80));
        t.feed(b"\x1b#6");
        assert_eq!(t.screen.line_size(0), LineSize::DoubleWidth);
    }

    #[test]
    fn c1_forms_conformance_and_resets() {
        let mut t = Terminal::default();
        t.feed(b"abc\x1b[?1h\x1b[?7h\x1b[4h\x1b=\x1b[!p");
        assert!(
            !t.application_cursor
                && !t.application_keypad
                && !t.screen.autowrap
                && !t.screen.insert_mode
        );
        assert_eq!(text(&t, 0, 3), "abc");
        assert_eq!(
            t.feed(b"\x9b5n\x1b G\x9b5n\x90$qz\x9c"),
            b"\x1b[0n\x9b0n\x901$r\x9c"
        );
        assert_eq!(t.feed(b"\x9b64;1\"p\x9b>c"), b"\x1b[>61;10;1c");
        assert_eq!(text(&t, 0, 3), "   ");
        assert_eq!(
            t.feed(b"\x9bc\x9b=0c"),
            b"\x1b[?64;1;6;21;42c\x1bP!|00000000\x1b\\"
        );
        assert_eq!(t.feed(b"\x1b[61\"p\x1b G\x1bZ"), b"\x1b[?1;0c");
        t.feed(b"\x1bc");
        assert!(!t.eight_bit_controls);
        assert_eq!(t.screen.cursor(), (0, 0));
    }
}
