//! POSIX mutex state and its wait-word transport.
use core::sync::atomic::{compiler_fence, AtomicU32, Ordering};
use dcpu32_os_abi::process::SCHED_RT_MAX;
use dcpu32_os_abi::sync::{
    ACQUIRE_CEILING, CHANGE_CEILING, MUTEX_CEILING_MASK, MUTEX_CEILING_SHIFT, RELEASE_CEILING,
    CURRENT_TASK_ID, MONOTONIC, MUTEX_WAITERS as WAITERS, NO_DEADLINE, REALTIME, RELEASE_WORD, ROBUST_CHECK,
    ROBUST_NOT_RECOVERABLE, WAIT_INHERIT, WAIT_ROBUST, WAIT_ROBUST_INHERIT, WAIT_WORD, WAIT_WORD_CANCELABLE,
};

use crate::{
    time::{absolute_micros, Timespec, CLOCK_MONOTONIC, CLOCK_REALTIME},
    transport::{invoke, word_call},
    EAGAIN, EBUSY, EDEADLK, EINTR, EINVAL, EIO, ENOTRECOVERABLE, EOWNERDEAD, EPERM,
};

pub const MUTEX_NORMAL: u32 = 0;
pub const MUTEX_ERRORCHECK: u32 = 1;
pub const MUTEX_RECURSIVE: u32 = 2;
pub const MUTEX_STALLED: u32 = 0;
pub const MUTEX_ROBUST: u32 = 1;
const ATTR_ROBUST: u32 = 2;
const ATTR_PROTOCOL_SHIFT: u32 = 2;
const ATTR_PROTOCOL_MASK: u32 = 3 << ATTR_PROTOCOL_SHIFT;
const ROBUST_KIND: u32 = 4;
const INHERIT_KIND: u32 = 8;
const INCONSISTENT: u32 = 1 << 31;
pub const PROCESS_PRIVATE: u32 = 0;
pub const PROCESS_SHARED: u32 = 1;
pub const PRIO_NONE: u32 = 0;
pub const PRIO_INHERIT: u32 = 1;
pub const PRIO_PROTECT: u32 = 2;

// WAITERS without a live owner cannot occur on an initialized mutex.
const DESTROYED: u32 = WAITERS;
const NORMAL_OWNER: u32 = 1;

pub(crate) mod rwlock;
pub(crate) mod cancellation;
mod spin;
pub use spin::SpinLock;
mod barrier;
pub use barrier::Barrier;
mod condition;
pub(crate) mod once;
pub use once::Once;
pub mod keys;
pub(crate) mod emutls;
pub use condition::{CondAttr, Condvar};

fn task_id() -> Result<u32, u32> {
    let reply = invoke(CURRENT_TASK_ID, 0, [0; 4]);
    let id = reply.words[0];
    if reply.status == 0 && (1..WAITERS).contains(&id) { Ok(id) } else { Err(EIO) }
}

/// Identity of this thread within the process.
pub fn thread_self() -> u32 {
    // Kernels predating CURRENT_TASK_ID support one thread per process.
    task_id().unwrap_or(1)
}

/// Start a native worker on an application-owned stack.
///
/// # Safety
/// The aligned stack must be writable, exclusive to the worker and remain live until exit.
/// The entry must terminate through `exit_worker` and must never unwind.
pub unsafe fn start_on_stack(
    entry: extern "C" fn(u32) -> !, stack_top: *mut u8, argument: u32, detached: bool,
) -> Result<u32, u32> {
    start(entry, stack_top, argument, u32::from(detached))
}

fn start(entry: extern "C" fn(u32) -> !, top: *mut u8, argument: u32, flags: u32) -> Result<u32, u32> {
    let op = crate::protocol::THREAD_START | (flags << 16);
    crate::transport::call_words([op, entry as usize as u32, top as u32, argument])
        .map(|reply| reply[1])
}

enum StartFunction {
    Posix(unsafe extern "C" fn(*mut core::ffi::c_void) -> *mut core::ffi::c_void),
    C11(unsafe extern "C" fn(*mut core::ffi::c_void) -> i32),
}

