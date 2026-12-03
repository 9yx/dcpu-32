//! Scheduler policy for blocking on a validated user word.

use super::{BufferOperation, Kernel, State, EINVAL, MAX_TASKS};
use dcpu32_os_abi::sync::{MONOTONIC, NO_DEADLINE, REALTIME};

pub(super) const ETIMEDOUT: u32 = 110;

pub(super) struct WaitOrder {
    sequence: u64,
    arrived: [u64; MAX_TASKS],
}

impl WaitOrder {
    pub const EMPTY: Self = Self { sequence: 0, arrived: [0; MAX_TASKS] };

    fn enqueue(&mut self, slot: usize) {
        self.arrived[slot] = self.sequence;
        self.sequence = self.sequence.wrapping_add(1);
    }

    fn age(&self, slot: usize) -> u64 {
        self.sequence.wrapping_sub(self.arrived[slot])
    }
}

impl Kernel {
    pub(super) fn wait_word(
        &mut self, slot: usize, address: u32, [expected, clock, lo, hi]: [u32; 4],
        transfer: &mut impl FnMut(BufferOperation<'_>) -> Result<(), u32>,
    ) {
        let deadline = u64::from(lo) | (u64::from(hi) << 32);
        let delay = match self.word_delay(clock, deadline) {
            Ok(delay) => delay,
            Err(errno) => return self.tasks[slot].error(errno),
        };
        let mut physical = 0;
        if let Err(errno) = transfer(BufferOperation::ResolveWord {
            root: self.tasks[slot].frame.root, address, expected: Some(expected), physical: &mut physical,
        }) {
            return self.tasks[slot].error(errno);
        }
        self.park_on_word(slot, physical, clock, deadline, delay);
    }

    pub(super) fn wait_word_releasing(
        &mut self, slot: usize, request: u32,
        transfer: &mut impl FnMut(BufferOperation<'_>) -> Result<(), u32>,
    ) {
        let result = (|| {
            let root = self.tasks[slot].frame.root;
            let mut input = [0; 24];
            transfer(BufferOperation::ReadUser { root, address: request, output: &mut input })?;
            let [address, release, expected, clock, lo, hi] =
                core::array::from_fn(|i| u32::from_le_bytes(input[i * 4..i * 4 + 4].try_into().unwrap()));
            let deadline = u64::from(lo) | (u64::from(hi) << 32);
            let delay = self.word_delay(clock, deadline)?;
            let mut waiting_on = 0;
            transfer(BufferOperation::ResolveWord {
                root, address, expected: None, physical: &mut waiting_on,
            })?;
            let mut released = 0;
            transfer(BufferOperation::ReleaseWord {
                root, address: release, expected, physical: &mut released,
            })?;
            // No other task can run between release and registration.
            self.wake_word_waiters(slot, released, u32::MAX);
            self.park_on_word(slot, waiting_on, clock, deadline, delay);
            Ok(())
        })();
        if let Err(errno) = result {
            self.tasks[slot].error(errno);
        }
    }

    fn word_delay(&self, clock: u32, deadline: u64) -> Result<Option<u64>, u32> {
        match clock {
            NO_DEADLINE if deadline == 0 => Ok(None),
            MONOTONIC => Ok(Some(deadline.saturating_sub(self.clock_elapsed))),
            REALTIME => Ok(Some(deadline.saturating_sub(self.realtime))),
            _ => Err(EINVAL),
        }
    }

    fn park_on_word(&mut self, slot: usize, physical: u32, clock: u32, deadline: u64, delay: Option<u64>) {
        if let Some(delay) = delay {
            if delay == 0 {
                return self.tasks[slot].error(ETIMEDOUT);
            }
            if clock == REALTIME {
                self.realtime_sleeping |= 1 << slot;
                self.start_delay(slot, deadline);
            } else {
                self.start_delay(slot, delay);
            }
        }
        // The trap serializes compare and enqueue. The blocked task owns
        // its mapping until it wakes or terminates, keeping the frame alive.
        self.word_wait_order.enqueue(slot);
        self.tasks[slot].state = State::WaitingWord(physical);
        self.interrupt_for_signal(slot);
    }

    pub(super) fn wake_word(
        &mut self, slot: usize, address: u32, limit: u32, release: Option<u32>,
        transfer: &mut impl FnMut(BufferOperation<'_>) -> Result<(), u32>,
    ) {
        let mut physical = 0;
        let root = self.tasks[slot].frame.root;
        let operation = match release {
            Some(expected) => BufferOperation::ReleaseWord { root, address, expected, physical: &mut physical },
            None => BufferOperation::ResolveWord { root, address, expected: None, physical: &mut physical },
        };
        if let Err(errno) = transfer(operation) {
            return self.tasks[slot].error(errno);
        }
        let count = self.wake_word_waiters(slot, physical, limit);
        self.tasks[slot].frame.complete(0, 0, [count, 0, 0, 0]);
    }

    fn wake_word_waiters(&mut self, slot: usize, physical: u32, limit: u32) -> u32 {
        let mut count = 0;
        if limit >= self.slot_end as u32 {
            for waiter in (slot + 1..self.slot_end).chain(0..slot) {
                if self.tasks[waiter].state == State::WaitingWord(physical) {
                    self.finish_word_wait(waiter, 0);
                    count += 1;
                }
            }
            return count;
        }
        while count < limit {
            let waiter = (0..self.slot_end)
                .filter(|&waiter| self.tasks[waiter].state == State::WaitingWord(physical))
                .max_by_key(|&waiter| {
                    (self.tasks[waiter].scheduling.priority, self.word_wait_order.age(waiter))
                });
            let Some(waiter) = waiter else { break };
            self.finish_word_wait(waiter, 0);
            self.realtime_tail(waiter);
            count += 1;
        }
        count
    }

    pub(super) fn finish_word_wait(&mut self, slot: usize, errno: u32) {
        self.clear_delay(slot);
        let task = &mut self.tasks[slot];
        if errno == 0 {
            task.frame.complete(0, 0, [0; 4]);
            task.state = State::Ready;
        } else {
            task.error(errno);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scheduler::realtime::Scheduling;
    use dcpu32_os_abi::{process::{SCHED_FIFO, SCHED_RR}, BOOT_ARCHIVE};

    #[test]
    fn limited_wake_uses_current_priority_then_wait_order() {
        let mut kernel = Kernel::new();
        kernel.start(&[[0x1000, 0, 0]; 5], BOOT_ARCHIVE);
        let physical = 0x1000;
        for (slot, policy, priority) in [(2, SCHED_FIFO, 5), (4, SCHED_RR, 1), (3, SCHED_FIFO, 10)] {
            kernel.set_scheduling(slot, Scheduling::new(policy, priority).unwrap(), false);
            kernel.park_on_word(slot, physical, NO_DEADLINE, 0, None);
        }
        kernel.set_scheduling(4, Scheduling::new(SCHED_RR, 10).unwrap(), true);
        assert_eq!(kernel.wake_word_waiters(1, physical, 1), 1);
        assert_eq!(kernel.tasks[4].state, State::Ready);
        assert_eq!(kernel.tasks[3].state, State::WaitingWord(physical));
        assert_eq!(kernel.tasks[2].state, State::WaitingWord(physical));
        assert_eq!(kernel.wake_word_waiters(1, physical, 1), 1);
        assert_eq!(kernel.tasks[3].state, State::Ready);
        assert_eq!(kernel.tasks[2].state, State::WaitingWord(physical));
        assert_eq!(kernel.wake_word_waiters(1, physical, u32::MAX), 1);
        assert_eq!(kernel.tasks[2].state, State::Ready);
    }
}
