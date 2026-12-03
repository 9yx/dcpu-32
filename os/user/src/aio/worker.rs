use core::{
    cell::UnsafeCell,
    ffi::c_void,
    sync::atomic::{AtomicU32, Ordering},
};

use dcpu32_os_abi::{
    sync::{MONOTONIC, NO_DEADLINE, WAIT_WORD, WAKE_WORD},
    CALL_READ_VECTOR, CALL_WRITE_VECTOR,
};

use super::queue::{Cancellation, Queue, Target};
use crate::{
    file_io::FileIoPin,
    protocol::{IO_PIN_READ, IO_PIN_WRITE},
    pthread::{self, Mutex},
    signal::{sigfillset, sigprocmask, SIG_SETMASK},
    time::{self, Timespec, CLOCK_MONOTONIC},
    transport::word_call,
    EAGAIN, EINPROGRESS, EINVAL, ETIMEDOUT,
};

pub enum Operation {
    Read { buffer: *mut u8, len: usize, offset: i64 },
    Write { buffer: *const u8, len: usize, offset: i64 },
    Sync { data_only: bool },
}

struct Job {
    file: FileIoPin,
    operation: Operation,
}

struct State {
    queue: Queue<Job>,
    worker: bool,
}

impl State {
    const fn new() -> Self {
        Self { queue: Queue::new(), worker: false }
    }
}

struct Runtime {
    lock: Mutex,
    state: UnsafeCell<State>,
    completion: AtomicU32,
}

// The mutex serializes access to state. The submitter owns the worker's buffer contract.
unsafe impl Sync for Runtime {}

static RUNTIME: Runtime = Runtime {
    lock: Mutex::new(),
    state: UnsafeCell::new(State::new()),
    completion: AtomicU32::new(0),
};

struct Unlock;

impl Drop for Unlock {
    fn drop(&mut self) {
        RUNTIME.lock.unlock().expect("unlock AIO queue");
    }
}

fn with_lock<T>(operation: impl FnOnce(&mut State) -> T) -> Result<T, u32> {
    RUNTIME.lock.lock()?;
    let _unlock = Unlock;
    Ok(operation(unsafe { &mut *RUNTIME.state.get() }))
}

fn with_state<T>(operation: impl FnOnce(&mut State) -> T) -> Result<T, u32> {
    // A handler may query or consume a result in the interrupted thread.
    // Defer delivery until after the queue lock is released.
    let mask = sigprocmask(SIG_SETMASK, Some(sigfillset()))?;
    let result = with_lock(operation);
    sigprocmask(SIG_SETMASK, Some(mask)).expect("restore caller's signal mask");
    result
}

fn completed() {
    // A changed word prevents a waiter from sleeping after it checked the queue.
    RUNTIME.completion.fetch_add(1, Ordering::Release);
    word_call(&RUNTIME.completion, WAKE_WORD, [u32::MAX, 0, 0, 0]).expect("wake AIO waiters");
}

pub(crate) fn reset_in_child() {
    // After fork this is the child's exclusive copy. Its POSIX service inherited
    // no pinned descriptions, so the copied jobs must be discarded without Drop.
    unsafe { RUNTIME.state.get().write(State::new()) };
    RUNTIME.completion.store(0, Ordering::Relaxed);
    RUNTIME.lock.reset_in_child();
}

/// Submit a request for the regular file currently associated with `fd`.
///
/// # Safety
/// Nonempty read buffers must be writable and exclusive, and nonempty write
/// buffers must stay readable and immutable, until completion or cancellation.
/// The request key must identify this operation until its result is taken.
pub unsafe fn submit(key: usize, fd: i32, operation: Operation) -> Result<(), u32> {
    match operation {
        Operation::Read { buffer, len, offset } => validate(buffer, len, offset)?,
        Operation::Write { buffer, len, offset } => validate(buffer, len, offset)?,
        Operation::Sync { .. } => (),
    }
    with_state(|state| {
        let slot = state.queue.check_submit(key)?;
        let file = FileIoPin::from_fd(fd)?;
        let target = Target { fd, description: file.description };
        if !state.worker {
            // A library worker inherits the blocked signal mask.
            unsafe { pthread::create(run, core::ptr::null_mut(), true) }?;
            state.worker = true;
        }
        state.queue.submit(slot, key, target, Job { file, operation })
    })?
}

