//! Service-owned RAM that can also be mapped into another task.

#[cfg(all(test, not(target_arch = "dcpu32")))]
extern crate std;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct SharedExtent {
    pub address: u32,
    pub bytes: u32,
}

pub struct SharedRam {
    base: usize,
    bytes: usize,
}

impl SharedRam {
    #[cfg(target_arch = "dcpu32")]
    pub fn allocate(bytes: usize) -> Result<Self, u32> {
        use crate::vm::{mmap, MAP_ANONYMOUS, MAP_SHARED, PROT_READ, PROT_WRITE};
        let address = unsafe {
            mmap(core::ptr::null_mut(), bytes, PROT_READ | PROT_WRITE,
                MAP_SHARED | MAP_ANONYMOUS, -1, 0)
        }?;
        Ok(Self { base: address as usize, bytes })
    }

    #[cfg(target_arch = "dcpu32")]
    pub fn allocate_dma(physical: u32, bytes: usize) -> Result<Self, u32> {
        let base = crate::vm::map_dma(physical, bytes)?;
        Ok(Self { base: base as usize, bytes })
    }

    /// Reserve ordinary RAM for a physically contiguous device-tree pool.
    #[cfg(target_arch = "dcpu32")]
    pub fn allocate_contiguous(bytes: usize) -> Result<Self, u32> {
        let base = crate::vm::allocate_contiguous_shared(bytes)?;
        Ok(Self { base: base as usize, bytes })
    }

    #[cfg(target_arch = "dcpu32")]
    pub fn address(&self) -> *mut u8 { self.base as *mut u8 }

    #[cfg(all(test, not(target_arch = "dcpu32")))]
    pub(crate) fn allocate(bytes: usize) -> Result<Self, u32> {
        let storage = std::vec![0; bytes].into_boxed_slice();
        let base = std::boxed::Box::into_raw(storage).cast::<u8>() as usize;
        Ok(Self { base, bytes })
    }

    #[cfg(target_arch = "dcpu32")]
    pub(crate) fn release(&mut self) -> Result<(), u32> {
        unsafe { crate::vm::munmap(self.base as *mut u8, self.bytes)? };
        self.bytes = 0;
        Ok(())
    }

    #[cfg(all(not(test), target_arch = "aarch64", target_os = "none"))]
    pub fn allocate(bytes: usize) -> Result<Self, u32> {
        extern crate alloc;
        let layout = core::alloc::Layout::from_size_align(bytes, 4096).map_err(|_| crate::EINVAL)?;
        if bytes == 0 || bytes % 4096 != 0 { return Err(crate::EINVAL); }
        let base = unsafe { alloc::alloc::alloc_zeroed(layout) };
        if base.is_null() { return Err(crate::ENOMEM); }
        Ok(Self { base: base as usize, bytes })
    }

    #[cfg(all(not(test), target_arch = "aarch64", target_os = "none"))]
    pub(crate) fn release(&mut self) -> Result<(), u32> {
        extern crate alloc;
        let bytes = core::mem::take(&mut self.bytes);
        if bytes != 0 {
            let layout = core::alloc::Layout::from_size_align(bytes, 4096).unwrap();
            unsafe { alloc::alloc::dealloc(self.base as *mut u8, layout) };
        }
        Ok(())
    }

    #[cfg(all(not(test), not(target_arch = "dcpu32"), not(all(target_arch = "aarch64", target_os = "none"))))]
    pub(crate) fn release(&mut self) -> Result<(), u32> { Ok(()) }

    #[cfg(all(test, not(target_arch = "dcpu32")))]
    pub(crate) fn release(&mut self) -> Result<(), u32> {
        let bytes = core::mem::take(&mut self.bytes);
        if bytes != 0 {
            let slice = core::ptr::slice_from_raw_parts_mut(self.base as *mut u8, bytes);
            // Host tests allocate with Box::into_raw and follow the same pin protocol.
            drop(unsafe { std::boxed::Box::from_raw(slice) });
        }
        Ok(())
    }

    pub(crate) fn len(&self) -> usize { self.bytes }

    /// The caller must not have lent these bytes to another task.
    pub(crate) unsafe fn unpublished_bytes(&mut self, bytes: usize) -> &mut [u8] {
        assert!(bytes <= self.bytes);
        unsafe { core::slice::from_raw_parts_mut(self.base as *mut u8, bytes) }
    }

    pub(crate) fn extent(&self, offset: usize, bytes: usize) -> SharedExtent {
        debug_assert!(offset <= self.bytes && bytes <= self.bytes - offset);
        SharedExtent { address: (self.base + offset) as u32, bytes: bytes as u32 }
    }

    /// Copy bytes from the shared mapping. The complete range must lie within it.
    pub fn read(&self, offset: usize, output: &mut [u8]) {
        assert!(offset <= self.bytes && output.len() <= self.bytes - offset);
        unsafe { read_mapped(self.base + offset, output) }
    }

    pub(crate) fn write(&self, offset: usize, input: &[u8]) {
        assert!(offset <= self.bytes && input.len() <= self.bytes - offset);
        unsafe { write_mapped(self.base + offset, input) }
    }

    pub(crate) fn zero(&self, mut start: usize, end: usize) {
        let zeros = [0; 256];
        while start < end {
            let len = (end - start).min(zeros.len());
            self.write(start, &zeros[..len]);
            start += len;
        }
    }
}

/// The caller must provide a readable mapping of at least `output.len()` bytes.
pub(crate) unsafe fn read_mapped(mut address: usize, output: &mut [u8]) {
    let head = output.len().min(address.wrapping_neg() & 3);
    let (prefix, rest) = output.split_at_mut(head);
    for byte in prefix {
        *byte = unsafe { core::ptr::with_exposed_provenance::<u8>(address).read_volatile() };
        address += 1;
    }
    let (words, tail) = rest.as_chunks_mut::<4>();
    for word in words {
        *word = unsafe { core::ptr::with_exposed_provenance::<u32>(address).read_volatile() }.to_le_bytes();
        address += 4;
    }
    for byte in tail {
        *byte = unsafe { core::ptr::with_exposed_provenance::<u8>(address).read_volatile() };
        address += 1;
    }
}

/// The caller must provide a writable mapping of at least `input.len()` bytes.
pub(crate) unsafe fn write_mapped(mut address: usize, input: &[u8]) {
    let head = input.len().min(address.wrapping_neg() & 3);
    let (prefix, rest) = input.split_at(head);
    for &byte in prefix {
        unsafe { core::ptr::with_exposed_provenance_mut::<u8>(address).write_volatile(byte) };
        address += 1;
    }
    let (words, tail) = rest.as_chunks::<4>();
    for &word in words {
        unsafe {
            core::ptr::with_exposed_provenance_mut::<u32>(address).write_volatile(u32::from_le_bytes(word))
        };
        address += 4;
    }
    for &byte in tail {
        unsafe { core::ptr::with_exposed_provenance_mut::<u8>(address).write_volatile(byte) };
        address += 1;
    }
}
