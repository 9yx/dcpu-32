//! IBM 4201 raster pages for the direct printer device.

use core::cell::{Cell, RefCell};

pub const WIDTH: usize = 960;
pub const HEIGHT: usize = 792;
pub const PAGE_PELS: usize = WIDTH * HEIGHT;
// Includes every full-width band and the longest 16-bit paper feed.
pub const PAGE_BYTES: usize = 100 * 1024;

const RESET: &[u8] = b"\x1b5\0\x1b4\x1bC\0\x0b\x12\x1bR\x1bX\x01\xff\r\x1bU\0\x1bF\x1bH\x1bT\x1b_\0\x1b-\0";
const GRAPHICS_SETUP: &[u8] = b"\x1bI\0\x1bC\0\x0b";

pub(crate) struct RasterPrinter<'a> {
    pub(crate) pels: &'a [Cell<u8>],
    encoded: RefCell<&'a mut [u8]>,
}

impl<'a> RasterPrinter<'a> {
    pub(crate) fn new(pels: &'a mut [u8], encoded: &'a mut [u8]) -> Option<Self> {
        let pels = Cell::from_mut(pels.get_mut(..PAGE_PELS)?).as_slice_of_cells();
        Some(Self { pels, encoded: RefCell::new(encoded) })
    }

    pub(crate) fn clear(&self) {
        for pel in self.pels {
            pel.set(0);
        }
    }

    pub(crate) fn emit(&self, port: impl FnOnce(&[u8]) -> bool) -> Option<()> {
        let mut encoded = self.encoded.try_borrow_mut().ok()?;
        let mut output = PageOutput { storage: &mut encoded, len: 0 };
        output.append(RESET)?;
        output.append(GRAPHICS_SETUP)?;
        // The build 4.99 driver uses 783 as the initial vertical origin.
        let mut previous = 783_i32;
        let mut columns = [0; WIDTH];
        for y in (0..HEIGHT).step_by(8).rev() {
            columns.fill(0);
            for bit in 0..8 {
                let row = (HEIGHT - 1 - y - bit) * WIDTH;
                for (column, pel) in columns.iter_mut().zip(&self.pels[row..row + WIDTH]) {
                    *column |= u8::from(pel.get() != 0) << bit;
                }
            }
            if let Some(last) = columns.iter().rposition(|&column| column != 0) {
                let count = last + 1;
                output.append(b"\r")?;
                output.feed(previous - y as i32)?;
                output.append(b"\x1bL")?;
                output.append(&(count as u16).to_le_bytes())?;
                output.append(&columns[..count])?;
                previous = y as i32;
            }
        }
        output.feed(previous)?;
        output.append(b"\x0c")?;
        output.append(RESET)?;
        if !port(&output.storage[..output.len]) {
            return None;
        }
        self.clear();
        Some(())
    }
}

struct PageOutput<'a> {
    storage: &'a mut [u8],
    len: usize,
}

impl PageOutput<'_> {
    fn append(&mut self, bytes: &[u8]) -> Option<()> {
        let end = self.len.checked_add(bytes.len())?;
        self.storage.get_mut(self.len..end)?.copy_from_slice(bytes);
        self.len = end;
        Some(())
    }

    fn feed(&mut self, pels: i32) -> Option<()> {
        let mut ticks = (3 * pels) as u16;
        while ticks != 0 {
            let count = ticks.min(255);
            self.append(&[0x1b, b'J', count as u8])?;
            ticks -= count;
        }
        Some(())
    }
}
