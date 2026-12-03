//! Process scheduling and snapshots.
pub use dcpu32_os_abi::{process::ProcessStatus, MAX_TASKS};
pub use dcpu32_os_abi::process::{ProcessDetail, WaitChannel, ARGUMENT_BYTES, FLAG_ADOPTED, FLAG_EXECUTED, FLAG_STOPPED};
#[cfg(target_arch = "dcpu32")]
use dcpu32_os_abi::process::{
    LONG_RECORD_BYTES, MEMORY_RECORD_BYTES, RECORD_BYTES, SNAPSHOT, SNAPSHOT_LONG, SNAPSHOT_WITH_GROUPS, SNAPSHOT_WITH_MEMORY,
    SNAPSHOT_WITH_START_TIME, START_TIME_RECORD_BYTES,
};

/// Read the available prefix of the original argv with NUL separators.
/// The final argument may be incomplete. The returned length can be zero.
#[cfg(target_arch = "dcpu32")]
pub fn arguments(pid: u32, output: &mut [u8]) -> Result<usize, u32> {
    use dcpu32_os_abi::process::READ_ARGUMENTS;

    let capacity = output.len().min(ARGUMENT_BYTES);
    let reply = crate::transport::invoke(
        READ_ARGUMENTS, pid, [output.as_mut_ptr() as u32, capacity as u32, 0, 0],
    );
    let length = reply.words[0] as usize;
    if reply.status != 0 {
        return Err(if length == 0 { crate::EIO } else { reply.words[0] });
    }
    if length > capacity {
        return Err(crate::EIO);
    }
    Ok(length)
}

#[cfg(target_arch = "dcpu32")]
pub fn snapshot(output: &mut [ProcessStatus]) -> Result<usize, u32> {
    snapshot_inner(output, SNAPSHOT_WITH_GROUPS, RECORD_BYTES)
}

/// Give the next runnable task a turn without arming a timer.
#[cfg(target_arch = "dcpu32")]
pub fn sched_yield() -> Result<(), u32> {
    let reply = crate::transport::invoke(dcpu32_os_abi::process::SCHED_YIELD, 0, [0; 4]);
    match (reply.status, reply.words[0]) {
        (0, _) => Ok(()),
        (_, 0) => crate::time::nanosleep(crate::stat::Timespec::default(), None),
        (_, error) => Err(error),
    }
}

/// Include the mapped virtual address space size in each returned record.
#[cfg(target_arch = "dcpu32")]
pub fn snapshot_with_memory(output: &mut [ProcessStatus]) -> Result<usize, u32> {
    snapshot_inner(output, SNAPSHOT_WITH_MEMORY, MEMORY_RECORD_BYTES)
}

/// Include the calendar timestamp recorded when the process was created.
#[cfg(target_arch = "dcpu32")]
pub fn snapshot_with_start_time(output: &mut [ProcessStatus]) -> Result<usize, u32> {
    snapshot_inner(output, SNAPSHOT_WITH_START_TIME, START_TIME_RECORD_BYTES)
}

/// Include memory accounting, start times and scheduler wait categories.
#[cfg(target_arch = "dcpu32")]
pub fn snapshot_long(output: &mut [ProcessStatus]) -> Result<usize, u32> {
    snapshot_inner(output, SNAPSHOT_LONG, LONG_RECORD_BYTES)
}

#[cfg(target_arch = "dcpu32")]
fn snapshot_inner(output: &mut [ProcessStatus], version: u32, stride: usize) -> Result<usize, u32> {
    let mut bytes = [0; MAX_TASKS * LONG_RECORD_BYTES];
    let capacity = output.len().min(MAX_TASKS);
    let reply = crate::transport::invoke(
        SNAPSHOT, bytes.as_mut_ptr() as u32, [capacity as u32, version, 0, 0],
    );
    let count = reply.words[0] as usize;
    if reply.status != 0 {
        return Err(if count == 0 { crate::EIO } else { reply.words[0] });
    }
    if count > capacity || reply.words[1] != stride as u32 {
        return Err(crate::EIO);
    }
    for (row, encoded) in output[..count].iter_mut().zip(bytes.chunks_exact(stride)) {
        *row = match version {
            SNAPSHOT_WITH_MEMORY => ProcessStatus::decode_memory(encoded.try_into().unwrap()),
            SNAPSHOT_WITH_START_TIME => ProcessStatus::decode_start_time(encoded.try_into().unwrap()),
            SNAPSHOT_LONG => ProcessStatus::decode_long(encoded.try_into().unwrap()),
            _ => ProcessStatus::decode(encoded.try_into().unwrap()),
        };
    }
    Ok(count)
}
