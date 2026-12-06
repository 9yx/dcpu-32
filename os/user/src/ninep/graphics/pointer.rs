use dcpu32_gpi::pointer::{DESKTOP_MASK_BYTES, DESKTOP_POINTER_SIDE, SPTR_ARROW};
use crate::{EINVAL, EOVERFLOW};

use super::{pm_queue::pointer::{PointerShape, SHARED_POINTER, SYSTEM_POINTER}, FrameSink, HGC_HEIGHT, HGC_STRIDE, HGC_WIDTH};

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
    generation: u32,
}

impl DesktopPointer {
    pub(super) const fn new() -> Self {
        Self { selection: Selection::Default, generation: 0 }
    }

    pub(super) fn reset(&mut self) {
        self.selection = Selection::Default;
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

    pub(super) fn shape(&self) -> Option<PointerShape> {
        match self.selection {
            Selection::Default => PointerShape::system(SPTR_ARROW),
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
    pub(super) fn compose(display: &mut impl FrameSink, [x, y]: [i32; 2], shape: &PointerShape) -> Option<Self> {
        let left = x - i32::from(shape.hotspot[0]);
        let top = y - (SIDE - 1 - i32::from(shape.hotspot[1]));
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
            let source_y = (SIDE - 1 - (y - top)) as usize;
            for x in start_x..end_x {
                let source_x = (x - left) as usize;
                let source_bit = 0x80 >> (source_x % 8);
                let source = source_y * (DESKTOP_POINTER_SIDE / 8) + source_x / 8;
                let keep = shape.masks[source] & source_bit != 0;
                let flip = shape.masks[DESKTOP_MASK_BYTES + source] & source_bit != 0;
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
