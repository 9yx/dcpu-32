//! 9P policies and shared-page storage for video collections.
use dcpu32_os_abi::task_slot;
use crate::{
    EACCES, EBADF, EBUSY, EINVAL, ENOENT, ENOSPC, SharedExtent, SharedRam,
    sysmem::{self, Constraints, Layout},
};

const SLOTS: usize = 8;
const BUDGET: u32 = 16 * 1024 * 1024;

struct Buffer {
    layout: Layout,
    ram: SharedRam,
}

struct Lease {
    id: u32,
    owner: u32,
    usage: u32,
    opens: u32,
    buffer: Option<Buffer>,
}

pub(super) struct VideoBuffers {
    slots: [Option<Lease>; SLOTS],
    next_id: u32,
    allocate: fn(usize) -> Result<SharedRam, u32>,
}

impl VideoBuffers {
    pub(super) const fn new(allocate: fn(usize) -> Result<SharedRam, u32>) -> Self {
        Self { slots: [const { None }; SLOTS], next_id: 1, allocate }
    }

    fn lease(&self, id: u32) -> Result<&Lease, u32> {
        self.slots.iter().flatten().find(|lease| lease.id == id).ok_or(ENOENT)
    }

    fn lease_mut(&mut self, id: u32) -> Result<&mut Lease, u32> {
        self.slots.iter_mut().flatten().find(|lease| lease.id == id).ok_or(ENOENT)
    }

    pub(super) fn open_control(&mut self, owner: u32, usage: u32) -> Result<u32, u32> {
        task_slot(owner).ok_or(EACCES)?;
        self.reclaim();
        let slot = self.slots.iter_mut().find(|slot| slot.is_none()).ok_or(ENOSPC)?;
        let id = self.next_id;
        self.next_id = id.checked_add(1).ok_or(ENOSPC)?;
        *slot = Some(Lease { id, owner, usage, opens: 0, buffer: None });
        Ok(id)
    }

    pub(super) fn create(&mut self, id: u32, request: &[u8], display: Constraints, gpu_allocate: Option<fn(usize) -> Result<SharedRam, u32>>) -> Result<(), u32> {
        let [usage, w0, w1, h0, h1, c0, c1, formats, row_alignment] = sysmem::words(request)?;
        let lease = self.lease(id)?;
        if lease.buffer.is_some() {
            return Err(EBUSY);
        }
        let fixed = lease.usage;
        if usage != fixed {
            return Err(EACCES);
        }
        let cpu = Constraints { width: (1, 4096), height: (1, 4096), count: (1, 8),
            formats: sysmem::MONO1 | sysmem::XRGB8888 | sysmem::NV12, row_alignment: 1 };
        let request = Constraints { width: (w0, w1), height: (h0, h1), count: (c0, c1),
            formats, row_alignment };
        let gpu = usage == sysmem::GPU_SCANOUT;
        let layout = request.negotiate_limit(if usage != 0 { display } else { cpu },
            if gpu { sysmem::GPU_MAX_BYTES } else { sysmem::MAX_COLLECTION_BYTES })?;
        let used = self.slots.iter().flatten().filter(|lease| (lease.usage == sysmem::GPU_SCANOUT) == gpu).filter_map(|lease| lease.buffer.as_ref())
            .map(|buffer| buffer.layout.bytes).sum::<u32>();
        if layout.bytes > BUDGET - used {
            return Err(ENOSPC);
        }
        let allocate = if gpu { gpu_allocate.ok_or(ENOENT)? } else { self.allocate };
        let ram = allocate(layout.bytes as usize)?;
        self.lease_mut(id)?.buffer = Some(Buffer { layout, ram });
        Ok(())
    }

    pub(super) fn info(&self, id: u32, offset: u64, output: &mut [u8]) -> Result<usize, u32> {
        let layout = self.buffer(id)?.layout;
        let mut bytes = [0; sysmem::INFO_BYTES];
        sysmem::encode(&mut bytes, &[id, layout.format, layout.width, layout.height,
            layout.count, layout.stride, layout.frame_bytes, layout.buffer_pitch, layout.bytes]);
        let at = offset.checked_sub(sysmem::CREATE_BYTES as u64).ok_or(EINVAL)?
            .min(bytes.len() as u64) as usize;
        let count = output.len().min(bytes.len() - at);
        output[..count].copy_from_slice(&bytes[at..at + count]);
        Ok(count)
    }

