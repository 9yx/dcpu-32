//! Host sector stores shared by the PIO and VirtIO block devices.
use crate::board::{Sector, SectorStore, SECTOR_SIZE};
use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io;
#[cfg(not(unix))]
use std::io::{Read, Seek, SeekFrom, Write};
#[cfg(unix)]
use std::os::unix::fs::FileExt;
use std::path::Path;

pub struct MemoryDisk {
    image: Vec<u8>,
    read_only: bool,
}

fn geometry(bytes: u64) -> io::Result<u64> {
    let sectors = bytes / SECTOR_SIZE as u64;
    if bytes == 0 || bytes % SECTOR_SIZE as u64 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "disk image must contain complete 512-byte sectors",
        ));
    }
    Ok(sectors)
}

impl MemoryDisk {
    pub fn new(image: Vec<u8>, read_only: bool) -> Result<Self, String> {
        geometry(image.len() as u64).map_err(|e| e.to_string())?;
        Ok(Self { image, read_only })
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.image
    }

    fn offset(&self, lba: u64) -> io::Result<usize> {
        if lba >= self.sectors() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "sector outside disk",
            ));
        }
        Ok(lba as usize * SECTOR_SIZE)
    }
}

impl SectorStore for MemoryDisk {
    fn sectors(&self) -> u64 {
        (self.image.len() / SECTOR_SIZE) as u64
    }
    fn read_only(&self) -> bool {
        self.read_only
    }

    fn read_sector(&mut self, lba: u64) -> io::Result<Sector> {
        let start = self.offset(lba)?;
        Ok(self.image[start..start + SECTOR_SIZE].try_into().unwrap())
    }

    fn read_sectors(&mut self, lba: u64, blocks: &mut [Sector]) -> io::Result<()> {
        self.check_span(lba, blocks.len())?;
        let start = lba as usize * SECTOR_SIZE;
        let output = blocks.as_flattened_mut();
        output.copy_from_slice(&self.image[start..start + output.len()]);
        Ok(())
    }

    fn write_sectors(&mut self, lba: u64, blocks: &[Sector]) -> io::Result<()> {
        self.check_span(lba, blocks.len())?;
        if self.read_only {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "disk is read-only"));
        }
        let start = lba as usize * SECTOR_SIZE;
        let bytes = blocks.as_flattened();
        self.image[start..start + bytes.len()].copy_from_slice(bytes);
        Ok(())
    }

    fn write_sector(&mut self, lba: u64, data: &Sector) -> io::Result<()> {
        let start = self.offset(lba)?;
        if self.read_only {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "disk is read-only",
            ));
        }
        self.image[start..start + SECTOR_SIZE].copy_from_slice(data);
        Ok(())
    }
}

/// A sector-addressed image. Unchanged sectors stay on disk. Accepted writes
/// remain in an overlay until flush, including if a host flush needs a retry.
pub struct FileDisk {
    file: File,
    sectors: u64,
    read_only: bool,
    dirty: BTreeMap<u64, Sector>,
}

impl FileDisk {
    pub fn open(path: impl AsRef<Path>, read_only: bool) -> io::Result<Self> {
        let file = OpenOptions::new().read(true).write(!read_only).open(path)?;
        if read_only {
            file.try_lock_shared()?;
        } else {
            file.try_lock()?;
        }
        let metadata = file.metadata()?;
        if !metadata.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected regular disk image",
            ));
        }
        Ok(Self {
            file,
            sectors: geometry(metadata.len())?,
            read_only,
            dirty: BTreeMap::new(),
        })
    }

    fn check_lba(&self, lba: u64) -> io::Result<()> {
        if lba >= self.sectors {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "sector outside disk",
            ));
        }
        Ok(())
    }
}

impl SectorStore for FileDisk {
    fn sectors(&self) -> u64 {
        self.sectors
    }
    fn read_only(&self) -> bool {
        self.read_only
    }

