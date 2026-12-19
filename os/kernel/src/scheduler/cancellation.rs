//! Thread cancellation state and delivery owned by the scheduler.

use super::{signal::EINTR, JoinStatus, Kernel, State, EINVAL};
use dcpu32_os_abi::{DEFER_CANCELLABLE, DEFER_CANCEL_RETURN, ENTRY_ARGUMENT_HOME_BYTES};
use dcpu32_os_abi::process::{CANCEL_ASYNCHRONOUS, CANCEL_DEFERRED, CANCEL_DISABLE, CANCEL_ENABLE, CANCEL_PENDING, CANCEL_REQUEST, CANCEL_SET_STATE, CANCEL_SET_TYPE, CANCEL_TEST};
use dcpu32_os_abi::signal::SIGSEGV;

#[derive(Clone, Copy)]
pub(super) struct Cancellation {
    enabled: bool,
    pending: bool,
    delivering: bool,
    async_entry: u32,
    pub(super) deferred: u32,
}

impl Cancellation {
    pub const DEFAULT: Self = Self { enabled: true, pending: false, delivering: false, async_entry: 0, deferred: 0 };

    pub fn forked(self) -> Self {
        Self { enabled: self.enabled, async_entry: self.async_entry, ..Self::DEFAULT }
    }

    fn set_state(&mut self, state: u32) -> Result<u32, u32> {
        let previous = if self.enabled { CANCEL_ENABLE } else { CANCEL_DISABLE };
        self.enabled = match state {
            CANCEL_ENABLE => true,
            CANCEL_DISABLE => false,
            _ => return Err(EINVAL),
        };
        Ok(previous)
    }

    fn requested(self) -> bool {
        self.enabled && self.pending && !self.delivering
    }

    fn set_type(&mut self, entry: u32) -> Result<u32, u32> {
        if entry & 3 != 0 { return Err(EINVAL); }
        let previous = if self.async_entry == 0 { CANCEL_DEFERRED } else { CANCEL_ASYNCHRONOUS };
        self.async_entry = entry;
        Ok(previous)
    }

    pub(super) fn async_requested(self) -> bool {
        self.async_entry != 0 && self.requested()
    }

    pub(super) fn take(&mut self) -> bool {
        if self.requested() {
            // Cleanup and thread exit must run to completion even if canceled again.
            *self = Self { enabled: false, delivering: true, ..Self::DEFAULT };
            true
        } else {
            false
        }
    }
}

impl Kernel {
    pub(super) fn cancellation_call(&mut self, caller: usize, operation: u32, argument: u32) {
        let result = match operation {
            CANCEL_REQUEST => self.request_cancellation(caller, argument).map(|()| 0),
            CANCEL_SET_STATE => self.tasks[caller].cancellation.set_state(argument),
            CANCEL_SET_TYPE => self.tasks[caller].cancellation.set_type(argument),
            CANCEL_TEST if argument == 0 => {
                if self.take_cancellation(caller) { Err(CANCEL_PENDING) } else { Ok(0) }
            }
            _ => Err(EINVAL),
        };
        match result {
            Ok(value) => self.tasks[caller].frame.complete(0, 0, [value, 0, 0, 0]),
            Err(error) => self.tasks[caller].error(error),
        }
    }

    fn request_cancellation(&mut self, caller: usize, thread: u32) -> Result<(), u32> {
        let slot = self.join_target(caller, thread)?;
        if let State::ThreadExited(_) = self.tasks[slot].state {
            return Ok(());
        }
        self.tasks[slot].cancellation.pending = true;
        if matches!(self.tasks[slot].state, State::DeferredReply { .. }) {
            self.notify_deferred_cancellation(slot);
            self.wake_posix_receiver();
            return Ok(());
        }
        let state = self.tasks[slot].state;
        let blocked_at_point = match state {
            State::WaitingJoin(_) | State::WaitingChild(..) | State::WaitingSignal(_) | State::Sleeping => true,
            State::WaitingWord(_) => self.word_wait_order.cancelable(slot),
            _ => false,
        };
        if blocked_at_point && self.take_cancellation(slot) {
            self.restore_suspended_mask(slot);
            if matches!(state, State::WaitingWord(_)) {
                self.finish_word_wait(slot, CANCEL_PENDING);
            } else {
                self.clear_delay(slot);
                self.tasks[slot].error(CANCEL_PENDING);
            }
        } else if self.tasks[slot].cancellation.async_requested() {
            match state {
                State::WaitingWord(_) => self.finish_word_wait(slot, EINTR),
                State::WaitingTimer(_) => self.tasks[slot].error(EINTR),
                _ => (),
            }
        }
        Ok(())
    }

