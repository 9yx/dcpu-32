//! POSIX resource limits for the calling process.

pub const RLIMIT_NOFILE: i32 = 7;
pub const RLIM_INFINITY: u32 = u32::MAX;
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
    let [_, rlim_cur, rlim_max, _] =
        crate::transport::call_words([crate::protocol::GETRLIMIT, resource as u32, 0, 0])?;
    Ok(Rlimit { rlim_cur, rlim_max })
}

#[cfg(target_arch = "dcpu32")]
pub fn setrlimit(resource: i32, limit: Rlimit) -> Result<(), u32> {
    crate::transport::call_words([
        crate::protocol::SETRLIMIT, resource as u32, limit.rlim_cur, limit.rlim_max,
    ]).map(|_| ())
}
