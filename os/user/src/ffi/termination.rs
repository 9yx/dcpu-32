//! C process termination for the guest's single-threaded address spaces.
use core::{ffi::{c_char, c_int, c_uint}, ptr};
use crate::config::ATEXIT_MAX;

type Handler = unsafe extern "C" fn();

struct Handlers {
    entries: [Option<Handler>; ATEXIT_MAX],
    count: usize,
}

impl Handlers {
    const EMPTY: Self = Self { entries: [None; ATEXIT_MAX], count: 0 };

    fn push(&mut self, handler: Option<Handler>) -> c_int {
        if handler.is_none() || self.count == ATEXIT_MAX {
            return -1;
        }
        self.entries[self.count] = handler;
        self.count += 1;
        0
    }

    fn pop(&mut self) -> Option<Handler> {
        self.count = self.count.checked_sub(1)?;
        self.entries[self.count].take()
    }

    // Keep no reference to the stack across a callback, which may register
    // another handler to run next.
    unsafe fn run(stack: *mut Self) {
        while let Some(handler) = unsafe { (*stack).pop() } {
            unsafe { handler() };
        }
    }
}

static mut EXIT_HANDLERS: Handlers = Handlers::EMPTY;
static mut QUICK_EXIT_HANDLERS: Handlers = Handlers::EMPTY;

/// # Safety
/// A non-null callback must remain callable until normal process termination.
#[no_mangle]
pub unsafe extern "C" fn atexit(handler: Option<Handler>) -> c_int {
    unsafe { (*ptr::addr_of_mut!(EXIT_HANDLERS)).push(handler) }
}

#[no_mangle]
pub extern "C" fn exit(status: c_int) -> ! {
    unsafe { Handlers::run(ptr::addr_of_mut!(EXIT_HANDLERS)) };
    super::stdio::flush_at_exit();
    _Exit(status)
}

/// # Safety
/// A non-null callback must remain callable until quick process termination.
#[no_mangle]
pub unsafe extern "C" fn at_quick_exit(handler: Option<Handler>) -> c_int {
    unsafe { (*ptr::addr_of_mut!(QUICK_EXIT_HANDLERS)).push(handler) }
}

#[no_mangle]
pub extern "C" fn quick_exit(status: c_int) -> ! {
    unsafe { Handlers::run(ptr::addr_of_mut!(QUICK_EXIT_HANDLERS)) };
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
