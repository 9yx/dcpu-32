//! Fast-safe RAM semaphore ownership over POSIX thread primitives.

use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

use dcpu32_user::{getpid, pthread::{thread_self, Condvar, Mutex}, EAGAIN, EPERM};
use dcpu32_win_user::pmwin::FsrSemaphoreHandle;

/// A caller-owned PMWIN semaphore. Use shared RAM when sharing it across processes.
pub struct FsrSemaphore {
    gate: Mutex,
    cleared: Condvar,
    process: AtomicU32,
    thread: AtomicU32,
    depth: AtomicU32,
    blocking: bool,
}

impl FsrSemaphore {
    pub const fn new(blocking: bool) -> Self {
        Self {
            gate: Mutex::new(),
            cleared: Condvar::new(),
            process: AtomicU32::new(0),
            thread: AtomicU32::new(0),
            depth: AtomicU32::new(0),
            blocking,
        }
    }

    /// Keep this semaphore live and at the same address during all calls through the pointer.
    pub fn as_handle(&self) -> *const FsrSemaphoreHandle {
        core::ptr::from_ref(self).cast()
    }

    fn enter(&self) -> Result<(), u32> {
        let pid = getpid()?;
        let tid = thread_self();
        self.gate.lock()?;
        let result = loop {
            let process = self.process.load(Relaxed);
            let thread = self.thread.load(Relaxed);
            if process == 0 || (process == pid && thread == tid) {
                let Some(depth) = self.depth.load(Relaxed).checked_add(1) else { break Err(EAGAIN); };
                self.process.store(pid, Relaxed);
                self.thread.store(tid, Relaxed);
                self.depth.store(depth, Relaxed);
                break Ok(());
            }
            if !self.blocking { break Err(PM_SEM_TIMEOUT); }
            if let Err(error) = self.cleared.wait(&self.gate) { break Err(error); }
        };
        result.and(self.gate.unlock())
    }

    fn release(&self, entire_process: bool) -> Result<(), u32> {
        let pid = getpid()?;
        let tid = thread_self();
        self.gate.lock()?;
        let result = self.release_locked(pid, tid, entire_process);
        result.and(self.gate.unlock())
    }

    fn release_locked(&self, pid: u32, tid: u32, entire_process: bool) -> Result<(), u32> {
        if self.process.load(Relaxed) != pid {
            return if entire_process { Ok(()) } else { Err(EPERM) };
        }
        if !entire_process && self.thread.load(Relaxed) != tid { return Err(EPERM); }

        let depth = self.depth.load(Relaxed);
        if !entire_process && depth > 1 {
            self.depth.store(depth - 1, Relaxed);
            return Ok(());
        }
        self.depth.store(0, Relaxed);
        self.thread.store(0, Relaxed);
        self.process.store(0, Relaxed);
        self.cleared.broadcast()
    }

    fn check(&self) -> Result<u64, u32> {
        let pid = getpid()?;
        self.gate.lock()?;
        let process = self.process.load(Relaxed);
        let thread = self.thread.load(Relaxed);
        self.gate.unlock()?;
        Ok(if process == 0 {
            u64::MAX
        } else if process != pid {
            (u64::from(process) << 32) | u64::from(thread)
        } else if thread != thread_self() {
            u64::from(thread)
        } else {
            0
        })
    }
}

const PM_SEM_TIMEOUT: u32 = 121;

/// The handle must come from a live, initialized FsrSemaphore.
pub(crate) unsafe extern "C" fn enter(handle: *const FsrSemaphoreHandle) -> u32 {
    if handle.is_null() { return dcpu32_user::EINVAL; }
    let semaphore = unsafe { &*handle.cast::<FsrSemaphore>() };
    semaphore.enter().err().unwrap_or(0)
}

/// The handle must come from a live, initialized FsrSemaphore.
pub(crate) unsafe extern "C" fn leave(handle: *const FsrSemaphoreHandle) -> u32 {
    if handle.is_null() { return dcpu32_user::EINVAL; }
    let semaphore = unsafe { &*handle.cast::<FsrSemaphore>() };
    semaphore.release(false).err().unwrap_or(0)
}

/// The handle must come from a live, initialized FsrSemaphore.
pub(crate) unsafe extern "C" fn exit(handle: *const FsrSemaphoreHandle) -> u32 {
    if handle.is_null() { return dcpu32_user::EINVAL; }
    let semaphore = unsafe { &*handle.cast::<FsrSemaphore>() };
    semaphore.release(true).err().unwrap_or(0)
}

/// The handle must come from a live, initialized FsrSemaphore.
pub(crate) unsafe extern "C" fn check(handle: *const FsrSemaphoreHandle) -> u64 {
    if handle.is_null() { return u64::MAX; }
    let semaphore = unsafe { &*handle.cast::<FsrSemaphore>() };
    semaphore.check().unwrap_or(u64::MAX)
}