struct StartRoutine {
    function: StartFunction,
    argument: *mut core::ffi::c_void,
}

extern "C" fn run_start_routine(address: u32) -> ! {
    let routine = unsafe { (address as *const StartRoutine).read() };
    let result = unsafe {
        match routine.function {
            StartFunction::Posix(function) => function(routine.argument) as u32,
            StartFunction::C11(function) => function(routine.argument) as u32,
        }
    };
    match finish_exit(result, false).expect("POSIX service rejected thread exit") {}
}

/// Run a pthread-style start routine and publish its return value for join.
///
/// # Safety
/// The stack range must be exclusive, writable, and large enough for the routine and
/// runtime. Keep it allocated until the worker exits. The argument must satisfy
/// the routine's contract, including any data it accesses while other threads run.
pub unsafe fn create_on_stack(
    stack: *mut u8, length: usize,
    function: unsafe extern "C" fn(*mut core::ffi::c_void) -> *mut core::ffi::c_void,
    argument: *mut core::ffi::c_void, detached: bool,
) -> Result<u32, u32> {
    unsafe { create_on_stack_with_options(stack, length, function, argument, StartOptions::new(u32::from(detached))) }
}

pub(crate) struct StartOptions {
    pub flags: u32,
    pub sporadic: Option<dcpu32_os_abi::process::SporadicThreadStart>,
}

impl StartOptions {
    fn new(flags: u32) -> Self {
        Self { flags, sporadic: None }
    }
}

pub(crate) unsafe fn create_on_stack_with_options(
    stack: *mut u8, length: usize,
    function: unsafe extern "C" fn(*mut core::ffi::c_void) -> *mut core::ffi::c_void,
    argument: *mut core::ffi::c_void, options: StartOptions,
) -> Result<u32, u32> {
    unsafe { launch_routine(stack, length, StartRoutine { function: StartFunction::Posix(function), argument }, options) }
}

unsafe fn launch_routine(stack: *mut u8, length: usize, routine: StartRoutine, options: StartOptions) -> Result<u32, u32> {
    use dcpu32_os_abi::{ENTRY_ARGUMENT_HOME_BYTES, THREAD_CONTROL_BYTES};

    let base = stack.addr();
    let address = base.checked_add(length)
        .and_then(|end| end.checked_sub(core::mem::size_of::<StartRoutine>()))
        .ok_or(EINVAL)? & !15;
    let launch_bytes = (ENTRY_ARGUMENT_HOME_BYTES + THREAD_CONTROL_BYTES) as usize;
    if stack.is_null() || address.checked_sub(base).is_none_or(|space| space <= launch_bytes) {
        return Err(EINVAL);
    }
    // The stack grows downward. The record stays above the kernel's initial TCB and frame.
    let top = stack.with_addr(address);
    unsafe {
        top.cast::<StartRoutine>().write(routine);
        if let Some(record) = options.sporadic {
            let bytes = record.encode();
            top.sub(launch_bytes).copy_from_nonoverlapping(bytes.as_ptr(), bytes.len());
        }
        start(run_start_routine, top, address as u32, options.flags)
    }
}

pub(crate) const DEFAULT_STACK_SIZE: usize = 64 * 1024;
pub(crate) const DEFAULT_GUARD_SIZE: usize = PAGE;
const PAGE: usize = crate::vm::PAGE_SIZE as usize;
const START_OVERHEAD: usize = core::mem::size_of::<StartRoutine>().next_multiple_of(16)
    + (dcpu32_os_abi::ENTRY_ARGUMENT_HOME_BYTES + dcpu32_os_abi::THREAD_CONTROL_BYTES) as usize;
const MAX_MAPPING_PAGES: usize = (dcpu32_os_abi::process::START_STACK_PAGES_MASK
    >> dcpu32_os_abi::process::START_STACK_PAGES_SHIFT) as usize;
const MAX_STACK_SIZE: usize = (MAX_MAPPING_PAGES - 1) * PAGE - START_OVERHEAD;

pub(crate) fn valid_stack_size(size: usize) -> bool {
    (crate::config::PTHREAD_STACK_MIN..=MAX_STACK_SIZE).contains(&size)
}

