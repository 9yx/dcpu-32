//! Elapsed time and sleeps. The board adapter supplies raw timer samples.
use super::{Context, Kernel, State, EINVAL, EX};
use dcpu32_os_abi::{CLOCK_MONOTONIC_US, CLOCK_SLEEP_US};

const EINTR: u32 = 4;
const QUANTUM_US: u32 = 10_000;

impl Context {
    pub(crate) fn clock_call(&self) -> bool {
        matches!(self.regs[EX], CLOCK_MONOTONIC_US | CLOCK_SLEEP_US)
    }

    pub(crate) fn sleep_call(&self) -> bool {
        self.regs[EX] == CLOCK_SLEEP_US
    }
}

impl Kernel {
    pub fn sleeping(&self) -> bool {
        self.sleeping != 0
    }

    pub fn can_wait(&self) -> bool {
        self.sleeping() || self.waiting_for_uart()
    }

    pub fn select_after_idle(&mut self) -> *mut Context {
        self.rotate();
        self.selected()
    }

    #[inline(never)]
    pub fn sample_clock(&mut self, raw: u64) {
        let elapsed = raw.wrapping_sub(self.clock_raw);
        self.clock_elapsed = self.clock_elapsed.saturating_add(elapsed);
        self.clock_raw = raw;
        let mut sleep = self.sleeping;
        while sleep != 0 {
            let slot = sleep.trailing_zeros() as usize;
            sleep &= sleep - 1;
            let remaining = self.sleep_remaining[slot].saturating_sub(elapsed);
            if remaining == 0 {
                self.finish_sleep(slot, 0, 0);
            } else {
                self.sleep_remaining[slot] = remaining;
            }
        }
    }

    pub fn timer_delay(&self) -> u32 {
        let mut delay = u64::from(QUANTUM_US);
        let mut sleep = self.sleeping;
        while sleep != 0 {
            let slot = sleep.trailing_zeros() as usize;
            sleep &= sleep - 1;
            delay = delay.min(self.sleep_remaining[slot]);
        }
        delay as u32
    }

    pub(super) fn clock_reply(&mut self, slot: usize) {
        let now = self.clock_elapsed;
        self.tasks[slot].frame.complete(0, 0, [now as u32, (now >> 32) as u32, 0, 0]);
    }

    pub(super) fn sleep(&mut self, slot: usize, flags: u32, lo: u32, hi: u32) {
        let value = u64::from(lo) | (u64::from(hi) << 32);
        let duration = match flags {
            0 => value,
            1 => value.saturating_sub(self.clock_elapsed),
            _ => return self.tasks[slot].error(EINVAL),
        };
        if duration == 0 {
            self.tasks[slot].frame.complete(0, 0, [0; 4]);
            return;
        }
        self.sleeping |= 1 << slot;
        self.sleep_remaining[slot] = duration;
        self.tasks[slot].state = State::Sleeping;
    }

    pub(super) fn interrupt_sleep(&mut self, slot: usize) {
        let remaining = self.sleep_remaining[slot];
        self.finish_sleep(slot, EINTR, remaining);
    }

    fn finish_sleep(&mut self, slot: usize, errno: u32, remaining: u64) {
        self.sleeping &= !(1 << slot);
        let status = if errno == 0 { 0 } else { u32::MAX };
        let task = &mut self.tasks[slot];
        task.frame.complete(status, 0, [errno, remaining as u32, (remaining >> 32) as u32, 0]);
        task.state = State::Ready;
    }
}