    pub(super) fn prepare_async_cancellation(&mut self) -> bool {
        let slot = self.current;
        let task = &self.tasks[slot];
        if task.state != State::Ready || !task.cancellation.async_requested() {
            return true;
        }
        let entry = task.cancellation.async_entry;
        let Some(stack) = (task.frame.regs[super::SP] & !15).checked_sub(ENTRY_ARGUMENT_HOME_BYTES) else {
            self.terminate(super::ChildStatus::Killed(SIGSEGV));
            return false;
        };
        self.take_cancellation(slot);
        let frame = &mut self.tasks[slot].frame;
        frame.pc = entry;
        frame.regs[super::SP] = stack;
        true
    }

    pub(super) fn notify_deferred_cancellation(&mut self, slot: usize) {
        let state = self.tasks[slot].cancellation;
        if state.deferred != 0 && state.requested() {
            self.deferred_interrupts |= 1 << slot;
        }
    }

    pub(super) fn acknowledge_deferred_cancellation(&mut self, slot: usize) -> Option<u32> {
        let state = self.tasks[slot].cancellation;
        if state.deferred & DEFER_CANCEL_RETURN != 0 && state.requested() {
            return Some(EINTR);
        }
        if state.deferred & DEFER_CANCELLABLE != 0 && self.take_cancellation(slot) {
            return Some(CANCEL_PENDING);
        }
        None
    }

    pub(super) fn take_cancellation(&mut self, slot: usize) -> bool {
        if !self.tasks[slot].cancellation.take() {
            return false;
        }
        // A signal handler can reach a cancellation point while an interrupted join still holds its claim.
        self.release_join_claims(self.tasks[slot].pid);
        true
    }

