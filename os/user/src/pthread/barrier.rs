//! Reusable rendezvous backed by a physical wait word for both sharing modes.
use core::sync::atomic::{compiler_fence, AtomicU32, Ordering::{Acquire, AcqRel, Release}};
use dcpu32_os_abi::sync::{NO_DEADLINE, RELEASE_WORD, WAIT_WORD, WAKE_WORD};
use crate::{transport::word_call, EAGAIN, EBUSY, EINTR, EINVAL};

const LEAVING: u32 = 1 << 31;
const DESTROYED: u32 = LEAVING; // No live round has zero departures outstanding.

#[repr(C)]
pub struct Barrier {
    count: u32,
    state: AtomicU32,
}

impl Barrier {
    pub fn new(count: u32) -> Result<Self, u32> {
        if count == 0 || count >= LEAVING { return Err(EINVAL); }
        Ok(Self { count, state: AtomicU32::new(0) })
    }

    fn sleep(&self, state: u32) -> Result<(), u32> {
        match word_call(&self.state, WAIT_WORD, [state, NO_DEADLINE, 0, 0]) {
            Ok(()) | Err(EAGAIN | EINTR) => Ok(()),
            Err(error) => Err(error),
        }
    }

    /// True for exactly one participant per round.
    pub fn wait(&self) -> Result<bool, u32> {
        let serial = loop {
            let state = self.state.load(Acquire);
            if state == DESTROYED { return Err(EINVAL); }
            if self.count == 1 {
                // Even a single-participant round synchronizes memory.
                self.state.compare_exchange(0, 0, AcqRel, Acquire).map_err(|_| EINVAL)?;
                return Ok(true);
            }
            if state & LEAVING != 0 {
                self.sleep(state)?;
                continue;
            }
            let arrived = state + 1;
            let serial = arrived == self.count;
            let next = if serial { LEAVING | arrived } else { arrived };
            if self.state.compare_exchange(state, next, AcqRel, Acquire).is_ok() { break serial; }
        };
        if serial {
            word_call(&self.state, WAKE_WORD, [u32::MAX, 0, 0, 0])?;
        }
        loop {
            let state = self.state.load(Acquire);
            if state & LEAVING == 0 {
                self.sleep(state)?;
            } else if state == LEAVING | 1 {
                // Clear and wake in one trap so destroy can immediately reuse the storage.
                compiler_fence(Release);
                word_call(&self.state, RELEASE_WORD, [state, 0, 0, 0])?;
                return Ok(serial);
            } else if self.state.compare_exchange(state, state - 1, AcqRel, Acquire).is_ok() {
                return Ok(serial);
            }
        }
    }

    pub fn destroy(&self) -> Result<(), u32> {
        loop {
            match self.state.compare_exchange(0, DESTROYED, AcqRel, Acquire) {
                Ok(_) => return Ok(()),
                Err(DESTROYED) => return Err(EINVAL),
                Err(state) if state & LEAVING != 0 => self.sleep(state)?,
                Err(_) => return Err(EBUSY),
            }
        }
    }
}
