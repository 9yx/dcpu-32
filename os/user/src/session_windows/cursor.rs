use crate::{EINVAL, ENOENT, EOVERFLOW};

pub const HALFTONE: u32 = 1;
pub const FRAME: u32 = 2;
pub const FLASH: u32 = 4;
pub const SET_POSITION: u32 = 0x8000;

#[derive(Clone, Copy)]
pub(crate) struct CursorShape {
    pub window: u32,
    pub bounds: [i32; 4],
    pub flags: u32,
    pub clip: Option<[i32; 4]>,
}

pub(crate) struct Cursor {
    shape: Option<(u32, CursorShape)>,
    level: u32,
    since: u64,
}

impl Cursor {
    pub const fn new() -> Self {
        Self { shape: None, level: 1, since: 0 }
    }

    pub fn shape(&self) -> Option<CursorShape> { self.shape.map(|(_, shape)| shape) }
    pub fn level(&self) -> u32 { self.level }

    pub fn translate(&mut self, window: u32, [dx, dy]: [i32; 2]) {
        if let Some((_, shape)) = self.shape.as_mut().filter(|(_, shape)| shape.window == window) {
            shape.bounds[0] = shape.bounds[0].saturating_add(dx);
            shape.bounds[1] = shape.bounds[1].saturating_add(dy);
        }
    }

    pub fn create(&mut self, queue: u32, mut shape: CursorShape, border: [i32; 2], now: u64) -> Result<(), u32> {
        if shape.flags & !(HALFTONE | FRAME | FLASH | SET_POSITION) != 0 { return Err(EINVAL); }
        if shape.flags & SET_POSITION != 0 {
            let current = self.owned(queue, shape.window)?;
            current.bounds[..2].copy_from_slice(&shape.bounds[..2]);
            self.since = now;
            return Ok(());
        }
        let [_, _, width, height] = &mut shape.bounds;
        if *width < 0 || *height < 0 { return Err(EINVAL); }
        if *width == 0 { *width = border[0]; }
        if *height == 0 { *height = border[1]; }
        self.shape = Some((queue, shape));
        self.level = 1;
        self.since = now;
        Ok(())
    }

    pub fn show(&mut self, queue: u32, window: u32, show: bool, now: u64) -> Result<(), u32> {
        self.owned(queue, window)?;
        self.level = if show { self.level.checked_sub(1).ok_or(EINVAL)? }
            else { self.level.checked_add(1).ok_or(EOVERFLOW)? };
        if self.level == 0 { self.since = now; }
        Ok(())
    }

    pub fn destroy(&mut self, queue: u32, window: u32) -> Result<(), u32> {
        self.owned(queue, window)?;
        self.remove();
        Ok(())
    }

    pub fn remove_window(&mut self, window: u32) {
        if self.shape().is_some_and(|shape| shape.window == window) { self.remove(); }
    }

    pub fn remove_queue(&mut self, queue: u32) {
        if self.shape.is_some_and(|(owner, _)| owner == queue) { self.remove(); }
    }

    fn remove(&mut self) {
        self.shape = None;
        self.level = self.level.saturating_add(1);
    }

    fn owned(&mut self, queue: u32, window: u32) -> Result<&mut CursorShape, u32> {
        self.shape.as_mut().filter(|(owner, shape)| *owner == queue && shape.window == window)
            .map(|(_, shape)| shape).ok_or(ENOENT)
    }

    /// The current blink phase and the next transition in monotonic microseconds.
    pub fn phase(&self, now: u64, interval_ms: u32) -> (bool, Option<u64>) {
        let Some(shape) = self.shape() else { return (false, None); };
        if self.level != 0 { return (false, None); }
        if shape.flags & FLASH == 0 || interval_ms == 0 { return (true, None); }
        let interval = u64::from(interval_ms) * 1_000;
        let elapsed = now.saturating_sub(self.since);
        let step = elapsed / interval;
        (step % 2 == 0, now.checked_add(interval - elapsed % interval))
    }
}
