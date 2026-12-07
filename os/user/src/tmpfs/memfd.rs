//! Anonymous file contents. Guest pages stay at stable virtual addresses so
//! existing MAP_SHARED aliases continue to refer to the same physical frames.
use crate::SharedExtent;

pub(super) struct MemfdBytes {
    #[cfg(target_arch = "dcpu32")]
    base: usize,
    #[cfg(target_arch = "dcpu32")]
    mapped: usize,
    #[cfg(not(target_arch = "dcpu32"))]
    data: crate::allocator::Buffer<u8>,
}

impl MemfdBytes {
    pub const fn new() -> Self {
        Self {
            #[cfg(target_arch = "dcpu32")]
            base: 0,
            #[cfg(target_arch = "dcpu32")]
            mapped: 0,
            #[cfg(not(target_arch = "dcpu32"))]
            data: crate::allocator::Buffer::new(),
        }
    }

    #[cfg(target_arch = "dcpu32")]
    pub fn resize(&mut self, slot: usize, old: usize, size: usize) -> Result<(), u32> {
        use dcpu32_os_abi::vm::{END, PAGE_SIZE, START};
        use crate::vm::{self, MAP_ANONYMOUS, MAP_SHARED, PROT_READ, PROT_WRITE};
        let page = PAGE_SIZE as usize;
        let rounded = size.checked_add(page - 1).ok_or(crate::EFBIG)? & !(page - 1);
        if rounded > self.mapped {
            // Distribute first mappings across the VM arena. A non-fixed hint
            // lets the kernel choose another free range in case of collision.
            let hint = if self.mapped == 0 {
                let stride = ((END - START) as usize / (super::FILES + 1)) & !(page - 1);
                START as usize + (slot + 1) * stride
            } else {
                self.base + self.mapped
            };
            let extra = rounded - self.mapped;
            let address = unsafe {
                vm::mmap(hint as *mut u8, extra, PROT_READ | PROT_WRITE, MAP_SHARED | MAP_ANONYMOUS, -1, 0)
            }? as usize;
            if self.mapped == 0 {
                self.base = address;
            } else if address != hint {
                unsafe { vm::munmap(address as *mut u8, extra)? };
                return Err(crate::ENOMEM);
            }
            self.mapped = rounded;
        }
        // Bytes in the final partial page may have been modified via mmap.
        // Never expose those bytes on regrowth, even within the same page.
        let start = size.min(old);
        let end = if size < old { old } else { size.min(old.next_multiple_of(page)) };
        if end > start {
            let zeros = [0; 256];
            for offset in (start..end).step_by(zeros.len()) {
                self.write(offset, &zeros[..(end-offset).min(zeros.len())]);
            }
        }
        if rounded < self.mapped {
            unsafe { vm::munmap((self.base + rounded) as *mut u8, self.mapped - rounded)? };
            self.mapped = rounded;
        }
        Ok(())
    }

    #[cfg(not(target_arch = "dcpu32"))]
    pub fn resize(&mut self, _: usize, _: usize, size: usize) -> Result<(), u32> {
        self.data.resize(size, 0)
    }

    pub fn read(&self, at: usize, out: &mut [u8]) {
        #[cfg(target_arch = "dcpu32")]
        unsafe { crate::shared_ram::read_mapped(self.base + at, out) };
        #[cfg(not(target_arch = "dcpu32"))]
        out.copy_from_slice(&self.data[at..at + out.len()]);
    }

    pub fn write(&mut self, at: usize, data: &[u8]) {
        #[cfg(target_arch = "dcpu32")]
        unsafe { crate::shared_ram::write_mapped(self.base + at, data) };
        #[cfg(not(target_arch = "dcpu32"))]
        self.data[at..at + data.len()].copy_from_slice(data);
    }

    pub fn extent(&self, size: usize) -> Result<SharedExtent, u32> {
        #[cfg(target_arch = "dcpu32")]
        { Ok(SharedExtent { address: self.base as u32, bytes: size as u32 }) }
        #[cfg(not(target_arch = "dcpu32"))]
        { let _ = size; Err(crate::ENOTSUP) }
    }
}

#[cfg(target_arch = "dcpu32")]
impl Drop for MemfdBytes {
    fn drop(&mut self) {
        if self.mapped != 0 {
            let _ = unsafe { crate::vm::munmap(self.base as *mut u8, self.mapped) };
        }
    }
}
