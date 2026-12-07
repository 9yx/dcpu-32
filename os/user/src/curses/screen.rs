//! Terminal-independent geometry and cell editing.

use core::ops::Range;

pub const BLANK: u32 = b' ' as u32;
pub(super) const COLOR_MASK: u32 = 0x7fff_0000;
pub(super) const COMPLEX_CHARACTERS: usize = 6;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Cell {
    pub packed: u32,
    pub text: [u32; COMPLEX_CHARACTERS],
}

impl Cell {
    pub const fn narrow(packed: u32) -> Self {
        Self { packed, text: [0; COMPLEX_CHARACTERS] }
    }

    pub fn character(&self) -> u32 {
        if self.is_wide() { self.text[0] } else { self.packed & 0xff }
    }

    pub fn is_wide(&self) -> bool {
        self.text[0] != 0
    }

    pub fn legacy(self) -> u32 {
        if self.is_wide() {
            self.packed | u32::from(u8::try_from(self.text[0]).unwrap_or(b'?'))
        } else {
            self.packed
        }
    }
}

pub(super) const BLANK_CELL: Cell = Cell::narrow(BLANK);

pub(super) fn with_color_fallback(cell: u32, fallback: u32) -> u32 {
    if cell & COLOR_MASK == 0 { cell | (fallback & COLOR_MASK) } else { cell }
}

#[derive(Clone, Copy)]
pub(super) struct Viewport {
    pub source: (usize, usize),
    pub target: (usize, usize),
    pub rows: usize,
    pub cols: usize,
}

#[derive(Clone, Copy)]
pub(super) enum Placement {
    Window(usize, usize),
    Pad(Option<Viewport>),
}

impl Placement {
    pub fn origin(self) -> (usize, usize) {
        match self {
            Self::Window(row, col) => (row, col),
            Self::Pad(view) => view.map_or((0, 0), |view| view.target),
        }
    }
}

impl Viewport {
    pub fn new(pad: Grid, screen: Grid, [py, px, top, left, bottom, right]: [i32; 6]) -> Option<Self> {
        let source = (py.max(0) as usize, px.max(0) as usize);
        let target = (top.max(0) as usize, left.max(0) as usize);
        let bottom = usize::try_from(bottom).ok()?;
        let right = usize::try_from(right).ok()?;
        if bottom >= screen.rows || right >= screen.cols {
            return None;
        }
        let rows = bottom.checked_sub(target.0)? + 1;
        let cols = right.checked_sub(target.1)? + 1;
        if source.0.checked_add(rows)? > pad.rows || source.1.checked_add(cols)? > pad.cols {
            return None;
        }
        Some(Self { source, target, rows, cols })
    }

    pub fn map_cursor(self, pad: Grid) -> Option<(usize, usize)> {
        let row = pad.row.checked_sub(self.source.0)?;
        let col = pad.col.checked_sub(self.source.1)?;
        (row < self.rows && col < self.cols).then_some((self.target.0 + row, self.target.1 + col))
    }
}

#[derive(Clone, Copy)]
pub struct Grid {
    pub rows: usize,
    pub cols: usize,
    stride: usize,
    pub row: usize,
    pub col: usize,
    pub background: u32,
    scroll_top: usize,
    scroll_bottom: usize,
    pub scroll_enabled: bool,
}

impl Grid {
    pub fn packed(self) -> Self {
        Self { stride: self.cols, ..self }
    }

    pub fn new(rows: usize, cols: usize) -> Option<Self> {
        (rows != 0 && cols != 0 && rows.checked_mul(cols).is_some())
            .then(|| Self {
                rows, cols, stride: cols, row: 0, col: 0, background: BLANK, scroll_top: 0, scroll_bottom: rows - 1,
                scroll_enabled: false,
            })
    }

