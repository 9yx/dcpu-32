//! Process timers and their deadlines in the scheduler's two clock domains.
use super::{signal::SignalOrigin, Kernel, EAGAIN, EINVAL, MAX_TASKS};
use dcpu32_os_abi::signal::{signal_bit, SIGALRM, SI_TIMER};
use dcpu32_os_abi::{
    SIGEV_DEFAULT, SIGEV_NONE, SIGEV_SIGNAL, TIMER_CREATE, TIMER_DELETE, TIMER_GETOVERRUN,
    TIMER_GETTIME, TIMER_MAX, TIMER_SET_ABSOLUTE, TIMER_SET_RELATIVE,
};

const SYSTEM_TIMERS: usize = 64;

#[derive(Clone, Copy)]
struct Timer {
    id: u32,
    owner: usize,
    realtime: bool,
    absolute_realtime: bool,
    signal: i32,
    value: u32,
    deadline: u64,
    period: u64,
    pending_overruns: u64,
    last_overruns: u32,
}

impl Timer {
    const EMPTY: Self = Self {
        id: 0, owner: 0, realtime: false, absolute_realtime: false, signal: 0, value: 0,
        deadline: 0, period: 0, pending_overruns: 0, last_overruns: 0,
    };

    fn time(self, monotonic: u64, realtime: u64) -> u64 {
        if self.absolute_realtime { realtime } else { monotonic }
    }

    fn remaining(self, monotonic: u64, realtime: u64) -> u64 {
        self.deadline.saturating_sub(self.time(monotonic, realtime))
    }

    fn advance(&mut self, now: u64) -> u64 {
        if self.period == 0 {
            self.deadline = 0;
            return 1;
        }
        let late = now - self.deadline;
        self.deadline = now.checked_add(self.period - late % self.period).unwrap_or(0);
        (late / self.period).saturating_add(1)
    }
}

pub(super) struct Timers {
    entries: [Timer; SYSTEM_TIMERS],
    next_id: u32,
    armed: u64,
    owned: [u64; MAX_TASKS],
}

impl Timers {
    pub(super) const EMPTY: Self = Self {
        entries: [Timer::EMPTY; SYSTEM_TIMERS], next_id: 0, armed: 0, owned: [0; MAX_TASKS],
    };

    fn index(&self, owner: usize, id: u32) -> Result<usize, u32> {
        if id == 0 {
            return Err(EINVAL);
        }
        let mut owned = self.owned[owner];
        while owned != 0 {
            let index = owned.trailing_zeros() as usize;
            if self.entries[index].id == id {
                return Ok(index);
            }
            owned &= owned - 1;
        }
        Err(EINVAL)
    }

    fn create(&mut self, owner: usize, clock: u32, [notify, signal, value, _]: [u32; 4]) -> Result<u32, u32> {
        if clock > 1 {
            return Err(EINVAL);
        }
        if self.owned[owner].count_ones() as usize >= TIMER_MAX {
            return Err(EAGAIN);
        }
        let id = self.next_id.checked_add(1).ok_or(EAGAIN)?;
        let (signal, value) = match notify {
            SIGEV_NONE => (0, 0),
            SIGEV_DEFAULT => (SIGALRM, id),
            SIGEV_SIGNAL if signal_bit(signal as i32).is_some() => (signal as i32, value),
            _ => return Err(EINVAL),
        };
        let index = self.entries.iter().position(|timer| timer.id == 0).ok_or(EAGAIN)?;
        self.entries[index] = Timer { id, owner, realtime: clock == 0, signal, value, ..Timer::EMPTY };
        self.owned[owner] |= 1 << index;
        self.next_id = id;
        Ok(id)
    }

    fn remove(&mut self, index: usize) {
        self.owned[self.entries[index].owner] &= !(1 << index);
        self.entries[index].id = 0;
        self.armed &= !(1 << index);
    }

    pub(super) fn has_deadlines(&self) -> bool {
        self.armed != 0
    }

    pub(super) fn delay(&self, monotonic: u64, realtime: u64, mut delay: u64) -> u64 {
        let mut armed = self.armed;
        while armed != 0 {
            let index = armed.trailing_zeros() as usize;
            armed &= armed - 1;
            delay = delay.min(self.entries[index].remaining(monotonic, realtime));
        }
        delay
    }
}

impl Kernel {
    pub(super) fn timer_call(&mut self, owner: usize, op: u32, selector: u32, words: [u32; 4]) {
        let result = if op == TIMER_CREATE {
            self.timers.create(owner, selector, words).map(|id| [id, 0, 0, 0])
        } else {
            self.timers.index(owner, selector).and_then(|index| self.update_timer(owner, index, op, words))
        };
        match result {
            Ok(words) => self.tasks[owner].frame.complete(0, 0, words),
            Err(errno) => self.tasks[owner].error(errno),
        }
    }

