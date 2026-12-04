//! Modern VirtIO MMIO driver with private split rings and one in-flight chain per queue.
use crate::{SharedRam, EAGAIN, EBUSY, EINVAL, EIO, ENODEV};
use core::ptr;
use core::sync::atomic::{compiler_fence, Ordering};
use dcpu32_os_abi::vm::VIRTIO_WINDOWS;

const MAX_QUEUES: usize = 4;
const RING_BYTES: usize = 128;
const AVAIL: usize = 32;
const USED: usize = 48;

#[derive(Clone, Copy, Default)]
struct Queue {
    sequence: u16,
    response: usize,
    capacity: usize,
    busy: bool,
}

pub struct Driver {
    mmio: u32,
    dma_start: u32,
    ram: SharedRam,
    queues: [Queue; MAX_QUEUES],
    count: usize,
    chunk: usize,
    features: u32,
}

fn read(base: u32, reg: u32) -> u32 {
    unsafe { ((base + reg) as *const u32).read_volatile() }
}

fn write(base: u32, reg: u32, value: u32) {
    unsafe { ((base + reg) as *mut u32).write_volatile(value) }
}

impl Driver {
    pub fn new(
        mmio: u32,
        dma_start: u32,
        dma_bytes: u32,
        id: u32,
        count: usize,
        wanted: u32,
    ) -> Result<Self, u32> {
        if !(1..=MAX_QUEUES).contains(&count)
            || dma_bytes < 4096 + 4 * count as u32
            || !VIRTIO_WINDOWS.iter().any(|&(reg, start, end)| {
                reg == mmio && start == dma_start && dma_bytes <= end - start
            })
        {
            return Err(EINVAL);
        }
        if read(mmio, 0) != 0x7472_6976 || read(mmio, 4) != 2 || read(mmio, 8) != id {
            return Err(ENODEV);
        }
        let ram = SharedRam::allocate_dma(dma_start, dma_bytes as usize)?;
        let mut driver = Self {
            mmio,
            dma_start,
            ram,
            count,
            queues: [Queue::default(); MAX_QUEUES],
            chunk: (dma_bytes as usize - 4096) / count & !3,
            features: 0,
        };
        write(mmio, 0x70, 0);
        if read(mmio, 0x70) != 0 {
            return Err(EIO);
        }
        write(mmio, 0x70, 1);
        write(mmio, 0x70, 3);
        write(mmio, 0x14, 1);
        if read(mmio, 0x10) & 1 == 0 {
            return Err(ENODEV);
        }
        write(mmio, 0x14, 0);
        driver.features = read(mmio, 0x10) & wanted;
        for (page, value) in [(0, driver.features), (1, 1)] {
            write(mmio, 0x24, page);
            write(mmio, 0x20, value);
        }
        write(mmio, 0x70, 11);
        if read(mmio, 0x70) != 11 {
            return Err(EIO);
        }
        for q in 0..count {
            let at = q * RING_BYTES;
            write(mmio, 0x30, q as u32);
            if read(mmio, 0x34) < 2 {
                return Err(ENODEV);
            }
            write(mmio, 0x38, 2);
            for (reg, offset) in [(0x80, 0), (0x90, AVAIL), (0xa0, USED)] {
                write(mmio, reg, dma_start + (at + offset) as u32);
                write(mmio, reg + 4, 0);
            }
            driver.put16(at + AVAIL, 1); // guest drivers poll completion
            write(mmio, 0x44, 1);
        }
        write(mmio, 0x70, 15);
        if read(mmio, 0x70) != 15 {
            return Err(EIO);
        }
        Ok(driver)
    }

    pub fn features(&self) -> u32 {
        self.features
    }
    pub fn read_config(&self, offset: u32) -> u32 {
        assert!(offset < 0xf00 && offset % 4 == 0);
        read(self.mmio, 0x100 + offset)
    }
    fn put16(&self, at: usize, value: u16) {
        unsafe {
            self.ram
                .address()
                .add(at)
                .cast::<u16>()
                .write_volatile(value.to_le())
        }
    }
    fn put32(&self, at: usize, value: u32) {
        unsafe {
            self.ram
                .address()
                .add(at)
                .cast::<u32>()
                .write_volatile(value.to_le())
        }
    }
    fn desc(&self, at: usize, off: usize, len: usize, flags: u32) {
        self.put32(at, self.dma_start + off as u32);
        self.put32(at + 4, 0);
        self.put32(at + 8, len as u32);
        self.put32(at + 12, flags);
    }

