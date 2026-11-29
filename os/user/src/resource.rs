//! POSIX resource limits for the calling process.

pub const RLIMIT_NOFILE: i32 = 7;
pub use dcpu32_os_abi::{RLIMIT_CPU, RLIM_INFINITY};
pub const RLIM_SAVED_MAX: u32 = RLIM_INFINITY;
pub const RLIM_SAVED_CUR: u32 = RLIM_INFINITY;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rlimit {
    pub rlim_cur: u32,
    pub rlim_max: u32,
}

#[cfg(target_arch = "dcpu32")]
pub fn getrlimit(resource: i32) -> Result<Rlimit, u32> {
    if resource == RLIMIT_CPU {
        return cpu_limit(dcpu32_os_abi::CPU_LIMIT_GET, 0, 0);
    }
    let [_, rlim_cur, rlim_max, _] =
        crate::transport::call_words([crate::protocol::GETRLIMIT, resource as u32, 0, 0])?;
    Ok(Rlimit { rlim_cur, rlim_max })
}

#[cfg(target_arch = "dcpu32")]
pub fn setrlimit(resource: i32, limit: Rlimit) -> Result<(), u32> {
    if resource == RLIMIT_CPU {
        return cpu_limit(dcpu32_os_abi::CPU_LIMIT_SET, limit.rlim_cur, limit.rlim_max).map(|_| ());
    }
    crate::transport::call_words([
        crate::protocol::SETRLIMIT, resource as u32, limit.rlim_cur, limit.rlim_max,
    ]).map(|_| ())
}

#[cfg(target_arch = "dcpu32")]
fn cpu_limit(op: u32, soft: u32, hard: u32) -> Result<Rlimit, u32> {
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