    pub fn subgrid(&self, rows: i32, cols: i32, row: i32, col: i32) -> Option<(Self, usize)> {
        let rows = usize::try_from(rows).ok()?;
        let cols = usize::try_from(cols).ok()?;
        let row = usize::try_from(row).ok()?;
        let col = usize::try_from(col).ok()?;
        let available_rows = self.rows.checked_sub(row)?;
        let available_cols = self.cols.checked_sub(col)?;
        let rows = if rows == 0 { available_rows } else { rows };
        let cols = if cols == 0 { available_cols } else { cols };
        if rows > available_rows || cols > available_cols {
            return None;
        }
        let mut grid = Self::new(rows, cols)?;
        grid.stride = self.stride;
        Some((grid, self.offset(row, col)))
    }

    pub fn offset(&self, row: usize, col: usize) -> usize {
        row * self.stride + col
    }

    pub fn storage_len(&self) -> usize {
        self.offset(self.rows - 1, self.cols)
    }

    pub fn row_range(&self, row: usize) -> Range<usize> {
        let start = self.offset(row, 0);
        start..start + self.cols
    }

    pub fn cursor_range(&self, count: i32) -> Range<usize> {
        let start = self.offset(self.row, self.col);
        let remaining = self.cols - self.col;
        let count = usize::try_from(count).unwrap_or(remaining).min(remaining);
        start..start + count
    }

    pub fn move_to(&mut self, row: usize, col: usize) -> bool {
        if row >= self.rows || col >= self.cols {
            return false;
        }
        self.row = row;
        self.col = col;
        true
    }

    pub fn set_scroll_region(&mut self, top: usize, bottom: usize) -> bool {
        if top > bottom || bottom >= self.rows {
            return false;
        }
        self.scroll_top = top;
        self.scroll_bottom = bottom;
        true
    }

    pub(super) fn scroll_top(&self) -> usize {
        self.scroll_top
    }

    pub(super) fn scroll_bottom(&self) -> usize {
        self.scroll_bottom
    }

    pub fn scroll(&self, cells: &mut [Cell], lines: i32, dirty: &mut Range<usize>) -> bool {
        if !self.scroll_enabled {
            return false;
        }
        if lines == 0 {
            return true;
        }
        let rows = self.scroll_top..self.scroll_bottom + 1;
        self.shift_rows(cells, rows.clone(), lines.unsigned_abs() as usize, lines < 0);
        mark_dirty(dirty, rows);
        true
    }

    pub fn edit_lines(&self, cells: &mut [Cell], lines: i32) -> Range<usize> {
        if lines == 0 {
            return 0..0;
        }
        let rows = self.row..self.rows;
        self.shift_rows(cells, rows.clone(), lines.unsigned_abs() as usize, lines > 0);
        rows
    }

    fn shift_rows(&self, cells: &mut [Cell], rows: Range<usize>, count: usize, down: bool) {
        let count = count.min(rows.len());
        if !down {
            for row in rows.start..rows.end - count {
                cells.copy_within(self.row_range(row + count), self.offset(row, 0));
            }
            self.fill_rows(cells, rows.end - count..rows.end);
        } else {
            for row in (rows.start + count..rows.end).rev() {
                cells.copy_within(self.row_range(row - count), self.offset(row, 0));
            }
            self.fill_rows(cells, rows.start..rows.start + count);
        }
    }

    fn fill_rows(&self, cells: &mut [Cell], rows: Range<usize>) {
        for row in rows {
            cells[self.row_range(row)].fill(Cell::narrow(self.background));
        }
    }

    fn advance_line(&mut self, cells: &mut [Cell], dirty: &mut Range<usize>) -> bool {
        if self.row != self.scroll_bottom {
            return self.move_to(self.row + 1, 0);
        }
        if !self.scroll(cells, 1, dirty) {
            return false;
        }
        self.col = 0;
        true
    }

