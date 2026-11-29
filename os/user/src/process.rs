//! Process snapshots obtained without walking live task slots one at a time.
pub use dcpu32_os_abi::{process::ProcessStatus, MAX_TASKS};

#[cfg(target_arch = "dcpu32")]
pub fn snapshot(output: &mut [ProcessStatus]) -> Result<usize, u32> {
    use dcpu32_os_abi::process::{RECORD_BYTES, SNAPSHOT, SNAPSHOT_WITH_GROUPS};

    let mut bytes = [0; MAX_TASKS * RECORD_BYTES];
    let capacity = output.len().min(MAX_TASKS);
    let reply = crate::transport::invoke(
        SNAPSHOT, bytes.as_mut_ptr() as u32, [capacity as u32, SNAPSHOT_WITH_GROUPS, 0, 0],
    );
    let count = reply.words[0] as usize;
    if reply.status != 0 {
        return Err(if count == 0 { crate::EIO } else { reply.words[0] });
    }
    if count > capacity || reply.words[1] != RECORD_BYTES as u32 {
        return Err(crate::EIO);
    }
    for (row, encoded) in output[..count].iter_mut().zip(bytes.chunks_exact(RECORD_BYTES)) {
        *row = ProcessStatus::decode(encoded.try_into().unwrap());
    }
    Ok(count)
}
