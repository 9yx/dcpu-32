//! Positions submitted during a single WM_ADJUSTFRAMEPOS callback.
extern crate alloc;

use alloc::vec::Vec;
use super::{Thread, WindowPos};

pub(super) type PlacementPaints = Vec<u32>;

impl Thread<'_> {
    pub fn begin_placement_paints(&mut self) -> bool {
        if self.placement_paints.is_some() { return false; }
        self.placement_paints = Some(Vec::new());
        true
    }

    pub fn defer_placement_paint(&mut self, hwnd: u32) -> bool {
        let Some(pending) = self.placement_paints.as_mut() else { return false; };
        if hwnd != 0 && !pending.contains(&hwnd) && pending.try_reserve(1).is_ok() { pending.push(hwnd); }
        true
    }

    pub fn take_placement_paints(&mut self) -> Vec<u32> {
        self.placement_paints.take().unwrap_or_default()
    }
}

pub(super) struct FramePositionSave {
    handle: u32,
    saved: Option<Vec<WindowPos>>,
    failed: bool,
}

impl Thread<'_> {
    pub fn accepts_frame_positions(&self, handle: u32) -> bool {
        self.frame_position_save.as_ref().is_some_and(|active| active.handle == handle && active.saved.is_none() && !active.failed)
    }

    /// Runs one frame adjustment and restores an enclosing adjustment if the callback reenters PM.
    pub fn collect_frame_positions(
        &mut self, adjust: impl FnOnce(&mut Self, u32),
    ) -> Option<Vec<WindowPos>> {
        self.collect_frame_positions_checked(adjust).ok().flatten()
    }

    pub fn collect_frame_positions_checked(
        &mut self, adjust: impl FnOnce(&mut Self, u32),
    ) -> Result<Option<Vec<WindowPos>>, ()> {
        let handle = self.next_handle().ok_or(())?;
        let outer = self.frame_position_save.replace(FramePositionSave { handle, saved: None, failed: false });
        adjust(self, handle);
        let active = core::mem::replace(&mut self.frame_position_save, outer).ok_or(())?;
        if active.failed { return Err(()); }
        Ok(active.saved)
    }

    pub fn reject_frame_positions(&mut self, handle: u32) {
        if let Some(active) = self.frame_position_save.as_mut().filter(|active| active.handle == handle) {
            active.failed = true;
        }
    }

    /// Accepts one nonempty submission per active handle.
    pub fn save_frame_positions(&mut self, handle: u32, positions: &[WindowPos]) -> bool {
        if !self.accepts_frame_positions(handle) { return false; }
        let active = self.frame_position_save.as_mut().unwrap();
        if positions.is_empty() { return true; }
        let mut saved = Vec::new();
        if saved.try_reserve_exact(positions.len()).is_err() { return false; }
        saved.extend_from_slice(positions);
        active.saved = Some(saved);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_position_ticket_is_one_use_and_restored_after_reentrancy() {
        let mut thread = Thread::new(&mut []);
        let mut closed = 0;
        let first = WindowPos { window: 14, ..WindowPos::default() };
        let second = WindowPos { window: 15, ..WindowPos::default() };
        let saved = thread.collect_frame_positions(|thread, outer| {
            assert!(thread.save_frame_positions(outer, &[]));
            let nested = thread.collect_frame_positions(|thread, inner| {
                assert_ne!(outer, inner);
                assert!(!thread.save_frame_positions(outer, &[first]));
                assert!(thread.save_frame_positions(inner, &[second]));
                assert!(!thread.save_frame_positions(inner, &[first]));
                closed = inner;
            });
            assert_eq!(nested.as_deref(), Some(&[second][..]));
            assert!(!thread.save_frame_positions(closed, &[second]));
            assert!(thread.save_frame_positions(outer, &[first, second]));
            closed = outer;
        });
        assert_eq!(saved.as_deref(), Some(&[first, second][..]));
        assert!(!thread.save_frame_positions(closed, &[first]));
    }
}