    fn update_timer(&mut self, owner: usize, index: usize, op: u32, words: [u32; 4]) -> Result<[u32; 4], u32> {
        let timer = self.timers.entries[index];
        match op {
            TIMER_DELETE => {
                self.timers.remove(index);
                self.tasks[owner].signals.discard_timer(timer.id);
                return Ok([0; 4]);
            }
            TIMER_GETOVERRUN => return Ok([timer.last_overruns, 0, 0, 0]),
            _ => (),
        }
        let remaining = timer.remaining(self.clock_elapsed, self.realtime);
        let previous = [remaining as u32, (remaining >> 32) as u32, timer.period as u32, (timer.period >> 32) as u32];
        if op == TIMER_GETTIME {
            return Ok(previous);
        }
        let [lo, hi, period_lo, period_hi] = words;
        let value = u64::from(lo) | (u64::from(hi) << 32);
        let deadline = match op {
            TIMER_SET_RELATIVE if value != 0 => self.clock_elapsed.checked_add(value).ok_or(EINVAL)?,
            TIMER_SET_RELATIVE | TIMER_SET_ABSOLUTE => value,
            _ => return Err(EINVAL),
        };
        let timer = &mut self.timers.entries[index];
        timer.deadline = deadline;
        timer.absolute_realtime = op == TIMER_SET_ABSOLUTE && timer.realtime;
        timer.period = u64::from(period_lo) | (u64::from(period_hi) << 32);
        if deadline == 0 {
            self.timers.armed &= !(1 << index);
        } else {
            self.timers.armed |= 1 << index;
            self.expire_timers(self.clock_elapsed, self.realtime, Some(owner));
        }
        Ok(previous)
    }

    pub(super) fn delete_task_timers(&mut self, owner: usize) {
        while self.timers.owned[owner] != 0 {
            let index = self.timers.owned[owner].trailing_zeros() as usize;
            let id = self.timers.entries[index].id;
            self.timers.remove(index);
            self.tasks[owner].signals.discard_timer(id);
        }
    }

    pub(super) fn expire_timers(&mut self, monotonic: u64, realtime: u64, owner: Option<usize>) {
        let mut armed = self.timers.armed;
        let mut notified = false;
        while armed != 0 {
            let index = armed.trailing_zeros() as usize;
            armed &= armed - 1;
            let timer = &mut self.timers.entries[index];
            let now = timer.time(monotonic, realtime);
            if owner.is_some_and(|owner| timer.owner != owner) || now < timer.deadline {
                continue;
            }
            let count = timer.advance(now);
            if timer.deadline == 0 {
                self.timers.armed &= !(1 << index);
            }
            if timer.signal == 0 {
                continue;
            }
            let (owner, id, signal, value) = (timer.owner, timer.id, timer.signal, timer.value);
            if self.tasks[owner].signals.has_timer(id) {
                timer.pending_overruns = timer.pending_overruns.saturating_add(count);
            } else {
                timer.pending_overruns = count - 1;
                let origin = SignalOrigin { code: SI_TIMER, pid: id, uid: 0, status: value as i32 };
                self.queue_signal_from(owner, signal, origin).expect("validated timer signal");
                notified = true;
            }
        }
        if notified && self.deferred_interrupts != 0 {
            self.wake_posix_receiver();
        }
    }

    pub(super) fn record_timer_delivery(&mut self, owner: usize, origin: SignalOrigin) {
        if origin.code == SI_TIMER {
            if let Ok(index) = self.timers.index(owner, origin.pid) {
                let timer = &mut self.timers.entries[index];
                timer.last_overruns = timer.pending_overruns.min(i32::MAX as u64) as u32;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scheduler::{B, EX};
    use dcpu32_os_abi::signal::{SIGMASK, SIGRTMIN, SIG_BLOCK};

    #[test]
    fn late_sample_preserves_phase_and_one_notification() {
        let mut kernel = Kernel::new();
        kernel.start(&[[0x1000, 0, 0], [0x2000, 0, 0]], Default::default());
        let bit = signal_bit(SIGRTMIN).unwrap();
        kernel.signal_call(SIGMASK, SIG_BLOCK, [bit, 1, 0, 0]);
        kernel.timer_call(0, TIMER_CREATE, 1, [SIGEV_SIGNAL, SIGRTMIN as u32, 42, 0]);
        let id = kernel.tasks[0].frame.regs[B];
        assert_eq!(kernel.tasks[0].frame.regs[EX], 0);
        kernel.timer_call(0, TIMER_SET_RELATIVE, id, [1000, 0, 1000, 0]);
        kernel.sample_clock(5500);
        kernel.timer_call(0, TIMER_GETTIME, id, [0; 4]);
        assert_eq!(kernel.tasks[0].frame.payload(), [500, 0, 1000, 0]);
        kernel.wait_for_pending_signal(0, bit, true, Ok(Some(0)));
        assert_eq!(kernel.tasks[0].frame.payload(), [SIGRTMIN as u32, SI_TIMER as u32, 0, 0]);
        kernel.timer_call(0, TIMER_GETOVERRUN, id, [0; 4]);
        assert_eq!(kernel.tasks[0].frame.regs[B], 4);
        kernel.wait_for_pending_signal(0, bit, true, Ok(Some(0)));
        assert_eq!(kernel.tasks[0].frame.regs[B], EAGAIN);
    }
}
