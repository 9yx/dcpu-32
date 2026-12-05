//! Linux-compatible process handles and waits on the native scheduler.
#[cfg(target_arch = "dcpu32")]
use crate::{
    protocol::{PIDFD_OPEN, PIDFD_TARGET},
    transport::{call_words, invoke},
    EIO,
};

#[cfg(target_arch = "dcpu32")]
fn state(pid: u32) -> Option<u32> {
    let reply = invoke(dcpu32_os_abi::process::PIDFD_STATE, pid, [0; 4]);
    (reply.status == 0).then_some(reply.words[0])
}

#[cfg(target_arch = "dcpu32")]
pub(crate) fn resolve_pidfd(caller: u32, pid: u32) -> Result<u32, u32> {
    use dcpu32_os_abi::process::{PIDFD_RESOLVE_CALLER, PIDFD_STATE};
    let reply = invoke(PIDFD_STATE, caller, [PIDFD_RESOLVE_CALLER, pid, 0, 0]);
    if reply.status == 0 { Ok(reply.words[1]) } else { Err(reply.words[0]) }
}
#[cfg(target_arch = "dcpu32")]
pub(crate) fn pidfd_events(pid: u32) -> i16 {
    match state(pid) {
        Some(0) => 0,
        Some(_) => crate::poll::READ_EVENTS,
        None => crate::poll::READ_EVENTS | crate::poll::POLLHUP,
    }
}

#[cfg(not(target_arch = "dcpu32"))]
pub(crate) fn resolve_pidfd(_: u32, _: u32) -> Result<u32, u32> {
    Err(crate::ESRCH)
}
#[cfg(not(target_arch = "dcpu32"))]
pub(crate) fn pidfd_events(_: u32) -> i16 {
    0
}

#[cfg(target_arch = "dcpu32")]
pub fn pidfd_open(pid: i32, flags: u32) -> Result<i32, u32> {
    call_words([PIDFD_OPEN, pid as u32, flags, 0]).map(|words| words[1] as i32)
}

#[cfg(target_arch = "dcpu32")]
pub fn pidfd_send_signal(
    fd: i32,
    signal: i32,
    info: Option<&crate::signal::SigInfo>,
    flags: u32,
) -> Result<(), u32> {
    pidfd_signal_raw(
        fd,
        signal,
        info.map_or(core::ptr::null(), core::ptr::from_ref),
        flags,
    )
}

#[cfg(target_arch = "dcpu32")]
pub(crate) fn pidfd_signal_raw(
    fd: i32,
    signal: i32,
    info: *const crate::signal::SigInfo,
    flags: u32,
) -> Result<(), u32> {
    if flags != 0 {
        return Err(crate::EINVAL);
    }
    let pid = call_words([PIDFD_TARGET, fd as u32, 0, 0])?[1];
    let reply = invoke(
        dcpu32_os_abi::process::PIDFD_SIGNAL,
        pid,
        [signal as u32, info as u32, 0, 0],
    );
    if reply.status == 0 {
        Ok(())
    } else {
        Err(reply.words[0])
    }
}

/// WAIT compares and blocks in one kernel trap. Timeout is relative CLOCK_MONOTONIC.
#[cfg(target_arch = "dcpu32")]
pub fn futex(
    address: *const u32,
    operation: u32,
    value: u32,
    timeout: *const crate::stat::Timespec,
) -> Result<i32, u32> {
    futex_with_layout(address, operation, value, timeout as u32, dcpu32_os_abi::sync::FUTEX_NATIVE_TIME)
}

#[cfg(target_arch = "dcpu32")]
pub(crate) fn futex_with_layout(address: *const u32, operation: u32, value: u32, timeout: u32, layout: u32) -> Result<i32, u32> {
    let reply = invoke(
        dcpu32_os_abi::sync::FUTEX,
        address as u32,
        [operation, value, timeout, layout],
    );
    match (reply.status, reply.words[0]) {
        (0, count) => Ok(count as i32),
        (_, 0) => Err(EIO),
        (_, error) => Err(error),
    }
}

pub const CLONE_VM: u32 = dcpu32_os_abi::process::FORK_SHARE_VM;
pub const CLONE_SIGHAND: u32 = dcpu32_os_abi::process::FORK_SHARE_SIGHAND;
pub const CLONE_FS:u32=0x200;
pub const CLONE_FILES: u32 = 0x400;
pub const CLONE_NEWNS: u32 = 0x00020000;
pub const CLONE_NEWUSER: u32 = dcpu32_os_abi::process::FORK_NEW_USER_NAMESPACE;
pub const CLONE_NEWPID: u32 = dcpu32_os_abi::process::FORK_NEW_PID_NAMESPACE;
pub const CLONE_NEWNET: u32 = 0x40000000;
pub const CLONE_NEWUTS: u32 = 0x04000000;
#[cfg(target_arch = "dcpu32")]
pub fn unshare(flags: u32) -> Result<(), u32> {
    call_words([crate::protocol::UTS_UNSHARE, flags, 0, 0]).map(|_| ())
}
#[cfg(target_arch = "dcpu32")]
pub fn setns(fd: i32, flags: u32) -> Result<(), u32> {
    call_words([crate::protocol::UTS_SETNS, fd as u32, flags, 0]).map(|_| ())
}
#[cfg(target_arch = "dcpu32")]
pub fn sethostname(name: &[u8]) -> Result<(), u32> {
    crate::transport::call_read_buffer(crate::protocol::UTS_SETHOSTNAME, 0, name).map(|_| ())
}
