//! DCPU-32 PIO block adapter. The board completes sector transfers synchronously.
use dcpu32_user::archive::BlockDevice;

const DISK: usize = 0xffff_3000;
const EIO: u32 = 5;

pub struct PioDisk;

impl BlockDevice for PioDisk {
    fn capacity(&self) -> u32 {
        unsafe { (DISK as *const u32).read_volatile() }
    }

    fn read_sector(&mut self, lba: u32, block: &mut [u8; 512]) -> Result<(), u32> {
        unsafe {
            ((DISK + 4) as *mut u32).write_volatile(lba);
            ((DISK + 8) as *mut u32).write_volatile(1);
            let result = ((DISK + 16) as *const u32).read_volatile();
            ((DISK + 24) as *mut u32).write_volatile(1);
            if result != 0 {
                return Err(EIO);
            }
            for (i, dst) in block.chunks_exact_mut(4).enumerate() {
                let word = ((DISK + 0x200 + 4 * i) as *const u32).read_volatile();
                dst.copy_from_slice(&word.to_le_bytes());
            }
        }
        Ok(())
    }
}
