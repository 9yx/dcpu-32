//! Terminal-independent geometry and byte-cell editing.

pub const BLANK: u32 = b' ' as u32;

#[derive(Clone, Copy)]
pub struct Grid {
    pub rows: usize,
    pub cols: usize,
    pub row: usize,
    pub col: usize,
}

impl Grid {
    pub fn new(rows: usize, cols: usize) -> Option<Self> {
        (rows != 0 && cols != 0 && rows.checked_mul(cols).is_some())
            .then_some(Self { rows, cols, row: 0, col: 0 })
    }

    pub fn move_to(&mut self, row: usize, col: usize) -> bool {
        if row >= self.rows || col >= self.cols {
            return false;
        }
        self.row = row;
        self.col = col;
        true
    }

    pub fn put(&mut self, cells: &mut [u32], cell: u32) -> bool {
        let start = self.row * self.cols;
        match cell as u8 {
            b'\r' => self.col = 0,
            8 => self.col = self.col.saturating_sub(1),
            b'\n' => {
                cells[start + self.col..start + self.cols].fill(BLANK);
                return self.move_to(self.row + 1, 0);
            }
            b'\t' => {
                let spaces = 8 - self.col % 8;
                return (0..spaces).all(|_| self.put(cells, (cell & !0xff) | BLANK));
            }
            b' '..=b'~' => {
                cells[start + self.col] = cell;
                return self.move_to(self.row, self.col + 1) || self.move_to(self.row + 1, 0);
            }
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edges_do_not_move_the_cursor_outside_the_window() {
        let mut grid = Grid::new(2, 2).unwrap();
        let mut cells = [BLANK; 4];
        for byte in b"abc" {
            assert!(grid.put(&mut cells, u32::from(*byte)));
        }
        assert!(!grid.put(&mut cells, u32::from(b'd')));
        assert_eq!(cells, [97, 98, 99, 100]);
        assert_eq!((grid.row, grid.col), (1, 1));
        assert!(!grid.move_to(1, 2));
        assert!(!grid.put(&mut cells, u32::from(b'\n')));
        assert_eq!(cells, [97, 98, 99, BLANK]);
    }
}
