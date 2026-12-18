#![no_std]
#![no_main]

use dcpu32_programs::{io::diagnostic, startup::Startup};
use dcpu32_user::{
    execvp_iter, exit, fork, getpgid, getpgrp, getpid, setpgid, waitpid,
    signal::{
        kill, kill_group_others, raise, sigaction, signal_bit, signal_number, sigprocmask,
        sigtimedwait, sigwaitinfo, SigAction, SigSet, CLD_CONTINUED, CLD_EXITED, SIGCHLD,
        SIGCONT, SIGKILL, SIGRTMAX, SIGSTOP, SIGTERM, SIGTSTP, SIGTTIN, SIGTTOU, SIGWINCH,
        SIG_BLOCK, SIG_SETMASK, SIG_UNBLOCK,
    },
    time::{clock_gettime, Timespec, CLOCK_MONOTONIC},
    EAGAIN, EINTR, ENOENT, ENOTDIR, EOVERFLOW, ESRCH, WCONTINUED, WNOHANG, WUNTRACED,
};

dcpu32_programs::entry!(run; allocator);

const NAME: &[u8] = b"timeout";
const MICROS_PER_SECOND: u64 = 1_000_000;

struct Options {
    foreground: bool,
    preserve: bool,
    kill_after: Option<u64>,
    signal: i32,
}

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let mut options = Options { foreground: false, preserve: false, kill_after: None, signal: SIGTERM };
    while let Some(arg) = args.peek().copied().filter(|arg| arg.len() > 1 && arg[0] == b'-') {
        args.next();
        if arg == b"--" {
            break;
        }
        let mut flags = &arg[1..];
        while let Some((&flag, rest)) = flags.split_first() {
            flags = rest;
            match flag {
                b'f' => options.foreground = true,
                b'p' => options.preserve = true,
                b'k' | b's' => {
                    let Some(value) = (if rest.is_empty() { args.next() } else { Some(rest) }) else {
                        return usage();
                    };
                    if flag == b'k' {
                        let Some(delay) = duration(value) else { return usage() };
                        options.kill_after = (delay != 0).then_some(delay);
                    } else {
                        let Some(signal) = parse_signal(value) else { return usage() };
                        options.signal = signal;
                    }
                    break;
                }
                _ => return usage(),
            }
        }
    }
    let (Some(delay), Some(command)) = (args.next().and_then(duration), args.next()) else {
        return usage();
    };
    let path = start.environment().find_map(|value| value.strip_prefix(b"PATH="));
    let result = supervise(
        &options, delay, command, core::iter::once(command).chain(args), path, start.environment(),
    );
    match result {
        Ok(status) => status,
        Err(_) => {
            diagnostic(NAME, command, b"cannot supervise utility");
            125
        }
    }
}

fn usage() -> i32 {
    diagnostic(NAME, b"", b"usage: timeout [-fp] [-k time] [-s signal] duration utility [argument...]");
    125
}

fn parse_signal(input: &[u8]) -> Option<i32> {
    let mut name = [0; dcpu32_user::signal::SIG2STR_MAX];
    let name = name.get_mut(..input.len())?;
    name.copy_from_slice(input);
    name.make_ascii_uppercase();
    signal_number(name)
}

fn duration(input: &[u8]) -> Option<u64> {
    let (&last, rest) = input.split_last()?;
    let (scale, digits) = match last {
        b's' => (1, rest),
        b'm' => (60, rest),
        b'h' => (3600, rest),
        b'd' => (86400, rest),
        _ => (1, input),
    };
    let unit = scale * MICROS_PER_SECOND;
    let digits = digits.strip_prefix(b"+").unwrap_or(digits);
    let mut parts = digits.splitn(2, |&byte| byte == b'.');
    let whole = parts.next()?;
    let fraction = parts.next().unwrap_or_default();
    if whole.is_empty() && fraction.is_empty() {
        return None;
    }
    let mut integer = 0u64;
    for &byte in whole {
        if !byte.is_ascii_digit() { return None; }
        integer = integer.checked_mul(10)?.checked_add(u64::from(byte - b'0'))?;
    }
    // Work from the least significant digit, rounding a positive fraction up.
    let mut micros = 0;
    for &byte in fraction.iter().rev() {
        if !byte.is_ascii_digit() { return None; }
        micros = (unit * u64::from(byte - b'0') + micros).div_ceil(10);
    }
    integer.checked_mul(unit)?.checked_add(micros)
}

fn now() -> Result<u64, u32> {
    let time = clock_gettime(CLOCK_MONOTONIC)?;
    (time.tv_sec as u64).checked_mul(MICROS_PER_SECOND)
        .and_then(|seconds| seconds.checked_add(time.tv_nsec as u64 / 1000)).ok_or(EOVERFLOW)
}

fn timespec(micros: u64) -> Timespec {
    Timespec::new((micros / MICROS_PER_SECOND) as i64, (micros % MICROS_PER_SECOND) as i32 * 1000)
}

fn watch_signals(selected: i32) -> SigSet {
    let mut mask = 0;
    for signal in 1..=SIGRTMAX {
        if !matches!(signal, SIGKILL | SIGSTOP)
            && (signal == selected || !matches!(signal, SIGCONT | SIGTSTP | SIGTTIN | SIGTTOU | SIGWINCH))
        {
            mask |= signal_bit(signal).unwrap();
        }
    }
    mask
}

#[cfg(target_arch = "dcpu32")]
extern "C" fn child_notification(_: i32) {}

