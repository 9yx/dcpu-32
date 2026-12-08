use core::{
    cell::UnsafeCell,
    ffi::c_void,
    sync::atomic::{AtomicU32, Ordering},
};

use dcpu32_os_abi::{
    sync::{MONOTONIC, NO_DEADLINE, WAIT_WORD, WAIT_WORD_CANCELABLE, WAKE_WORD},
    CALL_READ_VECTOR, CALL_WRITE_VECTOR,
};

use super::{
    notification::{self, Notification, ReservedNotification},
    queue::{Cancellation, Queue, Target, CAPACITY},
};
use crate::{
    file_io::FileIoPin,
    protocol::{IO_PIN_READ, IO_PIN_WRITE},
    pthread::{self, Mutex},
    signal::{sigfillset, sigprocmask, SIG_SETMASK},
    time::{self, Timespec, CLOCK_MONOTONIC},
    transport::word_call,
    EAGAIN, EINPROGRESS, EINVAL, EIO, ETIMEDOUT,
};

#[derive(Clone, Copy)]
pub enum Operation {
    Read { buffer: *mut u8, len: usize, offset: i64 },
    Write { buffer: *const u8, len: usize, offset: i64 },
    Sync { data_only: bool },
}

#[derive(Clone, Copy)]
pub(crate) struct BatchRequest {
    pub key: usize,
    pub operation: Result<(i32, Operation), u32>,
    pub notification: Option<Notification>,
}

struct Job {
    file: FileIoPin,
    operation: Operation,
    notification: Option<ReservedNotification>,
    group: Option<usize>,
}

struct Group {
    remaining: usize,
    failed: bool,
    wait: bool,
    notification: Option<ReservedNotification>,
}

struct State {
    queue: Queue<Job>,
    worker: bool,
    groups: [Option<Group>; CAPACITY],
}

impl State {
    const fn new() -> Self {
        Self { queue: Queue::new(), worker: false, groups: [const { None }; CAPACITY] }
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
    notification::reset_in_child();
    RUNTIME.completion.store(0, Ordering::Relaxed);
    RUNTIME.lock.reset_in_child();
}

/// Submit a request for the file currently associated with `fd`.
///
/// # Safety
/// Nonempty read buffers must be writable and exclusive, and nonempty write
/// buffers must stay readable and immutable, until completion or cancellation.
/// The request key must identify this operation until its result is taken.
pub unsafe fn submit(key: usize, fd: i32, operation: Operation) -> Result<(), u32> {
    unsafe { submit_notified(key, fd, operation, None) }
}

pub(crate) unsafe fn submit_notified(
    key: usize, fd: i32, operation: Operation, notification: Option<Notification>,
) -> Result<(), u32> {
    validate_operation(operation)?;
    with_state(|state| {
        let slot = state.queue.check_submit(key)?;
        submit_locked(state, slot, key, fd, operation, notification, None)
    })?
}

fn submit_locked(
    state: &mut State, slot: usize, key: usize, fd: i32, operation: Operation,
    notification: Option<Notification>, group: Option<usize>,
) -> Result<(), u32> {
    let (file, description) = match operation {
        Operation::Sync { .. } => FileIoPin::for_sync(fd),
        _ => FileIoPin::from_fd_with_description(fd),
    }?;
    let target = Target { fd, description };
    if !state.worker {
        // A library worker inherits the blocked signal mask.
        unsafe { pthread::create(run, core::ptr::null_mut(), true) }?;
        state.worker = true;
    }
    let notification = notification.map(Notification::reserve).transpose()?;
    state.queue.submit(slot, key, target, Job { file, operation, notification, group })
}

pub(crate) struct Batch {
    pub outcome: Result<(), u32>,
    pub waiter: Option<usize>,
}

/// Submit operations with the same buffer lifetime requirements as `submit`.
pub(crate) unsafe fn submit_batch(
    requests: &[BatchRequest], notification: Option<Notification>, wait: bool,
) -> Result<Batch, u32> {
    with_state(|state| {
        state.queue.check_batch(requests.iter().map(|request| request.key))?;
        let group = if notification.is_some() || wait {
            let index = state.groups.iter().position(Option::is_none).ok_or(EAGAIN)?;
            let notification = notification.map(Notification::reserve).transpose()?;
            state.groups[index] = Some(Group { remaining: requests.len(), failed: false, wait, notification });
            Some(index)
        } else {
            None
        };
        let mut outcome = Ok(());
        for &BatchRequest { key, operation, notification } in requests {
            let slot = state.queue.check_submit(key).expect("reserved AIO slot");
            let result = operation.and_then(|(fd, operation)| {
                validate_operation(operation)?;
                submit_locked(state, slot, key, fd, operation, notification, group)
            });
            if let Err(error) = result {
                state.queue.fail_submission(slot, key, error);
                finish_group(&mut state.groups, group, true);
                if error == EAGAIN || outcome.is_ok() {
                    outcome = Err(if error == EAGAIN { EAGAIN } else { EIO });
                }
            }
        }
        if requests.is_empty() {
            notify_group(&mut state.groups, group);
        }
        Ok(Batch { outcome, waiter: group.filter(|_| wait) })
    })?
}

fn finish_group(groups: &mut [Option<Group>], index: Option<usize>, failed: bool) {
    if let Some(group) = index.and_then(|index| groups[index].as_mut()) {
        group.remaining -= 1;
        group.failed |= failed;
    }
    notify_group(groups, index);
}

fn notify_group(groups: &mut [Option<Group>], index: Option<usize>) {
    let Some(slot) = index.map(|index| &mut groups[index]) else { return; };
    let group = slot.as_mut().expect("registered AIO group");
    if group.remaining == 0 {
        if let Some(notification) = group.notification.take() {
            notification.send();
        }
        if !group.wait {
            *slot = None;
        }
    }
}

fn validate_operation(operation: Operation) -> Result<(), u32> {
    let (buffer, len, offset) = match operation {
        Operation::Read { buffer, len, offset } => (buffer.cast_const(), len, offset),
        Operation::Write { buffer, len, offset } => (buffer, len, offset),
        Operation::Sync { .. } => return Ok(()),
    };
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
            let Job { file, notification, group, .. } = job;
            drop(file);
            state.queue.finish(key, result);
            if let Some(notification) = notification {
                notification.send();
            }
            finish_group(&mut state.groups, group, result.is_err());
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
        Ok(cancel_matching(state, |candidate, _| candidate == key))
    })?
}