pub(crate) fn valid_stack_range(stack: *mut u8, size: usize) -> bool {
    !stack.is_null() && valid_stack_size(size) && stack.addr() % 16 == 0
        && stack.addr().checked_add(size).is_some_and(|end| end % 16 == 0)
}

/// Create a worker on a private 64 KiB stack with an inaccessible guard page.
///
/// # Safety
/// The argument must satisfy the start routine's contract through termination.
pub unsafe fn create(
    function: unsafe extern "C" fn(*mut core::ffi::c_void) -> *mut core::ffi::c_void,
    argument: *mut core::ffi::c_void, detached: bool,
) -> Result<u32, u32> {
    unsafe { create_with_size(function, argument, StartOptions::new(u32::from(detached)), DEFAULT_STACK_SIZE, DEFAULT_GUARD_SIZE) }
}

pub(crate) unsafe fn create_with_size(
    function: unsafe extern "C" fn(*mut core::ffi::c_void) -> *mut core::ffi::c_void,
    argument: *mut core::ffi::c_void, options: StartOptions, stack_size: usize, guard_size: usize,
) -> Result<u32, u32> {
    let routine = StartRoutine { function: StartFunction::Posix(function), argument };
    unsafe { create_routine(routine, options, stack_size, guard_size) }
}

pub(crate) unsafe fn create_c11(
    function: unsafe extern "C" fn(*mut core::ffi::c_void) -> i32,
    argument: *mut core::ffi::c_void,
) -> Result<u32, u32> {
    let routine = StartRoutine { function: StartFunction::C11(function), argument };
    unsafe { create_routine(routine, StartOptions::new(0), DEFAULT_STACK_SIZE, DEFAULT_GUARD_SIZE) }
}

unsafe fn create_routine(routine: StartRoutine, mut options: StartOptions, stack_size: usize, guard_size: usize) -> Result<u32, u32> {
    use crate::vm::{self, MAP_ANONYMOUS, MAP_PRIVATE, PROT_NONE, PROT_READ, PROT_WRITE};
    if !valid_stack_size(stack_size) { return Err(EINVAL); }
    let guard_pages = guard_size.div_ceil(PAGE);
    let pages = guard_pages + (stack_size + START_OVERHEAD).div_ceil(PAGE);
    if pages > MAX_MAPPING_PAGES { return Err(EINVAL); }
    let guard_length = guard_pages * PAGE;
    let length = pages * PAGE;
    let mapping = unsafe {
        vm::mmap(core::ptr::null_mut(), length, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0)
    }.map_err(|error| match routine.function {
        StartFunction::Posix(_) => EAGAIN,
        StartFunction::C11(_) => error,
    })?;
    let protection = if guard_length == 0 { Ok(()) } else {
        unsafe { vm::mprotect(mapping, guard_length, PROT_NONE) }
    };
    let result = protection.and_then(|()| {
        options.flags |= (pages as u32) << dcpu32_os_abi::process::START_STACK_PAGES_SHIFT;
        unsafe { launch_routine(mapping.add(guard_length), length - guard_length, routine, options) }
    });
    if result.is_err() { unsafe { vm::munmap(mapping, length) }?; }
    result
}

/// Exit the calling thread. The final thread runs normal process termination.
pub fn exit_worker(value: u32) -> Result<core::convert::Infallible, u32> {
    finish_exit(value, true)
}

fn finish_exit(value: u32, run_cleanup: bool) -> Result<core::convert::Infallible, u32> {
    cancellation::disable_for_exit()?;
    if run_cleanup {
        crate::ffi::pthread_cleanup::run();
    }
    let mask = keys::destroy_values();
    let result = crate::transport::call_words([crate::protocol::THREAD_EXIT, value, 0, 0]);
    if let Some(mask) = mask {
        crate::signal::sigprocmask(crate::signal::SIG_SETMASK, Some(mask))
            .expect("restore exiting thread signal mask");
    }
    match result {
        Err(errno) => Err(errno),
        Ok([0, dcpu32_os_abi::process::EXIT_LAST_THREAD, 0, 0]) => crate::ffi::exit(0),
        Ok(_) => Err(EIO),
    }
}

