//! Track the effective priority contribution of held ceiling mutexes.

use super::{BufferOperation, Kernel, EAGAIN, EINVAL, EPERM, MAX_TASKS};
use dcpu32_os_abi::{
    process::{SCHED_RT_MAX, TaskMask},
    sync::{MUTEX_CEILING_MASK, MUTEX_CEILING_SHIFT, MUTEX_KIND_OFFSET, MUTEX_WAITERS,
        ROBUST_NOT_RECOVERABLE, ROBUST_OWNER_DEAD},
    task_slot,
};

const LEVELS: usize = SCHED_RT_MAX as usize;

#[derive(Clone, Copy)]
struct HeldCeilings {
    counts: [u32; LEVELS],
    levels: u32,
}

impl HeldCeilings {
    const EMPTY: Self = Self { counts: [0; LEVELS], levels: 0 };
}

pub(super) struct PriorityCeilings {
    held: [HeldCeilings; MAX_TASKS],
    active: TaskMask,
}

impl PriorityCeilings {
    pub(super) const EMPTY: Self = Self { held: [HeldCeilings::EMPTY; MAX_TASKS], active: 0 };

    pub(super) fn active(&self) -> TaskMask { self.active }

    pub(super) fn clear(&mut self, slot: usize) {
        if self.active & (1 << slot) != 0 {
            self.held[slot] = HeldCeilings::EMPTY;
            self.active &= !(1 << slot);
        }
    }

    fn max(&self, slot: usize) -> u8 {
        (u32::BITS - self.held[slot].levels.leading_zeros()) as u8
    }

    fn enter(&mut self, slot: usize, level: usize) {
        self.held[slot].counts[level] += 1;
        self.held[slot].levels |= 1 << level;
        self.active |= 1 << slot;
    }

    fn leave(&mut self, slot: usize, level: usize) {
        let held = &mut self.held[slot];
        held.counts[level] -= 1;
        if held.counts[level] == 0 {
            held.levels &= !(1 << level);
        }
        if held.levels == 0 {
            self.active &= !(1 << slot);
        }
    }
}

fn level(ceiling: u32) -> Result<usize, u32> {
    let index = ceiling.wrapping_sub(1) as usize;
    if index < LEVELS { Ok(index) } else { Err(EINVAL) }
}

impl Kernel {
    pub(super) fn mutex_priority_floor(&self, slot: usize) -> u8 {
        self.tasks[slot].scheduling.assigned_priority().max(self.priority_ceiling.max(slot))
    }

