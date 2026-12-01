//! POSIX semaphores in private or shared user memory.

use core::sync::atomic::{AtomicU32, Ordering};
use dcpu32_os_abi::sync::{MONOTONIC, NO_DEADLINE, REALTIME, WAIT_WORD, WAKE_WORD};

use crate::{time::{self, Timespec, CLOCK_MONOTONIC, CLOCK_REALTIME}, EAGAIN, EINVAL, EIO, EOVERFLOW};

mod named;
pub use crate::config::SEM_VALUE_MAX;
pub use named::NamedSemaphore;
pub(crate) use named::{close_named, open_named, unlink_named};
const CONTENDED: u32 = 1 << 31;

/// Store this object in a writable shared mapping for interprocess use.
#[repr(transparent)]
pub struct Semaphore {
    state: AtomicU32,
}

impl Semaphore {
    pub const fn new(value: u32) -> Result<Self, u32> {
        if value > SEM_VALUE_MAX {
            return Err(EINVAL);
        }
        Ok(Self { state: AtomicU32::new(value) })
    }

    pub fn value(&self) -> u32 {
        self.state.load(Ordering::Relaxed) & SEM_VALUE_MAX
    }

    pub fn try_wait(&self) -> Result<(), u32> {
        let mut state = self.state.load(Ordering::Relaxed);
        loop {
            if state & SEM_VALUE_MAX == 0 {
                return Err(EAGAIN);
            }
            match self.state.compare_exchange_weak(state, state - 1, Ordering::Acquire, Ordering::Relaxed) {
                Ok(_) => return Ok(()),
                Err(current) => state = current,
            }
        }
    }

    pub fn post(&self) -> Result<(), u32> {
        let mut state = self.state.load(Ordering::Relaxed);
        loop {
            if state & SEM_VALUE_MAX == SEM_VALUE_MAX {
                return Err(EOVERFLOW);
            }
            match self.state.compare_exchange_weak(state, state + 1, Ordering::Release, Ordering::Relaxed) {
                Ok(_) => break,
                Err(current) => state = current,
            }
        }
        // The bit stays set after contention so that a timed-out or killed
        // waiter cannot remove a new waiter's registration.
        if state & CONTENDED != 0 {
            self.word_call(WAKE_WORD, [1, 0, 0, 0])?;
        }
        Ok(())
    }

    pub fn wait(&self) -> Result<(), u32> {
        self.try_wait().or_else(|_| self.wait_contended(NO_DEADLINE, 0))
    }

    pub fn timed_wait(&self, deadline: Timespec) -> Result<(), u32> {
        self.clock_wait(CLOCK_REALTIME, deadline)
    }

    pub fn clock_wait(&self, clock: i32, deadline: Timespec) -> Result<(), u32> {
        let clock = match clock {
            CLOCK_REALTIME => REALTIME,
            CLOCK_MONOTONIC => MONOTONIC,
            _ => return Err(EINVAL),
        };
        if self.try_wait().is_ok() {
            return Ok(());
        }
        // Negative epochs are already due. Validate the subsecond field
        // even in this case, and round future deadlines up to a clock tick.
        let time = time::to_micros(Timespec::new(deadline.tv_sec.max(0), deadline.tv_nsec), true)?;
        self.wait_contended(clock, if deadline.tv_sec < 0 { 0 } else { time })
    }

    fn wait_contended(&self, clock: u32, deadline: u64) -> Result<(), u32> {
        loop {
            if self.try_wait().is_ok() {
                return Ok(());
            }
            if let Err(state) = self.state.compare_exchange(0, CONTENDED, Ordering::Relaxed, Ordering::Relaxed) {
                if state != CONTENDED {
                    continue;
                }
            }
            match self.word_call(WAIT_WORD, [CONTENDED, clock, deadline as u32, (deadline >> 32) as u32]) {
                Ok(()) | Err(EAGAIN) => (),
                Err(errno) => return Err(errno),
            }
        }
    }

    fn word_call(&self, operation: u32, words: [u32; 4]) -> Result<(), u32> {
        let reply = crate::transport::invoke(operation, self.state.as_ptr() as u32, words);
        match (reply.status, reply.words[0]) {
            (0, _) => Ok(()),
            (_, 0) => Err(EIO),
            (_, errno) => Err(errno),
        }
    }
}
