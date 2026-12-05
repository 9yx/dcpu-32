use super::RectL;
extern crate alloc;

use alloc::boxed::Box;
use dcpu32_gpi::{region::Region, Gpi, Rect};

struct Painting {
    queue: u32,
    window: u32,
    bounds: RectL,
    saved: i32,
}

/// A GPI presentation space borrowed for a native PMWIN paint operation.
pub struct Paint<'ps, 'pixels> {
    ps: &'ps mut Gpi<'pixels>,
    active: Option<Painting>,
}

impl<'ps, 'pixels> Paint<'ps, 'pixels> {
    pub fn new(ps: &'ps mut Gpi<'pixels>) -> Self {
        Self { ps, active: None }
    }

    pub fn presentation_space(&mut self) -> &mut Gpi<'pixels> {
        self.ps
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
        if self.active.is_some() || self.ps.paint_damage_clip().is_some() {
            return None;
        }
        let saved = self.ps.save().ok()?;
        let Some((bounds, damage)) = take_damage() else {
            let _ = self.ps.restore(saved);
            return None;
        };
        let _ = self.ps.set_clip(Rect::new(bounds.left, bounds.bottom, bounds.right, bounds.top));
        self.ps.set_paint_damage_clip(damage);
        self.active = Some(Painting { queue, window, bounds, saved });
        Some(bounds)
    }

    pub fn end(&mut self, queue: u32, publish: impl FnOnce(u32, RectL, &Gpi<'_>) -> bool) -> bool {
        let Some(active) = self.active.take_if(|active| active.queue == queue) else {
            return false;
        };
        let uploaded = publish(active.window, active.bounds, self.ps);
        self.ps.set_paint_damage_clip(None);
        self.ps.restore(active.saved).is_ok() && uploaded
    }
}

impl Drop for Paint<'_, '_> {
    fn drop(&mut self) {
        if let Some(active) = self.active.take() {
            self.ps.set_paint_damage_clip(None);
            let _ = self.ps.restore(active.saved);
        }
    }
}
