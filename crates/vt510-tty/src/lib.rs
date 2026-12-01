//! A VT510 view for an interactive host terminal. The host viewport crops the
//! guest page. Double-width lines occupy two host columns per logical cell;
//! double-height halves use the host's normal glyph at double spacing.
use crossterm::{
    cursor::{Hide, MoveTo, SetCursorStyle, Show},
    event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers},
    execute, queue,
    style::{
        Attribute, Color, Print, ResetColor, SetAttribute, SetBackgroundColor, SetForegroundColor,
    },
    terminal::{self, Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen},
};
#[cfg(unix)]
use crossterm::event::{KeyboardEnhancementFlags, PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags};
use dcpu32_vt510::{CursorStyle, Display, Key, LineSize, Terminal};
use std::{
    io::{self, IsTerminal, Stdout, Write},
    marker::PhantomData,
    rc::Rc,
    time::{Duration, Instant},
};

const AMBER: Color = Color::Rgb {
    r: 255,
    g: 183,
    b: 70,
};
const DARK: Color = Color::Rgb { r: 22, g: 15, b: 7 };

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Ink {
    bold: bool,
    underline: bool,
    inverse: bool,
}

impl Ink {
    fn apply(self, out: &mut impl Write) -> io::Result<()> {
        queue!(
            out,
            SetAttribute(Attribute::Reset),
            SetForegroundColor(AMBER),
            SetBackgroundColor(DARK)
        )?;
        if self.inverse {
            queue!(out, SetAttribute(Attribute::Reverse))?;
        }
        if self.bold {
            queue!(out, SetAttribute(Attribute::Bold))?;
        }
        if self.underline {
            queue!(out, SetAttribute(Attribute::Underlined))?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Pixel {
    ch: char,
    ink: Ink,
}

/// Limit output to spacing characters used by the VT510 repertoires. Neither
/// terminal controls nor Unicode direction/format controls reach the host.
fn printable(ch: char) -> char {
    match ch {
        '\u{ad}' => '-',
        '\u{e000}' => '┌',
        '\u{e001}' => '└',
        '\u{e002}' => '╲',
        '\u{e003}' => '╱',
        '\u{e004}' | '\u{e005}' => '─',
        '\u{e006}' => '>',
        ' '..='~'
        | '\u{a0}'..='\u{2ff}'
        | '\u{370}'..='\u{482}'
        | '\u{48a}'..='\u{52f}'
        | '\u{5d0}'..='\u{5ea}'
        | '\u{2010}'..='\u{2027}'
        | '\u{2030}'..='\u{205e}'
        | '\u{20a0}'..='\u{20bf}'
        | '\u{2190}'..='\u{22ff}'
        | '⌠' | '⌡'
        | '\u{23a1}'..='\u{23ad}'
        | '⎷'
        | '\u{23ba}'..='\u{23bd}'
        | '\u{2400}'..='\u{2426}'
        | '\u{2500}'..='\u{25ff}'
        | '№' | '⸮' | '\u{fffd}' => ch,
        _ => ' ',
    }
}

fn pixel(screen: &Display<'_>, row: usize, x: usize, doubled: bool, blink_on: bool) -> Pixel {
    let col = if doubled { x / 2 } else { x };
    let cell = screen.cell(row, col);
    let attr = cell.rendition;
    let padding = doubled && x % 2 == 1;
    let hidden = attr.invisible || (attr.blink && !blink_on);
    Pixel {
        ch: if padding || hidden {
            ' '
        } else {
            printable(cell.ch)
        },
        ink: Ink {
            bold: attr.bold,
            underline: attr.underline && !hidden,
            inverse: attr.inverse ^ screen.reverse_video(),
        },
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Cursor {
    x: u16,
    y: u16,
    style: CursorStyle,
    blink: bool,
}

impl Cursor {
    fn draw(self, out: &mut impl Write) -> io::Result<()> {
        use SetCursorStyle::*;
        let style = match (self.style, self.blink) {
            (CursorStyle::Block, true) => BlinkingBlock,
            (CursorStyle::Block, false) => SteadyBlock,
            (CursorStyle::Underline, true) => BlinkingUnderScore,
            (CursorStyle::Underline, false) => SteadyUnderScore,
            (CursorStyle::Bar, true) => BlinkingBar,
            (CursorStyle::Bar, false) => SteadyBar,
        };
        queue!(out, MoveTo(self.x, self.y), style, Show)
    }
}

#[derive(Default)]
struct View {
    dimensions: Option<(usize, usize)>,
    pixels: Vec<Option<Pixel>>,
    run: String,
    bell_count: u64,
    cursor: Option<Cursor>,
    ink: Option<Ink>,
}

impl View {
    fn render(
        &mut self,
        terminal: &Terminal,
        host: (u16, u16),
        blink_on: bool,
        out: &mut impl Write,
    ) -> io::Result<()> {
        let screen = terminal.display();
        let width = screen.cols().min(usize::from(host.0));
        let height = screen.display_rows().min(usize::from(host.1));
        let resized = self.dimensions != Some((width, height));
        if resized {
            self.dimensions = Some((width, height));
            self.pixels.clear();
            self.pixels.resize(width * height, None);
            self.ink = None;
            queue!(
                out,
                SetAttribute(Attribute::Reset),
                SetBackgroundColor(DARK),
                Clear(ClearType::All)
            )?;
        }
        let mut moved = false;
        for y in 0..height {
            let doubled = screen.display_line_size(y) != LineSize::Single;
            let mut next_x = None;
            self.run.clear();
            for x in 0..width {
                let new = pixel(&screen, y, x, doubled, blink_on);
                let old = &mut self.pixels[y * width + x];
                if *old == Some(new) {
                    continue;
                }
                if !moved {
                    queue!(out, Hide)?;
                    moved = true;
                }
                if (next_x != Some(x) || self.ink != Some(new.ink)) && !self.run.is_empty() {
                    queue!(out, Print(&self.run))?;
                    self.run.clear();
                }
                if next_x != Some(x) {
                    queue!(out, MoveTo(x as u16, y as u16))?;
                }
                if self.ink != Some(new.ink) {
                    new.ink.apply(out)?;
                    self.ink = Some(new.ink);
                }
                self.run.push(new.ch);
                *old = Some(new);
                next_x = Some(x + 1);
            }
            if !self.run.is_empty() {
                queue!(out, Print(&self.run))?;
            }
        }
        let (y, col) = screen.display_cursor();
        let x = if screen.display_line_size(y) == LineSize::Single {
            col
        } else {
            2 * col
        };
        let cursor = (screen.cursor_is_visible() && x < width && y < height).then_some(Cursor {
            x: x as u16,
            y: y as u16,
            style: screen.cursor_style(),
            blink: screen.cursor_blink(),
        });
        let cursor_changed = cursor != self.cursor;
        if resized || moved || cursor_changed {
            if let Some(c) = cursor {
                c.draw(out)?;
            } else {
                queue!(out, Hide)?;
            }
            self.cursor = cursor;
        }
        let bell = terminal.bell_count != self.bell_count;
        if bell {
            out.write_all(b"\x07")?;
        }
        if resized || moved || cursor_changed || bell {
            out.flush()?;
            self.bell_count = terminal.bell_count;
        }
        Ok(())
    }
}

fn keyboard(term: &Terminal, event: KeyEvent) -> (bool, Vec<u8>) {
    if event.kind == KeyEventKind::Release {
        return (true, vec![]);
    }
    let m = event.modifiers;
    let shift = m.contains(KeyModifiers::SHIFT) || event.code == KeyCode::BackTab;
    let control = m.contains(KeyModifiers::CONTROL);
    let alt = m.contains(KeyModifiers::ALT);
    let keypad = event.state.contains(KeyEventState::KEYPAD);
    // On Unix crossterm decodes the legacy byte 0x1d as Ctrl+5.
    if control && !alt && !keypad && matches!(event.code, KeyCode::Char(']' | '5')) {
        return (false, vec![]);
    }
    let key = match event.code {
        KeyCode::NumLock => Key::Pf(1),
        KeyCode::Char('/') if keypad => Key::Pf(2),
        KeyCode::Char('*') if keypad => Key::Pf(3),
        KeyCode::Char('-') if keypad => Key::Pf(4),
        KeyCode::Insert if keypad => Key::Keypad('0'),
        KeyCode::End if keypad => Key::Keypad('1'),
        KeyCode::Down if keypad => Key::Keypad('2'),
        KeyCode::PageDown if keypad => Key::Keypad('3'),
        KeyCode::Left if keypad => Key::Keypad('4'),
        KeyCode::KeypadBegin => Key::Keypad('5'),
        KeyCode::Right if keypad => Key::Keypad('6'),
        KeyCode::Home if keypad => Key::Keypad('7'),
        KeyCode::Up if keypad => Key::Keypad('8'),
        KeyCode::PageUp if keypad => Key::Keypad('9'),
        KeyCode::Delete if keypad => Key::Keypad('.'),
        KeyCode::Char(c) if keypad && matches!(c, '0'..='9' | '+' | ',' | '.') => {
            Key::Keypad(c)
        }
        KeyCode::Char(c) => Key::Character(c),
        KeyCode::Up => Key::Up,
        KeyCode::Down => Key::Down,
        KeyCode::Left => Key::Left,
        KeyCode::Right => Key::Right,
        KeyCode::Enter if keypad => Key::Keypad('\r'),
        KeyCode::Enter => Key::Return,
        KeyCode::Pause => Key::Break,
        KeyCode::Backspace => Key::Backspace,
        KeyCode::Tab | KeyCode::BackTab => Key::Tab,
        KeyCode::Esc => Key::Escape,
        KeyCode::Delete => Key::Delete,
        KeyCode::Insert => Key::Insert,
        KeyCode::Home => Key::Home,
        KeyCode::End => Key::End,
        KeyCode::PageUp => Key::PageUp,
        KeyCode::PageDown => Key::PageDown,
        KeyCode::F(n) => Key::Function(n),
        _ => return (true, vec![]),
    };
    (
        true,
        term.encode_modified_key(key, shift, alt, control),
    )
}

fn handle_key(term: &Terminal, event: KeyEvent, halted: bool) -> (bool, Vec<u8>) {
    if halted && event.code == KeyCode::Enter && event.kind != KeyEventKind::Release {
        return (false, vec![]);
    }
    keyboard(term, event)
}

/// Owns the alternate screen and raw-input lifetime on the opening thread.
pub struct Tty {
    out: Stdout,
    size: (u16, u16),
    raw_owned: bool,
    #[cfg(unix)]
    keyboard_pushed: bool,
    epoch: Instant,
    view: View,
    _thread: PhantomData<Rc<()>>,
}

impl Tty {
    pub fn open() -> Result<Self, String> {
        let out = io::stdout();
        if !io::stdin().is_terminal() || !out.is_terminal() {
            return Err("VT510 requires a terminal on standard input and output".into());
        }
        let size = terminal::size().map_err(|e| e.to_string())?;
        let raw_owned = !terminal::is_raw_mode_enabled().map_err(|e| e.to_string())?;
        if raw_owned {
            terminal::enable_raw_mode().map_err(|e| e.to_string())?;
        }
        let mut tty = Self {
            out,
            size,
            raw_owned,
            #[cfg(unix)]
            keyboard_pushed: false,
            epoch: Instant::now(),
            view: View::default(),
            _thread: PhantomData,
        };
        execute!(tty.out, EnterAlternateScreen, Hide).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            execute!(tty.out, PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES))
                .map_err(|e| e.to_string())?;
            tty.keyboard_pushed = true;
        }
        Ok(tty)
    }

    /// Returns (still open, guest input). A bounded poll leaves time for the CPU.
    pub fn poll(&mut self, term: &Terminal) -> Result<(bool, Vec<u8>), String> {
        self.poll_keys(term, false)
    }

    /// Keep processing host events after HALT, with Enter as a local exit key.
    pub fn poll_final(&mut self, term: &Terminal) -> Result<bool, String> {
        self.poll_keys(term, true).map(|(open, _)| open)
    }

    fn poll_keys(&mut self, term: &Terminal, halted: bool) -> Result<(bool, Vec<u8>), String> {
        let mut bytes = Vec::new();
        for _ in 0..64 {
            if !event::poll(Duration::ZERO).map_err(|e| e.to_string())? {
                break;
            }
            match event::read().map_err(|e| e.to_string())? {
                Event::Key(key) => {
                    let (open, data) = handle_key(term, key, halted);
                    if !open {
                        return Ok((false, bytes));
                    }
                    bytes.extend(data);
                }
                Event::Resize(w, h) => {
                    self.size = (w, h);
                    self.view.dimensions = None;
                }
                _ => {}
            }
        }
        Ok((true, bytes))
    }

    pub fn draw(&mut self, term: &Terminal) -> Result<(), String> {
        let blink_on = (self.epoch.elapsed().as_millis() / 500) % 2 == 0;
        self.view
            .render(term, self.size, blink_on, &mut self.out.lock())
            .map_err(|e| e.to_string())
    }
}

impl Drop for Tty {
    fn drop(&mut self) {
        #[cfg(unix)]
        if self.keyboard_pushed {
            let _ = execute!(self.out, PopKeyboardEnhancementFlags);
        }
        let _ = execute!(
            self.out,
            SetAttribute(Attribute::Reset),
            ResetColor,
            SetCursorStyle::DefaultUserShape,
            Show,
            LeaveAlternateScreen
        );
        if self.raw_owned {
            let _ = terminal::disable_raw_mode();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn halt_exit_uses_the_host_enter_event_even_when_keyboard_is_locked() {
        let mut term = Terminal::default();
        term.feed(b"\x1b[2h");
        let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
        assert_eq!(handle_key(&term, enter, false), (true, vec![]));
        assert_eq!(handle_key(&term, enter, true), (false, vec![]));
        let release = KeyEvent::new_with_kind(KeyCode::Enter, KeyModifiers::NONE, KeyEventKind::Release);
        assert!(handle_key(&term, release, true).0);
        term.feed(b"\x1b[2l");
        let ctrl_m = KeyEvent::new(KeyCode::Char('m'), KeyModifiers::CONTROL);
        assert_eq!(handle_key(&term, ctrl_m, true), (true, vec![13]));
    }

    #[test]
    fn physical_keypad_keeps_its_position_in_application_mode() {
        let mut t = Terminal::default();
        t.feed(b"\x1b=");
        for (code, expected) in [
            (KeyCode::Char('/'), &b"\x1bOQ"[..]),
            (KeyCode::Char('*'), b"\x1bOR"),
            (KeyCode::Char('-'), b"\x1bOS"),
            (KeyCode::Left, b"\x1bOt"),
            (KeyCode::KeypadBegin, b"\x1bOu"),
            (KeyCode::Delete, b"\x1bOn"),
        ] {
            let mut event = KeyEvent::new(code, KeyModifiers::NONE);
            event.state = KeyEventState::KEYPAD;
            assert_eq!(keyboard(&t, event), (true, expected.to_vec()));
        }
        let plain = |code| KeyEvent::new(code, KeyModifiers::NONE);
        assert_eq!(keyboard(&t, plain(KeyCode::NumLock)).1, b"\x1bOP");
        assert_eq!(keyboard(&t, plain(KeyCode::Char('/'))).1, b"/");
        assert_eq!(keyboard(&t, plain(KeyCode::Left)).1, b"\x1b[D");
    }

    #[test]
    fn backtab_uses_the_guest_control_encoding() {
        let mut term = Terminal::default();
        let event = KeyEvent::new(KeyCode::BackTab, KeyModifiers::NONE);
        assert_eq!(keyboard(&term, event).1, b"\x1b[Z");
        term.feed(b"\x1b G");
        assert_eq!(keyboard(&term, event).1, b"\x9bZ");
        assert_eq!(keyboard(&term, KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)).1, b"\t");
        term.feed(b"\x1b[2h");
        assert!(keyboard(&term, event).1.is_empty());
    }

    #[test]
    fn status_line_is_drawn_below_the_page_and_can_hold_the_cursor() {
        let mut terminal = Terminal::default();
        terminal.feed(b"\x1b[2$~\x1b[1$}STATUS");
        let mut view = View::default();
        let mut output = Vec::new();
        view.render(&terminal, (80, 26), true, &mut output).unwrap();
        assert!(output.windows(6).any(|window| window == b"STATUS"));
        assert_eq!(view.cursor.map(|cursor| (cursor.x, cursor.y)), Some((6, 24)));
        terminal.feed(b"\x1b[0$}");
        view.render(&terminal, (80, 26), true, &mut output).unwrap();
        assert_eq!(view.cursor.map(|cursor| (cursor.x, cursor.y)), Some((0, 0)));
    }

    #[test]
    fn keyboard_routes_ctrl_c_and_application_cursor_and_exits_on_ctrl_bracket() {
        let mut term = Terminal::default();
        term.feed(b"\x1b[?1h");
        let key = KeyEvent::new(KeyCode::Up, KeyModifiers::NONE);
        assert_eq!(keyboard(&term, key), (true, b"\x1bOA".to_vec()));
        assert_eq!(
            keyboard(
                &term,
                KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)
            ),
            (true, vec![3])
        );
        assert_eq!(
            keyboard(
                &term,
                KeyEvent::new_with_kind(
                    KeyCode::Char('x'),
                    KeyModifiers::NONE,
                    KeyEventKind::Release
                )
            ),
            (true, vec![])
        );
        term.feed(b"\x1b[2h"); // The local exit key also works with guest keyboard lock.
        for ch in [']', '5'] {
            assert_eq!(
                keyboard(
                    &term,
                    KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL)
                ),
                (false, vec![])
            );
        }
    }

    #[test]
    fn technical_bracket_and_integral_parts_reach_host_output() {
        let mut term = Terminal::default();
        term.feed(b"\x1b)>\x0e!$'(B");
        let mut out = Vec::new();
        View::default().render(&term, (5, 1), true, &mut out).unwrap();
        assert!(String::from_utf8(out).unwrap().contains("⎷⌠⎡⎣∞"));
    }

    #[test]
    fn cyrillic_numero_and_substitute_reach_host_output() {
        let mut term = Terminal::default();
        term.feed(b"\x1b.L\xf0\x1b[12;\x1a!");
        let mut out = Vec::new();
        View::default().render(&term, (3, 1), true, &mut out).unwrap();
        assert!(String::from_utf8(out).unwrap().contains("№⸮!"));
    }

    #[test]
    fn bell_without_screen_changes_is_delivered_once_per_frame() {
        let mut term = Terminal::default();
        let mut view = View::default();
        view.render(&term, (12, 1), true, &mut Vec::new()).unwrap();
        for (input, expected) in [
            (&b"\x07\x07"[..], &b"\x07"[..]),
            (b"", b""),
            (b"\x1bc", b""),
            (b"\x07\x1bc", b"\x07"),
        ] {
            term.feed(input);
            let mut out = Vec::new();
            view.render(&term, (12, 1), true, &mut out).unwrap();
            assert_eq!(out, expected);
        }
    }

    #[test]
    fn contiguous_changes_with_the_same_ink_share_a_write() {
        #[derive(Default)]
        struct Writes(Vec<Vec<u8>>);
        impl Write for Writes {
            fn write(&mut self, data: &[u8]) -> io::Result<usize> {
                self.0.push(data.to_vec());
                Ok(data.len())
            }
            fn flush(&mut self) -> io::Result<()> { Ok(()) }
        }

        let mut term = Terminal::default();
        let mut view = View::default();
        view.render(&term, (12, 1), true, &mut Vec::new()).unwrap();
        term.feed(b"abc\x1b[1mDEF\x1b[9Gxy");
        let mut out = Writes::default();
        view.render(&term, (12, 1), true, &mut out).unwrap();
        for run in [&b"abc"[..], b"DEF", b"xy"] {
            assert!(out.0.iter().any(|write| write == run));
        }
    }

    #[test]
    fn unchanged_frame_emits_nothing_and_change_is_local() {
        let mut term = Terminal::default();
        let mut view = View::default();
        let mut bytes = Vec::new();
        term.feed(b"abc");
        view.render(&term, (12, 3), true, &mut bytes)
            .unwrap();
        assert!(String::from_utf8(bytes.clone()).unwrap().contains("abc"));
        bytes.clear();
        view.render(&term, (12, 3), false, &mut bytes)
            .unwrap();
        assert!(bytes.is_empty());
        term.feed(b"\rX");
        view.render(&term, (12, 3), true, &mut bytes)
            .unwrap();
        let changes = String::from_utf8(bytes).unwrap();
        assert!(changes.contains('X'));
        assert!(!changes.contains("bc") && !changes.contains("\x1b[2J"));
    }

    #[test]
    fn cropping_double_lines_attributes_and_guest_controls() {
        let mut term = Terminal::default();
        term.feed(b"\x1b#6\x1b[1;4;5;7mAB");
        let mut view = View::default();
        view.render(&term, (3, 1), true, &mut Vec::new())
            .unwrap();
        let pixels: Vec<_> = view.pixels.iter().map(|p| p.unwrap()).collect();
        assert_eq!(pixels.iter().map(|p| p.ch).collect::<String>(), "A B");
        assert!(pixels
            .iter()
            .all(|p| p.ink.bold && p.ink.underline && p.ink.inverse));
        assert!(view.cursor.is_none()); // Logical column 3 is outside 3 physical columns.
        view.render(&term, (3, 1), false, &mut Vec::new())
            .unwrap();
        assert!(view
            .pixels
            .iter()
            .all(|p| p.unwrap().ch == ' ' && !p.unwrap().ink.underline));
        for bad in ['\x1b', '\x07', '\n', '\u{009b}', '\u{202e}', '\u{200f}'] {
            assert_eq!(printable(bad), ' ');
        }
        assert_eq!(printable('┼'), '┼');
        assert_eq!(printable('\u{e002}'), '╲');
    }

    #[test]
    fn reverse_video_uses_a_host_attribute_independent_of_color_policy() {
        let mut term = Terminal::default();
        term.feed(b"\x1b[?5hX\x1b[7mY");
        let mut view = View::default();
        let mut out = Vec::new();
        view.render(&term, (2, 1), true, &mut out).unwrap();
        let out = String::from_utf8(out).unwrap();
        assert!(out.contains("\x1b[7mX"));
        assert!(view.pixels[0].unwrap().ink.inverse);
        assert!(!view.pixels[1].unwrap().ink.inverse);
    }

    #[test]
    fn physical_resize_reveals_unmodified_guest_cells() {
        let mut term = Terminal::default();
        term.feed(b"text outside");
        let mut view = View::default();
        view.render(&term, (4, 1), true, &mut Vec::new())
            .unwrap();
        view.render(&term, (12, 1), true, &mut Vec::new())
            .unwrap();
        assert_eq!(
            view.pixels
                .iter()
                .map(|p| p.unwrap().ch)
                .collect::<String>(),
            "text outside"
        );
        assert_eq!((term.screen().cols(), term.screen().rows()), (80, 24));
    }
}
