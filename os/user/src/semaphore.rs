//! POSIX semaphores in private or shared user memory.

use core::sync::atomic::{compiler_fence, AtomicU32, Ordering};
use dcpu32_os_abi::sync::{MONOTONIC, NO_DEADLINE, POST_SEMAPHORE, REALTIME, SEM_CONTENDED, WAIT_SEMAPHORE};

use crate::{pthread::cancellation::{checkpoint, pthread_testcancel}, time::{self, Timespec, CLOCK_MONOTONIC, CLOCK_REALTIME},
            transport::word_call, EAGAIN, EINVAL, EOVERFLOW};

mod named;
pub use crate::config::SEM_VALUE_MAX;
pub use named::NamedSemaphore;
pub(crate) use named::{close_named, open_named, unlink_named};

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
            if state & SEM_CONTENDED != 0 {
                compiler_fence(Ordering::Release);
                match word_call(&self.state, POST_SEMAPHORE, [state, 0, 0, 0]) {
                    Err(EAGAIN) => state = self.state.load(Ordering::Relaxed),
                    result => return result,
                }
            } else {
                match self.state.compare_exchange_weak(state, state + 1, Ordering::Release, Ordering::Relaxed) {
                    Ok(_) => return Ok(()),
                    Err(current) => state = current,
                }
            }
        }
    }

    pub fn wait(&self) -> Result<(), u32> {
        pthread_testcancel();
        self.wait_contended(NO_DEADLINE, 0)
    }

    pub fn timed_wait(&self, deadline: Timespec) -> Result<(), u32> {
        self.clock_wait(CLOCK_REALTIME, deadline)
    }

    pub fn clock_wait(&self, clock: i32, deadline: Timespec) -> Result<(), u32> {
        pthread_testcancel();
        let clock = match clock {
            CLOCK_REALTIME => REALTIME,
            CLOCK_MONOTONIC => MONOTONIC,
            _ => return Err(EINVAL),
        };
        if self.try_wait().is_ok() {
            return Ok(());
        }
        self.wait_contended(clock, time::absolute_micros(deadline)?)
    }

    fn wait_contended(&self, clock: u32, deadline: u64) -> Result<(), u32> {
        loop {
            if self.try_wait().is_ok() {
                return Ok(());
            }
            // Once marked, posts consult the kernel even if a waiter has timed out.
            if let Err(state) = self.state.compare_exchange(0, SEM_CONTENDED, Ordering::Relaxed, Ordering::Relaxed) {
                if state != SEM_CONTENDED {
                    continue;
                }
            }
            match word_call(&self.state, WAIT_SEMAPHORE, [0, clock, deadline as u32, (deadline >> 32) as u32]) {
                Ok(()) => {
                    compiler_fence(Ordering::Acquire);
                    return Ok(());
                }
                Err(EAGAIN) => (),
                Err(errno) => return checkpoint(Err(errno)),
            }
        }
    }
}