    pub fn clear_from_cursor(&self, cells: &mut [Cell], to_bottom: bool, dirty: &mut Range<usize>) {
        let end = if to_bottom { self.rows } else { self.row + 1 };
        cells[self.offset(self.row, self.col)..self.offset(self.row, self.cols)].fill(Cell::narrow(self.background));
        self.fill_rows(cells, self.row + 1..end);
        mark_dirty(dirty, self.row..end);
    }

    pub fn apply_background(&self, cells: &mut [Cell], old: u32, dirty: &mut Range<usize>) {
        let old_attributes = old & !(0xff | COLOR_MASK);
        let new_attributes = self.background & !(0xff | COLOR_MASK);
        for row in 0..self.rows {
            for cell in &mut cells[self.row_range(row)] {
                let character = if !cell.is_wide() && cell.packed as u8 == old as u8 { self.background as u8 } else { cell.packed as u8 };
                let mut next = (cell.packed & !0xff & !old_attributes) | new_attributes | u32::from(character);
                if next & COLOR_MASK == old & COLOR_MASK {
                    next &= !COLOR_MASK;
                }
                cell.packed = with_color_fallback(next, self.background);
            }
        }
        *dirty = 0..self.rows;
    }

    pub fn put(&mut self, cells: &mut [Cell], cell: u32, dirty: &mut Range<usize>) -> bool {
        match cell as u8 {
            b'\r' => self.col = 0,
            8 => self.col = self.col.saturating_sub(1),
            b'\n' => {
                self.clear_from_cursor(cells, false, dirty);
                return self.advance_line(cells, dirty);
            }
            b'\t' => {
                let spaces = 8 - self.col % 8;
                return (0..spaces).all(|_| self.put(cells, (cell & !0xff) | BLANK, dirty));
            }
            b' '..=b'~' => {
                return self.put_cell(cells, Cell::narrow(cell), dirty);
            }
            _ => return false,
        }
        true
    }

    pub fn put_cell(&mut self, cells: &mut [Cell], cell: Cell, dirty: &mut Range<usize>) -> bool {
        cells[self.offset(self.row, self.col)] = self.render_cell(cell);
        mark_dirty(dirty, self.row..self.row + 1);
        self.move_to(self.row, self.col + 1) || self.advance_line(cells, dirty)
    }

    pub(super) fn render_cell(&self, mut cell: Cell) -> Cell {
        cell.packed = self.render(cell.packed);
        cell
    }

    pub(super) fn render(&self, cell: u32) -> u32 {
        let background = self.background & !COLOR_MASK;
        let cell = if cell as u8 == b' ' {
            (cell & !0xff) | background
        } else {
            cell | (background & !0xff)
        };
        with_color_fallback(cell, self.background)
    }

    pub fn delete_cell(&self, cells: &mut [Cell]) {
        let start = self.offset(self.row, self.col);
        let end = self.row_range(self.row).end;
        cells.copy_within(start + 1..end, start);
        cells[end - 1] = Cell::narrow(self.background);
    }

    pub fn insert_display_cell(&mut self, cells: &mut [Cell], cell: Cell, dirty: &mut Range<usize>) -> bool {
        let cursor = (self.row, self.col);
        let ok = self.insert_and_advance(cells, cell, dirty);
        (self.row, self.col) = cursor;
        ok
    }

    pub fn insert_text(
        &mut self, cells: &mut [Cell], dirty: &mut Range<usize>, mut next: impl FnMut() -> Result<Option<Cell>, ()>,
    ) -> bool {
        let cursor = (self.row, self.col);
        let ok = loop {
            if self.col == self.cols {
                break true;
            }
            match next() {
                Ok(Some(cell)) => {
                    if !self.insert_and_advance(cells, cell, dirty) {
                        break false;
                    }
                }
                Ok(None) => break true,
                Err(()) => break false,
            }
        };
        (self.row, self.col) = cursor;
        ok
    }

