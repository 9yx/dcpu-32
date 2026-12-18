//! The POSIX service samples the RTC. Only the architectural counter is read here.
pub use crate::stat::Timespec;
use crate::{EINVAL, EOVERFLOW, EPERM};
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
        _ => Err(EINVAL),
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
pub fn nanosleep(request: Timespec, _: Option<&mut Timespec>) -> Result<(), u32> {
    if request.tv_sec < 0 || !(0..1_000_000_000).contains(&request.tv_nsec) {
        return Err(EINVAL);
    }
    // A longer busy wait would monopolize the synchronous tablet console.
    if request.tv_sec > 1 || (request.tv_sec == 1 && request.tv_nsec > 0) {
        return Err(crate::EOPNOTSUPP);
    }
    let (start, hz) = counter();
    let duration = (request.tv_sec as u64)
        .checked_mul(hz)
        .and_then(|n| n.checked_add((request.tv_nsec as u64 * hz).div_ceil(1_000_000_000)))
        .ok_or(EOVERFLOW)?;
    while counter().0.wrapping_sub(start) < duration {
        core::hint::spin_loop()
    }
    Ok(())
}

#[path="../src/usage.rs"]
mod usage;
pub use usage::*;

#[path = "../src/process_times.rs"]
mod process_times;
pub use process_times::*;
