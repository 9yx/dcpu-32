//! Partition discovery over the 512-byte device address space.

use super::BlockDevice;
use crate::{EINVAL, ENODEV, EROFS};

mod recovery;
pub use recovery::{named_gpt, repair_gpt, restore_primary_gpt, GptRepair};

mod writer;
pub use writer::{SinglePartition, TableKind};

const BLOCK: u64 = 512;
const BASIC_DATA: [u8; 16] = [
    0xa2, 0xa0, 0xd0, 0xeb, 0xe5, 0xb9, 0x33, 0x44, 0x87, 0xc0, 0x68, 0xb6, 0xb7, 0x26, 0x99, 0xc7,
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Partition {
    pub start: u64,
    pub blocks: u64,
    /// A backup GPT may predate a partitioning change.
    pub recovered: bool,
}

impl Partition {
    fn checked(start: u64, end: u64, capacity: u64, recovered: bool) -> Result<Self, u32> {
        if start == 0 || start >= end || end > capacity {
            return Err(EINVAL);
        }
        Ok(Self {
            start,
            blocks: end - start,
            recovered,
        })
    }

    fn overlaps(self, other: Self) -> bool {
        self.start < other.start + other.blocks && other.start < self.start + self.blocks
    }
}

/// Inspect a partition table and select the first matching data partition in
/// table order. Protective MBRs are handled only through GPT.
pub fn find<D: BlockDevice>(
    device: &mut D,
    mut matches: impl FnMut(&mut D, Partition) -> Result<bool, u32>,
) -> Result<Partition, u32> {
    if device.capacity() < 2 {
        return Err(ENODEV);
    }
    let mut sector = [0; 512];
    device.read_sector(0, &mut sector)?;
    if sector[510..] != [0x55, 0xaa] {
        return Err(ENODEV);
    }
    let entries = &sector[446..510];
    if protective_size(entries)?.is_some() {
        return find_gpt(device, &mut matches);
    }
    let mut primary = [None; 4];
    for (slot, entry) in primary.iter_mut().zip(entries.chunks_exact(16)) {
        if entry[4] == 0 {
            continue;
        }
        let start = u64::from(le32(entry, 8));
        let end = start + u64::from(le32(entry, 12));
        *slot = Some((
            entry[4],
            Partition::checked(start, end, device.capacity(), false)?,
        ));
    }
    for (index, &(_, partition)) in primary.iter().flatten().enumerate() {
        if primary
            .iter()
            .flatten()
            .skip(index + 1)
            .any(|&(_, next)| partition.overlaps(next))
        {
            return Err(EINVAL);
        }
    }
    for &(kind, partition) in primary.iter().flatten() {
        if kind == 0x07 && matches(device, partition)? {
            return Ok(partition);
        }
        if extended(kind) {
            if let Some(found) = find_logical(device, partition, &mut matches)? {
                return Ok(found);
            }
        }
    }
    Err(ENODEV)
}

fn protective_size(entries: &[u8]) -> Result<Option<u32>, u32> {
    let Some(protective) = entries.chunks_exact(16).find(|entry| entry[4] == 0xee) else {
        return Ok(None);
    };
    let size = le32(protective, 12);
    if le32(protective, 8) != 1
        || size == 0
        || entries
            .chunks_exact(16)
            .filter(|entry| entry[4] != 0)
            .count()
            != 1
    {
        return Err(EINVAL);
    }
    Ok(Some(size))
}

fn extended(kind: u8) -> bool {
    matches!(kind, 0x05 | 0x0f | 0x85)
}

fn find_logical<D: BlockDevice>(
    device: &mut D,
    container: Partition,
    matches: &mut impl FnMut(&mut D, Partition) -> Result<bool, u32>,
) -> Result<Option<Partition>, u32> {
    let start = container.start;
    let end = start + container.blocks;
    let mut current = start;
    let mut sector = [0; 512];
    // Traverse the entire chain even after a match so its extent cannot include
    // another EBR or overlap another logical volume. Brent detects cyclic links.
    let mut selected: Option<(u64, Partition)> = None;
    for pass in 0..2 {
        let mut anchor = start;
        let mut power = 1u64;
        let mut distance = 0u64;
        loop {
            if current < start || current >= end {
                return Err(EINVAL);
            }
            if pass == 1
                && selected.is_some_and(|(_, p)| {
                    p.start <= current && current < (p.start + p.blocks)
                })
            {
                return Err(EINVAL);
            }
            device.read_sector(current, &mut sector)?;
            if sector[510..] != [0x55, 0xaa] {
                return Err(EINVAL);
            }
            let entry = &sector[446..462];
            if entry[4] != 0 {
                let first = current + u64::from(le32(entry, 8));
                let last = first + u64::from(le32(entry, 12));
                if first <= current || last > end {
                    return Err(EINVAL);
                }
                let partition = Partition::checked(first, last, device.capacity(), false)?;
                if pass == 0
                    && selected.is_none()
                    && entry[4] == 0x07
                    && matches(device, partition)?
                {
                    selected = Some((current, partition));
                }
                if pass == 1
                    && selected.is_some_and(|(owner, p)| owner != current && p.overlaps(partition))
                {
                    return Err(EINVAL);
                }
            }
            let link = &sector[462..478];
            if link[4] == 0 {
                break;
            }
            if !extended(link[4]) {
                return Err(EINVAL);
            }
            current = start + u64::from(le32(link, 8));
            let link_blocks = u64::from(le32(link, 12));
            if link_blocks == 0 || current + link_blocks > end {
                return Err(EINVAL);
            }
            distance += 1;
            if current == anchor {
                return Err(EINVAL);
            }
            if distance == power {
                anchor = current;
                power *= 2;
                distance = 0;
            }
        }
        if selected.is_none() {
            return Ok(None);
        }
        current = start;
    }
    Ok(selected.map(|(_, partition)| partition))
}

struct Gpt {
    units: u64,
    first: u64,
    last: u64,
    table: u64,
    count: u32,
    entry_size: u32,
    table_crc: u32,
    backup: bool,
}

impl Gpt {
    fn verified<D: BlockDevice>(device: &mut D, units: u64, backup: bool) -> Result<Self, u32> {
        let gpt = Self::read(device, units, backup)?;
        gpt.check_crc(device)?;
        Ok(gpt)
    }

    fn read<D: BlockDevice>(device: &mut D, units: u64, backup: bool) -> Result<Self, u32> {
        let capacity = device.capacity();
        if capacity % units != 0 || capacity / units < 4 {
            return Err(ENODEV);
        }
        let last_lba = capacity / units - 1;
        let here = if backup { last_lba } else { 1 };
        let other = if backup { 1 } else { last_lba };
        let mut bytes = [0; 4096];
        let mut sector = [0; 512];
        device.read_sector(here * units, &mut sector)?;
        if &sector[..8] != b"EFI PART" {
            return Err(ENODEV);
        }
        let header_size = u64::from(le32(&sector, 12));
        if le32(&sector, 8) != 0x0001_0000
            || !(92..=units * BLOCK).contains(&header_size)
            || le32(&sector, 20) != 0
            || le64(&sector, 24) != here
            || le64(&sector, 32) != other
        {
            return Err(EINVAL);
        }

        let expected = le32(&sector, 16);
        let mut crc = !0;
        sector[16..20].fill(0);
        bytes[..512].copy_from_slice(&sector);
        for offset in 1..header_size.div_ceil(BLOCK) {
            device.read_sector(here * units + offset, &mut sector)?;
            let begin = offset as usize * 512;
            bytes[begin..begin + 512].copy_from_slice(&sector);
        }
        crc = crc32(crc, &bytes[..header_size as usize]);
        if !crc != expected {
            return Err(EINVAL);
        }

        let first = le64(&bytes, 40);
        let last = le64(&bytes, 48);
        let entries = le64(&bytes, 72);
        let count = le32(&bytes, 80);
        let entry_size = le32(&bytes, 84);
        if first < 2
            || first > last
            || last >= last_lba
            || count == 0
            || entry_size < 128
            || !entry_size.is_power_of_two()
        {
            return Err(EINVAL);
        }
        let size = u64::from(count) * u64::from(entry_size);
        let table_blocks = size.div_ceil(units * BLOCK);
        if first < 2 + table_blocks || last_lba - last <= table_blocks {
            return Err(EINVAL);
        }
        let end = entries.checked_add(table_blocks).ok_or(EINVAL)?;
        let placed = if backup {
            entries > last && end <= here
        } else {
            entries > here && end <= first
        };
        if !placed {
            return Err(EINVAL);
        }
        Ok(Self {
            units,
            first,
            last,
            table: entries * units,
            count,
            entry_size,
            table_crc: le32(&bytes, 88),
            backup,
        })
    }

    fn check_crc<D: BlockDevice>(&self, device: &mut D) -> Result<(), u32> {
        let size = u64::from(self.count) * u64::from(self.entry_size);
        let mut sector = [0; 512];
        let mut crc = !0;
        for offset in (0..size).step_by(512) {
            device.read_sector(self.table + offset / BLOCK, &mut sector)?;
            crc = crc32(crc, &sector[..(size - offset).min(BLOCK) as usize]);
        }
        if !crc != self.table_crc {
            return Err(EINVAL);
        }
        Ok(())
    }

    fn visit<D: BlockDevice>(
        &self,
        device: &mut D,
        mut visit: impl FnMut(&mut D, u32, &[u8], Partition) -> Result<(), u32>,
    ) -> Result<(), u32> {
        let mut sector = [0; 512];
        let mut loaded = u64::MAX;
        for index in 0..self.count {
            let offset = u64::from(index) * u64::from(self.entry_size);
            let lba = self.table + offset / BLOCK;
            if lba != loaded {
                device.read_sector(lba, &mut sector)?;
                loaded = lba;
            }
            let entry = &sector[(offset % BLOCK) as usize..];
            if entry[..16] == [0; 16] {
                continue;
            }
            let start = le64(entry, 32);
            let end = le64(entry, 40);
            if start < self.first || start > end || end > self.last {
                return Err(EINVAL);
            }
            let partition = Partition::checked(
                start * self.units,
                (end + 1) * self.units,
                device.capacity(),
                self.backup,
            )?;
            visit(device, index, &entry[..128], partition)?;
        }
        Ok(())
    }

    fn find<D: BlockDevice>(
        &self,
        device: &mut D,
        matches: &mut impl FnMut(&mut D, Partition) -> Result<bool, u32>,
    ) -> Result<Partition, u32> {
        let mut selected = None;
        self.visit(device, |device, index, entry, p| {
            if selected.is_none() && entry[..16] == BASIC_DATA && matches(device, p)? {
                selected = Some((index, p));
            }
            Ok(())
        })?;
        let (index, partition) = selected.ok_or(ENODEV)?;
        self.visit(device, |_, other_index, _, other| {
            if index != other_index && partition.overlaps(other) {
                return Err(EINVAL);
            }
            Ok(())
        })?;
        Ok(partition)
    }
}

fn find_gpt<D: BlockDevice>(
    device: &mut D,
    matches: &mut impl FnMut(&mut D, Partition) -> Result<bool, u32>,
) -> Result<Partition, u32> {
    let mut error = ENODEV;
    for backup in [false, true] {
        for units in [1, 2, 4, 8] {
            match Gpt::verified(device, units, backup) {
                Ok(gpt) => return gpt.find(device, matches),
                Err(err) if err != ENODEV && error == ENODEV => error = err,
                Err(_) => {}
            }
        }
    }
    Err(error)
}

fn crc32(mut crc: u32, bytes: &[u8]) -> u32 {
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    crc
}

fn le32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

fn le64(bytes: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(bytes[offset..offset + 8].try_into().unwrap())
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::*;
    use std::{vec, vec::Vec};

    struct Disk(Vec<[u8; 512]>);

    impl BlockDevice for Disk {
        fn capacity(&self) -> u64 {
            self.0.len() as u64
        }

        fn read_sector(&mut self, lba: u64, block: &mut [u8; 512]) -> Result<(), u32> {
            *block = self.0[lba as usize];
            Ok(())
        }
    }

    fn mbr_entry(disk: &mut Disk, lba: usize, slot: usize, kind: u8, start: u32, blocks: u32) {
        let sector = &mut disk.0[lba];
        sector[510..].copy_from_slice(&[0x55, 0xaa]);
        let entry = &mut sector[446 + slot * 16..][..16];
        entry[4] = kind;
        entry[8..12].copy_from_slice(&start.to_le_bytes());
        entry[12..].copy_from_slice(&blocks.to_le_bytes());
    }

    #[test]
    fn selects_logical_data_partition_and_rejects_cycle() {
        let mut disk = Disk(vec![[0; 512]; 240]);
        mbr_entry(&mut disk, 0, 0, 0x0f, 30, 200);
        mbr_entry(&mut disk, 30, 0, 0x83, 1, 30);
        mbr_entry(&mut disk, 30, 1, 0x0f, 60, 100);
        mbr_entry(&mut disk, 90, 0, 0x07, 3, 70);
        assert_eq!(
            find(&mut disk, |_, _| Ok(true)),
            Ok(Partition {
                start: 93,
                blocks: 70,
                recovered: false
            }),
        );
        mbr_entry(&mut disk, 90, 1, 0x0f, 0, 200);
        assert_eq!(find(&mut disk, |_, _| Ok(true)), Err(EINVAL));
    }

    #[test]
    fn refuses_to_probe_overlapping_primary_partitions() {
        let mut disk = Disk(vec![[0; 512]; 80]);
        mbr_entry(&mut disk, 0, 0, 0x07, 10, 40);
        mbr_entry(&mut disk, 0, 1, 0x83, 45, 12);
        assert_eq!(
            find(&mut disk, |_, _| panic!("overlapping partition")),
            Err(EINVAL)
        );
    }

    #[test]
    fn gpt_uses_ieee_crc32() {
        assert_eq!(!crc32(!0, b"123456789"), 0xcbf4_3926);
    }
}