    fn post_parts(&mut self, q: usize, inputs: &[&[u8]], capacity: usize) -> Result<(), u32> {
        if q >= self.count {
            return Err(EINVAL);
        }
        if self.queues[q].busy {
            return Err(EBUSY);
        }
        let input = inputs
            .iter()
            .try_fold(0usize, |n, s| n.checked_add(s.len()))
            .ok_or(EINVAL)?;
        if input > self.chunk || capacity > self.chunk - input || (input == 0 && capacity == 0) {
            return Err(EINVAL);
        }
        let start = 4096 + self.chunk * q;
        let mut response = start;
        for bytes in inputs {
            unsafe {
                ptr::copy_nonoverlapping(
                    bytes.as_ptr(),
                    self.ram.address().add(response),
                    bytes.len(),
                )
            };
            response += bytes.len();
        }
        let at = q * RING_BYTES;
        if input != 0 {
            self.desc(at, start, input, if capacity != 0 { 0x10001 } else { 0 });
        }
        if capacity != 0 {
            self.desc(at + if input == 0 { 0 } else { 16 }, response, capacity, 2);
        }
        let seq = self.queues[q].sequence;
        self.put16(at + AVAIL + 4 + 2 * usize::from(seq % 2), 0);
        compiler_fence(Ordering::Release);
        self.queues[q] = Queue {
            sequence: seq.wrapping_add(1),
            response,
            capacity,
            busy: true,
        };
        self.put16(at + AVAIL + 2, seq.wrapping_add(1));
        compiler_fence(Ordering::SeqCst);
        write(self.mmio, 0x50, q as u32);
        Ok(())
    }

    pub fn post(&mut self, q: usize, input: &[u8], capacity: usize) -> Result<(), u32> {
        self.post_parts(q, &[input], capacity)
    }

    fn response(&mut self, q: usize) -> Result<Option<&[u8]>, u32> {
        if q >= self.count || !self.queues[q].busy {
            return Err(EINVAL);
        }
        let state = self.queues[q];
        let base = unsafe { self.ram.address().add(q * RING_BYTES + USED) };
        let idx = unsafe { base.add(2).cast::<u16>().read_volatile() };
        if read(self.mmio, 0x70) != 15 {
            return Err(EIO);
        }
        if idx == state.sequence.wrapping_sub(1) {
            return Ok(None);
        }
        compiler_fence(Ordering::Acquire);
        let entry = unsafe {
            base.add(4 + 8 * usize::from(state.sequence.wrapping_sub(1) % 2))
                .cast::<u32>()
        };
        let (head, len) = unsafe { (entry.read_volatile(), entry.add(1).read_volatile() as usize) };
        if idx != state.sequence || head != 0 || len > state.capacity {
            return Err(EIO);
        }
        self.queues[q].busy = false;
        Ok(Some(unsafe {
            core::slice::from_raw_parts(self.ram.address().add(state.response), len)
        }))
    }

    pub fn complete(&mut self, q: usize, out: &mut [u8]) -> Result<Option<usize>, u32> {
        if q >= self.count || out.len() < self.queues[q].capacity {
            return Err(EINVAL);
        }
        let Some(data) = self.response(q)? else {
            return Ok(None);
        };
        out[..data.len()].copy_from_slice(data);
        Ok(Some(data.len()))
    }

    pub fn request(&mut self, q: usize, input: &[u8], out: &mut [u8]) -> Result<usize, u32> {
        self.request_checked_parts(q, &[input], &mut [out], |_| Ok(()))
    }

    pub fn request_checked_parts(
        &mut self,
        q: usize,
        inputs: &[&[u8]],
        outputs: &mut [&mut [u8]],
        validate: impl FnOnce(&[u8]) -> Result<(), u32>,
    ) -> Result<usize, u32> {
        let capacity = outputs
            .iter()
            .try_fold(0usize, |n, s| n.checked_add(s.len()))
            .ok_or(EINVAL)?;
        self.post_parts(q, inputs, capacity)?;
        let data = self.response(q)?.ok_or(EAGAIN)?;
        validate(data)?;
        let mut remaining = data;
        for output in outputs {
            let n = remaining.len().min(output.len());
            output[..n].copy_from_slice(&remaining[..n]);
            remaining = &remaining[n..];
        }
        Ok(data.len())
    }
}

impl Drop for Driver {
    fn drop(&mut self) {
        write(self.mmio, 0x70, 0);
        let _ = self.ram.release();
    }
}
