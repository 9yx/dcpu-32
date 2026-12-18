//! Coordinate SIGINT with input waits and SCCS publication.
use core::sync::atomic::{AtomicBool, Ordering::Relaxed};

use dcpu32_user::{
    EINTR, waitpid,
    signal::{SIG_BLOCK, SIG_SETMASK, SIGCHLD, SIGINT, SIGKILL, SigSet,
        kill, sigaction, signal_bit, sigprocmask},
};

#[cfg(target_arch = "dcpu32")]
use dcpu32_user::{WNOHANG, poll::{POLLIN, PollFd, ppoll}, signal::{SigAction, sigwaitinfo}};
use super::Error;

static ENABLED: AtomicBool = AtomicBool::new(false);
static INTERRUPTED: AtomicBool = AtomicBool::new(false);
pub(super) const CANCELLED: Error = b"SCCS operation interrupted";

#[cfg(target_arch = "dcpu32")]
extern "C" fn interrupt(_: i32) {
    INTERRUPTED.store(true, Relaxed);
}

pub(super) fn install() -> Result<(), Error> {
    let old = sigaction(SIGINT, None).map_err(|_| b"cannot query SCCS interrupt handler".as_slice())?;
    if old.is_ignored() { return Ok(()); }
    #[cfg(target_arch = "dcpu32")]
    sigaction(SIGINT, Some(SigAction::handler(interrupt, 0, 0)))
        .map_err(|_| b"cannot install SCCS interrupt handler".as_slice())?;
    // ARM64 has no signal trampolines. Defer INT to cancellation points
    // so history publication and cleanup cannot be interrupted halfway.
    #[cfg(target_arch = "aarch64")]
    {
        let bit = signal_bit(SIGINT).unwrap();
        let inherited = sigprocmask(SIG_BLOCK, Some(bit)).map_err(|_| b"cannot block SCCS interrupt".as_slice())?;
        if inherited & bit != 0 { return Ok(()); }
    }
    ENABLED.store(true, Relaxed);
    Ok(())
}

pub(super) fn check() -> Result<(), Error> {
    #[cfg(target_arch = "aarch64")]
    if ENABLED.load(Relaxed) {
        let pending = dcpu32_user::signal::sigpending().map_err(|_| b"cannot read pending signals".as_slice())?;
        if pending & signal_bit(SIGINT).unwrap() != 0 { INTERRUPTED.store(true, Relaxed); }
    }
    if INTERRUPTED.load(Relaxed) { Err(CANCELLED) } else { Ok(()) }
}

pub(super) fn status(status: i32) -> i32 {
    if check().is_err() { 128 + SIGINT } else { status }
}

fn blocked<T>(signals: SigSet, action: impl FnOnce(Option<SigSet>) -> Result<T, Error>) -> Result<T, Error> {
    if !ENABLED.load(Relaxed) { return action(None); }
    let old = sigprocmask(SIG_BLOCK, Some(signals)).map_err(|_| b"cannot block SCCS signals".as_slice())?;
    let result = action(Some(old));
    let restored = sigprocmask(SIG_SETMASK, Some(old)).map_err(|_| b"cannot restore SCCS signal mask".as_slice());
    result.and_then(|value| restored.map(|_| value))
}

pub(super) fn protected<T>(action: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
    blocked(signal_bit(SIGINT).unwrap(), |_| action())
}

pub(super) fn input<T>(action: impl FnOnce(Option<SigSet>) -> Result<T, Error>) -> Result<T, Error> {
    blocked(signal_bit(SIGINT).unwrap(), action)
}

#[cfg(target_arch = "dcpu32")]
pub(super) fn wait_input(mask: Option<SigSet>) -> Result<(), Error> {
    check()?;
    let Some(mask) = mask else { return Ok(()); };
    let mut fds = [PollFd { fd: 0, events: POLLIN, revents: 0 }];
    loop {
        match ppoll(&mut fds, None, Some(mask)) {
            Ok(_) => return check(),
            Err(EINTR) => check()?,
            Err(_) => return Err(b"cannot wait for SCCS delta input"),
        }
    }
}

#[cfg(target_arch = "aarch64")]
pub(super) fn wait_input(_: Option<SigSet>) -> Result<(), Error> {
    check()
}

pub(super) fn wait_validator(child: i32) -> Result<i32, Error> {
    let int = signal_bit(SIGINT).unwrap();
    let chld = signal_bit(SIGCHLD).unwrap();
    blocked(int | chld, |_old| {
        #[cfg(target_arch = "aarch64")]
        let options = 0;
        #[cfg(target_arch = "dcpu32")]
        let options = if _old.is_some() { WNOHANG } else { 0 };
        loop {
            if check().is_err() {
                let _ = kill(child, SIGKILL);
                while waitpid(child, 0) == Err(EINTR) {}
                return Err(CANCELLED);
            }
            match waitpid(child, options) {
                Ok((pid, status)) if pid > 0 => return Ok(status),
                #[cfg(target_arch = "dcpu32")]
                Ok(_) => {
                    let watched = chld | (int & !_old.unwrap_or(int));
                    match sigwaitinfo(watched) {
                        Ok(info) if info.si_signo == SIGINT => interrupt(SIGINT),
                        Ok(_) | Err(EINTR) => (),
                        Err(_) => return Err(b"cannot wait for SCCS modification-request validator"),
                    }
                }
                #[cfg(target_arch = "aarch64")]
                Ok(_) => continue,
                Err(EINTR) => (),
                Err(_) => return Err(b"cannot wait for SCCS modification-request validator"),
            }
        }
    })
}
