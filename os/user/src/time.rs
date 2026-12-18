//! POSIX time interfaces for the board's microsecond clocks.
pub use crate::stat::Timespec;
use crate::select::Timeval;
use crate::{EINTR, EINVAL, EIO, ENOTSUP, EOVERFLOW, EPERM, ESRCH};
use dcpu32_os_abi::{
    ALARM, CLOCK_LAST_REALTIME_CHANGE_US, CLOCK_MONOTONIC_US, CLOCK_REALTIME_US,
    CLOCK_SET_REALTIME_US,
    CPU_CLOCK_THREAD, PROCESS_CPU_CLOCK,
    SIGEV_DEFAULT, SIGEV_NONE, SIGEV_SIGNAL, TIMER_CREATE, TIMER_DELETE, TIMER_GETOVERRUN,
    TIMER_GETTIME, TIMER_SET_ABSOLUTE, TIMER_SET_RELATIVE,
};
pub use dcpu32_os_abi::{CLOCK_PROCESS_CPUTIME_ID, CLOCK_THREAD_CPUTIME_ID};

pub const CLOCK_MONOTONIC: i32 = 1;
pub const CLOCK_REALTIME: i32 = 0;
pub const TIME_UTC: i32 = 1;
pub const TIMER_ABSTIME: u32 = 1;

pub type TimerId = u32;

#[derive(Clone, Copy)]
pub enum TimerNotification {
    None,
    Signal { number: i32, value: u32 },
}

#[repr(C)]
pub struct SignalEvent {
    pub sigev_notify: i32,
    pub sigev_signo: i32,
    pub sigev_value: crate::signal::SigValue,
    pub sigev_notify_function: Option<extern "C" fn(crate::signal::SigValue)>,
    pub sigev_notify_attributes: *mut core::ffi::c_void,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Itimerspec {
    pub it_interval: Timespec,
    pub it_value: Timespec,
}

pub fn timer_create(clock: i32, notification: Option<TimerNotification>) -> Result<TimerId, u32> {
    let words = match notification {
        None => [SIGEV_DEFAULT, 0, 0, 0],
        Some(TimerNotification::None) => [SIGEV_NONE, 0, 0, 0],
        Some(TimerNotification::Signal { number, value }) => [SIGEV_SIGNAL, number as u32, value, 0],
    };
    Ok(timer_trap(TIMER_CREATE, clock as u32, words)?[0])
}

#[cfg(target_arch = "dcpu32")]
pub(crate) fn create_thread_timer(clock: i32) -> Result<TimerId, u32> {
    Ok(timer_trap(TIMER_CREATE, clock as u32, [dcpu32_os_abi::SIGEV_THREAD, 0, 0, 0])?[0])
}

#[cfg(target_arch = "dcpu32")]
pub(crate) fn wait_thread_timer() -> Result<TimerId, u32> {
    Ok(timer_trap(dcpu32_os_abi::TIMER_WAIT, 0, [0; 4])?[0])
}

pub fn timer_delete(id: TimerId) -> Result<(), u32> {
    timer_trap(TIMER_DELETE, id, [0; 4]).map(|_| ())
}

pub fn timer_gettime(id: TimerId) -> Result<Itimerspec, u32> {
    timer_trap(TIMER_GETTIME, id, [0; 4]).map(timer_times)
}

pub fn timer_settime(id: TimerId, flags: u32, time: Itimerspec) -> Result<Itimerspec, u32> {
    let op = match flags {
        0 => TIMER_SET_RELATIVE,
        TIMER_ABSTIME => TIMER_SET_ABSOLUTE,
        _ => return Err(EINVAL),
    };
    let value = to_micros(time.it_value, true)?;
    let interval = to_micros(time.it_interval, true)?;
    timer_trap(op, id, [value as u32, (value >> 32) as u32, interval as u32, (interval >> 32) as u32])
        .map(timer_times)
}

pub fn timer_getoverrun(id: TimerId) -> Result<i32, u32> {
    Ok(timer_trap(TIMER_GETOVERRUN, id, [0; 4])?[0] as i32)
}

fn timer_trap(op: u32, selector: u32, words: [u32; 4]) -> Result<[u32; 4], u32> {
    let reply = crate::transport::invoke(op, selector, words);
    if reply.status == 0 { Ok(reply.words) } else { Err(errno(reply.words[0])) }
}

fn timer_times([value_lo, value_hi, interval_lo, interval_hi]: [u32; 4]) -> Itimerspec {
    Itimerspec {
        it_value: from_micros(words_to_micros(value_lo, value_hi)),
        it_interval: from_micros(words_to_micros(interval_lo, interval_hi)),
    }
}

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

/// Obtain a CPU clock bound to the full PID. Zero selects the calling process.
pub fn clock_getcpuclockid(pid: i32) -> Result<i32, u32> {
    let (_, pid) = cpu_clock_micros(pid as u32, 0)?;
    let pid = i32::try_from(pid).map_err(|_| EIO)?;
    if pid == 0 {
        return Err(EIO);
    }
    Ok(-pid)
}

/// Obtain a CPU clock bound to a live thread in the calling process.
pub fn pthread_getcpuclockid(thread: u32) -> Result<i32, u32> {
    if thread == 0 {
        return Err(ESRCH);
    }
    let (_, id) = cpu_clock_micros(thread, CPU_CLOCK_THREAD)?;
    i32::try_from(id).ok().and_then(|id| id.checked_add(CLOCK_THREAD_CPUTIME_ID)).ok_or(EIO)
}

fn cpu_clock_target(clock: i32) -> Option<(u32, u32)> {
    match clock {
        CLOCK_PROCESS_CPUTIME_ID => Some((0, 0)),
        clock if clock < 0 => Some((clock.unsigned_abs(), 0)),
        CLOCK_THREAD_CPUTIME_ID.. => Some(((clock - CLOCK_THREAD_CPUTIME_ID) as u32, CPU_CLOCK_THREAD)),
        _ => None,
    }
}

fn cpu_clock_micros(id: u32, kind: u32) -> Result<(u64, u32), u32> {
    let reply = crate::transport::invoke(PROCESS_CPU_CLOCK, id, [kind, 0, 0, 0]);
    let [lo, hi, pid, _] = reply.words;
    if reply.status == 0 { Ok((words_to_micros(lo, hi), pid)) } else { Err(errno(lo)) }
}

fn clock_error(error: u32) -> u32 {
    if error == ESRCH { EINVAL } else { error }
}

pub fn monotonic_micros() -> Result<u64, u32> {
    clock_micros(CLOCK_MONOTONIC)
}

pub fn realtime_micros() -> Result<u64, u32> {
    clock_micros(CLOCK_REALTIME)
}

/// Read a coherent time and clock-step generation for absolute realtime timers.
pub(crate) fn realtime_sample() -> Result<(u64, u64), u32> {
    let reply = crate::transport::invoke(CLOCK_REALTIME_US, 0, [0; 4]);
    let [lo, hi, epoch_lo, epoch_hi] = reply.words;
    if reply.status == 0 {
        Ok((words_to_micros(lo, hi), words_to_micros(epoch_lo, epoch_hi)))
    } else {
        Err(errno(lo))
    }
}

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