fn thread_operation(op: u32, thread: u32) -> Result<u32, u32> {
    let reply = invoke(op, thread, [0; 4]);
    match (reply.status, reply.words[0]) {
        (0, value) => Ok(value),
        (_, 0) => Err(crate::ENOSYS),
        (_, errno) => Err(errno),
    }
}

/// Wait for a joinable worker and collect its pointer-sized exit value.
pub fn thread_join(thread: u32) -> Result<u32, u32> {
    cancellation::checkpoint(thread_operation(dcpu32_os_abi::process::JOIN_THREAD, thread))
}

/// Release the worker's result when it exits, or immediately if it already exited.
pub fn thread_detach(thread: u32) -> Result<(), u32> {
    thread_operation(dcpu32_os_abi::process::DETACH_THREAD, thread).map(|_| ())
}

fn word_clock(clock: i32) -> Result<u32, u32> {
    match clock {
        CLOCK_REALTIME => Ok(REALTIME),
        CLOCK_MONOTONIC => Ok(MONOTONIC),
        _ => Err(EINVAL),
    }
}

#[derive(Clone, Copy)]
#[repr(C)]
pub struct MutexAttr {
    kind: u32,
    shared: u32,
}

impl MutexAttr {
    pub const DEFAULT: Self = Self { kind: MUTEX_NORMAL, shared: PROCESS_PRIVATE };

    fn validate(&self) -> Result<(), u32> {
        if self.kind <= MUTEX_RECURSIVE && self.shared & !(PROCESS_SHARED | ATTR_ROBUST | ATTR_PROTOCOL_MASK | MUTEX_CEILING_MASK) == 0
            && (self.shared & ATTR_PROTOCOL_MASK) >> ATTR_PROTOCOL_SHIFT <= PRIO_PROTECT
            && (self.shared & MUTEX_CEILING_MASK) >> MUTEX_CEILING_SHIFT <= SCHED_RT_MAX as u32 { Ok(()) } else { Err(EINVAL) }
    }

    pub fn kind(&self) -> Result<u32, u32> {
        self.validate().map(|()| self.kind)
    }

    pub fn set_kind(&mut self, kind: u32) -> Result<(), u32> {
        self.validate()?;
        if kind > MUTEX_RECURSIVE { return Err(EINVAL); }
        self.kind = kind;
        Ok(())
    }

    pub fn process_shared(&self) -> Result<u32, u32> {
        self.validate().map(|()| self.shared & PROCESS_SHARED)
    }

    pub fn set_process_shared(&mut self, shared: u32) -> Result<(), u32> {
        self.validate()?;
        if shared > PROCESS_SHARED { return Err(EINVAL); }
        self.shared = (self.shared & !PROCESS_SHARED) | shared;
        Ok(())
    }

    pub fn robust(&self) -> Result<u32, u32> {
        self.validate().map(|()| u32::from(self.shared & ATTR_ROBUST != 0))
    }

    pub fn set_robust(&mut self, robust: u32) -> Result<(), u32> {
        self.validate()?;
        if robust > MUTEX_ROBUST { return Err(EINVAL); }
        self.shared = (self.shared & !ATTR_ROBUST) | robust * ATTR_ROBUST;
        Ok(())
    }

    pub fn protocol(&self) -> Result<u32, u32> {
        self.validate().map(|()| (self.shared & ATTR_PROTOCOL_MASK) >> ATTR_PROTOCOL_SHIFT)
    }

    pub fn set_protocol(&mut self, protocol: u32) -> Result<(), u32> {
        self.validate()?;
        match protocol {
            PRIO_NONE | PRIO_INHERIT | PRIO_PROTECT => {
                self.shared = (self.shared & !ATTR_PROTOCOL_MASK) | (protocol << ATTR_PROTOCOL_SHIFT);
                Ok(())
            }
            _ => Err(EINVAL),
        }
    }

