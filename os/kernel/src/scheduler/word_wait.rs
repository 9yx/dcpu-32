//! Scheduler policy for blocking on a validated user word.

use super::{BufferOperation, Kernel, State, EFAULT, EINVAL, MAX_TASKS};
use dcpu32_os_abi::{process::{CANCEL_PENDING, TaskMask}, sync::{
    CANCELABLE_CONDITION, CANCELABLE_ROBUST_RELEASE, MONOTONIC, MUTEX_WAITERS, NO_DEADLINE, REALTIME, ROBUST_CHECK,
    RELEASE_CEILING_SHIFT, ROBUST_NOT_RECOVERABLE, ROBUST_OWNER_DEAD, SEM_CONTENDED, WAIT_INHERIT, WAIT_ROBUST, WAIT_ROBUST_INHERIT, WAIT_SEMAPHORE, WAIT_WORD, WAIT_WORD_CANCELABLE,
}, task_slot};

pub(super) const ETIMEDOUT: u32 = 110;
const EOVERFLOW: u32 = 75;

pub(super) struct WaitOrder {
    sequence: u64,
    arrived: [u64; MAX_TASKS],
    semaphore_addresses: [Option<u32>; MAX_TASKS],
    robust_owners: [u32; MAX_TASKS],
    inheritance_owners: [u32; MAX_TASKS],
    inheritance_waiters: TaskMask,
    cancelable: TaskMask,
}

enum WaitKind {
    Ordinary,
    Cancelable,
    Condition,
    Semaphore(u32),
    Mutex { owner: u32, robust: bool, inherit: bool },
}

impl WaitKind {
    fn cancelable(&self) -> bool {
        matches!(self, Self::Cancelable | Self::Condition | Self::Semaphore(_))
    }
}

impl WaitOrder {
    pub const EMPTY: Self = Self {
        sequence: 0, arrived: [0; MAX_TASKS], semaphore_addresses: [None; MAX_TASKS],
        robust_owners: [0; MAX_TASKS], inheritance_owners: [0; MAX_TASKS],
        inheritance_waiters: 0, cancelable: 0,
    };

    fn enqueue(&mut self, slot: usize, kind: WaitKind) {
        self.arrived[slot] = self.sequence;
        self.sequence = self.sequence.wrapping_add(1);
        self.robust_owners[slot] = match kind {
            WaitKind::Mutex { owner, robust: true, .. } => owner,
            _ => 0,
        };
        self.inheritance_waiters &= !(1 << slot);
        if let WaitKind::Mutex { owner, inherit: true, .. } = kind {
            self.inheritance_owners[slot] = owner;
            self.inheritance_waiters |= 1 << slot;
        }
        self.cancelable = (self.cancelable & !(1 << slot)) | (TaskMask::from(kind.cancelable()) << slot);
        self.semaphore_addresses[slot] = match kind {
            WaitKind::Semaphore(address) => Some(address),
            _ => None,
        };
    }

    pub(super) fn cancelable(&self, slot: usize) -> bool {
        self.cancelable & (1 << slot) != 0
    }

    fn age(&self, slot: usize) -> u64 {
        self.sequence.wrapping_sub(self.arrived[slot])
    }

    fn semaphore(&self, slot: usize) -> bool {
        self.semaphore_addresses[slot].is_some()
    }
}

