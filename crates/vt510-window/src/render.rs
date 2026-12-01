//! Rasterize page memory into a complete RGB24 frame for the SDL window surface.
use dcpu32_vt510::{Cell, CursorStyle, Display, LineSize};
// Packed public-domain Misc Fixed font. See assets/FONT.md.
const FONT: &[u8] = include_bytes!("../assets/fixed8x13.bin");
const GLASS: [u8; 3] = [20, 14, 9];
const HALO: [u8; 3] = [55, 34, 13];
const AMBER: [u8; 3] = [231, 161, 61];
const BRIGHT: [u8; 3] = [255, 202, 107];

struct Span {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    bright: bool,
}

#[derive(Default)]
pub(crate) struct Snapshot {
    cells: Vec<Cell>,
    sizes: Vec<LineSize>,
    cols: usize,
    cursor: Option<(usize, usize, CursorStyle)>,
    reverse: bool,
    blink_phase: bool,
}

impl Snapshot {
    pub fn changed(&mut self, screen: &Display<'_>, light: bool) -> bool {
        let (row, col) = screen.display_cursor();
        let cursor = (screen.cursor_is_visible() && (light || !screen.cursor_blink())).then_some((
            row,
            col,
            screen.cursor_style(),
        ));
        let blink_phase = light
            && screen
                .cells()
                .any(|c| c.rendition.blink && !c.rendition.invisible);
        if self.cols == screen.cols()
            && self.reverse == screen.reverse_video()
            && self.cursor == cursor
            && self.blink_phase == blink_phase
            && screen.cells().eq(self.cells.iter().copied())
            && self.sizes.len() == screen.display_rows()
            && self
                .sizes
                .iter()
                .enumerate()
                .all(|(i, s)| *s == screen.display_line_size(i))
        {
            return false;
        }
        self.cells.clear();
        self.cells.extend(screen.cells());
        self.sizes.clear();
        self.sizes
            .extend((0..screen.display_rows()).map(|r| screen.display_line_size(r)));
        self.cursor = cursor;
        self.blink_phase = blink_phase;
        self.reverse = screen.reverse_video();
        self.cols = screen.cols();
        true
    }
}

/// Sixteen logical scanlines, with the low bit at the left. DEC ruled lines
/// extend to the cell edges and use the same junction coordinates throughout.
// A large sigma spans three columns and five rows. Join the strokes at
// cell boundaries so the pieces stay connected at every integer scale.
fn sigma_piece(piece: char) -> [u8; 16] {
    let mut rows = [0; 16];
    match piece {
        '\u{e000}' => {
            rows[7] = 0xff;
            for (x, row) in rows[8..].iter_mut().enumerate() {
                *row = 1 << x;
            }
        }
        '\u{e001}' => {
            rows = sigma_piece('\u{e000}');
            rows.reverse();
        }
        '\u{e002}' | '\u{e003}' => {
            for (y, row) in rows.iter_mut().enumerate() {
                let x = y / 2;
                *row = 1 << if piece == '\u{e002}' { x } else { 7 - x };
            }
        }
        '\u{e004}' => rows[7] = 0xff,
        '\u{e005}' => rows[8] = 0xff,
        '\u{e006}' => {
            for (y, row) in rows.iter_mut().enumerate() {
                *row = 1 << y.min(15 - y);
            }
        }
        _ => unreachable!("only DEC sigma pieces are rasterized here"),
    }
    rows
}

