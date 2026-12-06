use dcpu32_gpi::pointer::{arrow_mask, ARROW_HOTSPOT, ARROW_SIDE};

use super::{FrameSink, HGC_HEIGHT, HGC_STRIDE, HGC_WIDTH};

const SCALE: i32 = 2;
const SIDE: i32 = ARROW_SIDE * SCALE;
const SAVED_BYTES: usize = SIDE as usize / 8 + 1;

pub(super) struct PointerOverlay {
    first_row: usize,
    first_byte: usize,
    width: usize,
    rows: usize,
    saved: [[u8; SAVED_BYTES]; SIDE as usize],
}

impl PointerOverlay {
    pub(super) fn compose(display: &mut impl FrameSink, [x, y]: [i32; 2]) -> Option<Self> {
        let left = x - ARROW_HOTSPOT.x * SCALE;
        let top = y - (SIDE - 1 - ARROW_HOTSPOT.y * SCALE);
        let (start_x, end_x) = (left.max(0), (left + SIDE).min(HGC_WIDTH as i32));
        let (start_y, end_y) = (top.max(0), (top + SIDE).min(HGC_HEIGHT as i32));
        if end_x <= start_x || end_y <= start_y { return None; }
        let first = start_x as usize / 8;
        let end = (end_x as usize).div_ceil(8);
        let mut overlay = Self {
            first_row: start_y as usize, first_byte: first, width: end - first,
            rows: (end_y - start_y) as usize, saved: [[0; SAVED_BYTES]; SIDE as usize],
        };
        let mut row = [0; HGC_STRIDE];
        for y in start_y..end_y {
            display.read_visible_row(y as usize, &mut row);
            overlay.saved[(y - start_y) as usize][..end - first].copy_from_slice(&row[first..end]);
            let source_y = (SIDE - 1 - (y - top)) / SCALE;
            for x in start_x..end_x {
                let (keep, flip) = arrow_mask((x - left) / SCALE, source_y);
                let index = x as usize / 8;
                let bit = 0x80 >> (x % 8);
                if !keep { row[index] &= !bit; }
                if flip { row[index] ^= bit; }
            }
            display.write_visible_row(y as usize, &row);
        }
        Some(overlay)
    }

    pub(super) fn erase(self, display: &mut impl FrameSink) {
        let mut row = [0; HGC_STRIDE];
        for (index, saved) in self.saved[..self.rows].iter().enumerate() {
            let y = self.first_row + index;
            display.read_visible_row(y, &mut row);
            row[self.first_byte..self.first_byte + self.width].copy_from_slice(&saved[..self.width]);
            display.write_visible_row(y, &row);
        }
    }
}
