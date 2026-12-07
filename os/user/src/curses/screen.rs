//! Terminal-independent geometry and cell editing.

use core::ops::Range;

pub const BLANK: u32 = b' ' as u32;
pub(super) const COLOR_MASK: u32 = 0x7fff_0000;
pub(super) const COMPLEX_CHARACTERS: usize = 6;
pub(super) const WIDE_LEAD: u32 = 1 << 13;
pub(super) const WIDE_TRAIL: u32 = 1 << 14;
pub(super) const WIDTH_MASK: u32 = WIDE_LEAD | WIDE_TRAIL;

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
            (self.packed & !WIDTH_MASK) | u32::from(u8::try_from(self.text[0]).unwrap_or(b'?'))
        } else {
            self.packed & !WIDTH_MASK
        }
    }

    pub fn columns(&self) -> usize {
        if self.packed & WIDE_LEAD != 0 { 2 } else { 1 }
    }

    pub fn is_trail(&self) -> bool {
        self.packed & WIDE_TRAIL != 0
    }

    pub fn same_glyph(&self, other: &Self) -> bool {
        (self.packed & (WIDTH_MASK | 0xff)) == (other.packed & (WIDTH_MASK | 0xff))
            && (!self.is_wide() && !other.is_wide() || self.text == other.text)
    }

    pub fn with_glyph(mut self, source: Self) -> Self {
        let glyph = WIDTH_MASK | 0xff;
        self.packed = (self.packed & !glyph) | (source.packed & glyph);
        self.text = source.text;
        self
    }
}

pub(super) const BLANK_CELL: Cell = Cell::narrow(BLANK);
const TRAIL_CELL: Cell = Cell::narrow(WIDE_TRAIL);

pub(super) struct CellWrite {
    pub completed: bool,
    pub position: Option<(usize, usize)>,
    pub scrolled: usize,
}

pub(super) fn logical_cell(row: &[Cell], col: usize, background: Cell) -> Cell {
    let cell = row[col];
    if cell.is_trail() {
        if col == 0 || row[col - 1].columns() != 2 { return background; }
    } else if cell.columns() == 2 && !row.get(col + 1).is_some_and(Cell::is_trail) {
        return background;
    }
    cell
}

pub(super) fn clear_split_pairs(row: &mut [Cell], start: usize, end: usize, background: Cell) {
    if start > 0 && start < row.len() && row[start].is_trail() && row[start - 1].columns() == 2 {
        row[start - 1] = background;
    }
    if end > 0 && end < row.len() && row[end - 1].columns() == 2 && row[end].is_trail() {
        row[end] = background;
    }
}

