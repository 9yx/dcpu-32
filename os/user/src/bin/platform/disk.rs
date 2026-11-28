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
}