pub(crate) fn cancel_fd(fd: i32, key: Option<usize>) -> Result<Cancellation, u32> {
    with_state(|state| {
        let target = Target { fd, description: FileIoPin::description_of(fd)? };
        Ok(cancel_matching(state, |candidate, file| {
            file == target && key.is_none_or(|key| key == candidate)
        }))
    })?
}

fn cancel_matching(state: &mut State, matches: impl Fn(usize, Target) -> bool) -> Cancellation {
    let mut canceled = false;
    let outcome = state.queue.cancel_matching(matches, |job| {
        let Job { file, notification, group, .. } = job;
        drop(file);
        if let Some(notification) = notification {
            notification.send();
        }
        finish_group(&mut state.groups, group, true);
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
    pthread::cancellation::pthread_testcancel();
    let (clock, deadline) = match timeout {
        Some(duration) => {
            let duration = time::to_micros(duration, true)?;
            let now = time::to_micros(time::clock_gettime(CLOCK_MONOTONIC)?, false)?;
            (MONOTONIC, now.saturating_add(duration))
        }
        None => (NO_DEADLINE, 0),
    };
    let result = wait_until(clock, deadline, |state| {
        let mut done = false;
        for key in keys.clone().filter(|&key| key != 0) {
            done |= state.queue.status(key)? != EINPROGRESS;
        }
        Ok(done.then_some(()))
    });
    pthread::cancellation::checkpoint(result)
}

pub(crate) fn wait_batch(index: usize) -> Result<bool, u32> {
    let result = wait_until(NO_DEADLINE, 0, |state| {
        let group = state.groups[index].as_ref().expect("registered AIO waiter");
        Ok((group.remaining == 0).then_some(group.failed))
    });
    // Drop the batch's waiter before cancellation runs the thread's cleanup.
    with_state(|state| {
        state.groups[index].as_mut().expect("registered AIO waiter").wait = false;
        notify_group(&mut state.groups, Some(index));
    })?;
    pthread::cancellation::checkpoint(result)
}

fn wait_until<T>(
    clock: u32, deadline: u64, check: impl Fn(&State) -> Result<Option<T>, u32>,
) -> Result<T, u32> {
    loop {
        let expected = RUNTIME.completion.load(Ordering::Acquire);
        if let Some(result) = with_state(|state| check(state))?? {
            return Ok(result);
        }
        match word_call(&RUNTIME.completion, WAIT_WORD, [
            expected, clock | WAIT_WORD_CANCELABLE, deadline as u32, (deadline >> 32) as u32,
        ]) {
            Ok(()) | Err(EAGAIN) => (),
            Err(ETIMEDOUT) => return Err(EAGAIN),
            Err(error) => return Err(error),
        }
    }
}
