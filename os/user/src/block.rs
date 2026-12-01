//! Block storage port for user-space filesystems.

use crate::EROFS;

pub mod partition;

/// A device addressed in 512-byte sectors.
pub trait BlockDevice {
    fn capacity(&self) -> u64;
    fn read_sector(&mut self, lba: u64, block: &mut [u8; 512]) -> Result<(), u32>;

    /// Attempt to read directly into a caller buffer. A device can return
    /// `None` to use the normal buffered read. On `None` or `Some(Err(_))`
    /// it must leave the buffer unchanged.
    fn read_sector_direct(&mut self, _lba: u64, _block: &mut [u8; 512]) -> Option<Result<(), u32>> {
        None
    }

    fn read_only(&self) -> bool {
        true
    }

    fn write_sector(&mut self, _lba: u64, _block: &[u8; 512]) -> Result<(), u32> {
        Err(EROFS)
    }

    /// Make all successful writes before this call persistent and ordered.
    fn flush(&mut self) -> Result<(), u32> {
        Err(EROFS)
    }
}

impl<D: BlockDevice + ?Sized> BlockDevice for &mut D {
    fn capacity(&self) -> u64 {
        (**self).capacity()
    }

    fn read_sector(&mut self, lba: u64, block: &mut [u8; 512]) -> Result<(), u32> {
        (**self).read_sector(lba, block)
    }

    fn read_sector_direct(&mut self, lba: u64, block: &mut [u8; 512]) -> Option<Result<(), u32>> {
        (**self).read_sector_direct(lba, block)
    }

    fn read_only(&self) -> bool {
        (**self).read_only()
    }

    fn write_sector(&mut self, lba: u64, block: &[u8; 512]) -> Result<(), u32> {
        (**self).write_sector(lba, block)
    }

    fn flush(&mut self) -> Result<(), u32> {
        (**self).flush()
    }
}