fn validate(buffer: *const u8, len: usize, offset: i64) -> Result<(), u32> {
    if offset < 0 || len > isize::MAX as usize || (len != 0 && buffer.is_null()) {
        return Err(EINVAL);
    }
    Ok(())
}

unsafe extern "C" fn run(_: *mut c_void) -> *mut c_void {
    while let Some((key, job)) = with_lock(|state| {
        let next = state.queue.start();
        if next.is_none() {
            state.worker = false;
        }
        next
    }).expect("lock AIO queue") {
        let result = match job.operation {
            Operation::Read { buffer, len, offset } => unsafe {
                job.file.transfer(buffer.cast(), len, offset, CALL_WRITE_VECTOR, IO_PIN_READ)
            },
            Operation::Write { buffer, len, offset } => unsafe {
                job.file.transfer(buffer.cast_mut().cast(), len, offset, CALL_READ_VECTOR, IO_PIN_WRITE)
            },
            Operation::Sync { data_only } => job.file.sync(data_only).map(|()| 0),
        };
        with_lock(|state| {
            // Keep the description live as long as cancellation can see Running.
            drop(job);
            state.queue.finish(key, result);
        }).expect("publish AIO result");
        completed();
    }
    core::ptr::null_mut()
}

/// Return 0 for success, EINPROGRESS while outstanding, or the operation's errno.
pub fn status(key: usize) -> Result<u32, u32> {
    with_state(|state| state.queue.status(key))?
}

/// Consume the result of a completed request.
pub fn take(key: usize) -> Result<Result<usize, u32>, u32> {
    with_state(|state| state.queue.take(key))?
}

/// Cancel a pending operation. An operation that has started keeps running.
pub fn cancel(key: usize) -> Result<Cancellation, u32> {
    with_state(|state| {
        state.queue.status(key)?;
        Ok(cancel_matching(&mut state.queue, |candidate, _| candidate == key))
    })?
}

pub(crate) fn cancel_fd(fd: i32, key: Option<usize>) -> Result<Cancellation, u32> {
    with_state(|state| {
        let target = Target { fd, description: FileIoPin::description_of(fd)? };
        Ok(cancel_matching(&mut state.queue, |candidate, file| {
            file == target && key.is_none_or(|key| key == candidate)
        }))
    })?
}

fn cancel_matching(queue: &mut Queue<Job>, matches: impl Fn(usize, Target) -> bool) -> Cancellation {
    let mut canceled = false;
    let outcome = queue.cancel_matching(matches, |job| {
        drop(job);
        canceled = true;
    });
    if canceled {
        completed();
    }
    outcome
}

/// Wait for a listed request to complete. A zero key is ignored.
pub fn wait(keys: &[usize], timeout: Option<Timespec>) -> Result<(), u32> {
    wait_keys(keys.iter().copied(), timeout)
}

pub(crate) fn wait_keys(
    keys: impl Iterator<Item = usize> + Clone, timeout: Option<Timespec>,
) -> Result<(), u32> {
    let (clock, deadline) = match timeout {
        Some(duration) => {
            let duration = time::to_micros(duration, true)?;
            let now = time::to_micros(time::clock_gettime(CLOCK_MONOTONIC)?, false)?;
            (MONOTONIC, now.saturating_add(duration))
        }
        None => (NO_DEADLINE, 0),
    };
    loop {
        let expected = RUNTIME.completion.load(Ordering::Acquire);
        let done = with_state(|state| -> Result<bool, u32> {
            let mut done = false;
            for key in keys.clone().filter(|&key| key != 0) {
                done |= state.queue.status(key)? != EINPROGRESS;
            }
            Ok(done)
        })??;
        if done { return Ok(()); }
        match word_call(&RUNTIME.completion, WAIT_WORD, [
            expected, clock, deadline as u32, (deadline >> 32) as u32,
        ]) {
            Ok(()) | Err(EAGAIN) => (),
            Err(ETIMEDOUT) => return Err(EAGAIN),
            Err(error) => return Err(error),
        }
    }
}
