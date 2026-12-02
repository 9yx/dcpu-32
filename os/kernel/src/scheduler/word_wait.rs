//! Scheduler policy for blocking on a validated user word.

use super::{BufferOperation, Kernel, State, EINVAL};
use dcpu32_os_abi::sync::{MONOTONIC, NO_DEADLINE, REALTIME};

pub(super) const ETIMEDOUT: u32 = 110;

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
        for waiter in (slot + 1..self.slot_end).chain(0..slot) {
            if count == limit {
                break;
            }
            if self.tasks[waiter].state == State::WaitingWord(physical) {
                self.finish_word_wait(waiter, 0);
                count += 1;
            }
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
