//! POSIX time interfaces for the board's microsecond clocks.
pub use crate::stat::Timespec;
use crate::select::Timeval;
use crate::{EINTR, EINVAL, EIO, ENOTSUP, EOVERFLOW, EPERM, ESRCH};
use dcpu32_os_abi::{
    ALARM, CLOCK_LAST_REALTIME_CHANGE_US, CLOCK_MONOTONIC_US, CLOCK_REALTIME_US,
    CLOCK_SET_REALTIME_US, CLOCK_SLEEP_US,
    CPU_CLOCK_THREAD, PROCESS_CPU_CLOCK, PROCESS_TIMES, PROCESS_USAGE,
    SIGEV_DEFAULT, SIGEV_NONE, SIGEV_SIGNAL, TIMER_CREATE, TIMER_DELETE, TIMER_GETOVERRUN,
    TIMER_GETTIME, TIMER_SET_ABSOLUTE, TIMER_SET_RELATIVE,
};
pub use dcpu32_os_abi::{CLOCK_PROCESS_CPUTIME_ID, CLOCK_THREAD_CPUTIME_ID, RUSAGE_CHILDREN, RUSAGE_SELF};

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

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProcessTimes {
    pub user: i32,
    pub system: i32,
    pub children_user: i32,
    pub children_system: i32,
}

/// Return elapsed board time and CPU counters in sysconf(SC_CLK_TCK) units.
pub fn times() -> Result<(i32, ProcessTimes), u32> {
    let reply = crate::transport::invoke(PROCESS_TIMES, 0, [0; 4]);
    if reply.status != 0 {
        return Err(errno(reply.words[0]));
    }
    let [user, system, children_user, children_system] = reply.words.map(|ticks| ticks as i32);
    Ok((reply.endpoint as i32, ProcessTimes { user, system, children_user, children_system }))
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResourceUsage {
    pub ru_utime: Timeval,
    pub ru_stime: Timeval,
}

/// CPU usage of this process or accumulated at successful waits for descendants.
pub fn getrusage(who: i32) -> Result<ResourceUsage, u32> {
    let [user, system] = usage_micros(who)?.map(|micros| Timeval {
        tv_sec: (micros / 1_000_000) as i64,
        tv_usec: (micros % 1_000_000) as i32,
    });
    Ok(ResourceUsage { ru_utime: user, ru_stime: system })
}

/// Processor time of the current process, in microseconds.
pub fn clock() -> Result<i32, u32> {
    let [user, system] = usage_micros(RUSAGE_SELF)?;
    i32::try_from(user.saturating_add(system)).map_err(|_| EOVERFLOW)
}

fn usage_micros(who: i32) -> Result<[u64; 2], u32> {
    let reply = crate::transport::invoke(PROCESS_USAGE, who as u32, [0; 4]);
    let [user_lo, user_hi, system_lo, system_hi] = reply.words;
    if reply.status != 0 {
        return Err(errno(user_lo));
    }
    Ok([words_to_micros(user_lo, user_hi), words_to_micros(system_lo, system_hi)])
}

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
    let reply = crate::transport::invoke(
        CLOCK_SLEEP_US, mode, [micros as u32, (micros >> 32) as u32, 0, 0],
    );
    if reply.status == 0 {
        return Ok(());
    }
    let error = errno(reply.words[0]);
    if error == EINTR && flags == 0 {
        if let Some(output) = remaining {
            let left = words_to_micros(reply.words[1], reply.words[2]);
            let fraction = request.tv_nsec % 1000;
            *output = if left != 0 && fraction != 0 {
                let whole = from_micros(left - 1);
                Timespec::new(whole.tv_sec, whole.tv_nsec + fraction)
            } else {
                from_micros(left)
            };
        }
    }
    crate::pthread::cancellation::checkpoint(Err(error))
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

pub(crate) fn to_micros(time: Timespec, round_up: bool) -> Result<u64, u32> {
    if time.tv_sec < 0 || !(0..1_000_000_000).contains(&time.tv_nsec) {
        return Err(EINVAL);
    }
    let nanos = time.tv_nsec as u32;
    let subsecond = if round_up { nanos.div_ceil(1000) } else { nanos / 1000 };
    (time.tv_sec as u64).checked_mul(1_000_000)
        .and_then(|seconds| seconds.checked_add(u64::from(subsecond)))
        .ok_or(EOVERFLOW)
}

/// Convert an absolute synchronization deadline to the kernel clock range.
pub(crate) fn absolute_micros(deadline: Timespec) -> Result<u64, u32> {
    match to_micros(Timespec::new(deadline.tv_sec.max(0), deadline.tv_nsec), true) {
        Ok(_) if deadline.tv_sec < 0 => Ok(0),
        Err(EOVERFLOW) => Ok(u64::MAX),
        result => result,
    }
}

fn errno(value: u32) -> u32 {
    if value == 0 { EIO } else { value }
}

fn words_to_micros(lo: u32, hi: u32) -> u64 {
    u64::from(lo) | (u64::from(hi) << 32)
}

pub(crate) fn from_micros(value: u64) -> Timespec {
    Timespec::new((value / 1_000_000) as i64, ((value % 1_000_000) * 1000) as i32)
}