fn glyph(ch: char) -> [u8; 16] {
    let links = match ch {
        '─' => Some((true, true, false, false)),
        '│' => Some((false, false, true, true)),
        '┌' => Some((false, true, false, true)),
        '┐' => Some((true, false, false, true)),
        '└' => Some((false, true, true, false)),
        '┘' => Some((true, false, true, false)),
        '├' => Some((false, true, true, true)),
        '┤' => Some((true, false, true, true)),
        '┬' => Some((true, true, false, true)),
        '┴' => Some((true, true, true, false)),
        '┼' => Some((true, true, true, true)),
        _ => None,
    };
    let mut out = [0; 16];
    if let Some((left, right, up, down)) = links {
        if up {
            out[..=7].fill(0x08);
        }
        if down {
            out[7..].fill(0x08);
        }
        if left {
            out[7] |= 0x0f;
        }
        if right {
            out[7] |= 0xf8;
        }
        return out;
    }
    match ch {
        '\u{e000}'..='\u{e006}' => return sigma_piece(ch),
        '⸮' => return glyph('?').map(u8::reverse_bits),
        '\u{200e}' | '\u{200f}' => return out,
        '⎺' | '⎻' | '⎼' | '⎽' => {
            let y = match ch {
                '⎺' => 1,
                '⎻' => 4,
                '⎼' => 10,
                _ => 13,
            };
            out[y] = 255;
            return out;
        }
        '◆' => {
            out[3..13].copy_from_slice(&[8, 28, 62, 127, 255, 255, 127, 62, 28, 8]);
            return out;
        }
        _ => (),
    }
    let (glyphs, _) = FONT.as_chunks::<15>();
    let index = u16::try_from(ch as u32)
        .ok()
        .and_then(|u| {
            glyphs
                .binary_search_by_key(&u, |r| u16::from_be_bytes([r[0], r[1]]))
                .ok()
        })
        .unwrap_or(0);
    for (row, bits) in out[1..14].iter_mut().zip(&glyphs[index][2..]) {
        *row = bits.reverse_bits();
    }
    out
}

fn paint_cell(cell: Cell, size: LineSize, cursor: Option<CursorStyle>, light: bool) -> [u8; 16] {
    let mut lines = glyph(cell.ch);
    let attr = cell.rendition;
    if attr.bold {
        for line in &mut lines {
            *line |= *line << 1;
        }
    }
    if attr.underline {
        lines[14] = 255;
    }
    if attr.invisible || (attr.blink && !light) {
        lines.fill(0);
    }
    let mut visible = [0; 16];
    for (i, bits) in visible.iter_mut().enumerate() {
        let src = match size {
            LineSize::DoubleHeightTop => i / 2,
            LineSize::DoubleHeightBottom => 8 + i / 2,
            _ => i,
        };
        *bits = lines[src];
        if attr.inverse {
            *bits = !*bits;
        }
        *bits ^= match cursor {
            Some(CursorStyle::Block) => 255,
            Some(CursorStyle::Underline) if i >= 14 => 255,
            Some(CursorStyle::Bar) => 1,
            _ => 0,
        };
    }
    visible
}

fn add_spans(rects: &mut Vec<Span>, bright: bool, lines: [u8; 16], x: u32, y: u32, w: u32, h: u32) {
    let mut row = 0;
    while row < 16 {
        let bits = lines[row];
        let start_y = y + row as u32 * h / 16;
        row += 1;
        while row < 16 && lines[row] == bits {
            row += 1;
        }
        let end_y = y + row as u32 * h / 16;
        if bits == 0 || end_y == start_y {
            continue;
        }
        let mut col = 0;
        while col < 8 {
            if bits & (1 << col) == 0 {
                col += 1;
                continue;
            }
            let start_x = x + col * w / 8;
            col += 1;
            while col < 8 && bits & (1 << col) != 0 {
                col += 1;
            }
            let end_x = x + col * w / 8;
            if end_x > start_x {
                rects.push(Span {
                    x: start_x,
                    y: start_y,
                    width: end_x - start_x,
                    height: end_y - start_y,
                    bright,
                });
            }
        }
    }
}

