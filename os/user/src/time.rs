//! POSIX time interfaces for the board's microsecond clocks.
pub use crate::stat::Timespec;
use crate::select::Timeval;
use crate::{EINTR, EINVAL, EIO, ENOTSUP, EOVERFLOW, EPERM};
use dcpu32_os_abi::{
    ALARM, CLOCK_LAST_REALTIME_CHANGE_US, CLOCK_MONOTONIC_US, CLOCK_REALTIME_US,
    CLOCK_SET_REALTIME_US, CPU_CLOCK_THREAD,
};

pub const CLOCK_MONOTONIC: i32 = 1;
pub const CLOCK_REALTIME: i32 = 0;
pub const TIME_UTC: i32 = 1;
#[path = "posix_timers.rs"]
mod posix_timers;
pub use posix_timers::*;

#[path="process_times.rs"]
mod process_times;
pub use process_times::*;

#[path="usage.rs"]
mod usage;
pub use usage::*;

fn read_operation(clock: i32) -> Result<u32, u32> {
    match clock {
        CLOCK_MONOTONIC => Ok(CLOCK_MONOTONIC_US),
        CLOCK_REALTIME => Ok(CLOCK_REALTIME_US),
        _ => Err(EINVAL),
    }
}

pub fn clock_getres(clock: i32) -> Result<Timespec, u32> {
    if let Some((id, kind)) = cpu_clock_target(clock) {
        cpu_clock_micros(id, kind).map_err(clock_error)?;
    } else {
        read_operation(clock)?;
    }
    Ok(Timespec::new(0, 1000))
}

pub fn clock_gettime(clock: i32) -> Result<Timespec, u32> {
    clock_micros(clock).map(from_micros)
}

/// Read whole seconds since the Unix epoch from the guest realtime clock.
pub fn time() -> Result<i64, u32> {
    clock_gettime(CLOCK_REALTIME).map(|now| now.tv_sec)
}

/// Return the elapsed seconds, rounding the difference once to binary64.
pub fn difftime(end: i64, start: i64) -> f64 {
    (i128::from(end) - i128::from(start)) as f64
}

pub fn monotonic_micros() -> Result<u64, u32> {
    clock_micros(CLOCK_MONOTONIC)
}

pub fn realtime_micros() -> Result<u64, u32> {
    clock_micros(CLOCK_REALTIME)
}

pub(crate) use sleep_call::realtime_sample;

fn clock_micros(clock: i32) -> Result<u64, u32> {
    if let Some((id, kind)) = cpu_clock_target(clock) {
        return cpu_clock_micros(id, kind).map(|(micros, _)| micros).map_err(clock_error);
    }
    let reply = crate::transport::invoke(read_operation(clock)?, 0, [0; 4]);
    if reply.status == 0 {
        Ok(words_to_micros(reply.words[0], reply.words[1]))
    } else {
        Err(errno(reply.words[0]))
    }
}

pub fn clock_settime(clock: i32, time: Timespec) -> Result<(), u32> {
    if let Some((id, kind)) = cpu_clock_target(clock) {
        to_micros(time, false).map_err(|_| EINVAL)?;
        cpu_clock_micros(id, kind).map_err(clock_error)?;
        return Err(EPERM);
    }
    if clock != CLOCK_REALTIME {
        return Err(EINVAL);
    }
    let micros = to_micros(time, false).map_err(|_| EINVAL)?;
    let reply = crate::transport::invoke(
        CLOCK_SET_REALTIME_US, 0, [micros as u32, (micros >> 32) as u32, 0, 0],
    );
    if reply.status == 0 {
        Ok(())
    } else {
        Err(errno(reply.words[0]))
    }
}

/// Read the previous and new realtime values of the last successful clock step.
pub fn last_realtime_change() -> Result<Option<(Timeval, Timeval)>, u32> {
    let reply = crate::transport::invoke(CLOCK_LAST_REALTIME_CHANGE_US, 0, [0; 4]);
    match (reply.status, reply.endpoint, reply.words) {
        (0, 0, _) => Ok(None),
        (0, 1, [before_lo, before_hi, after_lo, after_hi]) => {
            let time = |lo, hi| {
                let micros = words_to_micros(lo, hi);
                Timeval { tv_sec: (micros / 1_000_000) as i64, tv_usec: (micros % 1_000_000) as i32 }
            };
            Ok(Some((time(before_lo, before_hi), time(after_lo, after_hi))))
        }
        (0, _, _) => Err(EIO),
        (_, _, [0 | crate::ENOSYS, ..]) => Ok(None), // Older kernels lack the query.
        (_, _, [error, ..]) => Err(errno(error)),
    }
}

/// Schedule SIGALRM after the given seconds, or cancel with zero.
pub fn alarm(seconds: u32) -> u32 {
    crate::transport::invoke(ALARM, seconds, [0; 4]).words[0]
}

/// Wait for whole seconds, returning the unslept time rounded up.
pub fn sleep(seconds: u32) -> u32 {
    let request = Timespec::new(i64::from(seconds), 0);
    let mut remaining = request;
    match nanosleep(request, Some(&mut remaining)) {
        Ok(()) => 0,
        Err(EINTR) => (remaining.tv_sec + i64::from(remaining.tv_nsec != 0)) as u32,
        Err(_) => seconds,
    }
}

pub fn nanosleep(request: Timespec, remaining: Option<&mut Timespec>) -> Result<(), u32> {
    clock_nanosleep(CLOCK_MONOTONIC, 0, request, remaining)
}

pub fn clock_nanosleep(
    clock: i32, flags: u32, request: Timespec, remaining: Option<&mut Timespec>,
) -> Result<(), u32> {
    // The trap checks cancellation for valid requests, including zero sleep.
    let (mode, micros) = sleep_parameters(clock, flags, request)
        .inspect_err(|_| crate::pthread::cancellation::pthread_testcancel())?;
    crate::pthread::cancellation::checkpoint(sleep_call::sleep_call(mode, micros, request, remaining))
}

fn sleep_parameters(clock: i32, flags: u32, request: Timespec) -> Result<(u32, u64), u32> {
    let cpu = cpu_clock_target(clock);
    if cpu.is_none() {
        read_operation(clock)?;
    }
    if flags & !TIMER_ABSTIME != 0 {
        return Err(EINVAL);
    }
    let micros = to_micros(request, true).map_err(|error| {
        if flags == TIMER_ABSTIME { EINVAL } else { error }
    })?;
    if let Some((id, kind)) = cpu {
        cpu_clock_micros(id, kind).map_err(clock_error)?;
        let own_thread_clock = kind == CPU_CLOCK_THREAD && (id == 0 || id == crate::pthread::thread_self());
        return Err(if own_thread_clock { EINVAL } else { ENOTSUP });
    }
    let mode = match (clock, flags) {
        (_, 0) => 0,
        (CLOCK_REALTIME, _) => 2,
        _ => 1,
    };
    Ok((mode, micros))
}

#[path = "sleep_call.rs"]
mod sleep_call;
pub(crate) use sleep_call::{to_micros, from_micros};
use sleep_call::{errno, words_to_micros};

/// Convert an absolute synchronization deadline to the kernel clock range.
pub(crate) fn absolute_micros(deadline: Timespec) -> Result<u64, u32> {
    match to_micros(Timespec::new(deadline.tv_sec.max(0), deadline.tv_nsec), true) {
        Ok(_) if deadline.tv_sec < 0 => Ok(0),
        Err(EOVERFLOW) => Ok(u64::MAX),
        result => result,
    }
}
