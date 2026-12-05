use super::RectL;
use dcpu32_gpi::{Gpi, Rect};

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
        if self.active.is_some() {
            return None;
        }
        let saved = self.ps.save().ok()?;
        let Some(bounds) = take_damage() else {
            let _ = self.ps.restore(saved);
            return None;
        };
        let _ = self.ps.set_clip(Rect::new(bounds.left, bounds.bottom, bounds.right, bounds.top));
        self.active = Some(Painting { queue, window, bounds, saved });
        Some(bounds)
    }

    pub fn end(&mut self, queue: u32, publish: impl FnOnce(u32, RectL, &Gpi<'_>) -> bool) -> bool {
        let Some(active) = self.active.take_if(|active| active.queue == queue) else {
            return false;
        };
        let uploaded = publish(active.window, active.bounds, self.ps);
        self.ps.restore(active.saved).is_ok() && uploaded
    }
}

impl Drop for Paint<'_, '_> {
    fn drop(&mut self) {
        if let Some(active) = self.active.take() {
            let _ = self.ps.restore(active.saved);
        }
    }
}
