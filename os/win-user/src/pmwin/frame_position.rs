//! Positions submitted during a single WM_ADJUSTFRAMEPOS callback.
extern crate alloc;

use alloc::vec::Vec;
use super::{Thread, WindowPos};

pub(super) struct FramePositionSave {
    handle: u32,
    saved: Option<Vec<WindowPos>>,
}

impl Thread<'_> {
    pub fn accepts_frame_positions(&self, handle: u32) -> bool {
        self.frame_position_save.as_ref().is_some_and(|active| active.handle == handle && active.saved.is_none())
    }

    /// Runs one frame adjustment and restores an enclosing adjustment if the callback reenters PM.
    pub fn collect_frame_positions(
        &mut self, adjust: impl FnOnce(&mut Self, u32),
    ) -> Option<Vec<WindowPos>> {
        let handle = self.next_handle()?;
        let outer = self.frame_position_save.replace(FramePositionSave { handle, saved: None });
        adjust(self, handle);
        core::mem::replace(&mut self.frame_position_save, outer)?.saved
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