    pub fn priority_ceiling(&self) -> Result<u32, u32> {
        self.validate()?;
        Ok(((self.shared & MUTEX_CEILING_MASK) >> MUTEX_CEILING_SHIFT).max(1))
    }

    pub fn set_priority_ceiling(&mut self, ceiling: u32) -> Result<(), u32> {
        self.validate()?;
        check_ceiling(ceiling)?;
        self.shared = (self.shared & !MUTEX_CEILING_MASK) | (ceiling << MUTEX_CEILING_SHIFT);
        Ok(())
    }

    pub fn destroy(&mut self) -> Result<(), u32> {
        self.validate()?;
        self.kind = u32::MAX;
        Ok(())
    }
}

fn check_ceiling(ceiling: u32) -> Result<(), u32> {
    if (1..=SCHED_RT_MAX as u32).contains(&ceiling) { Ok(()) } else { Err(EINVAL) }
}

/// Store a process-shared mutex in writable shared RAM.
#[repr(C)]
pub struct Mutex {
    owner: AtomicU32,
    depth: AtomicU32,
    kind: AtomicU32,
}

impl Mutex {
    pub const fn new() -> Self {
        Self { owner: AtomicU32::new(0), depth: AtomicU32::new(0), kind: AtomicU32::new(MUTEX_NORMAL) }
    }

    pub(crate) const fn recursive() -> Self {
        Self { kind: AtomicU32::new(MUTEX_RECURSIVE), ..Self::new() }
    }

    // Only the owner calls this, while closing a recursively locked stream.
    pub(crate) fn keep_one_acquisition(&self) {
        self.depth.store(1, Ordering::Relaxed);
    }

    pub(crate) fn reset_in_child(&self) {
        self.depth.store(0, Ordering::Relaxed);
        self.owner.store(0, Ordering::Release);
    }

    pub fn with_attr(attr: MutexAttr) -> Result<Self, u32> {
        let config = match attr.protocol()? {
            PRIO_INHERIT => INHERIT_KIND,
            PRIO_PROTECT => attr.priority_ceiling()? << MUTEX_CEILING_SHIFT,
            _ => 0,
        };
        let kind = AtomicU32::new(attr.kind()? | attr.robust()? * ROBUST_KIND | config);
        Ok(Self { kind, ..Self::new() })
    }

    pub fn destroy(&self) -> Result<(), u32> {
        let state = self.owner.load(Ordering::Relaxed);
        if state != 0 && state != ROBUST_NOT_RECOVERABLE {
            return Err(if state == DESTROYED { EINVAL } else { EBUSY });
        }
        self.owner.compare_exchange(state, DESTROYED, Ordering::AcqRel, Ordering::Relaxed)
            .map(|_| ()).map_err(|state| if state == DESTROYED { EINVAL } else { EBUSY })
    }

    pub fn try_lock(&self) -> Result<(), u32> {
        let owner = self.owner_id()?;
        self.try_acquire(owner, false)
    }

    pub fn consistent(&self) -> Result<(), u32> {
        if !self.robust() || self.owner.load(Ordering::Relaxed) & !WAITERS != self.owner_id()? {
            return Err(EINVAL);
        }
        let depth = self.depth.load(Ordering::Relaxed);
        if depth & INCONSISTENT == 0 { return Err(EINVAL); }
        self.depth.store(depth & !INCONSISTENT, Ordering::Relaxed);
        Ok(())
    }

    fn kind(&self) -> u32 {
        self.kind.load(Ordering::Relaxed) & !(ROBUST_KIND | INHERIT_KIND | MUTEX_CEILING_MASK)
    }

    fn robust(&self) -> bool {
        self.kind.load(Ordering::Relaxed) & ROBUST_KIND != 0
    }

    fn ceiling(&self) -> u32 {
        (self.kind.load(Ordering::Relaxed) & MUTEX_CEILING_MASK) >> MUTEX_CEILING_SHIFT
    }

    pub fn priority_ceiling(&self) -> Result<u32, u32> {
        let ceiling = self.ceiling();
        if self.owner.load(Ordering::Relaxed) == DESTROYED || ceiling == 0 {
            return Err(EINVAL);
        }
        Ok(ceiling)
    }

