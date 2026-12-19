//! The POSIX service samples the RTC. Only the architectural counter is read here.
pub use crate::stat::Timespec;
use crate::{EINVAL, EPERM};
pub const CLOCK_REALTIME: i32 = 0;
pub const CLOCK_MONOTONIC: i32 = 1;
fn counter() -> (u64, u64) {
    let (ticks, hz);
    unsafe {
        core::arch::asm!("isb","mrs {}, cntvct_el0","mrs {}, cntfrq_el0",out(reg) ticks,out(reg) hz,options(nostack))
    }
    (ticks, hz)
}
pub fn clock_gettime(id: i32) -> Result<Timespec, u32> {
    match id {
        CLOCK_REALTIME => {
            let [_, low, high, nanos] =
                crate::posix_ipc::call_words([crate::protocol::REALTIME, 0, 0, 0])?;
            if low == 0 && high == 0 && nanos == 0 {
                return Err(crate::ENOSYS);
            }
            Ok(Timespec::new(
                ((high as i64) << 32) | low as i64,
                nanos as i32,
            ))
        }
        CLOCK_MONOTONIC => {
            let (ticks, hz) = counter();
            Ok(Timespec::new(
                (ticks / hz) as i64,
                ((ticks % hz) * 1_000_000_000 / hz) as i32,
            ))
        }
        _ => {
            let (target, kind) = cpu_clock_target(id).ok_or(EINVAL)?;
            cpu_clock_micros(target, kind)
                .map(|(micros, _)| sleep_call::from_micros(micros))
                .map_err(clock_error)
        }
    }
}
// The tablet only exposes read access to the PM6125 RTC.
pub fn clock_settime(id: i32, _: Timespec) -> Result<(), u32> {
    Err(if id == CLOCK_REALTIME { EPERM } else { EINVAL })
}
pub fn last_realtime_change(
) -> Result<Option<(crate::select::Timeval, crate::select::Timeval)>, u32> {
    Ok(None)
}
#[path = "../src/sleep_call.rs"]
mod sleep_call;
#[path = "../src/posix_timers.rs"]
mod posix_timers;
pub use posix_timers::*;
pub(crate) use sleep_call::{realtime_sample, to_micros};

pub fn monotonic_micros() -> Result<u64, u32> {
    to_micros(clock_gettime(CLOCK_MONOTONIC)?, false)
}

pub fn nanosleep(request: Timespec, remaining: Option<&mut Timespec>) -> Result<(), u32> {
    sleep_call::sleep_call(0, to_micros(request, true)?, request, remaining)
}

#[path="../src/usage.rs"]
mod usage;
pub use usage::*;

#[path = "../src/process_times.rs"]
mod process_times;
pub use process_times::*;
