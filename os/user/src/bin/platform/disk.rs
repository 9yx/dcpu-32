//! DCPU-32 PIO block adapter. The board completes sector transfers synchronously.
use dcpu32_user::{block::BlockDevice, EIO, ENODEV};

const DISK: usize = 0xffff_3000;
const EROFS: u32 = 30;

pub struct PioDisk;

impl BlockDevice for PioDisk {
    fn capacity(&self) -> u64 {
        unsafe {
            let low = (DISK as *const u32).read_volatile();
            let high = ((DISK + 28) as *const u32).read_volatile();
            u64::from(low) | (u64::from(high) << 32)
        }
    }

    fn read_sector(&mut self, lba: u64, block: &mut [u8; 512]) -> Result<(), u32> {
        unsafe {
            set_lba(lba);
            command(1)?;
            let aperture = (DISK + 0x200) as *const u32;
            let destination = block.as_mut_ptr().cast::<u32>();
            if destination.is_aligned() {
                // The buffer has 512 initialized bytes under an exclusive
                // borrow. Alignment now permits a whole-word RAM store.
                for i in 0..block.len() / size_of::<u32>() {
                    destination
                        .add(i)
                        .write(aperture.add(i).read_volatile().to_le());
                }
            } else {
                for (i, dst) in block.chunks_exact_mut(size_of::<u32>()).enumerate() {
                    dst.copy_from_slice(&aperture.add(i).read_volatile().to_le_bytes());
                }
            }
        }
        Ok(())
    }

    fn read_sector_direct(&mut self, lba: u64, block: &mut [u8; 512]) -> Option<Result<(), u32>> {
        // The PIO command must succeed before read_sector touches RAM.
        Some(self.read_sector(lba, block))
    }

    fn read_only(&self) -> bool {
        unsafe { ((DISK + 12) as *const u32).read_volatile() & 2 != 0 }
    }

    fn write_sector(&mut self, lba: u64, block: &[u8; 512]) -> Result<(), u32> {
        unsafe {
            set_lba(lba);
            let aperture = (DISK + 0x200) as *mut u32;
            for (index, word) in block.chunks_exact(4).enumerate() {
                aperture
                    .add(index)
                    .write_volatile(u32::from_le_bytes(word.try_into().unwrap()));
            }
            command(2)
        }
    }

    fn flush(&mut self) -> Result<(), u32> {
        unsafe { command(3) }
    }
}

unsafe fn set_lba(lba: u64) {
    ((DISK + 4) as *mut u32).write_volatile(lba as u32);
    ((DISK + 32) as *mut u32).write_volatile((lba >> 32) as u32);
}

unsafe fn command(value: u32) -> Result<(), u32> {
    ((DISK + 8) as *mut u32).write_volatile(value);
    let result = ((DISK + 16) as *const u32).read_volatile();
    ((DISK + 24) as *mut u32).write_volatile(1);
    match result {
        0 => Ok(()),
        1 => Err(ENODEV),
        3 => Err(EROFS),
        _ => Err(EIO),
    }
}