    pub fn set_priority_ceiling(&self, new: u32) -> Result<u32, u32> {
        check_ceiling(new)?;
        self.priority_ceiling()?;
        // EOWNERDEAD transfers ownership without applying the requested change.
        self.lock()?;
        let old = self.ceiling();
        let change = loop {
            let owner = self.owner.load(Ordering::Relaxed);
            let result = word_call(&self.owner, CHANGE_CEILING, [old, new, owner, 0]);
            if result != Err(EAGAIN) || self.owner.load(Ordering::Relaxed) == owner {
                break result;
            }
        };
        let released = self.unlock();
        change.and(released).map(|()| old)
    }

    fn depth(&self) -> u32 {
        let depth = self.depth.load(Ordering::Relaxed);
        if self.robust() { depth & !INCONSISTENT } else { depth }
    }

    fn release_value(&self) -> u32 {
        if self.robust() && self.depth.load(Ordering::Relaxed) & INCONSISTENT != 0 {
            ROBUST_NOT_RECOVERABLE
        } else {
            0
        }
    }

    fn try_acquire(&self, owner: u32, blocking: bool) -> Result<(), u32> {
        loop {
            let state = self.owner.load(Ordering::Relaxed);
            match self.attempt(owner, blocking) {
                Err(EBUSY) if self.robust() => (),
                result => return result,
            }
            if state == 0 { continue; }
            match word_call(&self.owner, WAIT_ROBUST, [state, ROBUST_CHECK, 0, 0]) {
                Err(EAGAIN) => (),
                Err(EOWNERDEAD) => match self.recover(state, owner) {
                    Err(EAGAIN) => (),
                    result => return result,
                },
                Ok(()) => return Err(EBUSY),
                Err(errno) => return Err(errno),
            }
        }
    }

    fn recover(&self, dead: u32, owner: u32) -> Result<(), u32> {
        if dead == ROBUST_NOT_RECOVERABLE { return Err(ENOTRECOVERABLE); }
        if dead == DESTROYED { return Err(EINVAL); }
        let ceiling = self.ceiling();
        if ceiling != 0 {
            match word_call(&self.owner, ACQUIRE_CEILING, [dead, ceiling, 0, 0]) {
                Err(EOWNERDEAD) => compiler_fence(Ordering::Acquire),
                Err(error) => return Err(error),
                Ok(()) => return Err(EIO),
            }
        } else {
            self.owner.compare_exchange(dead, owner | dead & WAITERS, Ordering::Acquire, Ordering::Relaxed)
                .map_err(|_| EAGAIN)?;
        }
        self.depth.store(INCONSISTENT | 1, Ordering::Relaxed);
        Err(EOWNERDEAD)
    }

    pub fn lock(&self) -> Result<(), u32> {
        self.acquire(NO_DEADLINE, None)
    }

    pub(crate) fn lock_stream(&self) -> Result<(), u32> {
        self.acquire(NO_DEADLINE | WAIT_WORD_CANCELABLE, None)
    }

    pub fn timed_lock(&self, deadline: Timespec) -> Result<(), u32> {
        self.clock_lock(CLOCK_REALTIME, deadline)
    }

    pub fn clock_lock(&self, clock: i32, deadline: Timespec) -> Result<(), u32> {
        self.acquire(word_clock(clock)?, Some(deadline))
    }

    fn owner_id(&self) -> Result<u32, u32> {
        if self.kind.load(Ordering::Relaxed) == MUTEX_NORMAL {
            return Ok(NORMAL_OWNER);
        }
        task_id()
    }

