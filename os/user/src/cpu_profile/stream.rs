use super::Sample;
use crate::sysmem::{Access, Collection, Constraints};
use crate::{ebpf_objects::CPU_READ_RING, protocol::LINUX_BPF, transport, EIO};
use core::sync::atomic::{fence, Ordering};
use dcpu32_os_abi::profile::RING;

/// One reader owns the cursor. A refill replaces only consumed records and also
/// acknowledges that the caller has finished resolving their module IDs.
pub struct SampleStream {
    ring: Collection,
    fd: i32,
    sequence: u32,
    remaining: u32,
    lost: u32,
}

impl SampleStream {
    pub fn new() -> Result<Self, u32> {
        let bytes = RING.bytes() as u32;
        let ring = Collection::create_with_access(Constraints::bytes(bytes, bytes), 0, Access::Read)?;
        let fd = ring.open_buffer(Access::ReadWrite)?;
        Ok(Self { ring, fd, sequence: 0, remaining: 0, lost: 0 })
    }

    pub fn has_pending(&self) -> bool { self.remaining != 0 }

    pub fn next(&mut self, program: i32, target: u32) -> Result<(Option<Sample>, u32), u32> {
        if self.remaining == 0 {
            let request = [CPU_READ_RING, program as u32, 0, target, self.fd as u32, self.sequence];
            let mut buffer = request.map(u32::to_le_bytes);
            let size = transport::call_exchange_buffer(LINUX_BPF, buffer.as_flattened_mut(), 24)?;
            if size != 8 { return Err(EIO); }
            self.remaining = u32::from_le_bytes(buffer[0]);
            self.lost = u32::from_le_bytes(buffer[1]);
            if self.remaining > RING.slots() { return Err(EIO); }
            if self.remaining == 0 { return Ok((None, self.lost)); }
            fence(Ordering::Acquire);
        }
        let mut sample = Sample::EMPTY;
        self.ring.read_range(0, RING.offset(self.sequence), sample.as_bytes_mut())?;
        self.sequence = self.sequence.wrapping_add(1);
        self.remaining -= 1;
        Ok((Some(sample), self.lost))
    }
}

impl Drop for SampleStream {
    fn drop(&mut self) { let _ = crate::close(self.fd); }
}
