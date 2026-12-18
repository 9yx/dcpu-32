//! The wait builtin joins known children without changing terminal ownership.
use super::{
    foreground::{self, WAIT_CHANGES},
    jobs::{Jobs, WaitStatus, WaitTarget},
};
#[cfg(target_arch = "dcpu32")]
use super::run::traps;
use crate::io::diagnostic;
use dcpu32_user::{signal::SIGINT, waitpid, EINTR};
#[cfg(target_arch = "dcpu32")]
use dcpu32_user::{
    signal::{sigaction, signal_bit, sigprocmask, sigtimedwait, sigwaitinfo, SigSet,
             SIGCHLD, SIG_BLOCK, SIG_SETMASK},
    time::Timespec, EAGAIN, WNOHANG,
};

pub(super) fn run<'a>(jobs: &mut Jobs, args: impl Iterator<Item = &'a [u8]>, notify: bool) -> u8 {
    #[cfg(target_arch = "aarch64")]
    return wait_for_jobs(jobs, args, None, notify);
    #[cfg(target_arch = "dcpu32")]
    wait_trapping(jobs, args, notify)
}

#[cfg(target_arch = "dcpu32")]
fn wait_trapping<'a>(jobs: &mut Jobs, args: impl Iterator<Item = &'a [u8]>, notify: bool) -> u8 {
    let caught = traps::caught_mask();
    if caught == 0 {
        return wait_for_jobs(jobs, args, None, notify);
    }
    let watched = caught | signal_bit(SIGCHLD).unwrap();
    let Ok(previous) = sigprocmask(SIG_BLOCK, Some(watched)) else { return wait_error() };
    let signals = WaitSignals {
        caught,
        watched,
        // An explicitly ignored SIGCHLD does not notify sigwaitinfo.
        child_ignored: sigaction(SIGCHLD, None).is_ok_and(|action| action.is_ignored()),
    };
    let status = wait_for_jobs(jobs, args, Some(signals), notify);
    if sigprocmask(SIG_SETMASK, Some(previous)).is_ok() { status } else { wait_error() }
}

#[cfg(target_arch = "aarch64")]
type WaitSignals = core::convert::Infallible;

#[cfg(target_arch = "dcpu32")]
#[derive(Clone, Copy)]
struct WaitSignals {
    caught: SigSet,
    watched: SigSet,
    child_ignored: bool,
}

fn wait_for_jobs<'a>(
    jobs: &mut Jobs, mut args: impl Iterator<Item = &'a [u8]>, signals: Option<WaitSignals>, notify: bool,
) -> u8 {
    foreground::refresh(jobs);
    if notify {
        foreground::report_notices(jobs, false);
    }
    let first = match args.next() {
        Some(b"--") => args.next(),
        first => first,
    };
    let Some(first) = first else {
        while jobs.has_unfinished_known_jobs() {
            if let Err(status) = receive(jobs, -1, WAIT_CHANGES, signals, notify) {
                return status;
            }
        }
        jobs.discard_known_completions();
        return 0;
    };

    let mut status = 0;
    for operand in core::iter::once(first).chain(args) {
        let target = if operand.starts_with(b"%") {
            jobs.select(operand).map(WaitTarget::Job)
        } else if !operand.is_empty() && operand.iter().all(u8::is_ascii_digit) {
            core::str::from_utf8(operand).ok()
                .and_then(|digits| digits.parse::<i32>().ok())
                .filter(|&pid| pid > 0)
                .map(WaitTarget::Process)
        } else {
            diagnostic(b"sh", operand, b"wait expects a PID or job ID");
            return 2;
        };
        status = 127;
        let Some(target) = target else { continue; };
        loop {
            match jobs.collect(target) {
                WaitStatus::Complete(code) => {
                    status = code;
                    break;
                }
                WaitStatus::Unknown => break,
                WaitStatus::Pending(child) => {
                    // A partially reaped pipeline can still have other live
                    // stages, including ones that changed process groups.
                    let (pid, options) = if notify { (-1, WAIT_CHANGES) } else {
                        child.map_or((-1, WAIT_CHANGES), |pid| (pid, 0))
                    };
                    if let Err(code) = receive(jobs, pid, options, signals, notify) {
                        return code;
                    }
                }
            }
        }
    }
    status
}

fn receive(jobs: &mut Jobs, pid: i32, options: u32, signals: Option<WaitSignals>, notify: bool) -> Result<(), u8> {
    if let Some(signals) = signals {
        #[cfg(target_arch = "aarch64")]
        match signals {}
        #[cfg(target_arch = "dcpu32")]
        receive_with_signals(jobs, pid, options, signals)?;
    } else {
        match waitpid(pid, options) {
            Ok((pid, status)) => jobs.record(pid, status),
            Err(EINTR) => return Err(128 + SIGINT as u8),
            Err(_) => return Err(wait_error()),
        }
    }
    if notify {
        // Keep job numbers valid for the operands of this wait invocation.
        foreground::report_notices(jobs, false);
    }
    Ok(())
}

#[cfg(target_arch = "dcpu32")]
fn receive_with_signals(jobs: &mut Jobs, pid: i32, options: u32, signals: WaitSignals) -> Result<(), u8> {
    loop {
        if let Some(signal) = traps::pending(signals.caught) {
            return Err(128 + signal as u8);
        }
        match waitpid(pid, options | WNOHANG) {
            Ok((0, _)) => (),
            Ok((pid, status)) => {
                jobs.record(pid, status);
                return Ok(());
            }
            Err(EINTR) => return Err(128 + SIGINT as u8),
            Err(_) => return Err(wait_error()),
        }
        let received = if signals.child_ignored {
            sigtimedwait(signals.watched, Timespec::new(0, 100_000_000))
        } else {
            sigwaitinfo(signals.watched)
        };
        match received {
            Ok(info) if signal_bit(info.si_signo).is_some_and(|bit| signals.caught & bit != 0) => {
                traps::record(info.si_signo);
                return Err(128 + info.si_signo as u8);
            }
            Ok(_) | Err(EAGAIN) => (),
            Err(EINTR) => return Err(128 + SIGINT as u8),
            Err(_) => return Err(wait_error()),
        }
    }
}

fn wait_error() -> u8 {
    diagnostic(b"sh", b"wait", b"cannot wait for child");
    1
}