fn supervise<'a>(
    options: &Options, delay: u64, command: &'a [u8],
    argv: impl Iterator<Item = &'a [u8]>, path: Option<&[u8]>,
    env: impl Iterator<Item = &'a [u8]>,
) -> Result<i32, u32> {
    let watched = watch_signals(options.signal);
    let mask = sigprocmask(SIG_BLOCK, Some(watched | signal_bit(SIGTTIN).unwrap() | signal_bit(SIGTTOU).unwrap()))?;
    #[cfg(target_arch = "dcpu32")]
    let notification = SigAction::handler(child_notification, 0, 0);
    // Blocked SIGCHLD is queued for sigwaitinfo even with default disposition.
    #[cfg(target_arch = "aarch64")]
    let notification = SigAction::DEFAULT;
    let previous_child = sigaction(SIGCHLD, Some(notification))?;
    let group = if options.foreground {
        None
    } else {
        let pid = getpid()? as i32;
        if getpgrp()? != pid {
            setpgid(0, 0)?;
        }
        Some(pid)
    };
    let deadline = if delay == 0 { None } else { Some(now()?.checked_add(delay).ok_or(EOVERFLOW)?) };
    let child = fork()?;
    if child == 0 {
        let prepared = sigaction(SIGCHLD, Some(previous_child)).and_then(|_| {
            if !matches!(options.signal, SIGKILL | SIGSTOP) {
                sigaction(options.signal, Some(SigAction::DEFAULT))?;
            }
            sigprocmask(SIG_SETMASK, Some(mask))
        });
        if prepared.is_err() { exit(125); }
        match execvp_iter(command, path, argv, env) {
            Ok(never) => match never {},
            Err(ENOENT | ENOTDIR) => {
                diagnostic(NAME, command, b"not found");
                exit(127);
            }
            Err(_) => {
                diagnostic(NAME, command, b"cannot execute");
                exit(126);
            }
        }
    }
    let result = (|| {
        sigaction(SIGTTIN, Some(SigAction::IGNORE))?;
        sigaction(SIGTTOU, Some(SigAction::IGNORE))?;
        monitor(options, watched, child, group, deadline)
    })();
    if result.is_err() {
        let _ = send(child, group, SIGKILL);
        while waitpid(child, 0) == Err(EINTR) {}
    }
    result
}

fn send(child: i32, group: Option<i32>, signal: i32) -> Result<(), u32> {
    let result = if let Some(group) = group {
        if getpgid(child).is_ok_and(|current| current != group) {
            kill(child, signal)?;
        }
        if matches!(signal, SIGSTOP | SIGKILL) {
            kill_group_others(signal)
        } else {
            let previous = sigaction(signal, Some(SigAction::IGNORE))?;
            let result = kill(0, signal);
            let restored = sigaction(signal, Some(previous));
            restored.and(result)
        }
    } else {
        kill(child, signal)
    };
    match result {
        Err(ESRCH) => Ok(()), // The child may have exited since the wait check.
        result => result,
    }
}

fn monitor(
    options: &Options, watched: SigSet, child: i32, group: Option<i32>, mut deadline: Option<u64>,
) -> Result<i32, u32> {
    let mut timed_out = false;
    let mut sent = false;
    let mut escalation = false;
    let mut stopped = false;
    let mut resume_on_stop = false;
    loop {
        match waitpid(child, WNOHANG | WUNTRACED | WCONTINUED) {
            Ok((0, _)) => (),
            Ok((_, 0xffff)) => stopped = false,
            Ok((_, status)) if status & 0xff == 0x7f => {
                stopped = true;
                if resume_on_stop {
                    send(child, group, SIGCONT)?;
                    resume_on_stop = false;
                }
            }
            Ok((_, status)) => return finish(status, timed_out && !options.preserve),
            Err(EINTR) => continue,
            Err(error) => return Err(error),
        }

        let remaining = deadline.map(|end| now().map(|current| end.saturating_sub(current))).transpose()?;
        let signal = if remaining == Some(0) {
            deadline = None;
            if escalation {
                SIGKILL
            } else {
                timed_out = true;
                options.signal
            }
        } else {
            let received = match remaining {
                Some(delay) => sigtimedwait(watched, timespec(delay)),
                None => sigwaitinfo(watched),
            };
            match received {
                Ok(info) if info.si_signo == SIGCHLD &&
                    (options.signal != SIGCHLD
                        || (CLD_EXITED as i32..=CLD_CONTINUED as i32).contains(&info.si_code)) => continue,
                Ok(info) => info.si_signo,
                // Check the child again before acting on an expired timer.
                Err(EINTR | EAGAIN) => continue,
                Err(error) => return Err(error),
            }
        };
        send(child, group, signal)?;
        if !sent {
            sent = true;
            if let Some(grace) = options.kill_after {
                deadline = Some(now()?.checked_add(grace).ok_or(EOVERFLOW)?);
                escalation = true;
            }
        }
        if !matches!(signal, SIGCONT | SIGKILL) {
            if stopped {
                send(child, group, SIGCONT)?;
                stopped = false;
            } else {
                resume_on_stop = true;
            }
        }
    }
}

fn finish(status: i32, timed_out: bool) -> Result<i32, u32> {
    if timed_out {
        return Ok(124);
    }
    let signal = status & 0x7f;
    if signal == 0 {
        return Ok((status >> 8) & 0xff);
    }
    // Guest signals never produce a core image.
    if signal != SIGKILL {
        sigaction(signal, Some(SigAction::DEFAULT))?;
        sigprocmask(SIG_UNBLOCK, signal_bit(signal))?;
    }
    raise(signal)?;
    Ok(125)
}
