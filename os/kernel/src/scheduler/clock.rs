//! Clock and sleep policy. The board adapter supplies the epoch and timer samples.
use super::{Context, Kernel, State, EINVAL, EPERM, EX};
use dcpu32_os_abi::{CLOCK_MONOTONIC_US, CLOCK_SET_REALTIME_US, CLOCK_SLEEP_US};

const EINTR: u32 = 4;
const QUANTUM_US: u32 = 10_000;

impl Context {
    pub(crate) fn clock_call(&self) -> bool {
        matches!(self.regs[EX], CLOCK_MONOTONIC_US..=CLOCK_SET_REALTIME_US)
    }

    pub(crate) fn changes_timer(&self) -> bool {
        matches!(self.regs[EX], CLOCK_SLEEP_US | CLOCK_SET_REALTIME_US)
    }
}

impl Kernel {
    pub fn init_realtime(&mut self, unix_micros: u64) {
        self.realtime = unix_micros;
    }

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
        self.realtime = self.realtime.saturating_add(elapsed);
        let mut sleep = self.sleeping;
        while sleep != 0 {
            let slot = sleep.trailing_zeros() as usize;
            sleep &= sleep - 1;
            if self.realtime_sleeping & (1 << slot) == 0 {
                self.sleep_time[slot] = self.sleep_time[slot].saturating_sub(elapsed);
            }
            if self.delay_for(slot) == 0 {
                self.finish_sleep(slot, 0, 0);
            }
        }
    }

    pub fn timer_delay(&self) -> u32 {
        let mut delay = u64::from(QUANTUM_US);
        let mut sleep = self.sleeping;
        while sleep != 0 {
            let slot = sleep.trailing_zeros() as usize;
            sleep &= sleep - 1;
            delay = delay.min(self.delay_for(slot));
        }
        delay as u32
    }

    fn delay_for(&self, slot: usize) -> u64 {
        let target = self.sleep_time[slot];
        if self.realtime_sleeping & (1 << slot) != 0 {
            target.saturating_sub(self.realtime)
        } else {
            target
        }
    }

    pub(super) fn clock_reply(&mut self, slot: usize, now: u64) {
        self.tasks[slot].frame.complete(0, 0, [now as u32, (now >> 32) as u32, 0, 0]);
    }

    pub(super) fn set_realtime(&mut self, slot: usize, lo: u32, hi: u32) {
        if self.tasks[slot].user_ids.effective != 0 {
            return self.tasks[slot].error(EPERM);
        }
        self.realtime = u64::from(lo) | (u64::from(hi) << 32);
        self.sample_clock(self.clock_raw);
        self.tasks[slot].frame.complete(0, 0, [0; 4]);
    }

    pub(super) fn sleep(&mut self, slot: usize, flags: u32, lo: u32, hi: u32) {
        let value = u64::from(lo) | (u64::from(hi) << 32);
        let duration = match flags {
            0 => value,
            1 => value.saturating_sub(self.clock_elapsed),
            2 => value.saturating_sub(self.realtime),
            _ => return self.tasks[slot].error(EINVAL),
        };
        if duration == 0 {
            self.tasks[slot].frame.complete(0, 0, [0; 4]);
            return;
        }
        self.sleeping |= 1 << slot;
        self.sleep_time[slot] = if flags == 2 {
            self.realtime_sleeping |= 1 << slot;
            value
        } else {
            duration
        };
        self.tasks[slot].state = State::Sleeping;
    }

    pub(super) fn interrupt_sleep(&mut self, slot: usize) {
        let remaining = self.delay_for(slot);
        self.finish_sleep(slot, EINTR, remaining);
    }

    fn finish_sleep(&mut self, slot: usize, errno: u32, remaining: u64) {
        self.sleeping &= !(1 << slot);
        self.realtime_sleeping &= !(1 << slot);
        let status = if errno == 0 { 0 } else { u32::MAX };
        let task = &mut self.tasks[slot];
        task.frame.complete(status, 0, [errno, remaining as u32, (remaining >> 32) as u32, 0]);
        task.state = State::Ready;
    }
}
