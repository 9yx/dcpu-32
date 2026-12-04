//! Block storage port for user-space filesystems.

use crate::EROFS;

pub mod partition;

/// Bound a synchronous transfer so the disk service can return to IPC regularly.
pub const BATCH_SECTORS: usize = 64;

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

    /// Optional contiguous transfer with the same unchanged-on-error guarantee.
    fn read_sectors_direct(&mut self, _lba: u64, _blocks: &mut [[u8; 512]]) -> Option<Result<(), u32>> {
        None
    }

    fn write_sectors(&mut self, lba: u64, blocks: &[[u8; 512]]) -> Result<(), u32> {
        for (index, block) in blocks.iter().enumerate() {
            self.write_sector(lba.checked_add(index as u64).ok_or(crate::EINVAL)?, block)?;
        }
        Ok(())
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

    fn read_sectors_direct(&mut self, lba: u64, blocks: &mut [[u8; 512]]) -> Option<Result<(), u32>> {
        (**self).read_sectors_direct(lba, blocks)
    }

    fn write_sectors(&mut self, lba: u64, blocks: &[[u8; 512]]) -> Result<(), u32> {
        (**self).write_sectors(lba, blocks)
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