fn spans(screen: &Display<'_>, w: u32, h: u32, light: bool) -> Vec<Span> {
    let (cols, rows) = (screen.cols() as u32, screen.display_rows() as u32);
    let margin = 16.min(w / 20).min(h / 20);
    let cw = ((w - 2 * margin) / cols).max(1);
    let ch = ((h - 2 * margin) / rows).max(1);
    let ox = w.saturating_sub(cw * cols) / 2;
    let oy = h.saturating_sub(ch * rows) / 2;
    let mut rects = Vec::new();
    let cursor = screen.display_cursor();
    for row in 0..screen.display_rows() {
        let size = screen.display_line_size(row);
        let sx = if size == LineSize::Single { 1 } else { 2 };
        for col in 0..screen.cols() / sx {
            let cell = screen.cell(row, col);
            let caret = (screen.cursor_is_visible()
                && (light || !screen.cursor_blink())
                && cursor == (row, col))
                .then_some(screen.cursor_style());
            if cell.ch == ' '
                && !cell.rendition.underline
                && !cell.rendition.inverse
                && caret.is_none()
            {
                continue;
            }
            add_spans(
                &mut rects,
                cell.rendition.bold,
                paint_cell(cell, size, caret, light),
                ox + col as u32 * cw * sx as u32,
                oy + row as u32 * ch,
                cw * sx as u32,
                ch,
            );
        }
    }
    rects
}

