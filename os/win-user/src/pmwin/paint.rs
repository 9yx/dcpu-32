use super::RectL;
extern crate alloc;

use alloc::boxed::Box;
use dcpu32_gpi::{device::CachedWindowPs, region::Region, Gpi, Rect};

struct Painting {
    queue: u32,
    window: u32,
    bounds: RectL,
    saved: i32,
}

struct CursorGuard(i32, fn(i32));

impl Drop for CursorGuard {
    fn drop(&mut self) { (self.1)(self.0); }
}

enum PaintTarget<'ps, 'pixels> {
    Supplied(&'ps mut Gpi<'pixels>),
    Cached { slot: &'ps mut CachedWindowPs<'pixels>, acquired: bool },
}

/// Presentation-space storage for a native PMWIN paint operation.
pub struct Paint<'ps, 'pixels> {
    target: PaintTarget<'ps, 'pixels>,
    active: Option<Painting>,
    cursor: Option<CursorGuard>,
}

impl<'ps, 'pixels> Paint<'ps, 'pixels> {
    pub fn new(ps: &'ps mut Gpi<'pixels>) -> Self {
        Self { target: PaintTarget::Supplied(ps), active: None, cursor: None }
    }

    /// Ask WinBeginPaint to open a temporary HPS in this empty slot.
    pub fn cached(slot: &'ps mut CachedWindowPs<'pixels>) -> Self {
        Self { target: PaintTarget::Cached { slot, acquired: false }, active: None, cursor: None }
    }

    /// The supplied HPS, or the temporary HPS between WinBeginPaint and WinEndPaint.
    pub fn presentation_space(&mut self) -> &mut Gpi<'pixels> {
        self.try_presentation_space().expect("paint presentation space is not open")
    }

    pub fn try_presentation_space(&mut self) -> Option<&mut Gpi<'pixels>> {
        match &mut self.target {
            PaintTarget::Supplied(ps) => Some(ps),
            PaintTarget::Cached { slot, acquired: true } => slot.presentation(),
            PaintTarget::Cached { .. } => None,
        }
    }

    /// Prepare a temporary HPS before consuming the update region.
    pub fn prepare(&mut self, open_cached: impl FnOnce(&mut CachedWindowPs<'pixels>) -> bool) -> bool {
        if self.active.is_some() { return false; }
        if let PaintTarget::Cached { slot, acquired } = &mut self.target {
            if *acquired { return false; }
            *acquired = open_cached(slot);
            return *acquired;
        }
        true
    }

    pub fn cancel_preparation(&mut self) {
        if self.active.is_none() {
            if let PaintTarget::Cached { slot, acquired } = &mut self.target {
                if core::mem::take(acquired) {
                    if let Some(ps) = slot.presentation() {
                        let hps = core::ptr::from_mut(ps).cast();
                        slot.release(hps);
                    }
                }
            }
            self.cursor = None;
        }
    }

    /// Keep a service descriptor open through painting, releasing its cursor guard on drop.
    pub fn hold_paint_cursor(&mut self, fd: i32, close: fn(i32)) {
        self.cursor = Some(CursorGuard(fd, close));
    }

    pub fn begin(&mut self, queue: u32, window: u32, take_damage: impl FnOnce() -> Option<RectL>) -> Option<RectL> {
        self.begin_with(queue, window, || take_damage().map(|bounds| (bounds, None)))
    }

    pub fn begin_region(&mut self, queue: u32, window: u32, take_damage: impl FnOnce() -> Option<Box<Region>>) -> Option<RectL> {
        self.begin_with(queue, window, || {
            let damage = take_damage()?;
            let rect = damage.bounds();
            Some((RectL::new(rect.left, rect.bottom, rect.right, rect.top), Some(damage)))
        })
    }

    fn begin_with(
        &mut self, queue: u32, window: u32, take_damage: impl FnOnce() -> Option<(RectL, Option<Box<Region>>)>,
    ) -> Option<RectL> {
        if self.active.is_some() { return None; }
        let ps = self.try_presentation_space()?;
        if ps.paint_damage_clip().is_some() { return None; }
        let saved = ps.save().ok()?;
        let Some((bounds, damage)) = take_damage() else {
            let _ = ps.restore(saved);
            return None;
        };
        let _ = ps.set_clip(Rect::new(bounds.left, bounds.bottom, bounds.right, bounds.top));
        ps.set_paint_damage_clip(damage);
        self.active = Some(Painting { queue, window, bounds, saved });
        Some(bounds)
    }

    pub fn end(&mut self, queue: u32, publish: impl FnOnce(u32, RectL, &Gpi<'_>) -> bool) -> bool {
        let Some(active) = self.active.take_if(|active| active.queue == queue) else {
            return false;
        };
        let ps = self.presentation_space();
        let uploaded = publish(active.window, active.bounds, ps);
        ps.set_paint_damage_clip(None);
        let restored = ps.restore(active.saved).is_ok();
        self.cancel_preparation();
        restored && uploaded
    }
}

impl Drop for Paint<'_, '_> {
    fn drop(&mut self) {
        if let Some(active) = self.active.take() {
            let ps = self.presentation_space();
            ps.set_paint_damage_clip(None);
            let _ = ps.restore(active.saved);
        }
        self.cancel_preparation();
    }
}
