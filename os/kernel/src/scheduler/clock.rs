//! Clock and deadline policy. The board adapter supplies the epoch and timer samples.
use super::{Context, Kernel, Receive, State, B, EINVAL, EPERM, EX, SERVER};
use dcpu32_os_abi::{
    signal::SIGALRM, ALARM, CLOCK_MONOTONIC_US, CLOCK_SET_REALTIME_US, CLOCK_SLEEP_US,
    PROCESS_TIMES, RECEIVE_DEADLINE, RECEIVE_EVENT,
};

const EINTR: u32 = 4;
const MICROS_PER_SECOND: u64 = 1_000_000;
const QUANTUM_US: u32 = 10_000;

impl Context {
    pub(crate) fn clock_call(&self) -> bool {
        matches!(self.regs[EX], CLOCK_MONOTONIC_US..=CLOCK_SET_REALTIME_US | ALARM | PROCESS_TIMES)
            || self.timed_receive()
    }

    pub(crate) fn changes_timer(&self) -> bool {
        matches!(self.regs[EX], CLOCK_SLEEP_US | CLOCK_SET_REALTIME_US | ALARM) || self.timed_receive()
    }

    fn timed_receive(&self) -> bool {
        self.regs[EX] == RECEIVE_EVENT && self.regs[B] & RECEIVE_DEADLINE != 0
    }
}

impl Kernel {
    pub fn init_realtime(&mut self, unix_micros: u64) {
        self.realtime = unix_micros;
    }

    pub fn sleeping(&self) -> bool {
        self.sleeping != 0
    }

    pub fn has_deadlines(&self) -> bool {
        self.sleeping | self.alarming != 0 || self.event_wait().is_some()
    }

    fn event_wait(&self) -> Option<Receive> {
        match self.tasks[SERVER].state {
            State::Receiving(mode @ (Receive::Events | Receive::EventsAndUart))
                if self.event_deadline != 0 => Some(mode),
            _ => None,
        }
    }

    pub fn select_after_idle(&mut self, write: impl FnMut(u32, u32, &[u8]) -> Result<(), u32>) -> *mut Context {
        self.rotate();
        self.selected(write)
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
        let mut alarms = self.alarming;
        while alarms != 0 {
            let slot = alarms.trailing_zeros() as usize;
            alarms &= alarms - 1;
            self.alarm_time[slot] = self.alarm_time[slot].saturating_sub(elapsed);
            if self.alarm_time[slot] == 0 {
                self.alarming &= !(1 << slot);
                self.queue_signal(slot, SIGALRM).expect("valid alarm signal");
                if self.deferred_interrupts != 0 {
                    self.wake_posix_receiver();
                }
            }
        }
        if self.event_deadline <= self.clock_elapsed {
            if let Some(mode) = self.event_wait() {
                self.receive(SERVER, mode);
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
        let mut alarms = self.alarming;
        while alarms != 0 {
            let slot = alarms.trailing_zeros() as usize;
            alarms &= alarms - 1;
            delay = delay.min(self.alarm_time[slot]);
        }
        if self.event_wait().is_some() {
            delay = delay.min(self.event_deadline.saturating_sub(self.clock_elapsed));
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

    pub(super) fn set_alarm(&mut self, slot: usize, seconds: u32) {
        let bit = 1 << slot;
        let previous = if self.alarming & bit == 0 {
            0
        } else {
            self.alarm_time[slot].div_ceil(MICROS_PER_SECOND) as u32
        };
        if seconds == 0 {
            self.alarming &= !bit;
        } else {
            self.alarming |= bit;
            self.alarm_time[slot] = u64::from(seconds) * MICROS_PER_SECOND;
        }
        self.tasks[slot].frame.complete(0, 0, [previous, 0, 0, 0]);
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
