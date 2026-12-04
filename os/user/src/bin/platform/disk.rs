//! DCPU-32 disk adapter for synchronous VirtIO block and PIO sector transfers.
use dcpu32_os_abi::vm::{BLK_DMA_START, BLK_MMIO};
use dcpu32_user::{block::BlockDevice, virtio::Driver, EIO, ENODEV};

const DISK: usize = 0xffff_3000;
const EROFS: u32 = 30;

struct PioDisk;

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


const FLUSH: u32 = 1 << 9;
const READ_ONLY: u32 = 1 << 5;
// One ring page and space for the request header, maximum transfer and status.
const DMA_BYTES: u32 =
    4096 + (dcpu32_user::block::BATCH_SECTORS as u32 * 512 + 17).next_multiple_of(4096);

pub struct Disk {
    virtio: Option<Driver>,
    pio: bool,
}

impl Disk {
    pub const fn new() -> Self {
        Self {
            virtio: None,
            pio: false,
        }
    }

    fn has_virtio(&self) -> bool {
        !self.pio && (self.virtio.is_some() || (register(0) == 0x7472_6976 && register(8) == 2))
    }

    fn driver(&mut self) -> Result<Option<&mut Driver>, u32> {
        if self.virtio.is_none() {
            if !self.has_virtio() {
                self.pio = true;
                return Ok(None);
            }
            self.virtio = Some(Driver::new(
                BLK_MMIO,
                BLK_DMA_START,
                DMA_BYTES,
                2,
                1,
                FLUSH | READ_ONLY,
            )?);
        }
        Ok(self.virtio.as_mut())
    }
}

fn register(offset: u32) -> u32 {
    unsafe { ((BLK_MMIO + offset) as *const u32).read_volatile() }
}

fn header(op: u32, sector: u64) -> [u8; 16] {
    let mut bytes = [0; 16];
    bytes[..4].copy_from_slice(&op.to_le_bytes());
    bytes[8..].copy_from_slice(&sector.to_le_bytes());
    bytes
}

// The disk status occupies the final byte of a complete response. Check it
// before exposing any data in the caller's read buffer.
fn completion(reply: &[u8], length: usize) -> Result<(), u32> {
    if reply.len() != length || reply.last() != Some(&0) {
        Err(EIO)
    } else {
        Ok(())
    }
}

fn read_run(driver: &mut Driver, sector: u64, data: &mut [u8]) -> Result<(), u32> {
    let length = data.len() + 1;
    let mut status = [0];
    driver.request_checked_parts(
        0,
        &[&header(0, sector)],
        &mut [data, &mut status],
        |reply| completion(reply, length),
    )?;
    Ok(())
}

fn write_run(driver: &mut Driver, sector: u64, data: &[u8]) -> Result<(), u32> {
    if driver.features() & READ_ONLY != 0 {
        return Err(EROFS);
    }
    let mut status = [0];
    driver.request_checked_parts(
        0,
        &[&header(1, sector), data],
        &mut [&mut status],
        |reply| completion(reply, 1),
    )?;
    Ok(())
}

impl BlockDevice for Disk {
    fn capacity(&self) -> u64 {
        if !self.has_virtio() {
            return PioDisk.capacity();
        }
        // The medium has fixed geometry for the life of this board.
        u64::from(register(0x100)) | (u64::from(register(0x104)) << 32)
    }

    fn read_only(&self) -> bool {
        if let Some(driver) = &self.virtio {
            return driver.features() & READ_ONLY != 0;
        }
        if !self.has_virtio() {
            return PioDisk.read_only();
        }
        unsafe {
            ((BLK_MMIO + 0x14) as *mut u32).write_volatile(0);
        }
        register(0x10) & READ_ONLY != 0
    }

    fn read_sector(&mut self, lba: u64, block: &mut [u8; 512]) -> Result<(), u32> {
        match self.driver()? {
            Some(driver) => read_run(driver, lba, block),
            None => PioDisk.read_sector(lba, block),
        }
    }

    fn read_sector_direct(&mut self, lba: u64, block: &mut [u8; 512]) -> Option<Result<(), u32>> {
        Some(self.read_sector(lba, block))
    }

    fn read_sectors_direct(
        &mut self,
        lba: u64,
        blocks: &mut [[u8; 512]],
    ) -> Option<Result<(), u32>> {
        if blocks.is_empty() || blocks.len() > dcpu32_user::block::BATCH_SECTORS {
            return None;
        }
        match self.driver() {
            Ok(Some(driver)) => Some(read_run(driver, lba, blocks.as_flattened_mut())),
            Ok(None) => None,
            Err(error) => Some(Err(error)),
        }
    }

    fn write_sector(&mut self, lba: u64, block: &[u8; 512]) -> Result<(), u32> {
        match self.driver()? {
            Some(driver) => write_run(driver, lba, block),
            None => PioDisk.write_sector(lba, block),
        }
    }

    fn write_sectors(&mut self, lba: u64, blocks: &[[u8; 512]]) -> Result<(), u32> {
        let Some(driver) = self.driver()? else {
            return PioDisk.write_sectors(lba, blocks);
        };
        let mut next = lba;
        for chunk in blocks.chunks(dcpu32_user::block::BATCH_SECTORS) {
            let end = next.checked_add(chunk.len() as u64).ok_or(EIO)?;
            write_run(driver, next, chunk.as_flattened())?;
            next = end;
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), u32> {
        let Some(driver) = self.driver()? else {
            return PioDisk.flush();
        };
        if driver.features() & FLUSH != 0 {
            let mut status = [0];
            driver.request_checked_parts(0, &[&header(4, 0)], &mut [&mut status], |reply| {
                completion(reply, 1)
            })?;
        }
        Ok(())
    }
}
