use crate::{EAGAIN, EINVAL, EPERM};

pub const USER_APPLICATION_TIMER_SLOTS: usize = 16;
pub const USER_TIMER_SLOTS: usize = USER_APPLICATION_TIMER_SLOTS + 2;
#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) struct TimerOwner {
    pub(crate) process: u32,
    pub(crate) window: u32,
    pub(crate) id: u32,
    pub(crate) system: bool,
}

pub(crate) struct SessionTimers([Option<TimerOwner>; USER_TIMER_SLOTS]);

impl SessionTimers {
    pub(crate) const fn new() -> Self {
        Self([None; USER_TIMER_SLOTS])
    }

    pub(crate) fn occupied(&self) -> u32 {
        self.0.iter().enumerate().fold(0, |mask, (slot, owner)| {
            mask | (u32::from(owner.is_some()) << slot)
        })
    }

    pub(crate) fn update(
        &mut self,
        slot: usize,
        owner: TimerOwner,
        active: bool,
        owns_window: impl FnOnce(u32) -> bool,
    ) -> Result<bool, u32> {
        let limit = if owner.system { USER_TIMER_SLOTS } else { USER_APPLICATION_TIMER_SLOTS };
        if slot >= limit || (owner.window == 0 && owner.id != slot as u32 + 1) {
            return Err(EINVAL);
        }
        if !active {
            if self.0[slot] == Some(owner) {
                self.0[slot] = None;
                return Ok(true);
            }
            return Ok(false);
        }
        if owner.window != 0 && !owns_window(owner.window) {
            return Err(EPERM);
        }
        if self.0[slot].is_some_and(|entry| entry != owner)
            || self.0.iter().enumerate().any(|(index, entry)| index != slot && *entry == Some(owner))
        {
            return Err(EAGAIN);
        }
        self.0[slot] = Some(owner);
        Ok(true)
    }

    pub(crate) fn remove_process(&mut self, process: u32) {
        self.remove_matching(|owner| owner.process == process);
    }

    pub(crate) fn remove_window(&mut self, process: u32, window: u32) {
        self.remove_matching(|owner| owner.process == process && owner.window == window);
    }

    pub(crate) fn remove_caret(&mut self, process: u32, window: u32) {
        self.remove_matching(|owner| {
            owner.process == process && owner.window == window && owner.system && owner.id == u32::MAX
        });
    }

    fn remove_matching(&mut self, predicate: impl Fn(TimerOwner) -> bool) {
        for owner in &mut self.0 {
            if owner.is_some_and(&predicate) {
                *owner = None;
            }
        }
    }
}
