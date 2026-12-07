//! Portable header for a Curses window snapshot. Cells follow in row order as
//! little-endian words. Format flags distinguish fixed and sparse Unicode data.

use super::screen::{Cell, Grid, Placement, Viewport, BLANK};

const MAGIC: &[u8; 8] = b"DC32WIN1";
pub(super) const HEADER_SIZE: usize = MAGIC.len() + 16 * 4;
const PAD: u32 = 1 << 0;
const VIEW: u32 = 1 << 1;
const SCROLL: u32 = 1 << 2;
pub(super) const KEYPAD: u32 = 1 << 3;
pub(super) const NO_ESCAPE_TIMEOUT: u32 = 1 << 4;
pub(super) const CLEAR: u32 = 1 << 5;
pub(super) const LEAVE_CURSOR: u32 = 1 << 6;
pub(super) const SYNC: u32 = 1 << 7;
pub(super) const PHYSICAL: u32 = 1 << 8;
pub(super) const IMMEDIATE: u32 = 1 << 9;
pub(super) const LINE_EDITS: u32 = 1 << 10;
pub(super) const NO_CHAR_EDITS: u32 = 1 << 11;
pub(super) const WIDE_CELLS: u32 = 1 << 12;
pub(super) const SPARSE_WIDE_CELLS: u32 = 1 << 13;
pub(super) const WIDE_BACKGROUND: u32 = 1 << 14;
const OPTIONS: u32 = KEYPAD | NO_ESCAPE_TIMEOUT | CLEAR | LEAVE_CURSOR | SYNC | PHYSICAL
    | IMMEDIATE | LINE_EDITS | NO_CHAR_EDITS | WIDE_CELLS | SPARSE_WIDE_CELLS | WIDE_BACKGROUND;

#[derive(Clone, Copy)]
pub(super) struct Snapshot {
    pub grid: Grid,
    pub placement: Placement,
    pub attributes: u32,
    pub timeout: i32,
    pub options: u32,
}

impl Snapshot {
    pub fn encode(&self) -> [u8; HEADER_SIZE] {
        let ((y, x), (py, px), (rows, cols), placement) = match self.placement {
            Placement::Window(y, x) => ((y, x), (0, 0), (0, 0), 0),
            Placement::Pad(None) => ((0, 0), (0, 0), (0, 0), PAD),
            Placement::Pad(Some(view)) => (view.target, view.source, (view.rows, view.cols), PAD | VIEW),
        };
        let flags = placement | self.options | if self.grid.scroll_enabled { SCROLL } else { 0 }
            | if self.grid.background.is_wide() { WIDE_BACKGROUND } else { 0 };
        let background = self.grid.background.packed | if self.grid.background.is_wide() { BLANK } else { 0 };
        let words = [
            self.grid.rows as u32, self.grid.cols as u32, self.grid.row as u32, self.grid.col as u32,
            background, self.grid.scroll_top() as u32, self.grid.scroll_bottom() as u32,
            self.attributes, self.timeout as u32, flags,
            y as u32, x as u32, py as u32, px as u32, rows as u32, cols as u32,
        ];
        let mut bytes = [0; HEADER_SIZE];
        bytes[..MAGIC.len()].copy_from_slice(MAGIC);
        for (destination, word) in bytes[MAGIC.len()..].chunks_exact_mut(4).zip(words) {
            destination.copy_from_slice(&word.to_le_bytes());
        }
        bytes
    }

    pub fn decode(bytes: &[u8; HEADER_SIZE], screen: Grid, area: Grid, rendition_mask: u32) -> Option<Self> {
        let values = bytes.strip_prefix(MAGIC)?;
        let mut words = [0; 16];
        for (word, source) in words.iter_mut().zip(values.chunks_exact(4)) {
            *word = u32::from_le_bytes(source.try_into().ok()?);
        }
        let [rows, cols, row, col, background, scroll_top, scroll_bottom, attributes, timeout, flags,
            y, x, py, px, view_rows, view_cols] = words;
        if rows > i32::MAX as u32 || cols > i32::MAX as u32
            || rows.checked_mul(cols)?.checked_mul(4)? > i32::MAX as u32
            || background & !(rendition_mask | 0xff) != 0 || !matches!(background as u8, b' '..=b'~')
            || flags & WIDE_BACKGROUND != 0 && background as u8 != b' '
            || attributes & !rendition_mask != 0
            || flags & !(PAD | VIEW | SCROLL | OPTIONS) != 0
            || flags & (PAD | PHYSICAL) == (PAD | PHYSICAL)
            || flags & (WIDE_CELLS | SPARSE_WIDE_CELLS) == (WIDE_CELLS | SPARSE_WIDE_CELLS)
        {
            return None;
        }
        let mut grid = Grid::new(rows as usize, cols as usize)?;
        if !grid.move_to(row as usize, col as usize)
            || !grid.set_scroll_region(scroll_top as usize, scroll_bottom as usize)
        {
            return None;
        }
        grid.background = Cell::narrow(background);
        grid.scroll_enabled = flags & SCROLL != 0;
        let bounds = if flags & PHYSICAL != 0 { screen } else { area };
        let placement = match flags & (PAD | VIEW) {
            0 if [py, px, view_rows, view_cols] == [0; 4] => {
                bounds.subgrid(rows as i32, cols as i32, i32::try_from(y).ok()?, i32::try_from(x).ok()?)?;
                Placement::Window(y as usize, x as usize)
            }
            PAD if [y, x, py, px, view_rows, view_cols] == [0; 6] => Placement::Pad(None),
            both if both == (PAD | VIEW) => {
                let viewport = [
                    py, px, y, x, y.checked_add(view_rows.checked_sub(1)?)?,
                    x.checked_add(view_cols.checked_sub(1)?)?,
                ];
                let [py, px, top, left, bottom, right] = viewport.map(|value| i32::try_from(value).ok());
                Placement::Pad(Some(Viewport::new(grid, bounds, [py?, px?, top?, left?, bottom?, right?])?))
            }
            _ => return None,
        };
        Some(Self { grid, placement, attributes, timeout: timeout as i32, options: flags & OPTIONS })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_snapshot_geometry_and_header() {
        let screen = Grid::new(24, 80).unwrap();
        let mut grid = Grid::new(5, 6).unwrap();
        assert!(grid.move_to(4, 5) && grid.set_scroll_region(1, 3));
        grid.scroll_enabled = true;
        let record = Snapshot { grid, placement: Placement::Window(2, 4), attributes: 0, timeout: -1, options: KEYPAD };
        let bytes = record.encode();
        let loaded = Snapshot::decode(&bytes, screen, screen, 0).unwrap();
        assert_eq!(loaded.placement.origin(), (2, 4));
        assert_eq!((loaded.grid.row, loaded.grid.col), (4, 5));
        assert_eq!((loaded.grid.scroll_top(), loaded.grid.scroll_bottom()), (1, 3));
        assert!(loaded.grid.scroll_enabled);
        assert_eq!((loaded.timeout, loaded.options), (-1, KEYPAD));
        let area = Grid::new(6, 80).unwrap();
        assert!(Snapshot::decode(&bytes, screen, area, 0).is_none());
        let physical = Snapshot { options: PHYSICAL, ..record }.encode();
        assert!(Snapshot::decode(&physical, screen, area, 0).is_some());
        let mut invalid = bytes;
        invalid[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(Snapshot::decode(&invalid, screen, screen, 0).is_none());
        invalid = bytes;
        invalid[0] = 0;
        assert!(Snapshot::decode(&invalid, screen, screen, 0).is_none());
    }
}
