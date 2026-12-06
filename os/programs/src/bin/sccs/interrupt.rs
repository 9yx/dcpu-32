//! Coordinate SIGINT with input waits and SCCS publication.
use core::sync::atomic::{AtomicBool, Ordering::Relaxed};

use dcpu32_user::{
    EINTR, WNOHANG, waitpid,
    poll::{POLLIN, PollFd, ppoll},
    signal::{SIG_BLOCK, SIG_SETMASK, SIGCHLD, SIGINT, SIGKILL, SigAction, SigSet,
        kill, sigaction, signal_bit, sigprocmask, sigwaitinfo},
};

use super::Error;

static ENABLED: AtomicBool = AtomicBool::new(false);
static INTERRUPTED: AtomicBool = AtomicBool::new(false);
pub(super) const CANCELLED: Error = b"SCCS operation interrupted";

extern "C" fn interrupt(_: i32) {
    INTERRUPTED.store(true, Relaxed);
}

pub(super) fn install() -> Result<(), Error> {
    let old = sigaction(SIGINT, None).map_err(|_| b"cannot query SCCS interrupt handler".as_slice())?;
    if old.is_ignored() { return Ok(()); }
    sigaction(SIGINT, Some(SigAction::handler(interrupt, 0, 0)))
        .map_err(|_| b"cannot install SCCS interrupt handler".as_slice())?;
    ENABLED.store(true, Relaxed);
    Ok(())
}

pub(super) fn check() -> Result<(), Error> {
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

pub(super) fn wait_validator(child: i32) -> Result<i32, Error> {
    let int = signal_bit(SIGINT).unwrap();
    let chld = signal_bit(SIGCHLD).unwrap();
    blocked(int | chld, |old| {
        let options = if old.is_some() { WNOHANG } else { 0 };
        loop {
            if check().is_err() {
                let _ = kill(child, SIGKILL);
                while waitpid(child, 0) == Err(EINTR) {}
                return Err(CANCELLED);
            }
            match waitpid(child, options) {
                Ok((pid, status)) if pid > 0 => return Ok(status),
                Ok(_) => {
                    let watched = chld | (int & !old.unwrap_or(int));
                    match sigwaitinfo(watched) {
                        Ok(info) if info.si_signo == SIGINT => interrupt(SIGINT),
                        Ok(_) | Err(EINTR) => (),
                        Err(_) => return Err(b"cannot wait for SCCS modification-request validator"),
                    }
                }
                Err(EINTR) => (),
                Err(_) => return Err(b"cannot wait for SCCS modification-request validator"),
            }
        }
    })
}
