//! Guest interface for attaching, streaming samples and identifying loaded modules.
pub use crate::protocol::profile_operation;
pub use crate::ebpf_objects::{CPU_SAMPLE, PROFILE_EVENT};
pub use dcpu32_os_abi::profile::Sample;

pub use dcpu32_os_abi::profile::{image_hash, Module, EVENT_IN_PROGRESS, EVENT_POSIX, EVENT_PREEMPT, FOLLOW, PARTIAL, TIMING};

pub fn module(target: u32, key: u32) -> Result<Module, u32> {
    let mut module = Module::EMPTY;
    let reply = crate::transport::invoke(dcpu32_os_abi::profile::MODULE_INFO, target,
        [key, core::ptr::addr_of_mut!(module) as u32, 0, 0]);
    if reply.status == 0 { Ok(module) } else { Err(reply.words[0]) }
}

pub fn arm() -> Result<(), u32> { arm_with_flags(0, 0) }

pub fn arm_with_flags(flags: u32, stack_words: u32) -> Result<(), u32> {
    control(dcpu32_os_abi::profile::ARM, 0, flags | dcpu32_os_abi::profile::STREAM, stack_words)
}

pub fn attach(pid: u32, flags: u32, stack_words: u32) -> Result<(), u32> {
    control(dcpu32_os_abi::profile::ATTACH, pid, flags, stack_words)
}

pub fn stop(pid: u32) -> Result<(), u32> {
    control(dcpu32_os_abi::profile::STOP, pid, 0, 0)
}

fn control(op: u32, pid: u32, flags: u32, stack_words: u32) -> Result<(), u32> {
    let reply = crate::transport::invoke(op, pid, [flags, stack_words, 0, 0]);
    if reply.status == 0 { Ok(()) } else { Err(reply.words[0]) }
}

pub(crate) use crate::cpu_profile_wire::ReadReply;

/// PROFILE_EVENT runs for every observation. CPU_SAMPLE selects only timer records.
/// EAGAIN indicates a live empty queue; None means the stream has ended.
pub fn next(program: i32, child: u32) -> Result<(Option<Sample>, u32), u32> {
    let mut reply = ReadReply::EMPTY;
    let buffer = reply.bytes();
    let request = [crate::ebpf_objects::CPU_READ, program as u32, 0, child];
    buffer[..16].copy_from_slice(request.map(u32::to_le_bytes).as_flattened());
    let size = crate::transport::call_exchange_buffer(crate::protocol::LINUX_BPF, buffer, 16)?;
    if size == 4 { return Ok((None, reply.lost)); }
    reply.unpack(size)?;
    Ok((Some(reply.sample), reply.lost))
}

#[cfg(target_arch = "dcpu32")]
mod stream;
#[cfg(target_arch = "dcpu32")]
pub use stream::SampleStream;

/// Frequent direct guest kernel operations shown in latency reports.
pub fn trap_name(op: u32) -> Option<&'static str> {
    use dcpu32_os_abi::{process, signal, sync, *};
    Some(match op {
        CLOCK_SLEEP_US => "CLOCK_SLEEP_US",
        CLOCK_MONOTONIC_US => "CLOCK_MONOTONIC_US",
        CLOCK_REALTIME_US => "CLOCK_REALTIME_US",
        WAITPID => "WAITPID",
        WAITID => "WAITID",
        process::JOIN_THREAD => "JOIN_THREAD",
        process::SCHED_YIELD => "SCHED_YIELD",
        sync::FUTEX => "FUTEX",
        sync::WAIT_WORD => "WAIT_WORD",
        sync::WAIT_WORD_RELEASE => "WAIT_WORD_RELEASE",
        sync::WAIT_SEMAPHORE => "WAIT_SEMAPHORE",
        sync::WAIT_ROBUST => "WAIT_ROBUST",
        sync::WAIT_INHERIT => "WAIT_INHERIT",
        sync::WAIT_ROBUST_INHERIT => "WAIT_ROBUST_INHERIT",
        signal::SIGWAIT => "SIGWAIT",
        signal::SIGWAIT_INFO => "SIGWAIT_INFO",
        _ => return None,
    })
}