    fn attempt(&self, owner: u32, blocking: bool) -> Result<(), u32> {
        let compare = if self.ceiling() != 0 {
            loop {
                let ceiling = self.ceiling();
                match word_call(&self.owner, ACQUIRE_CEILING, [0, ceiling, 0, 0]) {
                    Ok(()) => {
                        compiler_fence(Ordering::Acquire);
                        break Ok(0);
                    }
                    Err(EAGAIN) => {
                        let state = self.owner.load(Ordering::Relaxed);
                        if state != 0 && self.ceiling() == ceiling {
                            break Err(state);
                        }
                    }
                    Err(errno) => return Err(errno),
                }
            }
        } else {
            self.owner.compare_exchange(0, owner, Ordering::Acquire, Ordering::Relaxed)
        };
        match compare {
            Ok(_) => {
                if self.robust() || self.kind() == MUTEX_RECURSIVE {
                    self.depth.store(1, Ordering::Relaxed);
                }
                Ok(())
            }
            Err(DESTROYED) => Err(EINVAL),
            Err(ROBUST_NOT_RECOVERABLE) => Err(ENOTRECOVERABLE),
            Err(state) if state & !WAITERS == owner && self.kind() == MUTEX_RECURSIVE => {
                if self.robust() && self.depth() == INCONSISTENT - 1 { return Err(EAGAIN); }
                let depth = self.depth.load(Ordering::Relaxed).checked_add(1).ok_or(EAGAIN)?;
                self.depth.store(depth, Ordering::Relaxed);
                Ok(())
            }
            Err(state) if state & !WAITERS == owner && self.kind() == MUTEX_ERRORCHECK && blocking => Err(EDEADLK),
            Err(_) => Err(EBUSY),
        }
    }

    fn acquire(&self, clock: u32, deadline: Option<Timespec>) -> Result<(), u32> {
        let owner = self.owner_id()?;
        match self.try_acquire(owner, true) {
            Err(EBUSY) => (),
            result => return result,
        }
        let deadline = match deadline {
            Some(time) => absolute_micros(time)?,
            None => 0,
        };
        loop {
            // Read the value before attempting the lock so the subsequent
            // compare below never registers a wait against an unlocked word.
            let state = self.owner.load(Ordering::Relaxed);
            match self.attempt(owner, true) {
                Err(EBUSY) => (),
                result => return result,
            }
            if state == 0 || state == DESTROYED {
                continue;
            }
            let marked = state | WAITERS;
            if self.owner.compare_exchange(state, marked, Ordering::Relaxed, Ordering::Relaxed).is_err() {
                continue;
            }
            let operation = match (self.kind.load(Ordering::Relaxed) & INHERIT_KIND != 0, self.robust()) {
                (true, true) => WAIT_ROBUST_INHERIT,
                (true, false) => WAIT_INHERIT,
                (false, true) => WAIT_ROBUST,
                (false, false) => WAIT_WORD,
            };
            match word_call(&self.owner, operation, [marked, clock, deadline as u32, (deadline >> 32) as u32]) {
                Ok(()) | Err(EAGAIN | EINTR) => (),
                Err(EOWNERDEAD) if self.robust() => match self.recover(marked, owner) {
                    Err(EAGAIN) => (),
                    result => return result,
                },
                Err(errno) => return Err(errno),
            }
        }
    }

    pub fn unlock(&self) -> Result<(), u32> {
        let owner = self.owner_id()?;
        let state = self.owner.load(Ordering::Relaxed);
        if state == DESTROYED {
            return Err(EINVAL);
        }
        if state & !WAITERS != owner {
            return Err(EPERM);
        }
        if self.kind() == MUTEX_RECURSIVE && self.depth() > 1 {
            self.depth.fetch_sub(1, Ordering::Relaxed);
            return Ok(());
        }
        let release = self.release_value();
        let ceiling = self.ceiling();
        if ceiling != 0 {
            compiler_fence(Ordering::Release);
            loop {
                let state = self.owner.load(Ordering::Relaxed);
                if state & !WAITERS != owner { return Err(EPERM); }
                match word_call(&self.owner, RELEASE_CEILING, [state, release, ceiling, 0]) {
                    Err(EAGAIN) => continue,
                    result => return result,
                }
            }
        }
        match self.owner.compare_exchange(owner, release, Ordering::Release, Ordering::Relaxed) {
            Ok(_) => Ok(()),
            Err(state) if state == owner | WAITERS => {
                compiler_fence(Ordering::Release);
                word_call(&self.owner, RELEASE_WORD, [state, release, 0, 0])
            }
            Err(_) => Err(EPERM),
        }
    }
}
