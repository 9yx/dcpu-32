//! Byte storage for tmpfs. Guest mappings can alias the shared RAM.

use super::TMPFS_BYTES;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct SharedExtent {
    pub address: u32,
    pub bytes: u32,
}

/// Shared anonymous RAM owned by the task for its lifetime.
pub struct SharedTmpRam {
    base: u32,
}

impl SharedTmpRam {
    #[cfg(target_arch = "dcpu32")]
    pub fn allocate() -> Result<Self, u32> {
        use crate::vm::{mmap, MAP_ANONYMOUS, MAP_SHARED, PROT_READ, PROT_WRITE};
        let address = unsafe {
            mmap(core::ptr::null_mut(), TMPFS_BYTES, PROT_READ | PROT_WRITE,
                MAP_SHARED | MAP_ANONYMOUS, -1, 0)
        }?;
        Ok(Self { base: address as u32 })
    }

    fn extent(&self, offset: usize, bytes: usize) -> SharedExtent {
        SharedExtent { address: self.base + offset as u32, bytes: bytes as u32 }
    }

    fn read(&self, offset: usize, output: &mut [u8]) {
        let mut address = self.base as usize + offset;
        let head = output.len().min(address.wrapping_neg() & 3);
        let (prefix, rest) = output.split_at_mut(head);
        for byte in prefix {
            *byte = unsafe { core::ptr::without_provenance::<u8>(address).read_volatile() };
            address += 1;
        }
        let (words, tail) = rest.as_chunks_mut::<4>();
        for word in words {
            *word = unsafe { core::ptr::without_provenance::<u32>(address).read_volatile() }.to_le_bytes();
            address += 4;
        }
        for byte in tail {
            *byte = unsafe { core::ptr::without_provenance::<u8>(address).read_volatile() };
            address += 1;
        }
    }

    fn write(&self, offset: usize, input: &[u8]) {
        let mut address = self.base as usize + offset;
        let head = input.len().min(address.wrapping_neg() & 3);
        let (prefix, rest) = input.split_at(head);
        for &byte in prefix {
            unsafe { core::ptr::without_provenance_mut::<u8>(address).write_volatile(byte) };
            address += 1;
        }
        let (words, tail) = rest.as_chunks::<4>();
        for &word in words {
            unsafe {
                core::ptr::without_provenance_mut::<u32>(address).write_volatile(u32::from_le_bytes(word))
            };
            address += 4;
        }
        for &byte in tail {
            unsafe { core::ptr::without_provenance_mut::<u8>(address).write_volatile(byte) };
            address += 1;
        }
    }
}

pub(super) enum Ram<'a> {
    Private(&'a mut [u8]),
    Shared(SharedTmpRam),
}

impl Ram<'_> {
    pub fn len(&self) -> usize {
        match self {
            Self::Private(ram) => ram.len(),
            Self::Shared(_) => TMPFS_BYTES,
        }
    }

    pub fn extent(&self, offset: usize, bytes: usize) -> Result<SharedExtent, u32> {
        match self {
            Self::Shared(ram) => Ok(ram.extent(offset, bytes)),
            Self::Private(_) => Err(crate::ENOTSUP),
        }
    }

    pub fn read(&self, offset: usize, output: &mut [u8]) {
        match self {
            Self::Private(ram) => output.copy_from_slice(&ram[offset..offset + output.len()]),
            Self::Shared(ram) => ram.read(offset, output),
        }
    }

    pub fn write(&mut self, offset: usize, input: &[u8]) {
        match self {
            Self::Private(ram) => ram[offset..offset + input.len()].copy_from_slice(input),
            Self::Shared(ram) => ram.write(offset, input),
        }
    }

    pub fn zero(&mut self, mut start: usize, end: usize) {
        match self {
            Self::Private(ram) => ram[start..end].fill(0),
            Self::Shared(ram) => {
                let zeros = [0; 256];
                while start < end {
                    let len = (end - start).min(zeros.len());
                    ram.write(start, &zeros[..len]);
                    start += len;
                }
            }
        }
    }
}
