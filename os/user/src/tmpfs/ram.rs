//! Byte storage for tmpfs. Guest mappings can alias the shared RAM.

use super::TMPFS_BYTES;
use crate::shared_ram::SharedRam;
pub use crate::shared_ram::SharedExtent;

/// Shared anonymous RAM owned by the task for its lifetime.
pub struct SharedTmpRam(SharedRam);

impl SharedTmpRam {
    #[cfg(target_arch = "dcpu32")]
    pub fn allocate() -> Result<Self, u32> {
        SharedRam::allocate(TMPFS_BYTES).map(Self)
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
            Self::Shared(ram) => Ok(ram.0.extent(offset, bytes)),
            Self::Private(_) => Err(crate::ENOTSUP),
        }
    }

    pub fn read(&self, offset: usize, output: &mut [u8]) {
        match self {
            Self::Private(ram) => output.copy_from_slice(&ram[offset..offset + output.len()]),
            Self::Shared(ram) => ram.0.read(offset, output),
        }
    }

    pub fn write(&mut self, offset: usize, input: &[u8]) {
        match self {
            Self::Private(ram) => ram[offset..offset + input.len()].copy_from_slice(input),
            Self::Shared(ram) => ram.0.write(offset, input),
        }
    }

    pub fn zero(&mut self, start: usize, end: usize) {
        match self {
            Self::Private(ram) => ram[start..end].fill(0),
            Self::Shared(ram) => ram.0.zero(start, end),
        }
    }
}
