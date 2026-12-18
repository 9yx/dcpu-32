//! POSIX resource limits and process scheduling preferences.

pub const RLIMIT_NOFILE: i32 = 7;
pub const RLIMIT_FSIZE: i32 = 1;
pub use dcpu32_os_abi::{NZERO, PRIO_PGRP, PRIO_PROCESS, PRIO_USER, RLIMIT_AS, RLIMIT_CPU, RLIM_INFINITY};
pub const RLIM_SAVED_MAX: u32 = RLIM_INFINITY;
pub const RLIM_SAVED_CUR: u32 = RLIM_INFINITY;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rlimit {
    pub rlim_cur: u32,
    pub rlim_max: u32,
}

impl Rlimit {
    pub(crate) const UNLIMITED: Self = Self { rlim_cur: RLIM_INFINITY, rlim_max: RLIM_INFINITY };

    pub(crate) fn validate_change(self, requested: Self, privileged: bool) -> Result<(), u32> {
        if requested.rlim_cur > requested.rlim_max {
            Err(crate::EINVAL)
        } else if requested.rlim_max > self.rlim_max && !privileged {
            Err(crate::EPERM)
        } else {
            Ok(())
        }
    }
}

/// The caller's file-size ceiling and whether this request reached it.
pub(crate) struct FileSizeLimit {
    soft: u32,
    pub(crate) exceeded: bool,
}

pub(crate) fn allocation_range(offset: u64, length: u64) -> Result<core::ops::Range<u64>, u32> {
    let max = i64::MAX as u64;
    if offset > max || length == 0 || length > max {
        return Err(crate::EINVAL);
    }
    let end = offset.checked_add(length).filter(|&end| end <= max).ok_or(crate::EFBIG)?;
    Ok(offset..end)
}

impl FileSizeLimit {
    pub(crate) fn new(soft: u32) -> Self {
        Self { soft, exceeded: false }
    }

    pub(crate) fn active(&self) -> bool {
        self.soft != RLIM_INFINITY
    }

    pub(crate) fn check_length(&mut self, length: u64) -> Result<(), u32> {
        if self.active() && length > u64::from(self.soft) {
            self.exceeded = true;
            return Err(crate::EFBIG);
        }
        Ok(())
    }

    pub(crate) fn clip<'a>(&mut self, start: u64, input: &'a [u8]) -> Result<&'a [u8], u32> {
        if !self.active() || input.is_empty() {
            return Ok(input);
        }
        let room = u64::from(self.soft).saturating_sub(start);
        if room == 0 {
            self.exceeded = true;
            return Err(crate::EFBIG);
        }
        Ok(&input[..(input.len() as u64).min(room) as usize])
    }
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn getrlimit(resource: i32) -> Result<Rlimit, u32> {
    match resource {
        RLIMIT_CPU => return kernel_limit(dcpu32_os_abi::CPU_LIMIT_GET, 0, 0),
        RLIMIT_AS => return kernel_limit(dcpu32_os_abi::AS_LIMIT_GET, 0, 0),
        _ => (),
    }
    let [_, rlim_cur, rlim_max, _] =
        crate::transport::call_words([crate::protocol::GETRLIMIT, resource as u32, 0, 0])?;
    Ok(Rlimit { rlim_cur, rlim_max })
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn setrlimit(resource: i32, limit: Rlimit) -> Result<(), u32> {
    let op = match resource {
        RLIMIT_CPU => dcpu32_os_abi::CPU_LIMIT_SET,
        RLIMIT_AS => dcpu32_os_abi::AS_LIMIT_SET,
        _ => return crate::transport::call_words([
            crate::protocol::SETRLIMIT, resource as u32, limit.rlim_cur, limit.rlim_max,
        ]).map(|_| ()),
    };
    kernel_limit(op, limit.rlim_cur, limit.rlim_max).map(|_| ())
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
fn kernel_limit(op: u32, soft: u32, hard: u32) -> Result<Rlimit, u32> {
    let reply = crate::transport::invoke(op, 0, [soft, hard, 0, 0]);
    let [rlim_cur, rlim_max, _, _] = reply.words;
    if reply.status == 0 {
        Ok(Rlimit { rlim_cur, rlim_max })
    } else if rlim_cur != 0 {
        Err(rlim_cur)
    } else {
        Err(crate::EIO)
    }
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn getpriority(which: i32, who: u32) -> Result<i32, u32> {
    priority(dcpu32_os_abi::PRIO_GET, which, who, 0)
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn setpriority(which: i32, who: u32, nice: i32) -> Result<(), u32> {
    priority(dcpu32_os_abi::PRIO_SET, which, who, nice).map(|_| ())
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn nice(increment: i32) -> Result<i32, u32> {
    priority(dcpu32_os_abi::NICE_ADJUST, 0, increment as u32, 0)
}

/// Apply an increment to each process matching an explicit ID.
/// With PRIO_USER, match the saved set-user-ID.
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn adjust_priority(which: i32, who: u32, increment: i32) -> Result<(), u32> {
    priority(dcpu32_os_abi::PRIO_ADJUST, which, who, increment).map(|_| ())
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
fn priority(op: u32, which: i32, who: u32, nice: i32) -> Result<i32, u32> {
    let reply = crate::transport::invoke(op, which as u32, [who, nice as u32, 0, 0]);
    match (reply.status, reply.words[0]) {
        (0, value) => Ok(value as i32),
        (_, 0) => Err(crate::EIO),
        (_, errno) => Err(errno),
    }
}