    pub(super) fn release_join_claims(&mut self, thread: u32) {
        for task in &mut self.tasks[..self.slot_end] {
            if task.join == JoinStatus::Claimed(thread) {
                task.join = JoinStatus::Joinable;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scheduler::CLIENT;
    use dcpu32_os_abi::BOOT_ARCHIVE;

    #[test]
    fn async_delivery_waits_for_the_service_to_release_its_reply() {
        use crate::scheduler::{no_user_write, SERVER, SP};

        let mut kernel = Kernel::new();
        kernel.start(&[[0x1000, 0x1000, 0x9000]; 5], BOOT_ARCHIVE);
        let worker = 4;
        kernel.tasks[worker].process_id = kernel.tasks[CLIENT].process_id;
        let id = kernel.tasks[worker].pid;
        let stack = kernel.tasks[worker].frame.regs[SP];
        kernel.cancellation_call(worker, CANCEL_SET_TYPE, 0x2000);
        kernel.tasks[worker].state = State::DeferredReply { restart: false };
        kernel.tasks[worker].cancellation.deferred = DEFER_CANCELLABLE;

        kernel.cancellation_call(CLIENT, CANCEL_REQUEST, id);
        assert_ne!(kernel.deferred_interrupts & (1 << worker), 0);
        assert_eq!(kernel.tasks[worker].state, State::DeferredReply { restart: false });
        assert_eq!(kernel.tasks[worker].frame.pc, 0x1000);

        kernel.current = SERVER;
        kernel.reply(id, [0; 4], None);
        kernel.current = worker;
        assert!(!kernel.selected(no_user_write).is_null());
        assert_eq!(kernel.tasks[worker].frame.pc, 0x2000);
        assert_eq!(kernel.tasks[worker].frame.regs[SP], (stack & !15) - ENTRY_ARGUMENT_HOME_BYTES);

        kernel.cancellation_call(worker, CANCEL_SET_STATE, CANCEL_ENABLE);
        kernel.cancellation_call(CLIENT, CANCEL_REQUEST, id);
        assert!(!kernel.take_cancellation(worker));
    }

    #[test]
    fn cancel_word_wait_with_nonzero_expected_value() {
        use crate::scheduler::BufferOperation;
        use dcpu32_os_abi::sync::{MONOTONIC, WAIT_WORD, WAIT_WORD_CANCELABLE};

        let mut kernel = Kernel::new();
        kernel.start(&[[0x1000, 0, 0]; 5], BOOT_ARCHIVE);
        let waiter = 4;
        kernel.tasks[waiter].process_id = kernel.tasks[CLIENT].process_id;
        let mut resolve = |operation: BufferOperation<'_>| match operation {
            BufferOperation::ResolveWord { expected: Some(7), physical, .. } => {
                *physical = 0x9000;
                Ok(())
            }
            _ => panic!("unexpected word resolution"),
        };
        kernel.wait_word(waiter, 0x4000, [7, MONOTONIC | WAIT_WORD_CANCELABLE, 100, 0], WAIT_WORD, &mut resolve);
        assert_eq!(kernel.tasks[waiter].state, State::WaitingWord(0x9000));
        kernel.cancellation_call(CLIENT, CANCEL_REQUEST, kernel.tasks[waiter].pid);
        assert_eq!(kernel.tasks[waiter].state, State::Ready);
        assert_eq!(kernel.tasks[waiter].frame.payload()[0], CANCEL_PENDING);
    }

    #[test]
    fn cancel_parked_join_releases_claim_without_collecting_target() {
        let mut kernel = Kernel::new();
        kernel.start(&[[0x1000, 0, 0]; 5], BOOT_ARCHIVE);
        let (waiter, target) = (3, 4);
        let process = kernel.tasks[CLIENT].process_id;
        kernel.tasks[waiter].process_id = process;
        kernel.tasks[target].process_id = process;
        let (waiter_id, target_id) = (kernel.tasks[waiter].pid, kernel.tasks[target].pid);

        kernel.join_thread(waiter, target_id);
        assert_eq!(kernel.tasks[waiter].state, State::WaitingJoin(target_id));
        assert!(kernel.tasks[target].join == JoinStatus::Claimed(waiter_id));
        kernel.cancellation_call(CLIENT, CANCEL_REQUEST, waiter_id);
        assert_eq!(kernel.tasks[waiter].state, State::Ready);
        assert_eq!(kernel.tasks[waiter].frame.payload()[0], CANCEL_PENDING);
        assert!(kernel.tasks[target].join == JoinStatus::Joinable);
        kernel.tasks[target].state = State::ThreadExited(42);
        kernel.join_thread(CLIENT, target_id);
        assert_eq!(kernel.tasks[CLIENT].frame.payload()[0], 42);
    }

    #[test]
    fn cancellation_point_in_signal_handler_releases_interrupted_join() {
        let mut kernel = Kernel::new();
        kernel.start(&[[0x1000, 0, 0]; 5], BOOT_ARCHIVE);
        kernel.tasks[4].process_id = kernel.tasks[CLIENT].process_id;
        let target = kernel.tasks[4].pid;
        let waiter = kernel.tasks[CLIENT].pid;
        kernel.join_thread(CLIENT, target);
        // Signal delivery makes the thread ready and keeps the join claimed for restart.
        kernel.tasks[CLIENT].state = State::Ready;
        kernel.cancellation_call(CLIENT, CANCEL_REQUEST, waiter);
        assert!(kernel.tasks[4].join == JoinStatus::Claimed(waiter));
        kernel.cancellation_call(CLIENT, CANCEL_TEST, 0);
        assert_eq!(kernel.tasks[CLIENT].frame.payload()[0], CANCEL_PENDING);
        assert!(kernel.tasks[4].join == JoinStatus::Joinable);
    }

    #[test]
    fn cancel_process_wait_leaves_the_child_for_another_waiter() {
        use crate::scheduler::ChildStatus;

        let mut kernel = Kernel::new();
        kernel.start(&[[0x1000, 0, 0]; 5], BOOT_ARCHIVE);
        let (waiter, child) = (3, 4);
        let parent = kernel.tasks[CLIENT].process_id;
        kernel.tasks[waiter].process_id = parent;
        kernel.tasks[child].parent = parent;
        let id = kernel.tasks[child].pid;
        kernel.current = waiter;
        kernel.waitpid(id as i32, 0);
        assert!(matches!(kernel.tasks[waiter].state, State::WaitingChild(..)));
        kernel.cancellation_call(CLIENT, CANCEL_REQUEST, kernel.tasks[waiter].pid);
        assert_eq!(kernel.tasks[waiter].frame.payload()[0], CANCEL_PENDING);
        assert_eq!(kernel.tasks[waiter].state, State::Ready);
        assert_eq!(kernel.tasks[child].state, State::Ready);

        kernel.tasks[child].state = State::Zombie(ChildStatus::Exited(23));
        kernel.current = CLIENT;
        kernel.waitpid(id as i32, 0);
        assert_eq!(kernel.tasks[CLIENT].frame.payload()[..2], [id, 23 << 8]);
    }

    #[test]
    fn cancel_absolute_sleep_disarms_its_clock() {
        let mut kernel = Kernel::new();
        kernel.start(&[[0x1000, 0, 0]; 5], BOOT_ARCHIVE);
        let sleeper = 3;
        kernel.tasks[sleeper].process_id = kernel.tasks[CLIENT].process_id;
        kernel.sleep(sleeper, 2, 0, u32::MAX);
        let mask = 1 << sleeper;
        assert_eq!(kernel.realtime_sleeping & mask, mask);
        kernel.cancellation_call(CLIENT, CANCEL_REQUEST, kernel.tasks[sleeper].pid);
        assert_eq!(kernel.tasks[sleeper].frame.payload()[0], CANCEL_PENDING);
        assert_eq!(kernel.sleeping & mask, 0);
        assert_eq!(kernel.realtime_sleeping & mask, 0);
    }

    #[test]
    fn cancel_signal_wait_preserves_pending_signal_and_clears_timeout() {
        use dcpu32_os_abi::signal::{signal_bit, SIGMASK, SIGPENDING, SIGUSR1, SIG_BLOCK};

        let mut kernel = Kernel::new();
        kernel.start(&[[0x1000, 0, 0]; 5], BOOT_ARCHIVE);
        let slot = 3;
        let bit = signal_bit(SIGUSR1).unwrap();
        kernel.tasks[slot].process_id = kernel.tasks[CLIENT].process_id;
        kernel.current = slot;
        kernel.signal_call(SIGMASK, SIG_BLOCK, [bit, 1, 0, 0]);
        kernel.wait_for_pending_signal(slot, bit, true, Ok(Some(100)));
        kernel.queue_signal(slot, SIGUSR1).unwrap();
        assert!(matches!(kernel.tasks[slot].state, State::WaitingSignal(_)));
        kernel.cancellation_call(CLIENT, CANCEL_REQUEST, kernel.tasks[slot].pid);
        assert_eq!(kernel.tasks[slot].frame.payload()[0], CANCEL_PENDING);
        assert_eq!(kernel.sleeping & (1 << slot), 0);
        kernel.signal_call(SIGPENDING, 0, [0; 4]);
        assert_eq!(kernel.tasks[slot].frame.payload()[0], bit);
    }

    #[test]
    fn cancel_signal_suspend_restores_original_mask_before_return() {
        use dcpu32_os_abi::signal::{signal_bit, SIGMASK, SIGUSR1, SIGUSR2, SIG_BLOCK};

        let mut kernel = Kernel::new();
        kernel.start(&[[0x1000, 0, 0]; 5], BOOT_ARCHIVE);
        let slot = 3;
        kernel.tasks[slot].process_id = kernel.tasks[CLIENT].process_id;
        let original = signal_bit(SIGUSR1).unwrap();
        kernel.current = slot;
        kernel.signal_call(SIGMASK, SIG_BLOCK, [original, 1, 0, 0]);
        kernel.suspend_for_signal(slot, 1, signal_bit(SIGUSR2).unwrap());
        kernel.cancellation_call(CLIENT, CANCEL_REQUEST, kernel.tasks[slot].pid);
        assert_eq!(kernel.tasks[slot].frame.payload()[0], CANCEL_PENDING);
        assert_eq!(kernel.tasks[slot].state, State::Ready);
        kernel.signal_call(SIGMASK, SIG_BLOCK, [0; 4]);
        assert_eq!(kernel.tasks[slot].frame.payload()[0], original);
    }
}
