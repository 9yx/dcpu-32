//! C shell commands using the same process actions as posix_spawn.

use core::{ffi::{c_char, c_int}, ptr};

use super::{exec::execv, failure};
use crate::{
    signal::{sigaction, signal_bit, sigprocmask, SigAction, SIGCHLD, SIGINT, SIGQUIT, SIG_BLOCK, SIG_SETMASK},
    spawn::{spawn_with, Attributes, FileActions, POSIX_SPAWN_SETSIGDEF, POSIX_SPAWN_SETSIGMASK},
    waitpid, EINTR,
};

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
    loop {
        match waitpid(pid, 0) {
            Err(EINTR) => continue,
            result => return result.map(|(_, status)| status),
        }
    }
}

fn run(command: *const c_char) -> Result<c_int, u32> {
    let interrupt = sigaction(SIGINT, Some(SigAction::IGNORE))?;
    let quit = match sigaction(SIGQUIT, Some(SigAction::IGNORE)) {
        Ok(action) => action,
        Err(error) => {
            let _ = sigaction(SIGINT, Some(interrupt));
            return Err(error);
        }
    };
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
        unsafe { spawn_shell(command, None, Some(&attrs)) }.and_then(wait)
    });

    // Restore dispositions before unblocking a pending SIGCHLD handler.
    let interrupt = sigaction(SIGINT, Some(interrupt));
    let quit = sigaction(SIGQUIT, Some(quit));
    let mask = mask.and_then(|mask| sigprocmask(SIG_SETMASK, Some(mask)));
    status.and_then(|status| interrupt.and(quit).and(mask).map(|_| status))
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
