//! Shared process accounting from the scheduler.
use crate::select::Timeval;
pub use dcpu32_os_abi::{RUSAGE_CHILDREN, RUSAGE_SELF};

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
    Ok(ResourceUsage {
        ru_utime: user,
        ru_stime: system,
    })
}

/// Processor time of the current process, in microseconds.
pub fn clock() -> Result<i32, u32> {
    let [user, system] = usage_micros(RUSAGE_SELF)?;
    i32::try_from(user.saturating_add(system)).map_err(|_| crate::EOVERFLOW)
}

fn usage_micros(who: i32) -> Result<[u64; 2], u32> {
    let reply = crate::transport::invoke(dcpu32_os_abi::PROCESS_USAGE, who as u32, [0; 4]);
    let [user_lo, user_hi, system_lo, system_hi] = reply.words;
    if reply.status != 0 {
        return Err(if user_lo == 0 { crate::EIO } else { user_lo });
    }
    Ok([
        u64::from(user_lo) | (u64::from(user_hi) << 32),
        u64::from(system_lo) | (u64::from(system_hi) << 32),
    ])
}