    fn insert_and_advance(&mut self, cells: &mut [Cell], cell: Cell, dirty: &mut Range<usize>) -> bool {
        let byte = cell.packed as u8;
        let attributes = cell.packed & !0xff;
        let blanks = [Cell::narrow(attributes | BLANK); 8];
        let caret = [Cell::narrow(attributes | u32::from(b'^')), Cell::narrow(attributes | u32::from(byte ^ 0x40))];
        let insert = match byte {
            _ if cell.is_wide() => core::slice::from_ref(&cell),
            8 => {
                self.col = self.col.saturating_sub(1);
                return true;
            }
            b'\r' => {
                self.col = 0;
                return true;
            }
            b'\n' => {
                self.clear_from_cursor(cells, false, dirty);
                return self.advance_line(cells, dirty);
            }
            b'\t' => &blanks[..8 - self.col % 8],
            b' '..=b'~' => core::slice::from_ref(&cell),
            0..=31 | 127 => &caret,
            _ => return false,
        };
        let count = insert.len().min(self.cols - self.col);
        let start = self.offset(self.row, self.col);
        let end = self.row_range(self.row).end;
        cells.copy_within(start..end - count, start + count);
        for (target, cell) in cells[start..start + count].iter_mut().zip(insert) {
            *target = self.render_cell(*cell);
        }
        self.col += count;
        mark_dirty(dirty, self.row..self.row + 1);
        true
    }
}

