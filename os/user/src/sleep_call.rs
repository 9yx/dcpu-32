use crate::{stat::Timespec, EINTR, EINVAL, EOVERFLOW};
use dcpu32_os_abi::{CLOCK_REALTIME_US, CLOCK_SLEEP_US};

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Itimerspec {
    pub it_interval: Timespec,
    pub it_value: Timespec,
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

pub(super) fn errno(value: u32) -> u32 {
    if value == 0 { crate::EIO } else { value }
}

pub(super) fn sleep_call(mode: u32, micros: u64, request: Timespec, remaining: Option<&mut Timespec>) -> Result<(), u32> {
    let reply = crate::transport::invoke(
        CLOCK_SLEEP_US, mode, [micros as u32, (micros >> 32) as u32, 0, 0],
    );
    if reply.status == 0 {
        return Ok(());
    }
    let error = errno(reply.words[0]);
    if error == EINTR && mode == 0 {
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
    Err(error)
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

pub(super) fn words_to_micros(lo: u32, hi: u32) -> u64 {
    u64::from(lo) | (u64::from(hi) << 32)
}

pub(crate) fn from_micros(value: u64) -> Timespec {
    Timespec::new((value / 1_000_000) as i64, ((value % 1_000_000) * 1000) as i32)
}
