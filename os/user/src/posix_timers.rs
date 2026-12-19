//! POSIX timers and CPU clocks use the same register ABI on both architectures.
use super::sleep_call::{errno, from_micros, to_micros, words_to_micros};
use crate::{EINVAL, EIO, ESRCH};
use dcpu32_os_abi::{
    CPU_CLOCK_THREAD, PROCESS_CPU_CLOCK,
    SIGEV_DEFAULT, SIGEV_NONE, SIGEV_SIGNAL, TIMER_CREATE, TIMER_DELETE, TIMER_GETOVERRUN,
    TIMER_GETTIME, TIMER_SET_ABSOLUTE, TIMER_SET_RELATIVE,
};
pub use dcpu32_os_abi::{CLOCK_PROCESS_CPUTIME_ID, CLOCK_THREAD_CPUTIME_ID};
pub use super::sleep_call::Itimerspec;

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

pub(super) fn cpu_clock_target(clock: i32) -> Option<(u32, u32)> {
    match clock {
        CLOCK_PROCESS_CPUTIME_ID => Some((0, 0)),
        clock if clock < 0 => Some((clock.unsigned_abs(), 0)),
        CLOCK_THREAD_CPUTIME_ID.. => Some(((clock - CLOCK_THREAD_CPUTIME_ID) as u32, CPU_CLOCK_THREAD)),
        _ => None,
    }
}

pub(super) fn cpu_clock_micros(id: u32, kind: u32) -> Result<(u64, u32), u32> {
    let reply = crate::transport::invoke(PROCESS_CPU_CLOCK, id, [kind, 0, 0, 0]);
    let [lo, hi, pid, _] = reply.words;
    if reply.status == 0 { Ok((words_to_micros(lo, hi), pid)) } else { Err(errno(lo)) }
}

pub(super) fn clock_error(error: u32) -> u32 {
    if error == ESRCH { EINVAL } else { error }
}
