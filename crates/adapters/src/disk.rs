//! Host implementations of the sector store used by the PIO device.
use crate::board::{Sector, SectorStore, SECTOR_SIZE};
use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

pub struct MemoryDisk {
    image: Vec<u8>,
    read_only: bool,
}

fn geometry(bytes: u64) -> io::Result<u32> {
    let sectors = bytes / SECTOR_SIZE as u64;
    if bytes == 0 || bytes % SECTOR_SIZE as u64 != 0 || sectors > u32::MAX.into() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "disk image must contain 1..=4294967295 complete sectors",
        ));
    }
    Ok(sectors as u32)
}

impl MemoryDisk {
    pub fn new(image: Vec<u8>, read_only: bool) -> Result<Self, String> {
        geometry(image.len() as u64).map_err(|e| e.to_string())?;
        Ok(Self { image, read_only })
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.image
    }

    fn offset(&self, lba: u32) -> io::Result<usize> {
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
    fn sectors(&self) -> u32 {
        (self.image.len() / SECTOR_SIZE) as u32
    }
    fn read_only(&self) -> bool {
        self.read_only
    }

    fn read_sector(&mut self, lba: u32) -> io::Result<Sector> {
        let start = self.offset(lba)?;
        Ok(self.image[start..start + SECTOR_SIZE].try_into().unwrap())
    }

    fn write_sector(&mut self, lba: u32, data: &Sector) -> io::Result<()> {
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
    sectors: u32,
    read_only: bool,
    dirty: BTreeMap<u32, Sector>,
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

    fn check_lba(&self, lba: u32) -> io::Result<()> {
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
    fn sectors(&self) -> u32 {
        self.sectors
    }
    fn read_only(&self) -> bool {
        self.read_only
    }

    fn read_sector(&mut self, lba: u32) -> io::Result<Sector> {
        self.check_lba(lba)?;
        if let Some(data) = self.dirty.get(&lba) {
            return Ok(*data);
        }
        self.file
            .seek(SeekFrom::Start(u64::from(lba) * SECTOR_SIZE as u64))?;
        let mut data = [0; SECTOR_SIZE];
        self.file.read_exact(&mut data)?;
        Ok(data)
    }
    fn write_sector(&mut self, lba: u32, data: &Sector) -> io::Result<()> {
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
        for (&lba, data) in &self.dirty {
            self.file
                .seek(SeekFrom::Start(u64::from(lba) * SECTOR_SIZE as u64))?;
            self.file.write_all(data)?;
        }
        self.file.sync_data()?;
        self.dirty.clear();
        Ok(())
    }
}