pub(crate) fn paint(
    screen: &Display<'_>,
    w: u32,
    h: u32,
    pitch: usize,
    frame: &mut [u8],
    light: bool,
    bell: bool,
) {
    let background = if screen.reverse_video() { AMBER } else { GLASS };
    for row in frame.chunks_exact_mut(pitch) {
        for pixel in row[..w as usize * 3].chunks_exact_mut(3) {
            pixel.copy_from_slice(&background);
        }
    }
    let spans = spans(screen, w, h, light);
    let mut fill = |s: &Span, halo: u32, color: [u8; 3]| {
        let x1 = s.x.saturating_sub(halo).min(w) as usize * 3;
        let x2 = (s.x + s.width + halo).min(w) as usize * 3;
        for y in s.y.saturating_sub(halo)..(s.y + s.height + halo).min(h) {
            let base = y as usize * pitch;
            for pixel in frame[base + x1..base + x2].chunks_exact_mut(3) {
                pixel.copy_from_slice(&color);
            }
        }
    };
    if !screen.reverse_video() {
        for s in &spans {
            fill(s, 1, HALO);
        }
    }
    for s in &spans {
        let color = if screen.reverse_video() {
            GLASS
        } else if s.bright {
            BRIGHT
        } else {
            AMBER
        };
        fill(s, 0, color);
    }
    if bell {
        for (x, y, width, height) in [
            (0, 0, w, 2),
            (0, h.saturating_sub(2), w, 2),
            (0, 0, 2, h),
            (w.saturating_sub(2), 0, 2, h),
        ] {
            fill(
                &Span {
                    x,
                    y,
                    width,
                    height,
                    bright: false,
                },
                0,
                BRIGHT,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_sigma_pieces_join_across_cell_boundaries() {
        let mut term = dcpu32_vt510::Terminal::default();
        term.feed(b"\x1b)>\x0e1234567");
        let glyphs: Vec<_> = (0..7)
            .map(|column| glyph(term.screen().cell(0, column).unwrap().ch))
            .collect();
        let [top, bottom, down, up, top_right, bottom_right, middle] = glyphs.as_slice() else {
            unreachable!();
        };
        assert_eq!((top[7] >> 7, top_right[7] & 1), (1, 1));
        assert_eq!((bottom[8] >> 7, bottom_right[8] & 1), (1, 1));
        for (left, right) in [(top[15], down[0]), (down[15], middle[0]),
                              (up[0], middle[15]), (bottom[0], up[15])] {
            assert_eq!((left, right), (0x80, 1));
        }
    }

    #[test]
    fn status_text_invalidates_snapshot_and_renders_in_the_bottom_row() {
        let mut t = dcpu32_vt510::Terminal::default();
        t.feed(b"\x1b[?25l\x1b[2$~\x1b[1$}");
        let mut snapshot = Snapshot::default();
        assert!(snapshot.changed(&t.display(), true));
        assert!(!snapshot.changed(&t.display(), true));
        t.feed(b"STATUS");
        assert!(snapshot.changed(&t.display(), true));
        assert!(!snapshot.changed(&t.display(), true));
        let mut rgb = vec![0; 800 * 480 * 3];
        paint(&t.display(), 800, 480, 800 * 3, &mut rgb, true, false);
        let (page, bottom) = rgb.split_at(800 * 432 * 3);
        assert!(page.chunks_exact(3).all(|pixel| pixel == GLASS));
        assert!(bottom.chunks_exact(3).any(|pixel| pixel == AMBER));
    }

    #[test]
    fn hebrew_direction_marks_occupy_blank_cells_in_the_frame() {
        let frame = |bytes: &[u8]| {
            let mut t = dcpu32_vt510::Terminal::default();
            t.feed(b"\x1b[?25l\x1b.H");
            t.feed(bytes);
            assert_eq!(t.screen.cursor(), (0, 4));
            let mut pixels = vec![0; 800 * 480 * 3];
            paint(&t.display(), 800, 480, 800 * 3, &mut pixels, true, false);
            pixels
        };
        // Hebrew alef, LRM, underlined RLM, Hebrew bet.
        let marked = frame(b"\xe0\xfd\x1b[4m\xfe\x1b[0m\xe1");
        let spaces = frame(b"\xe0 \x1b[4m \x1b[0m\xe1");
        assert!(marked == spaces);
    }

    #[test]
    fn double_height_halves_reconstruct_bold_underlined_cell() {
        let mut c = Cell::new('Q', Default::default());
        c.rendition.bold = true;
        c.rendition.underline = true;
        let single = paint_cell(c, LineSize::Single, None, true);
        let top = paint_cell(c, LineSize::DoubleHeightTop, None, true);
        let bottom = paint_cell(c, LineSize::DoubleHeightBottom, None, true);
        for i in 0..16 {
            assert_eq!(top[i], single[i / 2]);
            assert_eq!(bottom[i], single[8 + i / 2]);
        }
        assert_eq!(bottom[12], 255);
    }

    #[test]
    fn blink_hide_cursor_and_reverse_are_compositional() {
        let mut c = Cell::new('A', Default::default());
        c.rendition.blink = true;
        assert_eq!(paint_cell(c, LineSize::Single, None, false), [0; 16]);
        c.rendition.inverse = true;
        assert_eq!(
            paint_cell(c, LineSize::Single, Some(CursorStyle::Block), false),
            [0; 16]
        );
        assert_eq!(
            paint_cell(c, LineSize::Single, Some(CursorStyle::Bar), false),
            [254; 16]
        );
    }
    #[test]
    fn rgb_frame_has_dark_glass_amber_glow_and_two_emission_levels() {
        let mut t = dcpu32_vt510::Terminal::default();
        t.feed(b"\x1b[?25lA\x1b[1mB");
        let mut rgb = vec![0; 800 * 480 * 3];
        paint(&t.display(), 800, 480, 800 * 3, &mut rgb, true, false);
        for color in [GLASS, HALO, AMBER, BRIGHT] {
            assert!(rgb.chunks_exact(3).any(|pixel| pixel == color));
            assert!(color[0] > color[1] && color[1] > color[2]);
        }
        t.feed(b"\x1b[?5h");
        paint(&t.display(), 800, 480, 800 * 3, &mut rgb, true, false);
        assert_eq!(rgb[..3], AMBER);
        paint(&t.display(), 800, 480, 800 * 3, &mut rgb, true, true);
        assert_eq!(rgb[..3], BRIGHT);
    }
    #[test]
    fn substitute_mirrors_the_question_mark_on_each_scanline() {
        assert_eq!(glyph('⸮'), glyph('?').map(u8::reverse_bits));
    }

    #[test]
    fn graphics_joins_and_scans_touch_edges() {
        assert_eq!(glyph('├')[0], 8);
        assert_eq!(glyph('├')[7], 0xf8);
        assert_eq!(glyph('├')[15], 8);
        assert_eq!(glyph('⎽')[13], 255);
    }
}
