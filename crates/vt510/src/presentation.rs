//! Cursor presentation state carried by DECCIR and DECRSPS.
use crate::{Charsets, Screen, Set, Terminal};

impl Terminal {
    pub(super) fn cursor_report(&self, out: &mut Vec<u8>) {
        let screen = if self.status.selected {
            &self.status.editor
        } else {
            &self.screen
        };
        let (row, col) = screen.cursor();
        let rendition = screen.rendition;
        let visual = 0x40
            | u8::from(rendition.bold)
            | (u8::from(rendition.underline) << 1)
            | (u8::from(rendition.blink) << 2)
            | (u8::from(rendition.inverse) << 3);
        let protection = 0x40 | u8::from(rendition.protected);
        let flags = 0x40
            | u8::from(screen.origin_mode)
            | (u8::from(self.charsets.single == Some(2)) << 1)
            | (u8::from(self.charsets.single == Some(3)) << 2)
            | (u8::from(screen.wrap_pending()) << 3);
        let mut sizes = 0x40;
        let mut designations = String::new();
        for (index, set) in self.charsets.g.into_iter().enumerate() {
            let code = match set {
                Set::Ascii => b'B',
                Set::British | Set::Latin1 => b'A',
                Set::Graphics => b'0',
                Set::DecTechnical => b'>',
                Set::DecSupplemental => {
                    designations.push('%');
                    b'5'
                }
                Set::DecNational(code, ..) | Set::Nrc(code, _) => {
                    designations.push_str(code);
                    continue;
                }
                Set::Preferred(_) => b'<',
                Set::Supplemental(code, _) => code,
            };
            if set.has_96_positions() {
                sizes |= 1 << index;
            }
            designations.push(char::from(code));
        }
        let (row, col, page) = (row + 1, col + 1, screen.active_page());
        let [visual, protection, flags, sizes] = [visual, protection, flags, sizes].map(char::from);
        let (gl, gr) = (self.charsets.gl, self.charsets.gr);
        self.string_reply(
            &format!("1$u{row};{col};{page};{visual};{protection};{flags};{gl};{gr};{sizes};{designations}"),
            out,
        );
    }

    pub(super) fn restore_cursor_report(&mut self, data: &[u8]) {
        let screen = if self.status.selected {
            &mut self.status.editor
        } else {
            &mut self.screen
        };
        restore(screen, &mut self.charsets, data);
    }
}

// DECRSPS stops at the first invalid field, retaining the already restored state.
fn restore(screen: &mut Screen, sets: &mut Charsets, data: &[u8]) -> Option<()> {
    let mut fields = data.splitn(10, |&byte| byte == b';');
    let row = decimal(fields.next()?, 1..=screen.rows())? - 1;
    let col = fields
        .next()
        .and_then(|field| decimal(field, 1..=screen.cols()))
        .map(|column| column - 1);
    let page = col.and_then(|_| decimal(fields.next()?, 1..=screen.page_count()));
    screen.restore_report_position(row, col, page);
    page?;

    let visual = bits(fields.next()?, 0x0f)?;
    screen.rendition.bold = visual & 1 != 0;
    screen.rendition.underline = visual & 2 != 0;
    screen.rendition.blink = visual & 4 != 0;
    screen.rendition.inverse = visual & 8 != 0;
    screen.rendition.protected = bits(fields.next()?, 1)? != 0;

    let flags = bits(fields.next()?, 0x0f)?;
    sets.single = match flags & 6 {
        0 => None,
        2 => Some(2),
        4 => Some(3),
        _ => return None,
    };
    screen.origin_mode = flags & 1 != 0;
    screen.restore_wrap_pending(flags & 8 != 0);
    sets.gl = decimal(fields.next()?, 0..=3)?;
    sets.gr = decimal(fields.next()?, 0..=3)?;

    let sizes = bits(fields.next()?, 0x0e)?; // Only G1 through G3 accept 96-character sets.
    let mut designations = fields.next()?;
    for (index, set) in sets.g.iter_mut().enumerate() {
        let end = designations.iter().position(|byte| (0x30..=0x7e).contains(byte))? + 1;
        let (code, rest) = designations.split_at(end);
        *set = Set::designate(sizes & (1 << index) != 0, code)?;
        designations = rest;
    }
    Some(())
}

fn decimal(field: &[u8], valid: std::ops::RangeInclusive<usize>) -> Option<usize> {
    if !field.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let value = std::str::from_utf8(field).ok()?.parse().ok()?;
    valid.contains(&value).then_some(value)
}

fn bits(field: &[u8], allowed: u8) -> Option<u8> {
    let &[byte] = field else {
        return None;
    };
    (byte & !allowed == 0x40).then_some(byte & allowed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fragmented_eight_bit_restore_carries_dec_supplemental() {
        let restore = b"\x901$t1;5;1;C;A;@;0;2;@;BB%5%5\x9c";
        for split in 0..=restore.len() {
            let mut terminal = Terminal::default();
            terminal.feed(b"\x1b G");
            terminal.feed(&restore[..split]);
            terminal.feed(&restore[split..]);
            assert_eq!(terminal.feed(b"\x9b1$w"), b"\x901$u1;5;1;C;A;@;0;2;@;BB%5%5\x9c");
            terminal.feed(b"\xd7");
            let cell = terminal.screen.cell(0, 4).unwrap();
            assert_eq!(cell.ch, 'Œ');
            assert!(cell.rendition.bold && cell.rendition.underline && cell.rendition.protected);
        }
    }

    #[test]
    fn invalid_field_keeps_prior_fields_and_cancel_discards_all() {
        let mut terminal = Terminal::default();
        terminal.feed(b"\x1b7\x1bP1$t6;8;2;!;A;@;0;2;@;BB%5%5\x1b\\");
        let partial = b"\x1bP1$u6;8;2;@;@;@;0;2;L;BBAA\x1b\\";
        assert_eq!(terminal.feed(b"\x1b[1$w"), partial);
        terminal.feed(b"\x1bP1$t10;20;1;O;A;@;0;2;@;BB%5%5\x18\x1b\\");
        assert_eq!(terminal.feed(b"\x1b[1$w"), partial);
        terminal.feed(b"\x1bP1$t10;20;1;O;A;@;0;2;@;");
        terminal.feed(&[b'B'; 128]);
        assert_eq!(terminal.feed(b"\x1b\\\x1b[1$w"), partial);
        terminal.feed(b"\x1b8");
        assert_eq!(terminal.screen.cursor(), (0, 0));
        assert_eq!(terminal.screen.active_page(), 2);
    }

    #[test]
    fn report_and_restore_follow_the_selected_status_display() {
        let mut terminal = Terminal::default();
        terminal.feed(b"\x1b[2 P\x1b[4;7H\x1b[2$~\x1b[1$}\x1bP1$t1;15;1;@;@;@;0;2;L;BBAA\x1b\\");
        assert_eq!(terminal.feed(b"\x1b[1$w"), b"\x1bP1$u1;15;1;@;@;@;0;2;L;BBAA\x1b\\");
        assert_eq!(terminal.feed(b"\x1b[0$}\x1b[1$w"), b"\x1bP1$u4;7;2;@;@;@;0;2;L;BBAA\x1b\\");
        terminal.feed(b"\x1b[61;1\"p\x1b[4;7H\x1bP1$t10;20;1;O;A;@;0;2;@;BB%5%5\x1b\\");
        assert!(terminal.feed(b"\x1b[1$w").is_empty());
        assert_eq!(terminal.screen.cursor(), (3, 6));
    }
}