    fn buffer(&self, id: u32) -> Result<&Buffer, u32> {
        self.lease(id)?.buffer.as_ref().ok_or(ENOENT)
    }

    pub(super) fn size(&self, id: u32) -> Result<u32, u32> {
        Ok(self.buffer(id)?.layout.bytes)
    }

    pub(super) fn open(&mut self, id: u32, owner: u32) -> Result<(), u32> {
        let lease = self.lease_mut(id)?;
        if lease.owner == 0 || lease.owner != owner {
            return Err(EACCES);
        }
        if lease.buffer.is_none() {
            return Err(ENOENT);
        }
        lease.opens = lease.opens.checked_add(1).ok_or(ENOSPC)?;
        Ok(())
    }

    pub(super) fn extent(&self, id: u32) -> Result<SharedExtent, u32> {
        let buffer = self.buffer(id)?;
        Ok(buffer.ram.extent(0, buffer.layout.bytes as usize))
    }

    pub(super) fn read(&self, id: u32, offset: u64, output: &mut [u8]) -> Result<usize, u32> {
        let buffer = self.buffer(id)?;
        let size = buffer.layout.bytes as usize;
        let at = offset.min(size as u64) as usize;
        let count = output.len().min(size - at);
        buffer.ram.read(at, &mut output[..count]);
        Ok(count)
    }

    pub(super) fn write(&self, id: u32, offset: u64, input: &[u8]) -> Result<usize, u32> {
        let buffer = self.buffer(id)?;
        let size = buffer.layout.bytes as usize;
        let at = offset.min(size as u64) as usize;
        let count = input.len().min(size - at);
        if count == 0 && !input.is_empty() {
            return Err(ENOSPC);
        }
        buffer.ram.write(at, &input[..count]);
        Ok(count)
    }

    pub(super) fn frame(&self, id: u32, index: u32) -> Result<(&SharedRam, Layout, usize), u32> {
        if self.lease(id)?.usage == 0 {
            return Err(EACCES);
        }
        let buffer = self.buffer(id)?;
        if index >= buffer.layout.count {
            return Err(EBADF);
        }
        Ok((&buffer.ram, buffer.layout, (index * buffer.layout.buffer_pitch) as usize))
    }

    pub(super) fn layer(&self, id: u32) -> Result<(u32, &SharedRam, Layout), u32> {
        let lease = self.lease(id)?;
        if lease.usage != 0 || lease.owner == 0 {
            return Err(EACCES);
        }
        let buffer = self.buffer(id)?;
        Ok((lease.owner, &buffer.ram, buffer.layout))
    }

    pub(super) fn close(&mut self, id: u32, control: bool) {
        if let Ok(lease) = self.lease_mut(id) {
            if control {
                lease.owner = 0;
            } else {
                lease.opens = lease.opens.saturating_sub(1);
            }
        }
        self.reclaim();
    }

    fn reclaim(&mut self) {
        for slot in &mut self.slots {
            if let Some(lease) = slot {
                if lease.owner == 0 && lease.opens == 0
                    && lease.buffer.as_mut().is_none_or(|buffer| buffer.ram.release().is_ok()) {
                    *slot = None;
                }
            }
        }
    }
}

#[cfg(all(test, not(target_arch = "dcpu32")))]
mod tests {
    use super::*;

    #[test]
    fn backing_is_private_to_the_owner_and_lives_until_last_buffer_close() {
        let mut service = VideoBuffers::new(SharedRam::allocate);
        let id = service.open_control(7, 0).unwrap();
        let mut request = [0; 36];
        sysmem::encode(&mut request, &[0, 64, 64, 32, 32, 2, 2, sysmem::NV12, 16]);
        let display = Constraints::exact(sysmem::MONO1, 720, 348, 1);
        assert_eq!(service.create(id, &request, display, None), Ok(()));
        assert_eq!(service.size(id), Ok(8192));
        assert_eq!(service.open(id, 8), Err(EACCES));
        assert_eq!(service.frame(id, 0).err(), Some(EACCES));
        assert_eq!(service.open(id, 7), Ok(()));
        service.close(id, true);
        assert_eq!(service.open(id, 7), Err(EACCES));
        let mut bytes = [255; 32];
        assert_eq!(service.read(id, 4096, &mut bytes), Ok(32));
        assert_eq!(bytes, [0; 32]);
        service.close(id, false);
        assert_eq!(service.size(id), Err(ENOENT));
    }
}
