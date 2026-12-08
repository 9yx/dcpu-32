use core::cell::OnceCell;

use dcpu32_gpi::pointer::{DESKTOP_MASK_BYTES, DESKTOP_POINTER_SIDE, SPTR_ARROW};
use crate::{EINVAL, EOVERFLOW};

use super::{pm_queue::pointer::{PointerShape, SHARED_POINTER, SYSTEM_POINTER}, FrameSink, HGC_HEIGHT, HGC_WIDTH};

const SIDE: i32 = DESKTOP_POINTER_SIDE as i32;
const SAVED_BYTES: usize = SIDE as usize / 8 + 1;

enum Selection {
    Default,
    Hidden,
    System(u32, PointerShape),
    Application { owner: u32, local: u32, shared: u32, shape: PointerShape },
}

pub(super) struct DesktopPointer {
    selection: Selection,
    default_shape: OnceCell<Option<PointerShape>>,
    // Outer None follows the window manager. An explicit None hides the device shape.
    device_shape: Option<Option<PointerShape>>,
    generation: u32,
}

impl DesktopPointer {
    pub(super) const fn new() -> Self {
        Self { selection: Selection::Default, default_shape: OnceCell::new(), device_shape: None, generation: 0 }
    }

    pub(super) fn reset(&mut self) {
        self.selection = Selection::Default;
        self.device_shape = None;
    }

    pub(super) fn detach(&mut self, process: u32) {
        if let Selection::Application { owner, .. } = &mut self.selection {
            if *owner == process { *owner = 0; }
        }
    }

    pub(super) fn handle(&self, process: u32) -> u32 {
        match self.selection {
            Selection::Default => SYSTEM_POINTER | SPTR_ARROW as u32,
            Selection::Hidden => 0,
            Selection::System(handle, _) => handle,
            Selection::Application { owner, local, shared, .. } => {
                if owner == process { local } else { shared }
            }
        }
    }

    pub(super) fn set_device_shape(&mut self, shape: Option<PointerShape>) {
        self.device_shape = Some(shape);
    }

    pub(super) fn shape(&self) -> Option<PointerShape> {
        if let Some(shape) = self.device_shape { return shape; }
        match self.selection {
            Selection::Default => *self.default_shape.get_or_init(|| PointerShape::system(SPTR_ARROW)),
            Selection::Hidden => None,
            Selection::System(_, shape) | Selection::Application { shape, .. } => Some(shape),
        }
    }

    pub(super) fn shared_shape(&self, handle: u32) -> Option<PointerShape> {
        match self.selection {
            Selection::Application { shared, shape, .. } if shared == handle => Some(shape),
            _ => None,
        }
    }

    pub(super) fn set(&mut self, process: u32, handle: u32, shape: Option<PointerShape>) -> Result<(), u32> {
        if let Some(shape) = shape {
            if handle == 0 || handle >= SHARED_POINTER { return Err(EINVAL); }
            if matches!(self.selection, Selection::Application { owner, local, shape: current, .. }
                if owner == process && local == handle && current == shape)
            {
                self.device_shape = None;
                return Ok(());
            }
            self.generation = self.generation.checked_add(1)
                .filter(|&value| value < SHARED_POINTER).ok_or(EOVERFLOW)?;
            self.selection = Selection::Application {
                owner: process, local: handle, shared: SHARED_POINTER | self.generation, shape,
            };
        } else if handle != self.handle(process) && self.shared_shape(handle).is_none() {
            self.selection = if handle == 0 {
                Selection::Hidden
            } else if handle & SYSTEM_POINTER != 0 {
                let id = i16::try_from(handle & !SYSTEM_POINTER).map_err(|_| EINVAL)?;
                Selection::System(handle, PointerShape::system(id).ok_or(EINVAL)?)
            } else {
                return Err(EINVAL);
            };
        }
        self.device_shape = None;
        Ok(())
    }
}

