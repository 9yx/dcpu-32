#[path = "storage/volume.rs"]
mod volume;
use dcpu32_user::{block::BlockDevice, exfat, EINVAL, EIO};
use volume::{Pages, Volume};

struct Memory {
    pages: Vec<[u8; 4096]>,
    fail: bool,
    synced: bool,
}

impl Pages for &mut Memory {
    fn read(&mut self, page: u32, data: &mut [u8; 4096]) -> Result<(), u32> {
        *data = self.pages[page as usize];
        Ok(())
    }
    fn write(&mut self, page: u32, data: &[u8; 4096]) -> Result<(), u32> {
        if self.fail {
            return Err(EIO);
        }
        self.synced = false;
        self.pages[page as usize] = *data;
        Ok(())
    }
    fn sync(&mut self) -> Result<(), u32> {
        self.synced = true;
        Ok(())
    }
}

fn main() {
    let mut memory = Memory {
        pages: vec![[0x55; 4096]; 1026],
        fail: true,
        synced: false,
    };
    let mut disk = Volume::new(&mut memory, 1, 1024).unwrap();
    let mut sector = [0; 512];
    assert_eq!(disk.write_sector(0, &[0; 512]), Err(EIO));
    disk.read_sector(0, &mut sector).unwrap();
    assert_eq!(sector, [0x55; 512]);
    memory.fail = false;
    let mut disk = Volume::new(&mut memory, 1, 1024).unwrap();
    assert_eq!(disk.write_sector(8192, &[0; 512]), Err(EINVAL));
    assert_eq!(disk.write_sector(u64::MAX, &[0; 512]), Err(EINVAL));
    disk.write_sector(8191, &[1; 512]).unwrap();
    disk.read_sector(8190, &mut sector).unwrap();
    assert_eq!(sector, [0x55; 512]);
    exfat::format_with_sector_size(&mut disk, 0, 8192, 42, "DCPU32", 4096, false).unwrap();
    disk.flush().unwrap();
    assert!(memory.synced);
    let disk = Volume::new(&mut memory, 1, 1024).unwrap();
    let mut upcase = [0; 65536];
    let fs = exfat::Filesystem::mount(disk, 0, 8192, &mut upcase).unwrap();
    assert_eq!(fs.geometry().serial, 42);
    assert_eq!(memory.pages[0], [0x55; 4096]);
    assert_eq!(memory.pages[1025], [0x55; 4096]);
}
