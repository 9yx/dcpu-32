//! Write a partition table for a newly created image containing one data volume.

use super::{crc32, BlockDevice, BASIC_DATA};
use crate::{EINVAL, EROFS};

const ALIGNMENT: u64 = 2048;
const GPT_ENTRIES: u32 = 128;
const GPT_ENTRY_BYTES: u32 = 128;
const GPT_TABLE_BLOCKS: u32 = GPT_ENTRIES * GPT_ENTRY_BYTES / 512;

#[derive(Clone, Copy)]
pub enum TableKind {
    Mbr,
    Gpt,
}

pub struct SinglePartition {
    kind: TableKind,
    units: u64,
    volume_blocks: u64,
    image_blocks: u64,
}

impl SinglePartition {
    pub fn new(kind: TableKind, volume_blocks: u64, sector_size: u32) -> Result<Self, u32> {
        if !matches!(sector_size, 512 | 1024 | 2048 | 4096)
            || volume_blocks == 0
            || volume_blocks % u64::from(sector_size / 512) != 0
        {
            return Err(EINVAL);
        }
        let units = u64::from(match kind {
            TableKind::Mbr => 1,
            TableKind::Gpt => sector_size / 512,
        });
        let trailer = match kind {
            TableKind::Mbr if volume_blocks <= u64::from(u32::MAX) => 0,
            TableKind::Mbr => return Err(EINVAL),
            TableKind::Gpt => u64::from(GPT_TABLE_BLOCKS) + units,
        };
        let image_blocks = volume_blocks
            .checked_add(ALIGNMENT + trailer)
            .ok_or(EINVAL)?;
        Ok(Self {
            kind,
            units,
            volume_blocks,
            image_blocks,
        })
    }

    pub fn start(&self) -> u64 {
        ALIGNMENT
    }

    pub fn image_blocks(&self) -> u64 {
        self.image_blocks
    }

    /// Publish a single-partition table on a new, exclusively held image.
    pub fn write<D: BlockDevice>(
        &self,
        device: &mut D,
        disk_guid: [u8; 16],
        partition_guid: [u8; 16],
    ) -> Result<(), u32> {
        if device.read_only() {
            return Err(EROFS);
        }
        if device.capacity() != self.image_blocks {
            return Err(EINVAL);
        }
        let mut mbr = [0; 512];
        let (kind, first, blocks) = match self.kind {
            TableKind::Mbr => (0x07, ALIGNMENT, self.volume_blocks),
            TableKind::Gpt => {
                if disk_guid == [0; 16] || partition_guid == [0; 16] || disk_guid == partition_guid
                {
                    return Err(EINVAL);
                }
                self.write_gpt(device, disk_guid, partition_guid)?;
                (0xee, 1, (self.image_blocks / self.units - 1).min(u64::from(u32::MAX)))
            }
        };
        let (first_chs, last_chs) = match self.kind {
            TableKind::Mbr => (chs(first), chs(first + blocks - 1)),
            TableKind::Gpt => ([0, 2, 0], [0xff; 3]),
        };
        mbr[447..450].copy_from_slice(&first_chs);
        mbr[450] = kind;
        mbr[451..454].copy_from_slice(&last_chs);
        mbr[454..458].copy_from_slice(&(first as u32).to_le_bytes());
        mbr[458..462].copy_from_slice(&(blocks as u32).to_le_bytes());
        mbr[510..].copy_from_slice(&[0x55, 0xaa]);
        device.write_sector(0, &mbr)?;
        device.flush()
    }

    fn write_gpt<D: BlockDevice>(
        &self,
        device: &mut D,
        disk_guid: [u8; 16],
        partition_guid: [u8; 16],
    ) -> Result<(), u32> {
        let last = self.image_blocks / self.units - 1;
        let first_data = ALIGNMENT / self.units;
        let last_data = first_data + (self.volume_blocks / self.units) - 1;
        let backup_table = last - u64::from(GPT_TABLE_BLOCKS) / self.units;
        let zero = [0; 512];
        let mut entry = [0; 512];
        entry[..16].copy_from_slice(&BASIC_DATA);
        entry[16..32].copy_from_slice(&partition_guid);
        entry[32..40].copy_from_slice(&first_data.to_le_bytes());
        entry[40..48].copy_from_slice(&last_data.to_le_bytes());
        for (field, unit) in entry[56..].chunks_exact_mut(2).zip("exFAT".encode_utf16()) {
            field.copy_from_slice(&unit.to_le_bytes());
        }
        let mut table_crc = crc32(!0, &entry);
        for _ in 1..GPT_TABLE_BLOCKS {
            table_crc = crc32(table_crc, &zero);
        }
        for (here, other, table) in [(last, 1, backup_table), (1, last, 2)] {
            let table_block = table * self.units;
            device.write_sector(table_block, &entry)?;
            for offset in 1..GPT_TABLE_BLOCKS {
                device.write_sector(table_block + u64::from(offset), &zero)?;
            }
            let mut header = [0; 512];
            header[..8].copy_from_slice(b"EFI PART");
            header[8..12].copy_from_slice(&0x0001_0000u32.to_le_bytes());
            header[12..16].copy_from_slice(&92u32.to_le_bytes());
            header[24..32].copy_from_slice(&here.to_le_bytes());
            header[32..40].copy_from_slice(&other.to_le_bytes());
            header[40..48].copy_from_slice(&first_data.to_le_bytes());
            header[48..56].copy_from_slice(&last_data.to_le_bytes());
            header[56..72].copy_from_slice(&disk_guid);
            header[72..80].copy_from_slice(&table.to_le_bytes());
            header[80..84].copy_from_slice(&GPT_ENTRIES.to_le_bytes());
            header[84..88].copy_from_slice(&GPT_ENTRY_BYTES.to_le_bytes());
            header[88..92].copy_from_slice(&(!table_crc).to_le_bytes());
            let header_crc = !crc32(!0, &header[..92]);
            header[16..20].copy_from_slice(&header_crc.to_le_bytes());
            let header_block = here * self.units;
            for offset in 1..self.units {
                device.write_sector(header_block + offset, &zero)?;
            }
            device.write_sector(header_block, &header)?;
            device.flush()?;
        }
        Ok(())
    }
}

fn chs(lba: u64) -> [u8; 3] {
    const TRACK: u64 = 63;
    const HEADS: u64 = 255;
    let cylinder = lba / (HEADS * TRACK);
    if cylinder > 1023 {
        return [0xfe, 0xff, 0xff];
    }
    [
        (lba / TRACK % HEADS) as u8,
        (lba % TRACK + 1) as u8 | ((cylinder >> 2) as u8 & 0xc0),
        cylinder as u8,
    ]
}