    fn read_sector(&mut self, lba: u64) -> io::Result<Sector> {
        self.check_lba(lba)?;
        if let Some(data) = self.dirty.get(&lba) {
            return Ok(*data);
        }
        let mut data = [0; SECTOR_SIZE];
        let offset = lba * SECTOR_SIZE as u64;
        #[cfg(unix)]
        self.file.read_exact_at(&mut data, offset)?;
        #[cfg(not(unix))]
        {
            self.file.seek(SeekFrom::Start(offset))?;
            self.file.read_exact(&mut data)?;
        }
        Ok(data)
    }
    fn read_sectors(&mut self, lba: u64, blocks: &mut [Sector]) -> io::Result<()> {
        self.check_span(lba, blocks.len())?;
        let end = lba + blocks.len() as u64;
        let mut next = lba;
        // A dirty sector shadows its disk contents. Read clean runs using one
        // host operation each, including the usual entirely clean request.
        for (&dirty, data) in self.dirty.range(lba..end) {
            let first = (next - lba) as usize;
            let index = (dirty - lba) as usize;
            read_run(&mut self.file, next, &mut blocks[first..index])?;
            blocks[index] = *data;
            next = dirty + 1;
        }
        read_run(&mut self.file, next, &mut blocks[(next - lba) as usize..])
    }

    fn write_sector(&mut self, lba: u64, data: &Sector) -> io::Result<()> {
        self.check_lba(lba)?;
        if self.read_only {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "read-only disk",
            ));
        }
        self.dirty.insert(lba, *data);
        Ok(())
    }
    fn flush(&mut self) -> io::Result<()> {
        if self.dirty.is_empty() {
            return Ok(());
        }
        let mut buffer = [0; 32 * SECTOR_SIZE];
        let mut dirty = self.dirty.iter().peekable();
        while let Some((&start, sector)) = dirty.next() {
            buffer[..SECTOR_SIZE].copy_from_slice(sector);
            let mut used = SECTOR_SIZE;
            while used < buffer.len() {
                let next_lba = start + (used / SECTOR_SIZE) as u64;
                let Some((_, sector)) = dirty.next_if(|(lba, _)| **lba == next_lba) else {
                    break;
                };
                buffer[used..used + SECTOR_SIZE].copy_from_slice(sector);
                used += SECTOR_SIZE;
            }
            let offset = start * SECTOR_SIZE as u64;
            #[cfg(unix)]
            self.file.write_all_at(&buffer[..used], offset)?;
            #[cfg(not(unix))]
            {
                self.file.seek(SeekFrom::Start(offset))?;
                self.file.write_all(&buffer[..used])?;
            }
        }
        self.file.sync_data()?;
        self.dirty.clear();
        Ok(())
    }
}

fn read_run(file: &mut File, lba: u64, blocks: &mut [Sector]) -> io::Result<()> {
    if blocks.is_empty() {
        return Ok(());
    }
    let bytes = blocks.as_flattened_mut();
    let offset = lba * SECTOR_SIZE as u64;
    #[cfg(unix)]
    {
        file.read_exact_at(bytes, offset)
    }
    #[cfg(not(unix))]
    {
        file.seek(SeekFrom::Start(offset))?;
        file.read_exact(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn file_disk_flushes_sparse_runs_and_retains_failed_writes() {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let path = std::env::temp_dir().join(format!(
            "dcpu32-file-disk-flush-{}-{nonce}.img",
            std::process::id()
        ));
        let image = OpenOptions::new().write(true).create_new(true).open(&path).unwrap();
        image.set_len(80 * SECTOR_SIZE as u64).unwrap();
        drop(image);
        let mut disk = FileDisk::open(&path, false).unwrap();
        let runs = (2..72).chain(76..79);
        for lba in runs.clone().rev() {
            disk.write_sector(lba, &[lba as u8; SECTOR_SIZE]).unwrap();
        }

        let mut mixed = [[0xff; SECTOR_SIZE]; 10];
        disk.read_sectors(70, &mut mixed).unwrap();
        for (sector, value) in mixed.iter().zip([70, 71, 0, 0, 0, 0, 76, 77, 78, 0]) {
            assert_eq!(sector, &[value; SECTOR_SIZE]);
        }

        // Hold the original image lock while injecting a host write failure.
        let writable = std::mem::replace(&mut disk.file, File::open(&path).unwrap());
        assert!(disk.flush().is_err());
        assert_eq!(disk.read_sector(71).unwrap(), [71; SECTOR_SIZE]);
        assert_eq!(disk.dirty.len(), 73);
        disk.file = writable;
        disk.flush().unwrap();
        assert!(disk.dirty.is_empty());

        let data = std::fs::read(&path).unwrap();
        for (lba, sector) in data.chunks_exact(SECTOR_SIZE).enumerate() {
            let expected = if runs.clone().any(|dirty| dirty == lba as u64) {
                lba as u8
            } else {
                0
            };
            assert_eq!(sector, &[expected; SECTOR_SIZE]);
        }
        drop(disk);
        std::fs::remove_file(path).unwrap();
    }
}
