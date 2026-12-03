//! Process-local LIFO callbacks shared by the guest's threads.
use core::{ffi::{c_char, c_int, c_uint}, mem, sync::atomic::{AtomicUsize, Ordering::{Acquire, Relaxed, Release}}};
use crate::{allocator::with_heap_lock, config::ATEXIT_MAX};

type Handler = unsafe extern "C" fn();

struct Handlers {
    entries: [AtomicUsize; ATEXIT_MAX],
    count: AtomicUsize,
}

impl Handlers {
    const EMPTY: Self = Self {
        entries: [const { AtomicUsize::new(0) }; ATEXIT_MAX],
        count: AtomicUsize::new(0),
    };

    fn push(&self, handler: Option<Handler>) -> c_int {
        let Some(handler) = handler else { return -1; };
        // One publisher at a time, including across the fork snapshot. A
        // terminating thread may pop the old top before we publish our entry.
        with_heap_lock(|| loop {
            let count = self.count.load(Acquire);
            if count == ATEXIT_MAX { return -1; }
            self.entries[count].store(handler as usize, Relaxed);
            if self.count.compare_exchange(count, count + 1, Release, Relaxed).is_ok() {
                return 0;
            }
        })
    }

    fn pop(&self) -> Option<Handler> {
        loop {
            let count = self.count.load(Acquire);
            let top = count.checked_sub(1)?;
            let address = self.entries[top].load(Relaxed);
            if self.count.compare_exchange(count, top, Release, Relaxed).is_ok() {
                // Publication initializes every slot below count with a C function.
                return Some(unsafe { mem::transmute::<usize, Handler>(address) });
            }
        }
    }

    fn run(&self) {
        while let Some(handler) = self.pop() {
            unsafe { handler() };
        }
    }
}

static EXIT_HANDLERS: Handlers = Handlers::EMPTY;
static QUICK_EXIT_HANDLERS: Handlers = Handlers::EMPTY;

/// # Safety
/// A non-null callback must remain callable until normal process termination.
#[no_mangle]
pub unsafe extern "C" fn atexit(handler: Option<Handler>) -> c_int {
    EXIT_HANDLERS.push(handler)
}

#[no_mangle]
pub extern "C" fn exit(status: c_int) -> ! {
    EXIT_HANDLERS.run();
    super::stdio::flush_at_exit();
    _Exit(status)
}

/// # Safety
/// A non-null callback must remain callable until quick process termination.
#[no_mangle]
pub unsafe extern "C" fn at_quick_exit(handler: Option<Handler>) -> c_int {
    QUICK_EXIT_HANDLERS.push(handler)
}

#[no_mangle]
pub extern "C" fn quick_exit(status: c_int) -> ! {
    QUICK_EXIT_HANDLERS.run();
    _Exit(status)
}

#[no_mangle]
pub extern "C" fn abort() -> ! {
    use crate::signal::{raise, sigaction, signal_bit, sigprocmask, SigAction, SIGABRT, SIG_UNBLOCK};

    let mask = signal_bit(SIGABRT).unwrap();
    // Queue before unblocking so an already pending SIGABRT coalesces with
    // this raise and a returning handler is called only once.
    let _ = raise(SIGABRT);
    let _ = sigprocmask(SIG_UNBLOCK, Some(mask));

    // A handler may return, or SIGABRT may have been ignored.
    let _ = sigaction(SIGABRT, Some(SigAction::DEFAULT));
    let _ = raise(SIGABRT);
    let _ = sigprocmask(SIG_UNBLOCK, Some(mask));
    _Exit(127)
}

/// # Safety
/// The three string arguments must point to readable NUL-terminated strings.
#[no_mangle]
pub unsafe extern "C" fn __dcpu_assert_fail(
    expression: *const c_char,
    file: *const c_char,
    line: c_uint,
    function: *const c_char,
) -> ! {
    use crate::signal::{signal_bit, sigpending, sigprocmask, sigwait, SIGPIPE, SIG_BLOCK, SIG_UNBLOCK};
    use super::stdio::{fflush, fprintf, stderr};

    // A closed diagnostic pipe must still lead to SIGABRT.
    unsafe {
        crate::pthread::cancellation::pthread_setcancelstate(
            dcpu32_os_abi::process::CANCEL_DISABLE as c_int, core::ptr::null_mut(),
        );
    }
    let pipe = signal_bit(SIGPIPE).unwrap();
    let restore_pipe = sigprocmask(SIG_BLOCK, Some(pipe)).is_ok_and(|mask| mask & pipe == 0);
    unsafe {
        let stream = stderr;
        if fprintf(stream, c"%s:%u: %s: Assertion `%s' failed.\n".as_ptr(), file, line, function, expression) >= 0 {
            fflush(stream);
        }
    }
    if restore_pipe {
        if sigpending().is_ok_and(|pending| pending & pipe != 0) {
            let _ = sigwait(pipe);
        }
        let _ = sigprocmask(SIG_UNBLOCK, Some(pipe));
    }
    abort()
}

#[allow(non_snake_case)]
#[no_mangle]
pub extern "C" fn _Exit(status: c_int) -> ! {
    crate::exit(status)
}
