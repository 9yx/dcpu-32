//! C shell commands using the same process actions as posix_spawn.

use core::{ffi::{c_char, c_int}, ptr};

use super::{exec::execv, failure};
use crate::{
    pthread::{cancellation::{checkpoint, pthread_testcancel}, Mutex},
    signal::{kill, sigaction, signal_bit, sigprocmask, SigAction, SIGCHLD, SIGINT, SIGKILL, SIGQUIT,
             SIG_BLOCK, SIG_SETMASK},
    spawn::{spawn_with, Attributes, FileActions, POSIX_SPAWN_SETSIGDEF, POSIX_SPAWN_SETSIGMASK},
    transport::waitpid_result, EINTR, ESRCH, WNOHANG,
};
use dcpu32_os_abi::process::CANCEL_PENDING;

struct SignalState {
    users: usize,
    interrupt: SigAction,
    quit: SigAction,
}

static SIGNAL_LOCK: Mutex = Mutex::new();
static mut SIGNALS: SignalState = SignalState {
    users: 0, interrupt: SigAction::DEFAULT, quit: SigAction::DEFAULT,
};

pub(crate) fn reset_system_in_child() {
    // The child inherits the actual dispositions, but no other callers of system().
    unsafe { SIGNALS.users = 0; }
    SIGNAL_LOCK.reset_in_child();
}

fn with_signals<T>(action: impl FnOnce(&mut SignalState) -> Result<T, u32>) -> Result<T, u32> {
    SIGNAL_LOCK.lock()?;
    let result = action(unsafe { &mut *ptr::addr_of_mut!(SIGNALS) });
    let unlocked = SIGNAL_LOCK.unlock();
    result.and_then(|value| unlocked.map(|()| value))
}

fn ignore_command_signals() -> Result<[SigAction; 2], u32> {
    with_signals(|state| {
        if state.users == 0 {
            let interrupt = sigaction(SIGINT, Some(SigAction::IGNORE))?;
            state.quit = sigaction(SIGQUIT, Some(SigAction::IGNORE)).inspect_err(|_| {
                let _ = sigaction(SIGINT, Some(interrupt));
            })?;
            state.interrupt = interrupt;
        }
        state.users += 1;
        Ok([state.interrupt, state.quit])
    })
}

fn restore_command_signals() -> Result<(), u32> {
    with_signals(|state| {
        state.users -= 1;
        if state.users == 0 {
            let interrupt = sigaction(SIGINT, Some(state.interrupt));
            let quit = sigaction(SIGQUIT, Some(state.quit));
            interrupt.and(quit)?;
        }
        Ok(())
    })
}

/// The command and C environment must remain readable through the fork.
pub(super) unsafe fn spawn_shell(
    command: *const c_char, actions: Option<&FileActions>, attrs: Option<&Attributes>,
) -> Result<c_int, u32> {
    spawn_with(actions, attrs, || {
        let argv = [c"sh".as_ptr(), c"-c".as_ptr(), c"--".as_ptr(), command, ptr::null()];
        unsafe { execv(c"/bin/sh".as_ptr(), argv.as_ptr()) };
    })
}

pub(super) fn wait(pid: c_int) -> Result<c_int, u32> {
    checkpoint(wait_for_shell(pid))
}

/// On cancellation, finish managing the child and leave thread exit to the caller.
pub(super) fn wait_for_owned_shell(pid: c_int) -> Result<c_int, u32> {
    let result = wait_for_shell(pid);
    if result == Err(CANCEL_PENDING) {
        terminate_owned_shell(pid);
    }
    result
}

pub(super) fn terminate_owned_shell(pid: c_int) {
    // The kernel has disabled cancellation for cleanup. Only signal a child
    // that still belongs to this process and needs reaping.
    if matches!(waitpid_result(pid, WNOHANG), Ok((0, _)))
        && matches!(kill(pid, SIGKILL), Ok(()) | Err(ESRCH))
    {
        let _ = wait_for_shell(pid);
    }
}

fn wait_for_shell(pid: c_int) -> Result<c_int, u32> {
    loop {
        match waitpid_result(pid, 0) {
            Err(EINTR) => continue,
            result => return result.map(|(_, status)| status),
        }
    }
}

fn run(command: *const c_char) -> Result<c_int, u32> {
    pthread_testcancel();
    let [interrupt, quit] = ignore_command_signals()?;
    let mask = sigprocmask(SIG_BLOCK, signal_bit(SIGCHLD));
    let status = mask.and_then(|signal_mask| {
        let mut attrs = Attributes {
            flags: POSIX_SPAWN_SETSIGDEF | POSIX_SPAWN_SETSIGMASK,
            signal_mask,
            ..Attributes::default()
        };
        for (signal, original) in [(SIGINT, interrupt), (SIGQUIT, quit)] {
            if !original.is_ignored() {
                attrs.signal_default |= signal_bit(signal).unwrap();
            }
        }
        unsafe { spawn_shell(command, None, Some(&attrs)) }.and_then(wait_for_owned_shell)
    });

    // Restore dispositions before unblocking a pending SIGCHLD handler.
    let signals = restore_command_signals();
    let mask = mask.and_then(|mask| sigprocmask(SIG_SETMASK, Some(mask)));
    checkpoint(status.and_then(|status| signals.and(mask).map(|_| status)))
}

/// # Safety
/// A non-null argument must be a readable NUL-terminated command. The C
/// environment must remain readable through the fork.
#[no_mangle]
pub unsafe extern "C" fn system(command: *const c_char) -> c_int {
    if command.is_null() {
        return c_int::from(run(c"exit 0".as_ptr()) == Ok(0));
    }
    run(command).unwrap_or_else(|error| failure(error as c_int) as c_int)
}