impl Kernel {
    pub(super) fn futex(
        &mut self, slot: usize, address: u32, [op, val, timeout, layout]: [u32; 4],
        transfer: &mut impl FnMut(BufferOperation<'_>) -> Result<(), u32>,
    ) {
        use dcpu32_os_abi::sync::{FUTEX_PRIVATE_FLAG, FUTEX_WAIT, FUTEX_WAKE};
        let command = op & !FUTEX_PRIVATE_FLAG;
        let result = (|| {
            if !matches!(command, FUTEX_WAIT | FUTEX_WAKE) { return Err(38); }
            if address & 3 != 0 { return Err(EINVAL); }
            let root = self.tasks[slot].frame.root;
            let delay = if command == FUTEX_WAIT && timeout != 0 {
                let mut bytes = [0; 16];
                use dcpu32_os_abi::sync::{FUTEX_NATIVE_TIME, FUTEX_TIME32, FUTEX_TIME64};
                let len = match layout {
                    FUTEX_NATIVE_TIME | FUTEX_TIME64 => 16,
                    FUTEX_TIME32 => 8,
                    _ => return Err(EINVAL),
                };
                transfer(BufferOperation::ReadUser { root, address: timeout, output: &mut bytes[..len] })?;
                let i32_at = |i: usize| i64::from(i32::from_le_bytes(bytes[i..i+4].try_into().unwrap()));
                let i64_at = |i: usize| i64::from_le_bytes(bytes[i..i+8].try_into().unwrap());
                let (seconds, nanos) = match layout {
                    FUTEX_TIME32 => (i32_at(0), i32_at(4)),
                    FUTEX_TIME64 => (i64_at(0), i64_at(8)),
                    _ => (i64_at(0), i32_at(8)),
                };
                if seconds < 0 || !(0..1_000_000_000).contains(&nanos) { return Err(EINVAL); }
                Some((seconds as u64).saturating_mul(1_000_000).saturating_add(u64::from((nanos as u32).div_ceil(1000))))
            } else { None };
            let mut physical = 0;
            transfer(BufferOperation::ResolveFutex { root, address,
                expected: (command == FUTEX_WAIT).then_some(val), physical: &mut physical })?;
            let key = if op & FUTEX_PRIVATE_FLAG != 0 {
                // Both virtual address and address space distinguish private aliases.
                (u64::from(root) << 32) | u64::from(address | 1)
            } else { u64::from(physical) };
            if command == FUTEX_WAKE {
                let count = self.wake_key_waiters(slot, key, val);
                self.tasks[slot].frame.complete(0, 0, [count, 0, 0, 0]);
            } else {
                self.park_on_word(slot, key, MONOTONIC, 0, delay, WaitKind::Ordinary);
            }
            Ok(())
        })();
        if let Err(errno) = result { self.tasks[slot].error(errno); }
    }

    pub(super) fn wait_word(
        &mut self, slot: usize, address: u32, [expected, clock, lo, hi]: [u32; 4],
        operation: u32,
        transfer: &mut impl FnMut(BufferOperation<'_>) -> Result<(), u32>,
    ) {
        let robust = matches!(operation, WAIT_ROBUST | WAIT_ROBUST_INHERIT);
        let inherit = matches!(operation, WAIT_INHERIT | WAIT_ROBUST_INHERIT);
        if inherit && expected & MUTEX_WAITERS == 0 {
            return self.tasks[slot].error(EINVAL);
        }
        let cancelable = operation == WAIT_WORD && clock & WAIT_WORD_CANCELABLE != 0;
        let clock = if cancelable { clock & !WAIT_WORD_CANCELABLE } else { clock };
        let check_only = robust && clock == ROBUST_CHECK;
        let semaphore = operation == WAIT_SEMAPHORE;
        let deadline = u64::from(lo) | (u64::from(hi) << 32);
        let delay = match self.word_delay(if check_only { NO_DEADLINE } else { clock }, deadline) {
            Ok(delay) => delay,
            Err(errno) => return self.tasks[slot].error(errno),
        };
        let expected = if semaphore { SEM_CONTENDED } else { expected };
        let mut physical = 0;
        if let Err(errno) = transfer(BufferOperation::ResolveWord {
            root: self.tasks[slot].frame.root, address, expected: Some(expected), physical: &mut physical,
        }) {
            return self.tasks[slot].error(errno);
        }
        let kind = if robust || inherit {
            let owner = expected & !MUTEX_WAITERS;
            let target = task_slot(owner).filter(|&index| {
                self.tasks[index].pid == owner && self.tasks[index].thread_alive()
            });
            if robust && target.is_none() {
                return self.tasks[slot].error(ROBUST_OWNER_DEAD);
            }
            if check_only {
                self.tasks[slot].frame.complete(0, 0, [0; 4]);
                return;
            }
            if let Some(target) = target.filter(|_| inherit) {
                // A PID from user RAM is insufficient to donate across address spaces.
                let root = self.tasks[target].frame.root;
                if self.is_service(target) || (root != self.tasks[slot].frame.root
                    && transfer(BufferOperation::CheckWordAlias { root, address_hint: address, physical }).is_err())
                {
                    return self.tasks[slot].error(EINVAL);
                }
            }
            // Stalled mutexes keep waiting after an owner dies.
            WaitKind::Mutex { owner, robust, inherit: inherit && target.is_some() }
        } else if semaphore {
            WaitKind::Semaphore(address)
        } else if cancelable {
            WaitKind::Cancelable
        } else {
            WaitKind::Ordinary
        };
        self.park_on_word(slot, u64::from(physical), clock, deadline, delay, kind);
    }

    pub(super) fn wait_word_releasing(
        &mut self, slot: usize, request: u32, flags: u32,
        transfer: &mut impl FnMut(BufferOperation<'_>) -> Result<(), u32>,
    ) {
        let result = (|| {
            let ceiling = flags >> RELEASE_CEILING_SHIFT;
            let flags = flags & ((1 << RELEASE_CEILING_SHIFT) - 1);
            let kind = match flags {
                0 => WaitKind::Ordinary,
                CANCELABLE_CONDITION | CANCELABLE_ROBUST_RELEASE => WaitKind::Condition,
                _ => return Err(EINVAL),
            };
            let root = self.tasks[slot].frame.root;
            let mut input = [0; 24];
            transfer(BufferOperation::ReadUser { root, address: request, output: &mut input })?;
            let [address, release, expected, clock, lo, hi] =
                core::array::from_fn(|i| u32::from_le_bytes(input[i * 4..i * 4 + 4].try_into().unwrap()));
            let deadline = u64::from(lo) | (u64::from(hi) << 32);
            let delay = self.word_delay(clock, deadline)?;
            let keep_mutex = matches!(kind, WaitKind::Condition) && release == 0;
            if ceiling != 0 && (!matches!(kind, WaitKind::Condition) || keep_mutex) {
                return Err(EINVAL);
            }
            let mut waiting_on = 0;
            transfer(BufferOperation::ResolveWord {
                root, address, expected: keep_mutex.then_some(0), physical: &mut waiting_on,
            })?;
            if !keep_mutex {
                let replacement = if flags == CANCELABLE_ROBUST_RELEASE { ROBUST_NOT_RECOVERABLE } else { 0 };
                let released = if ceiling != 0 {
                    self.release_ceiling_word(slot, release, expected, replacement, ceiling, transfer)?
                } else {
                    let mut physical = 0;
                    transfer(BufferOperation::ReleaseWord {
                        root, address: release, expected, replacement, physical: &mut physical,
                    })?;
                    physical
                };
                // No other task can run between release and registration.
                self.wake_word_waiters(slot, released, u32::MAX);
            }
            self.park_on_word(slot, u64::from(waiting_on), clock, deadline, delay, kind);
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

    fn park_on_word(
        &mut self, slot: usize, physical: u64, clock: u32, deadline: u64, delay: Option<u64>, kind: WaitKind,
    ) {
        if kind.cancelable() && self.take_cancellation(slot) {
            return self.tasks[slot].error(CANCEL_PENDING);
        }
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
        self.word_wait_order.enqueue(slot, kind);
        self.tasks[slot].state = State::WaitingWord(physical);
        self.interrupt_for_signal(slot);
    }

    pub(super) fn post_semaphore(
        &mut self, slot: usize, address: u32, expected: u32,
        transfer: &mut impl FnMut(BufferOperation<'_>) -> Result<(), u32>,
    ) {
        if expected & SEM_CONTENDED == 0 {
            return self.tasks[slot].error(EINVAL);
        }
        let result = (|| {
            let root = self.tasks[slot].frame.root;
            let mut physical = 0;
            transfer(BufferOperation::ResolveWord { root, address, expected: Some(expected), physical: &mut physical })?;
            let next = expected.checked_add(1).ok_or(EOVERFLOW)?;
            while let Some(waiter) = self.next_word_waiter(u64::from(physical), true) {
                // A sibling can change the blocked task's address space.
                let mut mapped = 0;
                let mapping = transfer(BufferOperation::ResolveWord {
                    root: self.tasks[waiter].frame.root,
                    address: self.word_wait_order.semaphore_addresses[waiter].unwrap(),
                    expected: None,
                    physical: &mut mapped,
                });
                if mapping.is_ok() && mapped == physical {
                    self.finish_word_wait(waiter, 0);
                    self.realtime_tail(waiter);
                    return Ok(());
                }
                self.finish_word_wait(waiter, EFAULT);
            }
            transfer(BufferOperation::WriteUser { root, address, bytes: &next.to_le_bytes() })
        })();
        match result {
            Ok(()) => self.tasks[slot].frame.complete(0, 0, [0; 4]),
            Err(error) => self.tasks[slot].error(error),
        }
    }

    pub(super) fn wake_word(
        &mut self, slot: usize, address: u32, limit: u32, release: Option<(u32, u32)>,
        transfer: &mut impl FnMut(BufferOperation<'_>) -> Result<(), u32>,
    ) {
        let mut physical = 0;
        let root = self.tasks[slot].frame.root;
        let operation = match release {
            Some((expected, replacement @ (0 | ROBUST_NOT_RECOVERABLE))) =>
                BufferOperation::ReleaseWord { root, address, expected, replacement, physical: &mut physical },
            Some(_) => return self.tasks[slot].error(EINVAL),
            None => BufferOperation::ResolveWord { root, address, expected: None, physical: &mut physical },
        };
        if let Err(errno) = transfer(operation) {
            return self.tasks[slot].error(errno);
        }
        let count = self.wake_word_waiters(slot, physical, limit);
        self.tasks[slot].frame.complete(0, 0, [count, 0, 0, 0]);
    }

    pub(super) fn wake_word_waiters(&mut self, slot: usize, physical: u32, limit: u32) -> u32 {
        self.wake_key_waiters(slot, u64::from(physical), limit)
    }

    fn wake_key_waiters(&mut self, slot: usize, physical: u64, limit: u32) -> u32 {
        let mut count = 0;
        if limit >= self.slot_end as u32 {
            for waiter in (slot + 1..self.slot_end).chain(0..slot) {
                if self.tasks[waiter].state == State::WaitingWord(physical) && !self.word_wait_order.semaphore(waiter) {
                    self.finish_word_wait(waiter, 0);
                    count += 1;
                }
            }
            return count;
        }
        while count < limit {
            let Some(waiter) = self.next_word_waiter(physical, false) else { break };
            self.finish_word_wait(waiter, 0);
            self.realtime_tail(waiter);
            count += 1;
        }
        count
    }

    fn next_word_waiter(&self, physical: u64, semaphore: bool) -> Option<usize> {
        let (_, inherited) = self.inherited_mutex_priorities();
        (0..self.slot_end)
            .filter(|&waiter| self.tasks[waiter].state == State::WaitingWord(physical)
                && self.word_wait_order.semaphore(waiter) == semaphore)
            .max_by_key(|&waiter| {
                (self.mutex_priority_floor(waiter).max(inherited[waiter]), self.word_wait_order.age(waiter))
            })
    }

    pub(super) fn inherited_mutex_priorities(&self) -> (TaskMask, [u8; MAX_TASKS]) {
        let mut boosted = 0;
        let mut priorities = [0; MAX_TASKS];
        let mut waiters = self.word_wait_order.inheritance_waiters;
        while waiters != 0 {
            let donor = waiters.trailing_zeros() as usize;
            waiters &= waiters - 1;
            let priority = self.mutex_priority_floor(donor);
            if priority == 0 { continue; }
            let mut slot = donor;
            // Each waiter has one outgoing edge. A complete walk can visit
            // at most MAX_TASKS slots, including in the case of a cycle.
            while self.word_wait_order.inheritance_waiters & (1 << slot) != 0
                && matches!(self.tasks[slot].state, State::WaitingWord(_))
            {
                let owner = self.word_wait_order.inheritance_owners[slot];
                let Some(next) = task_slot(owner) else { break };
                let task = &self.tasks[next];
                if task.pid != owner || !task.thread_alive() || priorities[next] >= priority {
                    break;
                }
                boosted |= 1 << next;
                priorities[next] = priority;
                slot = next;
            }
        }
        (boosted, priorities)
    }

    pub(super) fn wake_robust_waiters(&mut self, owner: u32) {
        if owner == 0 { return; }
        for slot in 0..self.slot_end {
            if self.word_wait_order.robust_owners[slot] == owner && matches!(self.tasks[slot].state, State::WaitingWord(_)) {
                self.finish_word_wait(slot, 0);
                self.realtime_tail(slot);
            }
        }
    }

    pub(super) fn finish_word_wait(&mut self, slot: usize, errno: u32) {
        self.word_wait_order.inheritance_waiters &= !(1 << slot);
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
    use core::cell::Cell;
    use crate::scheduler::realtime::Scheduling;
    use dcpu32_os_abi::{process::{SCHED_FIFO, SCHED_RR}, BOOT_ARCHIVE};

    #[test]
    fn cancellation_clears_condition_and_semaphore_waits_and_their_timers() {
        use crate::scheduler::CLIENT;
        use dcpu32_os_abi::process::{CANCEL_REQUEST, CANCEL_TEST};

        let mut kernel = Kernel::new();
        kernel.start(&[[0x1000, 0, 0]; 5], BOOT_ARCHIVE);
        for (slot, kind) in [(3, WaitKind::Condition), (4, WaitKind::Semaphore(0x2000))] {
            kernel.tasks[slot].process_id = kernel.tasks[CLIENT].process_id;
            kernel.park_on_word(slot, 0x3000, MONOTONIC, 100, Some(100), kind);
            assert_ne!(kernel.sleeping & (1 << slot), 0);
            let id = kernel.tasks[slot].pid;
            kernel.cancellation_call(CLIENT, CANCEL_REQUEST, id);
            assert_eq!(kernel.tasks[slot].state, State::Ready);
            assert_eq!(kernel.tasks[slot].frame.payload()[0], CANCEL_PENDING);
            assert_eq!(kernel.sleeping & (1 << slot), 0);
            kernel.cancellation_call(slot, CANCEL_TEST, 0);
            assert_eq!(kernel.tasks[slot].frame.payload()[0], 0);
        }
    }

    #[test]
    fn mutex_priority_propagates_through_a_chain_and_expires_with_a_wait() {
        let mut kernel = Kernel::new();
        kernel.start(&[[0x1000, 0, 0]; 6], 0);
        let (owner, middle, high, competing) = (2, 3, 4, 5);
        for slot in [middle, high] {
            kernel.tasks[slot].process_id = kernel.tasks[owner].process_id;
        }
        kernel.set_scheduling(high, Scheduling::new(SCHED_FIFO, 20).unwrap(), false);
        kernel.set_scheduling(competing, Scheduling::new(SCHED_FIFO, 10).unwrap(), false);
        let mut resolve = |operation: BufferOperation<'_>| match operation {
            BufferOperation::ResolveWord { address, physical, .. } => {
                *physical = address;
                Ok(())
            }
            BufferOperation::CheckWordAlias { .. } => Err(EFAULT),
            _ => panic!("unexpected memory operation"),
        };
        for (waiter, target, address) in [(middle, owner, 0x1000), (high, middle, 0x2000)] {
            let expected = kernel.tasks[target].pid | (1 << 31);
            kernel.wait_word(waiter, address, [expected, MONOTONIC, if waiter == high { 100 } else { 200 }, 0], WAIT_INHERIT, &mut resolve);
            assert_eq!(kernel.tasks[waiter].state, State::WaitingWord(u64::from(address)));
        }
        assert_eq!(kernel.realtime_next(), Some(owner));
        kernel.sample_clock(100);
        assert_eq!(kernel.tasks[high].frame.payload()[0], ETIMEDOUT);
        kernel.tasks[high].state = State::Sleeping;
        assert_eq!(kernel.realtime_next(), Some(competing));
        let unrelated = kernel.tasks[owner].pid | MUTEX_WAITERS;
        kernel.tasks[competing].frame.root = 0x9000;
        kernel.wait_word(competing, 0x1000, [unrelated, NO_DEADLINE, 0, 0], WAIT_INHERIT, &mut resolve);
        assert_eq!(kernel.tasks[competing].frame.payload()[0], EINVAL);
        assert_eq!(kernel.realtime_next(), Some(competing));
    }

    #[test]
    fn private_futexes_distinguish_address_spaces_and_virtual_aliases() {
        use dcpu32_os_abi::sync::{FUTEX_PRIVATE_FLAG as PRIVATE, FUTEX_WAIT as WAIT, FUTEX_WAKE as WAKE};
        let mut kernel = Kernel::new();
        kernel.start(&[[0x1000, 0, 0]; 6], 0);
        kernel.tasks[4].frame.root = 0x3000;
        kernel.tasks[5].frame.root = 0x3000;
        let mut resolve = |operation: BufferOperation<'_>| match operation {
            BufferOperation::ResolveFutex { physical, .. } => { *physical = 0x9000; Ok(()) }
            _ => panic!("unexpected memory operation"),
        };
        kernel.futex(3, 0x4000, [WAIT | PRIVATE, 0, 0, 0], &mut resolve);
        for (slot, address, command) in [(4, 0x4000, WAKE | PRIVATE), (2, 0x5000, WAKE | PRIVATE), (2, 0x4000, WAKE)] {
            kernel.futex(slot, address, [command, 1, 0, 0], &mut resolve);
            assert_eq!(kernel.tasks[slot].frame.payload()[0], 0);
        }
        kernel.futex(2, 0x4000, [WAKE | PRIVATE, 1, 0, 0], &mut resolve);
        assert_eq!(kernel.tasks[2].frame.payload()[0], 1);
        kernel.futex(3, 0x4000, [WAIT, 0, 0, 0], &mut resolve);
        kernel.futex(4, 0x5000, [WAKE, 1, 0, 0], &mut resolve);
        assert_eq!(kernel.tasks[4].frame.payload()[0], 1);
    }

    #[test]
    fn limited_wake_uses_current_priority_then_wait_order() {
        let mut kernel = Kernel::new();
        kernel.start(&[[0x1000, 0, 0]; 5], BOOT_ARCHIVE);
        let physical: u32 = 0x1000;
        for (slot, policy, priority) in [(2, SCHED_FIFO, 5), (4, SCHED_RR, 1), (3, SCHED_FIFO, 10)] {
            kernel.set_scheduling(slot, Scheduling::new(policy, priority).unwrap(), false);
            kernel.park_on_word(slot, u64::from(physical), NO_DEADLINE, 0, None, WaitKind::Ordinary);
        }
        kernel.set_scheduling(4, Scheduling::new(SCHED_RR, 10).unwrap(), true);
        assert_eq!(kernel.wake_word_waiters(1, physical, 1), 1);
        assert_eq!(kernel.tasks[4].state, State::Ready);
        assert_eq!(kernel.tasks[3].state, State::WaitingWord(u64::from(physical)));
        assert_eq!(kernel.tasks[2].state, State::WaitingWord(u64::from(physical)));
        assert_eq!(kernel.wake_word_waiters(1, physical, 1), 1);
        assert_eq!(kernel.tasks[3].state, State::Ready);
        assert_eq!(kernel.tasks[2].state, State::WaitingWord(u64::from(physical)));
        assert_eq!(kernel.wake_word_waiters(1, physical, u32::MAX), 1);
        assert_eq!(kernel.tasks[2].state, State::Ready);
    }

    #[test]
    fn semaphore_posts_skip_stale_waiter_mappings_and_leave_generic_waiters_alone() {
        let mut kernel = Kernel::new();
        kernel.start(&[[0x1000, 0, 0]; 5], BOOT_ARCHIVE);
        let physical: u32 = 0x1000;
        kernel.park_on_word(2, u64::from(physical), NO_DEADLINE, 0, None, WaitKind::Semaphore(0x2000));
        kernel.park_on_word(3, u64::from(physical), NO_DEADLINE, 0, None, WaitKind::Semaphore(0x3000));
        kernel.park_on_word(4, u64::from(physical), NO_DEADLINE, 0, None, WaitKind::Ordinary);

        let count = Cell::new(SEM_CONTENDED);
        let mut transfer = |operation: BufferOperation<'_>| match operation {
            BufferOperation::ResolveWord { address: 0x2000, physical, .. } => {
                *physical = 0x9000;
                Ok(())
            }
            BufferOperation::ResolveWord { physical, .. } => {
                *physical = 0x1000;
                Ok(())
            }
            BufferOperation::WriteUser { address: 0x4000, bytes, .. } => {
                count.set(u32::from_le_bytes(bytes.try_into().unwrap()));
                Ok(())
            }
            _ => panic!("unexpected memory operation"),
        };
        kernel.post_semaphore(1, 0x4000, SEM_CONTENDED, &mut transfer);
        assert_eq!(kernel.tasks[2].frame.payload()[0], EFAULT);
        assert_eq!(kernel.tasks[3].state, State::Ready);
        assert_eq!(kernel.tasks[4].state, State::WaitingWord(u64::from(physical)));
        assert_eq!(count.get(), SEM_CONTENDED);
        kernel.post_semaphore(1, 0x4000, SEM_CONTENDED, &mut transfer);
        assert_eq!(count.get(), SEM_CONTENDED + 1);
    }
}
