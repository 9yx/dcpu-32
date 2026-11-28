//! POSIX elapsed-time interfaces for the board's microsecond clock.
pub use crate::stat::Timespec;
use crate::{EINTR, EINVAL, EIO, EOVERFLOW};
use dcpu32_os_abi::{CLOCK_MONOTONIC_US, CLOCK_SLEEP_US};

pub const CLOCK_MONOTONIC: i32 = 1;
pub const CLOCK_REALTIME: i32 = 0;
pub const TIMER_ABSTIME: u32 = 1;

fn check_clock(clock: i32) -> Result<(), u32> {
    if clock == CLOCK_MONOTONIC { Ok(()) } else { Err(EINVAL) }
}

pub fn clock_getres(clock: i32) -> Result<Timespec, u32> {
    check_clock(clock)?;
    Ok(Timespec::new(0, 1000))
}

pub fn clock_gettime(clock: i32) -> Result<Timespec, u32> {
    check_clock(clock)?;
    let reply = crate::transport::invoke(CLOCK_MONOTONIC_US, 0, [0; 4]);
    if reply.status == 0 {
        Ok(from_micros(words_to_micros(reply.words[0], reply.words[1])))
    } else {
        Err(errno(reply.words[0]))
    }
}

pub fn nanosleep(request: Timespec, remaining: Option<&mut Timespec>) -> Result<(), u32> {
    clock_nanosleep(CLOCK_MONOTONIC, 0, request, remaining)
}

pub fn clock_nanosleep(
    clock: i32, flags: u32, request: Timespec, remaining: Option<&mut Timespec>,
) -> Result<(), u32> {
    check_clock(clock)?;
    if flags & !TIMER_ABSTIME != 0 || request.tv_sec < 0 || !(0..1_000_000_000).contains(&request.tv_nsec) {
        return Err(EINVAL);
    }
    let nanos = request.tv_nsec as u32;
    let micros = (request.tv_sec as u64).checked_mul(1_000_000)
        .and_then(|s| s.checked_add(u64::from(nanos.div_ceil(1000))))
        .ok_or(EOVERFLOW)?;
    let reply = crate::transport::invoke(CLOCK_SLEEP_US, flags, [micros as u32, (micros >> 32) as u32, 0, 0]);
    if reply.status == 0 {
        return Ok(());
    }
    let error = errno(reply.words[0]);
    if error == EINTR && flags == 0 {
        if let Some(output) = remaining {
            let left = words_to_micros(reply.words[1], reply.words[2]);
            let fraction = nanos % 1000;
            *output = if left != 0 && fraction != 0 {
                let whole = from_micros(left - 1);
                Timespec::new(whole.tv_sec, whole.tv_nsec + fraction as i32)
            } else {
                from_micros(left)
            };
        }
    }
    Err(error)
}

fn errno(value: u32) -> u32 {
    if value == 0 { EIO } else { value }
}

fn words_to_micros(lo: u32, hi: u32) -> u64 {
    u64::from(lo) | (u64::from(hi) << 32)
}

fn from_micros(value: u64) -> Timespec {
    Timespec::new((value / 1_000_000) as i64, ((value % 1_000_000) * 1000) as i32)
}