    fn ceiling_kind(
        &self, slot: usize, address: u32, ceiling: u32,
        transfer: &mut impl FnMut(BufferOperation<'_>) -> Result<(), u32>,
    ) -> Result<(u32, u32), u32> {
        let address = address.checked_add(MUTEX_KIND_OFFSET).ok_or(EINVAL)?;
        let mut bytes = [0; 4];
        transfer(BufferOperation::ReadUser { root: self.tasks[slot].frame.root, address, output: &mut bytes })?;
        let kind = u32::from_le_bytes(bytes);
        if (kind & MUTEX_CEILING_MASK) >> MUTEX_CEILING_SHIFT != ceiling {
            return Err(EAGAIN);
        }
        Ok((address, kind))
    }

    pub(super) fn change_ceiling(
        &mut self, slot: usize, address: u32, [old, new, expected, _]: [u32; 4],
        transfer: &mut impl FnMut(BufferOperation<'_>) -> Result<(), u32>,
    ) {
        let result = (|| {
            let from = level(old)?;
            let to = level(new)?;
            let task = &self.tasks[slot];
            if expected & !MUTEX_WAITERS != task.pid
                || (new > task.scheduling.priority as u32 && !task.capable(dcpu32_os_abi::capability::SYS_NICE))
            {
                return Err(EPERM);
            }
            let held = &self.priority_ceiling.held[slot];
            if held.counts[from] == 0 { return Err(EINVAL); }
            if from != to && held.counts[to] == u32::MAX { return Err(EAGAIN); }

            let root = task.frame.root;
            transfer(BufferOperation::ResolveWord { root, address, expected: Some(expected), physical: &mut 0 })?;
            let (kind_address, kind) = self.ceiling_kind(slot, address, old, transfer)?;
            if from != to {
                let updated = (kind & !MUTEX_CEILING_MASK) | (new << MUTEX_CEILING_SHIFT);
                transfer(BufferOperation::WriteUser { root, address: kind_address, bytes: &updated.to_le_bytes() })?;
                self.priority_ceiling.leave(slot, from);
                self.priority_ceiling.enter(slot, to);
            }
            Ok(())
        })();
        match result {
            Ok(()) => self.tasks[slot].frame.complete(0, 0, [0; 4]),
            Err(error) => self.tasks[slot].error(error),
        }
    }

    pub(super) fn acquire_ceiling(
        &mut self, slot: usize, address: u32, expected: u32, ceiling: u32,
        transfer: &mut impl FnMut(BufferOperation<'_>) -> Result<(), u32>,
    ) {
        let result = (|| {
            let priority = self.tasks[slot].scheduling.priority as u32;
            let index = level(ceiling)?;
            self.ceiling_kind(slot, address, ceiling, transfer)?;
            if ceiling < priority {
                return Err(EINVAL);
            }
            if ceiling > priority && !self.tasks[slot].capable(dcpu32_os_abi::capability::SYS_NICE) {
                return Err(EPERM);
            }
            if self.priority_ceiling.held[slot].counts[index] == u32::MAX {
                return Err(EAGAIN);
            }
            if expected != 0 {
                if expected == ROBUST_NOT_RECOVERABLE {
                    return Err(EINVAL);
                }
                let owner = expected & !MUTEX_WAITERS;
                let owner_slot = task_slot(owner).ok_or(EINVAL)?;
                let task = &self.tasks[owner_slot];
                if task.pid == owner && task.thread_alive() {
                    return Err(EAGAIN);
                }
            }
            let task = &self.tasks[slot];
            let mut physical = 0;
            transfer(BufferOperation::ReleaseWord {
                root: task.frame.root, address, expected,
                replacement: task.pid | (expected & MUTEX_WAITERS), physical: &mut physical,
            })?;
            self.priority_ceiling.enter(slot, index);
            Ok(())
        })();
        match result {
            Ok(()) if expected == 0 => self.tasks[slot].frame.complete(0, 0, [0; 4]),
            Ok(()) => self.tasks[slot].error(ROBUST_OWNER_DEAD),
            Err(error) => self.tasks[slot].error(error),
        }
    }

    pub(super) fn release_ceiling(
        &mut self, slot: usize, address: u32, [expected, replacement, ceiling, _]: [u32; 4],
        transfer: &mut impl FnMut(BufferOperation<'_>) -> Result<(), u32>,
    ) {
        match self.release_ceiling_word(slot, address, expected, replacement, ceiling, transfer) {
            Ok(physical) => {
                self.wake_word_waiters(slot, physical, u32::MAX);
                self.tasks[slot].frame.complete(0, 0, [0; 4]);
            }
            Err(error) => self.tasks[slot].error(error),
        }
    }

    pub(super) fn release_ceiling_word(
        &mut self, slot: usize, address: u32, expected: u32, replacement: u32, ceiling: u32,
        transfer: &mut impl FnMut(BufferOperation<'_>) -> Result<(), u32>,
    ) -> Result<u32, u32> {
        let index = level(ceiling)?;
        let task = &self.tasks[slot];
        if expected & !MUTEX_WAITERS != task.pid {
            return Err(EPERM);
        }
        if !matches!(replacement, 0 | ROBUST_NOT_RECOVERABLE) || self.priority_ceiling.held[slot].counts[index] == 0 {
            return Err(EINVAL);
        }
        let mut physical = 0;
        transfer(BufferOperation::ReleaseWord { root: task.frame.root, address, expected, replacement, physical: &mut physical })?;
        self.priority_ceiling.leave(slot, index);
        Ok(physical)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scheduler::Scheduling;
    use dcpu32_os_abi::process::SCHED_FIFO;

    #[test]
    fn held_ceilings_compose_and_failed_updates_leave_priority_and_word_intact() {
        let mut kernel = Kernel::new();
        kernel.start(&[[0x1000, 0, 0]; 4], 0);
        let (owner, medium) = (2, 3);
        kernel.set_scheduling(medium, Scheduling::new(SCHED_FIFO, 10).unwrap(), false);
        kernel.tasks[owner].user_ids.effective = 1000;
        kernel.acquire_ceiling(owner, 0, 0, 20, &mut |operation| match operation {
            BufferOperation::ReadUser { output, .. } => {
                output.copy_from_slice(&(20u32 << MUTEX_CEILING_SHIFT).to_le_bytes());
                Ok(())
            }
            _ => panic!("unprivileged acquire tried to write"),
        });
        assert_eq!(kernel.tasks[owner].frame.payload()[0], EPERM);
        kernel.tasks[owner].user_ids.effective = 0;

        let mut words = [0; 3];
        let mut access = |operation: BufferOperation<'_>| match operation {
            BufferOperation::ReadUser { address, output, .. } => {
                let ceiling = if address == MUTEX_KIND_OFFSET { 8u32 } else { 20 };
                output.copy_from_slice(&(ceiling << MUTEX_CEILING_SHIFT).to_le_bytes());
                Ok(())
            }
            BufferOperation::ReleaseWord { address, expected, replacement, physical, .. } => {
                let word = &mut words[address as usize];
                if *word != expected { return Err(EAGAIN); }
                *word = replacement;
                *physical = address;
                Ok(())
            }
            _ => panic!("unexpected memory operation"),
        };
        let pid = kernel.tasks[owner].pid;
        kernel.acquire_ceiling(owner, 0, 0, 8, &mut access);
        kernel.acquire_ceiling(owner, 1, 0, 20, &mut access);
        kernel.acquire_ceiling(owner, 2, 0, 20, &mut access);
        assert_eq!(kernel.tasks[owner].scheduling.priority, 0);
        assert_eq!(kernel.realtime_next(), Some(owner));
        kernel.release_ceiling(owner, 2, [pid | MUTEX_WAITERS, 0, 20, 0], &mut access);
        assert_eq!(kernel.tasks[owner].frame.payload()[0], EAGAIN);
        kernel.release_ceiling(owner, 1, [pid, 0, 20, 0], &mut access);
        assert_eq!(kernel.realtime_next(), Some(owner));
        kernel.release_ceiling(owner, 2, [pid, 0, 20, 0], &mut access);
        assert_eq!(kernel.mutex_priority_floor(owner), 8);
        assert_eq!(kernel.realtime_next(), Some(medium));
        kernel.release_ceiling(owner, 0, [pid, 0, 8, 0], &mut access);
        assert_eq!(kernel.mutex_priority_floor(owner), 0);
        assert_eq!(words, [0; 3]);
    }

    #[test]
    fn changing_base_priority_while_protected_retains_the_fifo_position() {
        let mut kernel = Kernel::new();
        kernel.start(&[[0x1000, 0, 0]; 4], 0);
        let (owner, medium) = (2, 3);
        kernel.set_scheduling(owner, Scheduling::new(SCHED_FIFO, 8).unwrap(), false);
        kernel.set_scheduling(medium, Scheduling::new(SCHED_FIFO, 10).unwrap(), false);
        let mut access = |operation: BufferOperation<'_>| match operation {
            BufferOperation::ReadUser { output, .. } => {
                output.copy_from_slice(&(20u32 << MUTEX_CEILING_SHIFT).to_le_bytes());
                Ok(())
            }
            BufferOperation::ReleaseWord { .. } => Ok(()),
            _ => panic!("unexpected memory operation"),
        };
        let pid = kernel.tasks[owner].pid;
        kernel.acquire_ceiling(owner, 0x2000, 0, 19, &mut access);
        assert_eq!(kernel.tasks[owner].frame.payload()[0], EAGAIN);
        assert_eq!(kernel.realtime_next(), Some(medium));
        kernel.acquire_ceiling(owner, 0x2000, 0, 20, &mut access);
        assert_eq!(kernel.realtime_next(), Some(owner));
        kernel.set_scheduling(owner, Scheduling::new(SCHED_FIFO, 10).unwrap(), true);
        kernel.release_ceiling(owner, 0x2000, [pid, 0, 20, 0], &mut access);
        assert_eq!(kernel.realtime_next(), Some(owner));
    }

    #[test]
    fn condition_wait_releases_the_word_and_its_ceiling_together() {
        use dcpu32_os_abi::sync::{CANCELABLE_CONDITION, NO_DEADLINE, RELEASE_CEILING_SHIFT};
        use crate::scheduler::State;

        let mut kernel = Kernel::new();
        kernel.start(&[[0x1000, 0, 0]; 4], 0);
        let owner = 2;
        let pid = kernel.tasks[owner].pid;
        let mut word = 0;
        let mut access = |operation: BufferOperation<'_>| match operation {
            BufferOperation::ReleaseWord { address: 0x2000, expected, replacement, physical, .. } => {
                if word != expected { return Err(EAGAIN); }
                word = replacement;
                *physical = 0x3000;
                Ok(())
            }
            BufferOperation::ReadUser { address: 0x2008, output, .. } => {
                output.copy_from_slice(&(20u32 << MUTEX_CEILING_SHIFT).to_le_bytes());
                Ok(())
            }
            BufferOperation::ReadUser { address: 0x5000, output, .. } => {
                for (bytes, value) in output.chunks_exact_mut(4).zip([0x4000u32, 0x2000, pid, NO_DEADLINE, 0, 0]) {
                    bytes.copy_from_slice(&value.to_le_bytes());
                }
                Ok(())
            }
            BufferOperation::ResolveWord { address: 0x4000, physical, .. } => {
                *physical = 0x6000;
                Ok(())
            }
            _ => panic!("unexpected memory operation"),
        };
        kernel.acquire_ceiling(owner, 0x2000, 0, 20, &mut access);
        assert_eq!(kernel.mutex_priority_floor(owner), 20);
        kernel.wait_word_releasing(owner, 0x5000, CANCELABLE_CONDITION | (20 << RELEASE_CEILING_SHIFT), &mut access);
        assert_eq!(kernel.tasks[owner].state, State::WaitingWord(0x6000));
        assert_eq!(kernel.mutex_priority_floor(owner), 0);
        assert_eq!(word, 0);
    }
}