pub(super) fn stage_columns(row: &mut [Cell], col: usize, source: &[Cell], background: Cell) {
    clear_split_pairs(row, col, col + source.len(), BLANK_CELL);
    let target = &mut row[col..col + source.len()];
    target.copy_from_slice(source);
    for (index, cell) in target.iter_mut().enumerate() {
        if cell.packed & WIDTH_MASK != 0 {
            *cell = logical_cell(source, index, background);
        }
    }
}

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
    pub(super) background: Cell,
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
                rows, cols, stride: cols, row: 0, col: 0, background: BLANK_CELL, scroll_top: 0, scroll_bottom: rows - 1,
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
                self.move_row(cells, row + count, row);
            }
            self.fill_rows(cells, rows.end - count..rows.end);
        } else {
            for row in (rows.start + count..rows.end).rev() {
                self.move_row(cells, row - count, row);
            }
            self.fill_rows(cells, rows.start..rows.start + count);
        }
    }

    fn move_row(&self, cells: &mut [Cell], from: usize, to: usize) {
        cells.copy_within(self.row_range(from), self.offset(to, 0));
        let line = &mut cells[self.row_range(to)];
        let background = self.background;
        if line[0].is_trail() { line[0] = background; }
        if line[self.cols - 1].columns() == 2 { line[self.cols - 1] = background; }
    }

    fn fill_rows(&self, cells: &mut [Cell], rows: Range<usize>) {
        for row in rows {
            cells[self.row_range(row)].fill(self.background);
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
        let row = &mut cells[self.row_range(self.row)];
        let background = self.background;
        clear_split_pairs(row, self.col, self.cols, background);
        row[self.col..].fill(background);
        self.fill_rows(cells, self.row + 1..end);
        mark_dirty(dirty, self.row..end);
    }

    pub fn apply_background(&self, cells: &mut [Cell], old: Cell, dirty: &mut Range<usize>) {
        let old_attributes = old.packed & !(0xff | COLOR_MASK);
        let new_attributes = self.background.packed & !(0xff | COLOR_MASK);
        for row in 0..self.rows {
            for cell in &mut cells[self.row_range(row)] {
                if cell.is_trail() { continue; }
                if cell.same_glyph(&old) {
                    *cell = cell.with_glyph(self.background);
                }
                let mut next = (cell.packed & !old_attributes) | new_attributes;
                if next & COLOR_MASK == old.packed & COLOR_MASK {
                    next &= !COLOR_MASK;
                }
                cell.packed = with_color_fallback(next, self.background.packed);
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
        self.place_cell(cells, cell, dirty).completed
    }

    pub fn place_cell(&mut self, cells: &mut [Cell], cell: Cell, dirty: &mut Range<usize>) -> CellWrite {
        let mut result = CellWrite { completed: false, position: None, scrolled: 0 };
        let width = cell.columns();
        if width > self.cols {
            return result;
        }
        if self.col + width > self.cols {
            self.clear_from_cursor(cells, false, dirty);
            let row = self.row;
            if !self.advance_line(cells, dirty) { return result; }
            result.scrolled += usize::from(self.row == row);
        }
        self.write_cell(cells, self.row, self.col, self.render_cell(cell));
        mark_dirty(dirty, self.row..self.row + 1);
        let (row, col) = (self.row, self.col);
        result.position = Some((row, col));
        if self.move_to(row, col + width) {
            result.completed = true;
        } else if self.advance_line(cells, dirty) {
            result.completed = true;
            if self.row == row {
                result.scrolled += 1;
                result.position = (row > self.scroll_top).then(|| (row - 1, col));
            }
        }
        result
    }

    pub fn write_cell(&self, cells: &mut [Cell], row: usize, col: usize, cell: Cell) {
        let row = &mut cells[self.row_range(row)];
        let width = cell.columns();
        clear_split_pairs(row, col, col + width, self.background);
        row[col] = cell;
        if width == 2 { row[col + 1] = TRAIL_CELL; }
    }

    pub(super) fn render_cell(&self, mut cell: Cell) -> Cell {
        if cell.same_glyph(&BLANK_CELL) {
            cell = cell.with_glyph(self.background);
        }
        cell.packed = with_color_fallback(cell.packed | (self.background.packed & !(0xff | COLOR_MASK)),
            self.background.packed);
        cell
    }

    pub fn delete_cell(&self, cells: &mut [Cell]) {
        let row = &mut cells[self.row_range(self.row)];
        let background = self.background;
        let mut start = self.col;
        if logical_cell(row, start, background).is_trail() { start -= 1; }
        let width = logical_cell(row, start, background).columns();
        row.copy_within(start + width.., start);
        row[self.cols - width..].fill(background);
    }

    pub fn insert_display_cell(&mut self, cells: &mut [Cell], cell: Cell, dirty: &mut Range<usize>) -> bool {
        let cursor = (self.row, self.col);
        self.start_of_character(cells);
        let ok = self.insert_and_advance(cells, cell, dirty);
        (self.row, self.col) = cursor;
        ok
    }

    pub fn insert_text(
        &mut self, cells: &mut [Cell], dirty: &mut Range<usize>, mut next: impl FnMut() -> Result<Option<Cell>, ()>,
    ) -> bool {
        let cursor = (self.row, self.col);
        self.start_of_character(cells);
        let ok = loop {
            if self.col == self.cols {
                break true;
            }
            match next() {
                Ok(Some(cell)) if cell.columns() > self.cols - self.col => break true,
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

    fn start_of_character(&mut self, cells: &[Cell]) {
        let line = &cells[self.row_range(self.row)];
        if logical_cell(line, self.col, self.background).is_trail() {
            self.col -= 1;
        }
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
        let wide = cell.columns() == 2;
        let remaining = self.cols - self.col;
        if wide && remaining < 2 { return false; }
        let count = if wide { 2 } else { insert.len().min(remaining) };
        let row = &mut cells[self.row_range(self.row)];
        let background = self.background;
        if row[self.col].is_trail() {
            clear_split_pairs(row, self.col, self.col, background);
            row[self.col] = background;
        }
        let kept_end = self.cols - count;
        if kept_end > self.col && row[kept_end].is_trail() && row[kept_end - 1].columns() == 2 {
            row[kept_end - 1] = background;
        }
        row.copy_within(self.col..kept_end, self.col + count);
        for (target, cell) in row[self.col..self.col + count].iter_mut().zip(insert) {
            *target = self.render_cell(*cell);
        }
        if wide { row[self.col + 1] = TRAIL_CELL; }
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
        grid.background = Cell::narrow(u32::from(b'.'));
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
            child.background = Cell::narrow(u32::from(b'.'));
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
        grid.background = Cell::narrow(u32::from(b'.') | 0x100);
        assert!(grid.put(&mut cells, BLANK, &mut dirty));
        assert!(grid.put(&mut cells, u32::from(b'X') | 0x200, &mut dirty));
        assert_eq!(cells.map(Cell::legacy), [0x12e, 0x358, BLANK, BLANK, BLANK, BLANK]);
        grid.clear_from_cursor(&mut cells, true, &mut dirty);
        assert_eq!((grid.row, grid.col), (0, 2));
        let old = grid.background;
        grid.background = Cell::narrow(u32::from(b'-') | 0x400);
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
