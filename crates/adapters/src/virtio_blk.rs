//! VirtIO block commands over the same sector-store port as the PIO disk.
use crate::board::{SectorStore, SECTOR_SIZE};
use crate::virtio::Device;
use dcpu32_domain::ports::{BusError, Width};
use std::io;

const FLUSH: u64 = 1 << 9;
const READ_ONLY: u64 = 1 << 5;
const IOERR: u8 = 1;
const UNSUPP: u8 = 2;

pub(crate) struct Block {
    media: Box<dyn SectorStore>,
}

impl Block {
    pub(crate) fn new(media: Box<dyn SectorStore>) -> Self {
        Self { media }
    }

    pub(crate) fn flush(&mut self) -> io::Result<()> {
        self.media.flush()
    }

    fn execute(&mut self, input: &[u8], output: &mut [u8], features: u64) -> Result<(), u8> {
        let header = input.get(..16).ok_or(IOERR)?;
        let operation = u32::from_le_bytes(header[..4].try_into().unwrap());
        let sector = u64::from_le_bytes(header[8..16].try_into().unwrap());
        let payload = &input[16..];
        match operation {
            0 if payload.is_empty() && !output.is_empty() => {
                let (blocks, tail) = output.as_chunks_mut::<SECTOR_SIZE>();
                if !tail.is_empty() {
                    return Err(IOERR);
                }
                self.media.read_sectors(sector, blocks).map_err(|_| IOERR)
            }
            1 if !payload.is_empty() && output.is_empty() && !self.media.read_only() => {
                let (blocks, tail) = payload.as_chunks::<SECTOR_SIZE>();
                if !tail.is_empty() {
                    return Err(IOERR);
                }
                self.media
                    .write_sectors(sector, blocks)
                    .map_err(|_| IOERR)?;
                // Without negotiated flush support the device is write-through.
                if features & FLUSH == 0 {
                    self.flush().map_err(|_| IOERR)?;
                }
                Ok(())
            }
            4 if features & FLUSH == 0 => Err(UNSUPP),
            4 if sector == 0 && payload.is_empty() && output.is_empty() => {
                self.flush().map_err(|_| IOERR)
            }
            0 | 1 | 4 => Err(IOERR),
            _ => Err(UNSUPP),
        }
    }
}

impl Device for Block {
    const ID: u32 = 2;
    const QUEUES: usize = 1;

    fn features(&self) -> u64 {
        FLUSH | if self.media.read_only() { READ_ONLY } else { 0 }
    }

    fn reset(&mut self) {} // media and acknowledged cached writes survive driver reset

    fn read_config(&self, offset: u32, width: Width) -> Result<u32, BusError> {
        let capacity = self.media.sectors().to_le_bytes();
        let start = offset as usize;
        let size = width.bytes();
        let data = capacity
            .get(start..start.checked_add(size).ok_or(BusError)?)
            .ok_or(BusError)?;
        let mut word = [0; 4];
        word[..size].copy_from_slice(data);
        Ok(u32::from_le_bytes(word))
    }

    fn command(
        &mut self,
        queue: usize,
        request: &[u8],
        writable: usize,
        _: &[u8],
        _: usize,
        features: u64,
    ) -> Result<Option<Vec<u8>>, ()> {
        if queue != 0 || writable == 0 {
            return Err(());
        }
        let mut response = vec![0; writable];
        let (status, data) = response.split_last_mut().unwrap();
        if let Err(code) = self.execute(request, data, features) {
            *status = code;
        }
        Ok(Some(response))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::{MemoryDisk, Sector};
    use std::{cell::RefCell, rc::Rc};

    fn request(op: u32, sector: u64, data: &[u8]) -> Vec<u8> {
        let mut bytes = vec![0; 16];
        bytes[..4].copy_from_slice(&op.to_le_bytes());
        bytes[8..].copy_from_slice(&sector.to_le_bytes());
        bytes.extend_from_slice(data);
        bytes
    }

    fn send(d: &mut Block, op: u32, lba: u64, input: &[u8], output: usize) -> Vec<u8> {
        d.command(0, &request(op, lba, input), output, &[], 0, FLUSH)
            .unwrap()
            .unwrap()
    }

    #[test]
    fn config_multisector_io_status_and_read_only() {
        let mut disk = Block::new(Box::new(MemoryDisk::new(vec![0; 6 * 512], false).unwrap()));
        assert_eq!(disk.read_config(0, Width::Word), Ok(6));
        assert_eq!(disk.read_config(4, Width::Word), Ok(0));
        assert_eq!(disk.read_config(0, Width::Byte), Ok(6));
        assert!(disk.read_config(8, Width::Word).is_err());
        assert_eq!(disk.features(), FLUSH);
        let mut data = vec![0; 3 * 512];
        for (i, b) in data.iter_mut().enumerate() {
            *b = (i.wrapping_mul(71) ^ (i >> 8)) as u8;
        }
        assert_eq!(send(&mut disk, 1, 2, &data, 1), [0]);
        let mut expected = data.clone();
        expected.push(0);
        assert_eq!(send(&mut disk, 0, 2, &[], expected.len()), expected);
        let past_end = send(&mut disk, 0, 4, &[], expected.len());
        assert_eq!(past_end.len(), expected.len());
        assert_eq!(past_end.last(), Some(&IOERR));
        assert_eq!(send(&mut disk, 0, 0, &[], 2), [0, IOERR]);
        assert_eq!(send(&mut disk, 1, 4, &data, 1), [IOERR]);
        assert_eq!(send(&mut disk, 1, u64::MAX, &data, 1), [IOERR]);
        assert_eq!(send(&mut disk, 1, 2, &[91], 1), [IOERR]);
        assert_eq!(send(&mut disk, 0, 2, &[], expected.len()), expected);
        assert_eq!(send(&mut disk, 99, 0, &[], 1), [UNSUPP]);
        assert_eq!(send(&mut disk, 4, 0, &[], 1), [0]);
        let mut ro = Block::new(Box::new(MemoryDisk::new(data.clone(), true).unwrap()));
        assert_eq!(ro.features(), READ_ONLY | FLUSH);
        assert_eq!(send(&mut ro, 1, 0, &vec![0; 512], 1), [IOERR]);
        assert_eq!(send(&mut ro, 0, 0, &[], expected.len()), expected);
    }

    #[test]
    fn flush_policy_reaches_the_store_and_propagates_failures() {
        struct Store(Rc<RefCell<Vec<&'static str>>>);
        impl SectorStore for Store {
            fn sectors(&self) -> u64 {
                4
            }
            fn read_only(&self) -> bool {
                false
            }
            fn read_sector(&mut self, _: u64) -> io::Result<Sector> {
                Ok([0; 512])
            }
            fn write_sector(&mut self, _: u64, _: &Sector) -> io::Result<()> {
                self.0.borrow_mut().push("write");
                Ok(())
            }
            fn flush(&mut self) -> io::Result<()> {
                self.0.borrow_mut().push("flush");
                Err(io::Error::other("flush failed"))
            }
        }
        let log = Rc::new(RefCell::new(Vec::new()));
        let mut disk = Block::new(Box::new(Store(log.clone())));
        assert_eq!(send(&mut disk, 1, 0, &[4; 512], 1), [0]);
        disk.reset();
        assert_eq!(send(&mut disk, 4, 0, &[], 1), [IOERR]);
        assert_eq!(
            disk.command(0, &request(1, 1, &[5; 512]), 1, &[], 0, 0),
            Ok(Some(vec![IOERR]))
        );
        assert_eq!(&*log.borrow(), &["write", "flush", "write", "flush"]);
    }
}
