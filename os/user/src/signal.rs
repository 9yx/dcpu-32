//! POSIX signal delivery, actions and masks.
use crate::{transport::invoke, EINTR, EINVAL};
use dcpu32_os_abi::signal::{KILL, SIGNAL_MASK, SIGACTION, SIGMASK, SIGPENDING};
pub use dcpu32_os_abi::signal::{
    signal_bit, SA_NOCLDSTOP, SA_NOCLDWAIT, SA_NODEFER, SA_RESETHAND, SA_RESTART, SIGABRT, SIGALRM, SIGBUS, SIGFPE, SIGHUP,
    SIGCHLD, SIGCONT, SIGILL, SIGINT, SIGKILL, SIGPIPE, SIGQUIT, SIGSEGV, SIGSTOP, SIGTERM, SIGTRAP, SIGTSTP, SIGTTIN, SIGTTOU, SIGUSR1, SIGUSR2,
    SIG_BLOCK, SIG_SETMASK, SIG_UNBLOCK,
};
use dcpu32_os_abi::signal::{SIGRAISE, SIGRETURN, SIGSUSPEND, SIGWAIT, SIG_DFL, SIG_IGN, SIG_QUERY};

pub type SigSet = u32;

#[derive(Clone, Copy)]
#[repr(C)]
pub struct SigAction {
    pub(crate) handler: usize,
    pub mask: SigSet,
    pub flags: u32,
}

impl SigAction {
    pub const DEFAULT: Self = Self { handler: SIG_DFL as usize, mask: 0, flags: 0 };
    pub const IGNORE: Self = Self { handler: SIG_IGN as usize, mask: 0, flags: 0 };

    pub fn handler(handler: extern "C" fn(i32), mask: SigSet, flags: u32) -> Self {
        Self { handler: handler as usize, mask, flags }
    }

    pub fn is_default(self) -> bool {
        self.handler == SIG_DFL as usize
    }

    pub fn is_ignored(self) -> bool {
        self.handler == SIG_IGN as usize
    }
}

extern "C" fn return_from_handler() -> ! {
    invoke(SIGRETURN, 0, [0; 4]);
    crate::exit(127)
}

fn trap(operation: u32, selector: u32, words: [u32; 4]) -> Result<[u32; 4], u32> {
    let reply = invoke(operation, selector, words);
    if reply.status == 0 { Ok(reply.words) } else { Err(reply.words[0]) }
}

pub fn sigaction(signal: i32, action: Option<SigAction>) -> Result<SigAction, u32> {
    let words = match action {
        None => [SIG_QUERY, 0, 0, 0],
        Some(action) if action.handler == SIG_QUERY as usize => return Err(EINVAL),
        Some(action) => [
            action.handler as u32, action.mask, action.flags, return_from_handler as *const () as u32,
        ],
    };
    let [handler, mask, flags, _] = trap(SIGACTION, signal as u32, words)?;
    Ok(SigAction { handler: handler as usize, mask, flags })
}

pub fn sigprocmask(how: u32, set: Option<SigSet>) -> Result<SigSet, u32> {
    trap(SIGMASK, how, [set.unwrap_or(0), u32::from(set.is_some()), 0, 0]).map(|words| words[0])
}

pub fn sigpending() -> Result<SigSet, u32> {
    trap(SIGPENDING, 0, [0; 4]).map(|words| words[0])
}

/// Replace the mask while waiting. A caught signal returns EINTR after its handler.
pub fn sigsuspend(set: SigSet) -> Result<(), u32> {
    trap(SIGSUSPEND, 1, [set, 0, 0, 0]).map(|_| ())
}

/// Wait for a signal using the current mask.
pub fn pause() -> Result<(), u32> {
    trap(SIGSUSPEND, 0, [0; 4]).map(|_| ())
}

/// Wait for and accept a blocked signal from the set without running its handler.
pub fn sigwait(set: SigSet) -> Result<i32, u32> {
    loop {
        match trap(SIGWAIT, set, [0; 4]) {
            Err(EINTR) => continue,
            result => return result.map(|words| words[0] as i32),
        }
    }
}

/// Signal a process or process group. Signal zero checks access.
pub fn kill(pid: i32, signal: i32) -> Result<(), u32> {
    trap(KILL, pid as u32, [signal as u32, 0, 0, 0]).map(|_| ())
}

pub fn raise(signal: i32) -> Result<(), u32> {
    trap(SIGRAISE, signal as u32, [0; 4]).map(|_| ())
}

pub const fn sigfillset() -> SigSet {
    SIGNAL_MASK
}
