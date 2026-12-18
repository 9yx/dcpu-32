//! Typed POSIX broker requests. Only inline bytes cross the IPC boundary.
use crate::{
    ebpf_objects::{TRACEPOINT, TRACE_ATTACH_SELF},
    protocol::LINUX_BPF,
    transport::transfer,
    EIO, ENOENT,
};

fn request(command: u32, fd: u32, data: &[u8], output: &mut [u8]) -> Result<usize, u32> {
    let mut frame = crate::allocator::Buffer::new();
    frame.extend(&[command, fd, 0].map(u32::to_le_bytes).as_flattened())?;
    frame.extend(data)?;
    let size = transfer(LINUX_BPF, frame.len() as u32, &frame, output)?;
    if !output.is_empty() && size != output.len() {
        return Err(EIO);
    }
    Ok(size)
}

pub fn create_map() -> Result<i32, u32> {
    let data = [1u32, 4, 8, 65536].map(u32::to_le_bytes);
    request(0, 0, data.as_flattened(), &mut []).map(|fd| fd as i32)
}

pub const REQUESTS: u32 = TRACEPOINT;

pub fn load(kind: u32, code: &[u8]) -> Result<i32, u32> {
    request(5, kind, code, &mut []).map(|fd| fd as i32)
}

pub fn attach(program: i32) -> Result<(), u32> {
    request(TRACE_ATTACH_SELF, program as u32, &[], &mut []).map(|_| ())
}

pub fn next(map: i32, previous: Option<u32>) -> Result<Option<(u64, u32)>, u32> {
    let mut key = [0; 4];
    let prev = previous.map(u32::to_le_bytes);
    match request(
        4,
        map as u32,
        prev.as_ref().map_or(&[], |k| k.as_slice()),
        &mut key,
    ) {
        Err(ENOENT) => return Ok(None),
        result => {
            result?;
        }
    }
    let mut value = [0; 8];
    request(1, map as u32, &key, &mut value)?;
    Ok(Some((u64::from_le_bytes(value), u32::from_le_bytes(key))))
}
