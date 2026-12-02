//! Single-word spin lock for the uniprocessor guest.
use core::sync::atomic::{AtomicU32, Ordering::{Acquire, Relaxed, Release}};
use crate::{process::sched_yield, EBUSY, EINVAL};

const FREE: u32 = 0;
const HELD: u32 = 1;
const DESTROYED: u32 = 2;

#[repr(transparent)]
pub struct SpinLock(AtomicU32);

impl SpinLock {
    pub const fn new() -> Self { Self(AtomicU32::new(FREE)) }

    pub fn try_lock(&self) -> Result<(), u32> {
        self.0.compare_exchange(FREE, HELD, Acquire, Relaxed)
            .map(|_| ()).map_err(|state| if state == HELD { EBUSY } else { EINVAL })
    }

    pub fn lock(&self) -> Result<(), u32> {
        loop {
            match self.try_lock() {
                Err(EBUSY) => sched_yield()?,
                result => return result,
            }
        }
    }

    pub fn unlock(&self) -> Result<(), u32> {
        self.0.compare_exchange(HELD, FREE, Release, Relaxed).map(|_| ()).map_err(|_| EINVAL)
    }

    pub fn destroy(&self) -> Result<(), u32> {
        self.0.compare_exchange(FREE, DESTROYED, Acquire, Relaxed)
            .map(|_| ()).map_err(|state| if state == HELD { EBUSY } else { EINVAL })
    }
}