fn mark_dirty(dirty: &mut Range<usize>, rows: Range<usize>) {
    if dirty.is_empty() {
        *dirty = rows;
    } else {
        dirty.start = dirty.start.min(rows.start);
        dirty.end = dirty.end.max(rows.end);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inserting_newline_clears_and_scrolls_without_moving_cursor() {
        let mut grid = Grid::new(2, 4).unwrap();
        let mut cells = b"abcdEFGH".map(|byte| Cell::narrow(u32::from(byte)));
        grid.background = u32::from(b'.');
        grid.scroll_enabled = true;
        assert!(grid.move_to(1, 2));
        let mut dirty = 0..0;
        assert!(grid.insert_display_cell(&mut cells, Cell::narrow(u32::from(b'\n')), &mut dirty));
        assert_eq!(cells, b"EF......".map(|byte| Cell::narrow(u32::from(byte))));
        assert_eq!((grid.row, grid.col), (1, 2));
        assert_eq!(dirty, 0..2);
    }

    #[test]
    fn strided_subgrid_scroll_and_clear_preserve_neighbor_cells() {
        let parent = Grid::new(3, 4).unwrap();
        let mut cells = b"LabRLcdRLefR".map(|byte| Cell::narrow(u32::from(byte)));
        let (mut child, start) = parent.subgrid(0, 2, 0, 1).unwrap();
        let mut dirty = 0..0;
        {
            let view = &mut cells[start..start + child.storage_len()];
            child.background = u32::from(b'.');
            child.scroll_enabled = true;
            assert!(child.scroll(view, 1, &mut dirty));
            assert!(child.scroll(view, -1, &mut dirty));
            assert!(child.move_to(1, 1));
            child.clear_from_cursor(view, false, &mut dirty);
        }
        assert_eq!(cells, b"L..RLc.RLefR".map(|byte| Cell::narrow(u32::from(byte))));
        assert_eq!(dirty, 0..3);
    }

    #[test]
    fn viewport_normalizes_origins_and_checks_both_rectangles() {
        let mut pad = Grid::new(30, 100).unwrap();
        let screen = Grid::new(24, 80).unwrap();
        let view = Viewport::new(pad, screen, [-1, 97, 21, -1, 23, 2]).unwrap();
        assert_eq!((view.source, view.target, view.rows, view.cols), ((0, 97), (21, 0), 3, 3));
        assert_eq!(view.map_cursor(pad), None);
        assert!(pad.move_to(2, 99));
        assert_eq!(view.map_cursor(pad), Some((23, 2)));
        assert!(Viewport::new(pad, screen, [0, 97, 21, 0, 23, 3]).is_none());
        assert!(Viewport::new(pad, screen, [0, 0, 21, 0, 20, 2]).is_none());
        assert!(Viewport::new(pad, screen, [0, 0, 21, 0, 24, 2]).is_none());
    }

    #[test]
    fn background_updates_rendition_and_fills_gaps() {
        let mut grid = Grid::new(2, 3).unwrap();
        let mut cells = [BLANK_CELL; 6];
        let mut dirty = 0..0;
        grid.background = u32::from(b'.') | 0x100;
        assert!(grid.put(&mut cells, BLANK, &mut dirty));
        assert!(grid.put(&mut cells, u32::from(b'X') | 0x200, &mut dirty));
        assert_eq!(cells.map(Cell::legacy), [0x12e, 0x358, BLANK, BLANK, BLANK, BLANK]);
        grid.clear_from_cursor(&mut cells, true, &mut dirty);
        assert_eq!((grid.row, grid.col), (0, 2));
        let old = grid.background;
        grid.background = u32::from(b'-') | 0x400;
        grid.apply_background(&mut cells, old, &mut dirty);
        assert_eq!(cells.map(Cell::legacy), [0x42d, 0x658, 0x42d, 0x42d, 0x42d, 0x42d]);
        grid.scroll_enabled = true;
        assert!(grid.scroll(&mut cells, -1, &mut dirty));
        assert_eq!(cells.map(Cell::legacy), [0x42d, 0x42d, 0x42d, 0x42d, 0x658, 0x42d]);
        assert_eq!(dirty, 0..2);
    }

    #[test]
    fn edges_do_not_move_the_cursor_outside_the_window() {
        let mut grid = Grid::new(2, 2).unwrap();
        let mut cells = [BLANK_CELL; 4];
        let mut dirty = 0..0;
        for byte in b"abc" {
            assert!(grid.put(&mut cells, u32::from(*byte), &mut dirty));
        }
        assert!(!grid.put(&mut cells, u32::from(b'd'), &mut dirty));
        assert_eq!(cells.map(Cell::legacy), [97, 98, 99, 100]);
        assert_eq!((grid.row, grid.col), (1, 1));
        assert!(!grid.move_to(1, 2));
        assert!(!grid.put(&mut cells, u32::from(b'\n'), &mut dirty));
        assert_eq!(cells.map(Cell::legacy), [97, 98, 99, BLANK]);
    }

    #[test]
    fn scrolling_moves_only_the_selected_rows_and_marks_them_dirty() {
        let mut grid = Grid::new(4, 2).unwrap();
        let mut cells = [65, 66, 67, 68, 69, 70, 71, 72].map(Cell::narrow);
        let mut dirty = 0..0;
        assert!(grid.set_scroll_region(1, 2));
        assert!(!grid.set_scroll_region(2, 1));
        assert!(!grid.scroll(&mut cells, 1, &mut dirty));
        assert!(grid.move_to(2, 1));
        grid.scroll_enabled = true;
        assert!(grid.put(&mut cells, 90, &mut dirty));
        assert_eq!(cells.map(Cell::legacy), [65, 66, 69, 90, BLANK, BLANK, 71, 72]);
        assert_eq!(dirty, 1..3);
        assert_eq!((grid.row, grid.col), (2, 0));
        assert!(grid.scroll(&mut cells, -1, &mut dirty));
        assert_eq!(cells.map(Cell::legacy), [65, 66, BLANK, BLANK, 69, 90, 71, 72]);
        assert_eq!((grid.row, grid.col), (2, 0));
        assert!(grid.scroll(&mut cells, i32::MIN, &mut dirty));
        assert_eq!(cells.map(Cell::legacy), [65, 66, BLANK, BLANK, BLANK, BLANK, 71, 72]);
    }
}
