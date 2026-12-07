//! Terminal-independent geometry and byte-cell editing.

use core::ops::Range;

pub const BLANK: u32 = b' ' as u32;

#[derive(Clone, Copy)]
pub struct Grid {
    pub rows: usize,
    pub cols: usize,
    pub row: usize,
    pub col: usize,
    scroll_top: usize,
    scroll_bottom: usize,
    pub scroll_enabled: bool,
}

impl Grid {
    pub fn new(rows: usize, cols: usize) -> Option<Self> {
        (rows != 0 && cols != 0 && rows.checked_mul(cols).is_some())
            .then(|| Self {
                rows, cols, row: 0, col: 0, scroll_top: 0, scroll_bottom: rows - 1,
                scroll_enabled: false,
            })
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

    pub fn scroll(&self, cells: &mut [u32], lines: i32, dirty: &mut Range<usize>) -> bool {
        if !self.scroll_enabled {
            return false;
        }
        if lines == 0 {
            return true;
        }
        let rows = self.scroll_top..self.scroll_bottom + 1;
        let count = (lines.unsigned_abs() as usize).min(rows.len()) * self.cols;
        let region = &mut cells[rows.start * self.cols..rows.end * self.cols];
        let remaining = region.len() - count;
        if lines > 0 {
            region.copy_within(count.., 0);
            region[remaining..].fill(BLANK);
        } else {
            region.copy_within(..remaining, count);
            region[..count].fill(BLANK);
        }
        mark_dirty(dirty, rows);
        true
    }

    fn advance_line(&mut self, cells: &mut [u32], dirty: &mut Range<usize>) -> bool {
        if self.row != self.scroll_bottom {
            return self.move_to(self.row + 1, 0);
        }
        if !self.scroll(cells, 1, dirty) {
            return false;
        }
        self.col = 0;
        true
    }

    pub fn clear_from_cursor(&self, cells: &mut [u32], to_bottom: bool, dirty: &mut Range<usize>) {
        let end = if to_bottom { self.rows } else { self.row + 1 };
        cells[self.row * self.cols + self.col..end * self.cols].fill(BLANK);
        mark_dirty(dirty, self.row..end);
    }

    pub fn put(&mut self, cells: &mut [u32], cell: u32, dirty: &mut Range<usize>) -> bool {
        let start = self.row * self.cols;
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
                cells[start + self.col] = cell;
                mark_dirty(dirty, self.row..self.row + 1);
                return self.move_to(self.row, self.col + 1) || self.advance_line(cells, dirty);
            }
            _ => return false,
        }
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
    fn edges_do_not_move_the_cursor_outside_the_window() {
        let mut grid = Grid::new(2, 2).unwrap();
        let mut cells = [BLANK; 4];
        let mut dirty = 0..0;
        for byte in b"abc" {
            assert!(grid.put(&mut cells, u32::from(*byte), &mut dirty));
        }
        assert!(!grid.put(&mut cells, u32::from(b'd'), &mut dirty));
        assert_eq!(cells, [97, 98, 99, 100]);
        assert_eq!((grid.row, grid.col), (1, 1));
        assert!(!grid.move_to(1, 2));
        assert!(!grid.put(&mut cells, u32::from(b'\n'), &mut dirty));
        assert_eq!(cells, [97, 98, 99, BLANK]);
    }

    #[test]
    fn scrolling_moves_only_the_selected_rows_and_marks_them_dirty() {
        let mut grid = Grid::new(4, 2).unwrap();
        let mut cells = [65, 66, 67, 68, 69, 70, 71, 72];
        let mut dirty = 0..0;
        assert!(grid.set_scroll_region(1, 2));
        assert!(!grid.set_scroll_region(2, 1));
        assert!(!grid.scroll(&mut cells, 1, &mut dirty));
        assert!(grid.move_to(2, 1));
        grid.scroll_enabled = true;
        assert!(grid.put(&mut cells, 90, &mut dirty));
        assert_eq!(cells, [65, 66, 69, 90, BLANK, BLANK, 71, 72]);
        assert_eq!(dirty, 1..3);
        assert_eq!((grid.row, grid.col), (2, 0));
        assert!(grid.scroll(&mut cells, -1, &mut dirty));
        assert_eq!(cells, [65, 66, BLANK, BLANK, 69, 90, 71, 72]);
        assert_eq!((grid.row, grid.col), (2, 0));
        assert!(grid.scroll(&mut cells, i32::MIN, &mut dirty));
        assert_eq!(cells, [65, 66, BLANK, BLANK, BLANK, BLANK, 71, 72]);
    }
}
