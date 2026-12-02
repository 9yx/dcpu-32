//! Reader counts and writer exclusion over the kernel wait-word queue.
use core::sync::atomic::{compiler_fence, AtomicU32, Ordering};
use dcpu32_os_abi::sync::{NO_DEADLINE, RELEASE_WORD, WAIT_WORD};

use super::{absolute_micros, word_clock, DESTROYED, WAITERS};
use crate::{time::Timespec, transport::word_call, EAGAIN, EBUSY, EINTR, EINVAL, EPERM};

const WRITER: u32 = 1 << 30;

#[repr(transparent)]
pub struct RwLock(AtomicU32);

impl RwLock {
    pub const fn new() -> Self {
        Self(AtomicU32::new(0))
    }

    pub fn destroy(&self) -> Result<(), u32> {
        self.0.compare_exchange(0, DESTROYED, Ordering::AcqRel, Ordering::Relaxed)
            .map(|_| ()).map_err(|state| if state == DESTROYED { EINVAL } else { EBUSY })
    }

    pub fn lock(&self, write: bool, blocking: bool, deadline: Option<(i32, Timespec)>) -> Result<(), u32> {
        let clock = deadline.map_or(Ok(NO_DEADLINE), |(clock, _)| word_clock(clock))?;
        let mut micros = None;
        loop {
            let state = self.0.load(Ordering::Relaxed);
            if state == DESTROYED {
                return Err(EINVAL);
            }
            let held = state & !WAITERS;
            let acquisition = match (write, held) {
                (true, 0) => Some(WRITER),
                (false, WRITER) | (true, _) => None,
                (false, readers) if readers == WRITER - 1 => return Err(EAGAIN),
                (false, _) => Some(state + 1),
            };
            if let Some(next) = acquisition {
                if self.0.compare_exchange(state, next, Ordering::Acquire, Ordering::Relaxed).is_ok() {
                    return Ok(());
                }
                continue;
            }
            if !blocking {
                return Err(EBUSY);
            }

            let when = match micros {
                Some(when) => when,
                None => {
                    let when = deadline.map_or(Ok(0), |(_, time)| absolute_micros(time))?;
                    micros = Some(when);
                    when
                }
            };
            let marked = state | WAITERS;
            if state != marked && self.0.compare_exchange(state, marked, Ordering::Relaxed, Ordering::Relaxed).is_err() {
                continue;
            }
            match word_call(&self.0, WAIT_WORD, [marked, clock, when as u32, (when >> 32) as u32]) {
                Ok(()) | Err(EAGAIN | EINTR) => (),
                Err(error) => return Err(error),
            }
        }
    }

    pub fn unlock(&self) -> Result<(), u32> {
        loop {
            let state = self.0.load(Ordering::Relaxed);
            if state == DESTROYED {
                return Err(EINVAL);
            }
            match state & !WAITERS {
                0 => return Err(EPERM),
                WRITER | 1 if state & WAITERS != 0 => {
                    compiler_fence(Ordering::Release);
                    match word_call(&self.0, RELEASE_WORD, [state, 0, 0, 0]) {
                        Err(EAGAIN) => continue,
                        result => return result,
                    }
                }
                _ => {
                    let next = if state == WRITER { 0 } else { state - 1 };
                    if self.0.compare_exchange(state, next, Ordering::Release, Ordering::Relaxed).is_ok() {
                        return Ok(());
                    }
                }
            }
        }
    }
}
