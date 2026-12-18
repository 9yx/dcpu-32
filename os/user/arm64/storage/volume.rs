//! Translate the filesystem's 512-byte sectors to a bounded 4 KiB volume.
use dcpu32_user::{block::BlockDevice, EINVAL, EIO};

pub trait Pages {
    fn read(&mut self, page: u32, data: &mut [u8; 4096]) -> Result<(), u32>;
    fn write(&mut self, page: u32, data: &[u8; 4096]) -> Result<(), u32>;
    fn sync(&mut self) -> Result<(), u32>;
}

pub struct Volume<P> {
    pages: P,
    first: u32,
    count: u32,
    cached: Option<u32>,
    data: [u8; 4096],
}

impl<P: Pages> Volume<P> {
    pub fn new(pages: P, first: u32, count: u32) -> Result<Self, u32> {
        if count == 0 || first.checked_add(count).is_none() {
            return Err(EINVAL);
        }
        Ok(Self {
            pages,
            first,
            count,
            cached: None,
            data: [0; 4096],
        })
    }

    fn load(&mut self, lba: u64) -> Result<usize, u32> {
        if lba >= self.capacity() {
            return Err(EINVAL);
        }
        let page = self.first + (lba / 8) as u32;
        if self.cached != Some(page) {
            self.cached = None;
            self.pages.read(page, &mut self.data)?;
            self.cached = Some(page);
        }
        Ok((lba % 8) as usize * 512)
    }
}

impl<P: Pages> BlockDevice for Volume<P> {
    fn capacity(&self) -> u64 {
        u64::from(self.count) * 8
    }
    fn read_sector(&mut self, lba: u64, block: &mut [u8; 512]) -> Result<(), u32> {
        let offset = self.load(lba)?;
        block.copy_from_slice(&self.data[offset..offset + 512]);
        Ok(())
    }
    fn read_only(&self) -> bool {
        false
    }
    fn write_sector(&mut self, lba: u64, block: &[u8; 512]) -> Result<(), u32> {
        let offset = self.load(lba)?;
        let page = self.cached.take().ok_or(EIO)?;
        self.data[offset..offset + 512].copy_from_slice(block);
        self.pages.write(page, &self.data)?;
        self.cached = Some(page);
        Ok(())
    }
    fn flush(&mut self) -> Result<(), u32> {
        self.cached = None;
        self.pages.sync()
    }
}