pub(super) struct PointerOverlay {
    first_row: usize,
    first_byte: usize,
    width: usize,
    rows: usize,
    saved: [[u8; SAVED_BYTES]; SIDE as usize],
}

impl PointerOverlay {
    pub(super) fn bounds(&self) -> [i32; 4] {
        [
            (self.first_byte * 8) as i32,
            self.first_row as i32,
            ((self.first_byte + self.width) * 8) as i32,
            (self.first_row + self.rows) as i32,
        ]
    }

    pub(super) fn compose(display: &mut impl FrameSink, [x, y]: [i32; 2], shape: &PointerShape) -> Option<Self> {
        let left = x - i32::from(shape.hotspot[0]);
        let top = y - (SIDE - 1 - i32::from(shape.hotspot[1]));
        let (start_x, end_x) = (left.max(0), (left + SIDE).min(HGC_WIDTH as i32));
        let (start_y, end_y) = (top.max(0), (top + SIDE).min(HGC_HEIGHT as i32));
        if end_x <= start_x || end_y <= start_y { return None; }
        let first = start_x as usize / 8;
        let end = (end_x as usize).div_ceil(8);
        let source_x = first as i32 * 8 - left;
        let first_source_byte = source_x.div_euclid(8);
        let shift = source_x.rem_euclid(8) as u32;
        let (and_mask, xor_mask) = shape.masks.split_at(DESKTOP_MASK_BYTES);
        let mut overlay = Self {
            first_row: start_y as usize, first_byte: first, width: end - first,
            rows: (end_y - start_y) as usize, saved: [[0; SAVED_BYTES]; SIDE as usize],
        };
        for y in start_y..end_y {
            let saved = &mut overlay.saved[(y - start_y) as usize];
            display.read_visible_span(y as usize, first, &mut saved[..overlay.width]);
            let mut row = *saved;
            let source_y = (SIDE - 1 - (y - top)) as usize;
            let stride = DESKTOP_POINTER_SIDE / 8;
            let source_row = source_y * stride..(source_y + 1) * stride;
            let and_row = &and_mask[source_row.clone()];
            let xor_row = &xor_mask[source_row];
            for (index, pixels) in row[..overlay.width].iter_mut().enumerate() {
                let source_byte = first_source_byte + index as i32;
                let keep = aligned_mask_byte(and_row, source_byte, shift, u8::MAX);
                let flip = aligned_mask_byte(xor_row, source_byte, shift, 0);
                *pixels = (*pixels & keep) ^ flip;
            }
            display.write_visible_span(y as usize, first, &row[..overlay.width]);
        }
        Some(overlay)
    }

    pub(super) fn erase(self, display: &mut impl FrameSink) {
        for (index, saved) in self.saved[..self.rows].iter().enumerate() {
            display.write_visible_span(self.first_row + index, self.first_byte, &saved[..self.width]);
        }
    }
}

fn aligned_mask_byte(row: &[u8], index: i32, shift: u32, transparent: u8) -> u8 {
    let byte = |index| row.get(index as usize).copied().unwrap_or(transparent);
    let pair = u16::from_be_bytes([byte(index), byte(index + 1)]);
    ((pair << shift) >> 8) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_keep_uncovered_pels_at_every_alignment() {
        let row = [0x82, 0x4c, 0xe9, 0x53];
        for transparent in [0, u8::MAX] {
            for start in -7i32..SIDE {
                let expected = (0..8).fold(0, |mask, bit| {
                    let pixel = start + bit;
                    let set = if (0..SIDE).contains(&pixel) {
                        row[pixel as usize / 8] >> (7 - pixel % 8) & 1
                    } else {
                        transparent & 1
                    };
                    (mask << 1) | set
                });
                assert_eq!(
                    aligned_mask_byte(&row, start.div_euclid(8), start.rem_euclid(8) as u32, transparent),
                    expected,
                    "mask at bit {start}, outside fill {transparent}",
                );
            }
        }
    }
}
