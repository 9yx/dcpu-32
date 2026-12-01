//! VT510 page memory. Cell and cursor queries use zero-based physical page
//! coordinates. Command arguments follow DEC's one-based coordinates.
//! See the [VT510 Programmer Information](https://vt100.net/docs/vt510-rm/).
use std::ops::Range;

pub(super) const MAX_COLUMNS: usize = 132;
pub(super) type TabStops = [bool; MAX_COLUMNS];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rendition {
    pub bold: bool,
    pub underline: bool,
    pub blink: bool,
    pub inverse: bool,
    pub invisible: bool,
    pub protected: bool,
}

#[derive(Clone, Copy)]
pub(super) struct Glyph {
    pub ch: char,
    pub code: u8,
}

impl Glyph {
    fn plain(ch: char) -> Self {
        Self {
            ch,
            code: u8::try_from(ch as u32).unwrap_or(0x1b),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Cell {
    pub ch: char,
    pub rendition: Rendition,
    // DEC page-memory code. None is an untouched blank, distinct from a written space.
    code: Option<u8>,
}

impl Cell {
    pub fn new(ch: char, rendition: Rendition) -> Self {
        Self::draw(Glyph::plain(ch), rendition)
    }

    fn draw(glyph: Glyph, rendition: Rendition) -> Self {
        Self {
            ch: glyph.ch,
            rendition,
            code: Some(glyph.code),
        }
    }

    fn checksum_word(self) -> Option<u16> {
        let code = self.code?;
        let r = self.rendition;
        let attributes = (u16::from(r.protected) << 2)
            | (u16::from(r.invisible) << 3)
            | (u16::from(r.underline) << 4)
            | (u16::from(r.inverse) << 5)
            | (u16::from(r.blink) << 6)
            | (u16::from(r.bold) << 7);
        Some(u16::from(code) + attributes)
    }
}

// Renderers compare visible cells to decide whether to redraw the frame.
impl PartialEq for Cell {
    fn eq(&self, other: &Self) -> bool {
        self.ch == other.ch && self.rendition == other.rendition
    }
}

impl Eq for Cell {}

impl Default for Cell {
    fn default() -> Self {
        Self {
            ch: ' ',
            rendition: Rendition::default(),
            code: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineSize {
    #[default]
    Single,
    DoubleWidth,
    DoubleHeightTop,
    DoubleHeightBottom,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CursorStyle {
    #[default]
    Block,
    Underline,
    Bar,
}

#[derive(Clone, Copy, Debug)]
struct Saved {
    row: usize,
    col: usize,
    rendition: Rendition,
    origin: bool,
    autowrap: bool,
    wrap_pending: bool,
}

#[derive(Clone, Debug)]
struct Page {
    cells: Vec<Cell>,
    sizes: Vec<LineSize>,
}

impl Page {
    fn blank(cols: usize, rows: usize) -> Self {
        Self {
            cells: vec![Cell::default(); cols * rows],
            sizes: vec![LineSize::Single; rows],
        }
    }
    fn width(&self, cols: usize, row: usize) -> usize {
        if self.sizes[row] == LineSize::Single {
            cols
        } else {
            (cols / 2).max(1)
        }
    }
}

fn shift_slice<T: Copy + Default>(slice: &mut [T], count: usize, toward_end: bool) {
    let retained = slice.len() - count;
    if toward_end {
        slice.copy_within(..retained, count);
        slice[..count].fill(T::default());
    } else {
        slice.copy_within(count.., 0);
        slice[retained..].fill(T::default());
    }
}

// VT510-specific DECSLPP table: 3×24, 2×25/36, 1×41/42/48/52/53/72.
fn page_count(rows: usize) -> usize {
    (72 / rows).clamp(1, 3)
}

#[derive(Clone, Debug)]
pub struct Screen {
    cols: usize,
    rows: usize,
    pages: Vec<Page>,
    active: usize,
    displayed: usize,
    pub page_coupled: bool,
    pub vertical_coupled: bool,
    screen_lines: usize,
    status_reserved: bool,
    single_line: bool,
    view_top: usize,
    tabs: TabStops,
    row: usize,
    col: usize,
    top: usize,
    bottom: usize,
    left: usize,
    right: usize,
    pub(super) lr_mode: bool,
    pub(super) preserve_on_column_change: bool,
    wrap_pending: bool,
    saved: Option<Saved>,
    pub rendition: Rendition,
    pub cursor_style: CursorStyle,
    pub cursor_visible: bool,
    pub cursor_blink: bool,
    pub reverse_video: bool,
    pub origin_mode: bool,
    pub insert_mode: bool,
    pub autowrap: bool,
}

impl Default for Screen {
    fn default() -> Self {
        Self::new(80, 24)
    }
}

impl Screen {
    pub fn new(cols: usize, rows: usize) -> Self {
        let cols = cols.clamp(1, MAX_COLUMNS);
        let rows = rows.clamp(1, 72);
        Self {
            cols,
            rows,
            pages: vec![Page::blank(cols, rows); page_count(rows)],
            active: 0,
            displayed: 0,
            page_coupled: true,
            vertical_coupled: true,
            screen_lines: 26,
            status_reserved: false,
            single_line: false,
            view_top: 0,
            tabs: std::array::from_fn(|c| c != 0 && c % 8 == 0),
            row: 0,
            col: 0,
            top: 0,
            bottom: rows - 1,
            left: 0,
            right: cols - 1,
            lr_mode: false,
            preserve_on_column_change: false,
            wrap_pending: false,
            saved: None,
            rendition: Rendition::default(),
            cursor_style: CursorStyle::Block,
            cursor_visible: true,
            cursor_blink: true,
            reverse_video: false,
            origin_mode: false,
            insert_mode: false,
            autowrap: false,
        }
    }
    pub fn rows(&self) -> usize {
        self.rows
    }
    pub fn cols(&self) -> usize {
        self.cols
    }
    pub fn cursor(&self) -> (usize, usize) {
        (self.row, self.col)
    }
    /// DECTCEM and the displayed window both determine visibility.
    pub fn cursor_is_visible(&self) -> bool {
        self.cursor_visible
            && self.active == self.displayed
            && (self.view_top..self.view_top + self.display_rows()).contains(&self.row)
    }
    /// Physical screen capacity (DECSNLS), independently of page height.
    pub fn screen_lines(&self) -> usize {
        self.screen_lines
    }
    pub fn set_screen_lines(&mut self, n: usize) {
        if matches!(n, 26 | 42 | 53) {
            self.screen_lines = n;
            self.follow_cursor();
        }
    }
    pub fn set_vertical_coupled(&mut self, on: bool) {
        self.vertical_coupled = on;
        self.follow_cursor();
    }
    pub(crate) fn status_line(cols: usize) -> Self {
        let mut screen = Self::new(cols, 1);
        screen.single_line = true;
        screen.pages.truncate(1);
        screen
    }

    pub(crate) fn reserve_status_line(&mut self, visible: bool) {
        self.status_reserved = visible;
        self.follow_cursor();
    }
    /// Operator-visible slice of the displayed logical page, cropped to the viewport.
    pub fn display_rows(&self) -> usize {
        self.rows.min(self.screen_lines - usize::from(self.status_reserved))
    }
    pub fn viewport_top(&self) -> usize {
        self.view_top
    }
    pub fn display_cells(&self) -> &[Cell] {
        &self.cells()[self.view_top * self.cols..(self.view_top + self.display_rows()) * self.cols]
    }
    pub fn display_line_size(&self, row: usize) -> LineSize {
        if row < self.display_rows() {
            self.line_size(self.view_top + row)
        } else {
            LineSize::Single
        }
    }
    pub fn display_cursor(&self) -> (usize, usize) {
        (self.row.saturating_sub(self.view_top), self.col)
    }
    /// Explicit SD/SU pans move the window without editing page memory or cursor.
    pub fn pan(&mut self, delta: isize) {
        self.view_top = self
            .view_top
            .saturating_add_signed(delta)
            .min(self.rows - self.display_rows());
    }
    fn follow_cursor(&mut self) {
        let height = self.display_rows();
        self.view_top = self.view_top.min(self.rows - height);
        if self.vertical_coupled && self.displayed == self.active {
            self.view_top = self
                .view_top
                .clamp((self.row + 1).saturating_sub(height), self.row);
        }
    }
    pub fn page_count(&self) -> usize {
        self.pages.len()
    }
    pub fn active_page(&self) -> usize {
        self.active + 1
    }
    pub fn displayed_page(&self) -> usize {
        self.displayed + 1
    }
    pub fn set_page_coupled(&mut self, coupled: bool) {
        self.page_coupled = coupled;
        if coupled {
            self.displayed = self.active;
            self.follow_cursor();
        }
    }
    pub fn select_page(&mut self, page: usize, home: bool) {
        if self.pages.len() == 1 {
            return;
        }
        self.active = page.clamp(1, self.pages.len()) - 1;
        if self.page_coupled {
            self.displayed = self.active;
        }
        self.wrap_pending = false;
        if home {
            self.home();
        } else {
            self.clamp_col();
            self.follow_cursor();
        }
    }
    /// The following cell/line queries describe the page visible to the operator.
    pub fn cells(&self) -> &[Cell] {
        &self.pages[self.displayed].cells
    }
    pub fn cell(&self, row: usize, col: usize) -> Option<&Cell> {
        if row >= self.rows || col >= self.cols {
            return None;
        }
        Some(&self.pages[self.displayed].cells[row * self.cols + col])
    }
    pub fn line_size(&self, row: usize) -> LineSize {
        self.pages[self.displayed]
            .sizes
            .get(row)
            .copied()
            .unwrap_or_default()
    }
    pub fn margins(&self) -> (usize, usize) {
        (self.top + 1, self.bottom + 1)
    }
    pub fn lr_margins(&self) -> (usize, usize) {
        (self.left + 1, self.right + 1)
    }
    pub fn reported_cursor(&self) -> (usize, usize) {
        if self.origin_mode {
            (
                self.row.saturating_sub(self.top) + 1,
                self.col.saturating_sub(self.left) + 1,
            )
        } else {
            (self.row + 1, self.col + 1)
        }
    }
    fn width(&self, row: usize) -> usize {
        self.pages[self.active].width(self.cols, row)
    }
    fn inside(&self) -> bool {
        (self.top..=self.bottom).contains(&self.row) && (self.left..=self.right).contains(&self.col)
    }
    fn clamp_col(&mut self) {
        self.col = self.col.min(self.width(self.row) - 1);
    }
    fn line_right(&self) -> usize {
        self.width(self.row) - 1
    }
    fn right_limit(&self) -> usize {
        if self.col <= self.right {
            self.right.min(self.line_right())
        } else {
            self.line_right()
        }
    }
    fn left_limit(&self) -> usize {
        if self.col >= self.left {
            self.left
        } else {
            0
        }
    }
    pub fn home(&mut self) {
        self.cup(1, 1);
    }
    pub fn cup(&mut self, row: usize, col: usize) {
        self.row(row);
        self.column(col);
    }
    pub fn row(&mut self, row: usize) {
        let (base, limit) = if self.origin_mode {
            (self.top, self.bottom)
        } else {
            (0, self.rows - 1)
        };
        self.row = base.saturating_add(row.saturating_sub(1)).min(limit);
        self.follow_cursor();
        self.clamp_col();
        self.wrap_pending = false;
    }
    pub fn column(&mut self, col: usize) {
        let (base, limit) = if self.origin_mode {
            (self.left, self.right)
        } else {
            (0, self.cols - 1)
        };
        self.col = base.saturating_add(col.saturating_sub(1)).min(limit);
        self.clamp_col();
        self.wrap_pending = false;
    }
    pub fn move_by(&mut self, dy: isize, dx: isize) {
        // CUU/CUD stop at a scrolling margin unless already outside it.
        let top = if self.row >= self.top { self.top } else { 0 };
        let bottom = if self.row <= self.bottom {
            self.bottom
        } else {
            self.rows - 1
        };
        self.row = self.row.saturating_add_signed(dy).clamp(top, bottom);
        if dy != 0 {
            self.follow_cursor();
        }
        self.clamp_col();
        // CUF/CUB address the entire line unless DECOM confines the cursor.
        let (left, right) = if self.origin_mode {
            (self.left, self.right.min(self.line_right()))
        } else {
            (0, self.line_right())
        };
        self.col = self.col.saturating_add_signed(dx).clamp(left, right);
        self.wrap_pending = false;
    }
    pub fn set_origin(&mut self, value: bool) {
        self.origin_mode = value;
        self.home();
    }
    pub fn set_margins(&mut self, top: usize, bottom: usize) {
        let top = top.max(1);
        let bottom = if bottom == 0 {
            self.rows
        } else {
            bottom.min(self.rows)
        };
        if top < bottom {
            self.top = top - 1;
            self.bottom = bottom - 1;
            self.home();
        }
    }
    pub fn set_lr_mode(&mut self, enabled: bool) {
        self.lr_mode = enabled;
        if enabled {
            for page in &mut self.pages {
                page.sizes.fill(LineSize::Single);
            }
        } else {
            self.left = 0;
            self.right = self.cols - 1;
        }
        self.wrap_pending = false;
    }
    pub fn set_lr_margins(&mut self, left: usize, right: usize) {
        let left = left.max(1);
        let right = if right == 0 {
            self.cols
        } else {
            right.min(self.cols)
        };
        if self.lr_mode && left < right {
            self.left = left - 1;
            self.right = right - 1;
            self.home();
        }
    }
    pub fn cr(&mut self) {
        self.col = self.left_limit();
        self.wrap_pending = false;
    }
    pub fn bs(&mut self) {
        self.move_by(0, -1);
    }
    pub fn lf(&mut self) {
        self.wrap_pending = false;
        if self.single_line {
            return;
        }
        if self.row == self.bottom && self.inside() {
            self.scroll_up(1);
        } else {
            self.row = (self.row + 1).min(self.rows - 1);
            self.follow_cursor();
        }
        self.clamp_col();
    }
    pub fn ri(&mut self) {
        self.wrap_pending = false;
        if self.single_line {
            return;
        }
        if self.row == self.top && self.inside() {
            self.scroll_down(1);
        } else {
            self.row = self.row.saturating_sub(1);
            self.follow_cursor();
        }
        self.clamp_col();
    }
    pub fn put(&mut self, ch: char) {
        self.put_glyph(Glyph::plain(ch));
    }

    pub(super) fn put_glyph(&mut self, glyph: Glyph) {
        self.repeat_glyph(glyph, 1);
    }

    pub(super) fn repeat_glyph(&mut self, glyph: Glyph, mut count: usize) {
        let cell = Cell::draw(glyph, self.rendition);
        while count > 0 {
            if self.wrap_pending && self.autowrap {
                self.cr();
                self.lf();
            }
            self.wrap_pending = false;
            let right = self.right_limit();
            let mut run = count.min(right - self.col + 1);
            if self.insert_mode {
                // Insertion starts shifting existing cells only inside the margins.
                if self.col < self.left {
                    run = run.min(self.left - self.col);
                }
                self.insert_chars(run);
            }
            let start = self.row * self.cols + self.col;
            self.pages[self.active].cells[start..start + run].fill(cell);
            let next = self.col + run;
            self.col = next.min(right);
            if next > right {
                if !self.autowrap {
                    break;
                }
                self.wrap_pending = true;
            }
            count -= run;
        }
    }

    pub fn tab(&mut self) {
        let right = self.right_limit();
        self.col = (self.col + 1..=right)
            .find(|&x| self.tabs[x])
            .unwrap_or(right);
        self.wrap_pending = false;
    }
    pub fn back_tab(&mut self) {
        let left = self.left_limit();
        self.col = (left..self.col)
            .rev()
            .find(|&x| self.tabs[x])
            .unwrap_or(left);
        self.wrap_pending = false;
    }
    pub fn set_tab(&mut self) {
        self.tabs[self.col] = true;
    }
    pub fn clear_tabs(&mut self, mode: u16) {
        match mode {
            0 => self.tabs[self.col] = false,
            3 => self.tabs.fill(false),
            _ => {}
        }
    }
    pub fn reset_tabs(&mut self) {
        for (col, stop) in self.tabs.iter_mut().enumerate() {
            *stop = col != 0 && col % 8 == 0;
        }
    }
    pub(crate) fn copy_tabs_from(&mut self, other: &Self) {
        self.tabs.copy_from_slice(&other.tabs);
    }
    pub(super) fn tab_stops(&self) -> impl Iterator<Item = usize> + '_ {
        self.tabs[..self.cols].iter().enumerate()
            .filter_map(|(column, &stop)| stop.then_some(column + 1))
    }

    pub(super) fn restore_tab_stops(&mut self, stops: &TabStops) {
        self.tabs[..self.cols].copy_from_slice(&stops[..self.cols]);
    }

    pub(super) fn restore_report_position(
        &mut self,
        row: usize,
        col: Option<usize>,
        page: Option<usize>,
    ) {
        let col = col.unwrap_or(self.col);
        self.row = row;
        if let Some(page) = page {
            self.select_page(page, false);
        }
        self.col = col;
        self.clamp_col();
        self.follow_cursor();
        self.wrap_pending = false;
    }

    pub(super) fn wrap_pending(&self) -> bool {
        self.wrap_pending
    }

    pub(super) fn restore_wrap_pending(&mut self, pending: bool) {
        self.wrap_pending = pending && self.autowrap && self.col == self.right_limit();
    }

    pub fn save_cursor(&mut self) {
        self.saved = Some(Saved {
            row: self.row,
            col: self.col,
            rendition: self.rendition,
            origin: self.origin_mode,
            autowrap: self.autowrap,
            wrap_pending: self.wrap_pending,
        });
    }
    pub fn restore_cursor(&mut self) {
        if let Some(s) = self.saved {
            self.origin_mode = s.origin;
            self.autowrap = s.autowrap;
            self.rendition = s.rendition;
            let (lo, hi) = if self.origin_mode {
                (self.top, self.bottom)
            } else {
                (0, self.rows - 1)
            };
            self.row = s.row.clamp(lo, hi);
            self.follow_cursor();
            self.col = if self.origin_mode {
                s.col.clamp(self.left, self.right)
            } else {
                s.col
            };
            self.clamp_col();
            self.wrap_pending = s.wrap_pending && self.col == self.right_limit();
        } else {
            self.origin_mode = false;
            self.rendition = Rendition::default();
            self.home();
        }
    }
    pub fn reset(&mut self) {
        *self = Self::default();
    }
    pub fn soft_reset(&mut self) {
        self.origin_mode = false;
        self.autowrap = false;
        self.insert_mode = false;
        self.cursor_visible = true;
        self.top = 0;
        self.bottom = self.rows - 1;
        self.set_lr_mode(false);
        self.saved = None;
        self.rendition = Rendition::default();
    }
    /// DECSCPP and DECSLPP retain the intersection of the old and new page.
    pub fn resize(&mut self, cols: usize, rows: usize) {
        let cols = cols.clamp(1, MAX_COLUMNS);
        let rows = rows.clamp(1, 72);
        // Preserve consecutive physical lines across page boundaries. Shrinking
        // columns discards the truncated suffix of each line.
        let count = if self.single_line { 1 } else { page_count(rows) };
        let mut pages = vec![Page::blank(cols, rows); count];
        let line_count = (self.pages.len() * self.rows).min(pages.len() * rows);
        for line in 0..line_count {
            let old = &self.pages[line / self.rows];
            let old_y = line % self.rows;
            let new = &mut pages[line / rows];
            let new_y = line % rows;
            new.sizes[new_y] = old.sizes[old_y];
            let keep = old.width(self.cols, old_y).min(new.width(cols, new_y));
            new.cells[new_y * cols..new_y * cols + keep]
                .copy_from_slice(&old.cells[old_y * self.cols..old_y * self.cols + keep]);
        }
        let cursor_line = (self.active * self.rows + self.row).min(pages.len() * rows - 1);
        self.active = cursor_line / rows;
        self.row = cursor_line % rows;
        self.displayed = if self.page_coupled {
            self.active
        } else {
            (self.displayed * self.rows / rows).min(pages.len() - 1)
        };
        self.pages = pages;
        if (self.top == 0 && self.bottom == self.rows - 1) || self.bottom >= rows {
            self.top = 0;
            self.bottom = rows - 1;
        }
        if (self.left == 0 && self.right == self.cols - 1) || self.right >= cols {
            self.left = 0;
            self.right = cols - 1;
        }
        self.cols = cols;
        self.rows = rows;
        self.row = self.row.min(rows - 1);
        self.follow_cursor();
        self.clamp_col();
        self.wrap_pending = false;
    }
    /// DECCOLM resets margins and clears page memory unless DECNCSM is set.
    pub fn set_columns(&mut self, cols: usize) {
        if !matches!(cols, 80 | 132) {
            return;
        }
        self.resize(cols, self.rows);
        self.set_lr_mode(false);
        self.top = 0;
        self.bottom = self.rows - 1;
        if !self.preserve_on_column_change {
            for p in &mut self.pages {
                p.cells.fill(Cell::default());
                p.sizes.fill(LineSize::Single);
            }
        }
        self.home();
    }
    pub fn set_lines(&mut self, n: usize) {
        let rows = [24, 25, 36, 41, 42, 48, 52, 53, 72]
            .into_iter()
            .find(|&r| r >= n)
            .unwrap_or(72);
        self.resize(self.cols, rows);
    }
    pub fn set_line_size(&mut self, size: LineSize) {
        if self.lr_mode {
            return;
        }
        self.pages[self.active].sizes[self.row] = size;
        let first = self.row * self.cols + self.width(self.row);
        self.pages[self.active].cells[first..(self.row + 1) * self.cols].fill(Cell::default());
        self.clamp_col();
        self.wrap_pending = false;
    }
    pub fn alignment_test(&mut self) {
        self.pages[self.active].cells.fill(Cell::new('E', Rendition::default()));
        self.pages[self.active].sizes.fill(LineSize::Single);
        self.top = 0;
        self.bottom = self.rows - 1;
        self.left = 0;
        self.right = self.cols - 1;
        self.home();
    }
    fn clear_span(&mut self, row: usize, cols: Range<usize>, selective: bool) {
        let start = row * self.cols;
        for cell in &mut self.pages[self.active].cells[start + cols.start..start + cols.end] {
            if !selective || !cell.rendition.protected {
                *cell = Cell::default();
            }
        }
    }
    pub fn erase_line(&mut self, mode: u16, selective: bool) {
        let end = self.width(self.row);
        let range = match mode {
            0 => self.col..end,
            1 => 0..self.col + 1,
            2 => 0..end,
            _ => return,
        };
        self.clear_span(self.row, range, selective);
        self.wrap_pending = false;
    }
    pub fn erase_display(&mut self, mode: u16, selective: bool) {
        let rows = match mode {
            0 => self.row..self.rows,
            1 => 0..self.row + 1,
            2 => 0..self.rows,
            _ => return,
        };
        for row in rows {
            let end = self.width(row);
            let range = match mode {
                0 if row == self.row => self.col..end,
                1 if row == self.row => 0..self.col + 1,
                _ => 0..end,
            };
            // ED restores line attributes on complete lines. Selective erase
            // leaves dimensions in place, including any protected cells.
            if !selective && range == (0..end) {
                self.pages[self.active].sizes[row] = LineSize::Single;
            }
            self.clear_span(row, range, selective);
        }
        self.wrap_pending = false;
    }
    pub fn erase_chars(&mut self, n: usize) {
        let end = self.col.saturating_add(n.max(1)).min(self.width(self.row));
        self.clear_span(self.row, self.col..end, false);
        self.wrap_pending = false;
    }
    fn shift_row(&mut self, row: usize, start: usize, end: usize, n: usize, right: bool) {
        let end = end.min(self.width(row));
        if start >= end {
            return;
        }
        let n = n.max(1).min(end - start);
        let base = row * self.cols;
        shift_slice(&mut self.pages[self.active].cells[base + start..base + end], n, right);
    }
    pub fn insert_chars(&mut self, n: usize) {
        self.edit_line(n, true);
    }
    pub fn delete_chars(&mut self, n: usize) {
        self.edit_line(n, false);
    }
    fn edit_line(&mut self, n: usize, insert: bool) {
        if self.inside() {
            self.shift_row(self.row, self.col, self.right + 1, n, insert);
        }
        self.wrap_pending = false;
    }
    fn shift_rows(&mut self, first: usize, last: usize, n: usize, down: bool) {
        let n = n.max(1).min(last - first + 1);
        let page = &mut self.pages[self.active];
        if self.left == 0 && self.right == self.cols - 1 {
            shift_slice(&mut page.cells[first * self.cols..(last + 1) * self.cols], n * self.cols, down);
            shift_slice(&mut page.sizes[first..=last], n, down);
        } else {
            let width = self.right - self.left + 1;
            for idx in 0..=last - first {
                let dst = if down { last - idx } else { first + idx };
                let dest = dst * self.cols + self.left;
                if idx + n <= last - first {
                    let src = if down { dst - n } else { dst + n };
                    let start = src * self.cols + self.left;
                    page.cells.copy_within(start..start + width, dest);
                } else {
                    page.cells[dest..dest + width].fill(Cell::default());
                }
            }
        }
        self.clamp_col();
        self.wrap_pending = false;
    }
    pub fn scroll_up(&mut self, n: usize) {
        self.shift_rows(self.top, self.bottom, n, false);
    }
    pub fn scroll_down(&mut self, n: usize) {
        self.shift_rows(self.top, self.bottom, n, true);
    }
    pub fn insert_lines(&mut self, n: usize) {
        if self.inside() {
            self.shift_rows(self.row, self.bottom, n, true);
        }
    }
    pub fn delete_lines(&mut self, n: usize) {
        if self.inside() {
            self.shift_rows(self.row, self.bottom, n, false);
        }
    }
    fn shift_columns(&mut self, start: usize, n: usize, right: bool) {
        for row in self.top..=self.bottom {
            self.shift_row(row, start, self.right + 1, n, right);
        }
        self.wrap_pending = false;
    }
    pub fn shift_left(&mut self, n: usize) {
        self.shift_columns(self.left, n, false);
    }
    pub fn shift_right(&mut self, n: usize) {
        self.shift_columns(self.left, n, true);
    }
    pub fn insert_columns(&mut self, n: usize) {
        if self.inside() {
            self.shift_columns(self.col, n, true);
        }
    }
    pub fn delete_columns(&mut self, n: usize) {
        if self.inside() {
            self.shift_columns(self.col, n, false);
        }
    }
    pub fn back_index(&mut self) {
        if self.col == self.left && self.inside() {
            self.shift_right(1);
        } else {
            self.move_by(0, -1);
        }
    }
    pub fn forward_index(&mut self) {
        if self.col == self.right_limit() && self.inside() {
            self.shift_left(1);
        } else {
            self.move_by(0, 1);
        }
    }

    // Convert the DEC top/left/bottom/right parameters to inclusive page
    // coordinates. Omitted bottom/right (encoded as zero) reach the last cell.
    fn rectangle(&self, area: [usize; 4]) -> Option<[usize; 4]> {
        let [t, l, b, r] = area;
        if (b != 0 && t > b) || (r != 0 && l > r) {
            return None;
        }
        let (base_y, base_x, end_y, end_x) = if self.origin_mode {
            (self.top, self.left, self.bottom, self.right)
        } else {
            (0, 0, self.rows - 1, self.cols - 1)
        };
        let coord = |value: usize, base: usize, end: usize| {
            base.saturating_add(value.saturating_sub(1)).min(end)
        };
        let t = coord(t, base_y, end_y);
        let l = coord(l, base_x, end_x);
        let b = if b == 0 {
            end_y
        } else {
            coord(b, base_y, end_y)
        };
        let r = if r == 0 {
            end_x
        } else {
            coord(r, base_x, end_x)
        };
        Some([t, l, b, r])
    }

    pub(super) fn checksum(&self, page: usize, area: [usize; 4]) -> u16 {
        let (pages, bounds) = if page == 0 {
            (&self.pages[..], [0, 0, self.rows - 1, self.cols - 1])
        } else {
            let Some(bounds) = self.rectangle(area) else {
                return 0;
            };
            let page = &self.pages[page.min(self.pages.len()) - 1];
            (std::slice::from_ref(page), bounds)
        };
        let [top, left, bottom, right] = bounds;
        let mut sum = 0u16;
        for page in pages {
            for row in top..=bottom {
                let end = (right + 1).min(page.width(self.cols, row));
                let base = row * self.cols;
                for col in left..end {
                    if let Some(word) = page.cells[base + col].checksum_word() {
                        sum = sum.wrapping_sub(word);
                    }
                }
            }
        }
        sum
    }
    fn edit_area(&mut self, area: [usize; 4], rectangular: bool, mut edit: impl FnMut(&mut Cell)) {
        let Some([t, l, b, r]) = self.rectangle(area) else {
            return;
        };
        for y in t..=b {
            let start = if rectangular || y == t {
                l
            } else if self.origin_mode {
                self.left
            } else {
                0
            };
            let end = if rectangular || y == b {
                r + 1
            } else if self.origin_mode {
                self.right + 1
            } else {
                self.cols
            };
            let base = y * self.cols;
            for x in start..end.min(self.width(y)) {
                edit(&mut self.pages[self.active].cells[base + x]);
            }
        }
    }
    pub fn erase_rect(&mut self, area: [usize; 4], selective: bool) {
        self.edit_area(area, true, |cell| {
            if !selective {
                *cell = Cell::default();
            } else if !cell.rendition.protected {
                cell.ch = ' ';
                cell.code = Some(b' ');
            }
        });
    }
    pub fn fill_rect(&mut self, area: [usize; 4], ch: char) {
        self.fill_rect_glyph(area, Glyph::plain(ch));
    }

    pub(super) fn fill_rect_glyph(&mut self, area: [usize; 4], glyph: Glyph) {
        let cell = Cell::draw(glyph, self.rendition);
        self.edit_area(area, true, |c| *c = cell);
    }
    pub fn copy_rect(&mut self, area: [usize; 4], dst_top: usize, dst_left: usize) {
        self.copy_rect_pages(
            area,
            self.active_page(),
            dst_top,
            dst_left,
            self.active_page(),
        );
    }
    pub fn copy_rect_pages(
        &mut self,
        area: [usize; 4],
        src_page: usize,
        dst_top: usize,
        dst_left: usize,
        dst_page: usize,
    ) {
        let src_page = src_page.clamp(1, self.pages.len()) - 1;
        let dst_page = dst_page.clamp(1, self.pages.len()) - 1;
        let Some([t, l, b, r]) = self.rectangle(area) else {
            return;
        };
        let Some([dt, dl, end_y, end_x]) = self.rectangle([dst_top, dst_left, 0, 0]) else {
            return;
        };
        let h = (b - t + 1).min(end_y - dt + 1);
        let w = (r - l + 1).min(end_x - dl + 1);
        // Vertical memmove order plus copy_within handles both overlap axes.
        for offset in 0..h {
            let j = if dt > t { h - 1 - offset } else { offset };
            let n = w
                .min(
                    self.pages[src_page]
                        .width(self.cols, t + j)
                        .saturating_sub(l),
                )
                .min(
                    self.pages[dst_page]
                        .width(self.cols, dt + j)
                        .saturating_sub(dl),
                );
            if n > 0 {
                let src = (t + j) * self.cols + l;
                let dst = (dt + j) * self.cols + dl;
                if src_page == dst_page {
                    self.pages[src_page].cells.copy_within(src..src + n, dst);
                } else {
                    let [source, dest] = self
                        .pages
                        .get_disjoint_mut([src_page, dst_page])
                        .expect("different pages");
                    dest.cells[dst..dst + n].copy_from_slice(&source.cells[src..src + n]);
                }
            }
        }
    }
    pub fn attribute_rect(
        &mut self,
        area: [usize; 4],
        params: &[u16],
        reverse: bool,
        rectangular: bool,
    ) {
        let params = if params.is_empty() { &[0][..] } else { params };
        self.edit_area(area, rectangular, |cell| {
            let a = &mut cell.rendition;
            for &p in params {
                if p == 0 {
                    a.bold = reverse && !a.bold;
                    a.underline = reverse && !a.underline;
                    a.blink = reverse && !a.blink;
                    a.inverse = reverse && !a.inverse;
                } else {
                    let attr = match p {
                        1 => &mut a.bold,
                        4 => &mut a.underline,
                        5 => &mut a.blink,
                        7 => &mut a.inverse,
                        22 if !reverse => &mut a.bold,
                        24 if !reverse => &mut a.underline,
                        25 if !reverse => &mut a.blink,
                        27 if !reverse => &mut a.inverse,
                        _ => continue,
                    };
                    *attr = if reverse { !*attr } else { p < 20 };
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(s: &Screen, y: usize) -> String {
        (0..s.width(y)).map(|x| s.cell(y, x).unwrap().ch).collect()
    }

    #[test]
    fn last_column_is_pending_until_next_graphic() {
        let mut s = Screen::new(3, 2);
        for c in "abcd".chars() {
            s.put(c);
        }
        assert_eq!(row(&s, 0), "abd");
        s.autowrap = true;
        s.put('x');
        assert_eq!(s.cursor(), (0, 2));
        s.put('y');
        assert_eq!(s.cursor(), (1, 1));
        s.put('z');
        s.put('w');
        s.cr();
        s.put('Q');
        assert_eq!(row(&s, 0), "abx");
        assert_eq!(row(&s, 1), "Qzw");
    }

    #[test]
    fn partial_scroll_preserves_side_columns_and_guard_rows() {
        let mut s = Screen::new(6, 5);
        for (i, c) in "ABCDE".chars().enumerate() {
            s.fill_rect([i + 1, 1, i + 1, 6], c);
        }
        s.set_margins(2, 4);
        s.set_lr_mode(true);
        s.set_lr_margins(2, 5);
        s.set_origin(true);
        s.cup(3, 1);
        s.lf();
        assert_eq!(s.reported_cursor(), (3, 1));
        assert_eq!(
            [row(&s, 0), row(&s, 1), row(&s, 2), row(&s, 3), row(&s, 4)],
            ["AAAAAA", "BCCCCB", "CDDDDC", "D    D", "EEEEEE"]
        );
        s.cup(1, 1);
        s.ri();
        assert_eq!(row(&s, 1), "B    B");
        assert_eq!(row(&s, 2), "CCCCCC");
    }

    #[test]
    fn full_width_scroll_moves_line_sizes_and_preserves_rows_outside_margins() {
        let mut s = Screen::new(8, 5);
        for (i, ch) in "ABCDE".chars().enumerate() {
            s.cup(i + 1, 1);
            s.put(ch);
        }
        s.cup(2, 1);
        s.set_line_size(LineSize::DoubleWidth);
        s.set_margins(2, 4);
        s.scroll_down(2);
        assert_eq!(s.cell(3, 0).unwrap().ch, 'B');
        assert_eq!(s.line_size(3), LineSize::DoubleWidth);
        s.scroll_up(99);
        for r in 1..4 {
            assert_eq!(row(&s, r), "        ");
            assert_eq!(s.line_size(r), LineSize::Single);
        }
        assert_eq!(s.cell(0, 0).unwrap().ch, 'A');
        assert_eq!(s.cell(4, 0).unwrap().ch, 'E');
    }

    #[test]
    fn double_lines_discard_right_half_and_travel_with_scroll() {
        let mut s = Screen::new(8, 3);
        s.cup(2, 1);
        for c in "abcdefgh".chars() {
            s.put(c);
        }
        s.set_line_size(LineSize::DoubleHeightBottom);
        assert_eq!(s.cursor(), (1, 3));
        s.scroll_up(1);
        assert_eq!(s.line_size(0), LineSize::DoubleHeightBottom);
        assert_eq!(row(&s, 0), "abcd");
        s.cup(1, 1);
        s.set_line_size(LineSize::Single);
        assert_eq!(row(&s, 0), "abcd    ");
        s.set_line_size(LineSize::DoubleWidth);
        s.erase_display(2, false);
        assert_eq!(s.line_size(0), LineSize::Single);
    }

    #[test]
    fn erase_rect_respects_protection_and_keeps_visual_attributes() {
        let mut s = Screen::new(5, 2);
        s.rendition.bold = true;
        s.put('A');
        s.rendition.protected = true;
        s.put('B');
        s.erase_rect([0; 4], true);
        assert_eq!(row(&s, 0), " B   ");
        assert!(s.cell(0, 0).unwrap().rendition.bold);
        s.erase_display(2, true);
        assert_eq!(s.cell(0, 1).unwrap().ch, 'B');
        s.erase_line(2, false);
        assert_eq!(s.cell(0, 1), Some(&Cell::default()));
    }

    #[test]
    fn overlaid_rectangles_and_stream_attributes() {
        let mut s = Screen::new(5, 3);
        for (y, chars) in ["abcde", "fghij", "klmno"].iter().enumerate() {
            s.cup(y + 1, 1);
            for c in chars.chars() {
                s.put(c);
            }
        }
        s.copy_rect([1, 1, 2, 4], 2, 2);
        assert_eq!(row(&s, 1), "fabcd");
        assert_eq!(row(&s, 2), "kfghi");
        s.attribute_rect([1, 2, 3, 3], &[1, 7], false, false);
        assert!(!s.cell(0, 0).unwrap().rendition.bold);
        assert!(s.cell(1, 0).unwrap().rendition.bold);
        assert!(s.cell(2, 2).unwrap().rendition.inverse);
        assert!(!s.cell(2, 3).unwrap().rendition.inverse);
    }

    #[test]
    fn saved_cursor_and_tab_stops_survive_in_place_resizes() {
        let mut s = Screen::new(80, 24);
        s.set_origin(true);
        s.set_margins(4, 22);
        s.autowrap = true;
        s.rendition.underline = true;
        s.cup(2, 5);
        s.set_tab();
        s.save_cursor();
        s.set_origin(false);
        s.autowrap = false;
        s.rendition = Rendition::default();
        s.resize(132, 24);
        s.restore_cursor();
        assert_eq!(s.reported_cursor(), (2, 5));
        assert!(s.origin_mode && s.autowrap && s.rendition.underline);
        s.home();
        s.tab();
        assert_eq!(s.col, 4);
        s.clear_tabs(0);
        s.cr();
        s.tab();
        assert_eq!(s.col, 8);
    }

    #[test]
    fn relative_horizontal_addressing_is_confined_only_in_origin_mode() {
        let mut s = Screen::new(80, 24);
        s.set_lr_mode(true);
        s.set_lr_margins(3, 76);
        s.cup(1, 3);
        s.move_by(0, -10);
        assert_eq!(s.cursor(), (0, 0));
        s.set_origin(true);
        s.move_by(0, 1000);
        assert_eq!(s.cursor(), (0, 75));
        s.set_margins(4, 24);
        s.resize(132, 42);
        assert_eq!(s.margins(), (4, 24));
        assert_eq!(s.lr_margins(), (3, 76));
    }

    #[test]
    fn huge_edit_counts_are_clipped_to_the_active_region() {
        let mut s = Screen::new(5, 3);
        s.fill_rect([0; 4], 'x');
        s.cup(2, 3);
        s.delete_chars(usize::MAX);
        assert_eq!(row(&s, 1), "xx   ");
        s.insert_lines(usize::MAX);
        assert_eq!(row(&s, 0), "xxxxx");
        assert_eq!(row(&s, 1), "     ");
        s.cup(usize::MAX, usize::MAX);
        s.erase_chars(usize::MAX);
        assert_eq!(s.cursor(), (2, 4));
    }
}
