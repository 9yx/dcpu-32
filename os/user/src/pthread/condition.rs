//! POSIX condition variables backed by the scheduler's wait-word queue.
use core::sync::atomic::{compiler_fence, AtomicU32, Ordering};
use dcpu32_os_abi::{process::CANCEL_PENDING, sync::{CANCELABLE_CONDITION, CANCELABLE_ROBUST_RELEASE, NO_DEADLINE, RELEASE_CEILING_SHIFT, WAIT_WORD_RELEASE, WAKE_WORD}};

use super::{absolute_micros, word_clock, Mutex, DESTROYED, MUTEX_RECURSIVE, PROCESS_PRIVATE, PROCESS_SHARED, WAITERS};
use crate::{
    time::{Timespec, CLOCK_REALTIME},
    transport::{invoke, word_call},
    EAGAIN, EINTR, EINVAL, EIO, EPERM, ETIMEDOUT,
};

#[derive(Clone, Copy)]
#[repr(C)]
pub struct CondAttr {
    clock: i32,
    shared: u32,
}

impl CondAttr {
    pub const DEFAULT: Self = Self { clock: CLOCK_REALTIME, shared: PROCESS_PRIVATE };

    pub fn clock(&self) -> Result<i32, u32> {
        word_clock(self.clock).map(|_| self.clock)
    }

    pub fn set_clock(&mut self, clock: i32) -> Result<(), u32> {
        self.clock()?;
        word_clock(clock)?;
        self.clock = clock;
        Ok(())
    }

    pub fn process_shared(&self) -> Result<u32, u32> {
        self.clock().map(|_| self.shared)
    }

    pub fn set_process_shared(&mut self, shared: u32) -> Result<(), u32> {
        self.clock()?;
        if shared > PROCESS_SHARED { return Err(EINVAL); }
        self.shared = shared;
        Ok(())
    }

    pub fn destroy(&mut self) -> Result<(), u32> {
        self.clock()?;
        self.clock = -1;
        Ok(())
    }
}

/// Store a process-shared condition variable in writable shared RAM.
#[repr(C)]
pub struct Condvar {
    word: AtomicU32,
    clock: i32,
}

impl Condvar {
    pub const fn new() -> Self {
        Self { word: AtomicU32::new(0), clock: CLOCK_REALTIME }
    }

    pub fn with_attr(attr: CondAttr) -> Result<Self, u32> {
        Ok(Self { clock: attr.clock()?, ..Self::new() })
    }

    /// The caller must ensure that no task can still wait on this condition.
    pub fn destroy(&self) -> Result<(), u32> {
        self.word.compare_exchange(0, 1, Ordering::AcqRel, Ordering::Relaxed)
            .map(|_| ()).map_err(|_| EINVAL)
    }

    pub fn signal(&self) -> Result<(), u32> { self.wake(1) }

    pub fn broadcast(&self) -> Result<(), u32> { self.wake(u32::MAX) }

    fn wake(&self, limit: u32) -> Result<(), u32> {
        if self.word.load(Ordering::Relaxed) != 0 { return Err(EINVAL); }
        word_call(&self.word, WAKE_WORD, [limit, 0, 0, 0])
    }

    pub fn wait(&self, mutex: &Mutex) -> Result<(), u32> {
        self.wait_target()?.wait(mutex)
    }

    pub fn timed_wait(&self, mutex: &Mutex, deadline: Timespec) -> Result<(), u32> {
        self.wait_target()?.timed_wait(mutex, deadline)
    }

    pub fn clock_wait(&self, mutex: &Mutex, clock: i32, deadline: Timespec) -> Result<(), u32> {
        self.wait_target()?.clock_wait(mutex, clock, deadline)
    }

    pub(crate) fn wait_target(&self) -> Result<CondWait, u32> {
        if self.word.load(Ordering::Relaxed) != 0 { return Err(EINVAL); }
        Ok(CondWait { address: self.word.as_ptr() as u32, clock: self.clock })
    }
}

// Keep only the address across the trap. An unblocked C waiter may still
// need to reacquire the mutex after the condition variable is destroyed.
pub(crate) struct CondWait {
    address: u32,
    clock: i32,
}

impl CondWait {
    pub(crate) fn wait(self, mutex: &Mutex) -> Result<(), u32> {
        self.wait_until(mutex, NO_DEADLINE, 0)
    }

    pub(crate) fn timed_wait(self, mutex: &Mutex, deadline: Timespec) -> Result<(), u32> {
        let clock = self.clock;
        self.clock_wait(mutex, clock, deadline)
    }

    pub(crate) fn clock_wait(self, mutex: &Mutex, clock: i32, deadline: Timespec) -> Result<(), u32> {
        self.wait_until(mutex, word_clock(clock)?, absolute_micros(deadline)?)
    }

    fn wait_until(self, mutex: &Mutex, clock: u32, deadline: u64) -> Result<(), u32> {
        let owner = mutex.owner_id()?;
        let recursive = mutex.kind() == MUTEX_RECURSIVE && mutex.depth() > 1;
        let result = loop {
            let state = mutex.owner.load(Ordering::Relaxed);
            if state == DESTROYED { return Err(EINVAL); }
            if state & !WAITERS != owner { return Err(EPERM); }
            let release = if recursive { 0 } else { mutex.owner.as_ptr() as u32 };
            let request = [
                self.address, release, state,
                clock, deadline as u32, (deadline >> 32) as u32,
            ];
            compiler_fence(Ordering::Release);
            let flags = if !recursive && mutex.release_value() != 0 {
                CANCELABLE_ROBUST_RELEASE
            } else {
                CANCELABLE_CONDITION
            };
            let ceiling = if recursive { 0 } else { mutex.ceiling() };
            let flags = flags | (ceiling << RELEASE_CEILING_SHIFT);
            let reply = invoke(WAIT_WORD_RELEASE, request.as_ptr() as u32, [flags, 0, 0, 0]);
            match (reply.status, reply.words[0]) {
                (0, _) | (_, EINTR) => break Ok(()),
                (_, error @ (ETIMEDOUT | CANCEL_PENDING)) => break Err(error),
                (_, EAGAIN) if recursive => return Err(EINVAL),
                (_, EAGAIN) => (), // A contender may have marked the mutex.
                (_, 0) => return Err(EIO),
                (_, errno) => return Err(errno),
            }
        };
        let reacquired = if recursive { Ok(()) } else { mutex.lock() };
        if result == Err(CANCEL_PENDING) {
            return super::cancellation::checkpoint(result);
        }
        reacquired.and(result)
    }
}
