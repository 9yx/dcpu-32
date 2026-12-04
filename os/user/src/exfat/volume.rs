use crate::{
    block::{partition, BlockDevice},
    EINVAL, EIO, ENODEV, EROFS,
};

const BLOCK: usize = 512;
const BOOT_SECTORS: u64 = 12;
const MAX_CLUSTERS: u32 = 0xffff_fff5;
pub(super) const END_OF_CHAIN: u32 = u32::MAX;
pub(super) const BAD_CLUSTER: u32 = 0xffff_fff7;

/// Bytes supplied either by a regular write or by a bounded copy from a mapping.
#[derive(Clone, Copy)]
pub(crate) enum WriteData<'a> {
    Bytes(&'a [u8]),
    Reader {
        len: usize,
        copy: &'a dyn Fn(usize, &mut [u8]),
    },
}

impl WriteData<'_> {
    pub(crate) fn len(self) -> usize {
        match self {
            Self::Bytes(bytes) => bytes.len(),
            Self::Reader { len, .. } => len,
        }
    }

    pub(crate) fn is_empty(self) -> bool {
        self.len() == 0
    }

    pub(super) fn copy_into(self, offset: usize, output: &mut [u8]) {
        match self {
            Self::Bytes(bytes) => output.copy_from_slice(&bytes[offset..][..output.len()]),
            Self::Reader { copy, .. } => copy(offset, output),
        }
    }
}

pub(super) fn le16(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes(bytes[offset..][..2].try_into().unwrap())
}

pub(super) fn le32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..][..4].try_into().unwrap())
}

pub(super) fn le64(bytes: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(bytes[offset..][..8].try_into().unwrap())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Geometry {
    pub sector_shift: u8,
    pub cluster_shift: u8,
    pub cluster_count: u32,
    pub root_cluster: u32,
    pub serial: u32,
    pub active_fat: u8,
    pub fat_count: u8,
    pub revision: u16,
    pub flags: u16,
    pub from_backup: bool,
    fat_start: u64,
    fat_blocks: u64,
    heap_start: u64,
}

impl Geometry {
    fn parse(block: &[u8; BLOCK], start: u64, limit: u64, backup: bool) -> Result<Self, u32> {
        check_signature(block)?;
        let sector_shift = block[108];
        let sectors_per_cluster_shift = block[109];
        let fat_count = block[110];
        let revision = le16(block, 104);
        if !(9..=12).contains(&sector_shift)
            || sectors_per_cluster_shift > 25 - sector_shift
            || !(1..=2).contains(&fat_count)
            || revision >> 8 != 1
            || revision as u8 > 99
        {
            return Err(EINVAL);
        }
        let blocks_per_sector = 1u64 << (sector_shift - 9);
        let volume_length = le64(block, 72);
        if volume_length < 1 << (20 - sector_shift)
            || volume_length > (limit - start) / blocks_per_sector
        {
            return Err(EINVAL);
        }
        let fat_offset = u64::from(le32(block, 80));
        let fat_length = u64::from(le32(block, 84));
        let heap_offset = u64::from(le32(block, 88));
        let cluster_count = le32(block, 92);
        let root_cluster = le32(block, 96);
        if fat_offset < (2 * BOOT_SECTORS)
            || fat_offset + fat_length * u64::from(fat_count) > heap_offset
            || fat_length << sector_shift < (u64::from(cluster_count) + 2) * 4
            || !(1..=MAX_CLUSTERS).contains(&cluster_count)
            || !(2..=cluster_count + 1).contains(&root_cluster)
            || heap_offset >= volume_length
            || u64::from(cluster_count)
                != ((volume_length - heap_offset) >> sectors_per_cluster_shift)
                    .min(u64::from(MAX_CLUSTERS))
            || (!backup && block[112] > 100 && block[112] != 255)
        {
            return Err(EINVAL);
        }
        let flags = if backup { 0 } else { le16(block, 106) };
        let active_fat = (flags & 1) as u8;
        if active_fat >= fat_count {
            return Err(EINVAL);
        }
        Ok(Self {
            sector_shift,
            cluster_shift: sector_shift + sectors_per_cluster_shift,
            cluster_count,
            root_cluster,
            serial: le32(block, 100),
            active_fat,
            fat_count,
            revision,
            flags,
            from_backup: backup,
            fat_start: start
                + ((fat_offset + fat_length * u64::from(active_fat)) * blocks_per_sector),
            fat_blocks: fat_length * blocks_per_sector,
            heap_start: start + heap_offset * blocks_per_sector,
        })
    }

    fn check_cluster(self, cluster: u32) -> Result<(), u32> {
        if (2..=self.cluster_count + 1).contains(&cluster) {
            Ok(())
        } else {
            Err(EIO)
        }
    }

    fn block_in_cluster(self, cluster: u32, offset: usize) -> u64 {
        self.heap_start + (u64::from(cluster - 2) << (self.cluster_shift - 9)) + (offset / BLOCK) as u64
    }

    pub fn cluster_size(self) -> u32 {
        1 << self.cluster_shift
    }
}

fn check_signature(block: &[u8; BLOCK]) -> Result<(), u32> {
    if &block[3..11] != b"EXFAT   " {
        return Err(ENODEV);
    }
    if block[..3] != [0xeb, 0x76, 0x90]
        || block[11..64].iter().any(|&byte| byte != 0)
        || le16(block, 510) != 0xaa55
    {
        return Err(EINVAL);
    }
    Ok(())
}

fn boot_region<D: BlockDevice>(
    disk: &mut D,
    volume: u64,
    limit: u64,
    start: u64,
    shift: u8,
    backup: bool,
) -> Result<Geometry, u32> {
    let blocks = 1u64 << (shift - 9);
    if limit - start < BOOT_SECTORS * blocks {
        return Err(EINVAL);
    }
    let mut block = [0; BLOCK];
    disk.read_sector(start, &mut block)?;
    let geometry = Geometry::parse(&block, volume, limit, backup)?;
    if geometry.sector_shift != shift {
        return Err(EINVAL);
    }
    let mut checksum = 0u32;
    let checksum_start = (BOOT_SECTORS - 1) * blocks;
    for block_index in 0..checksum_start {
        if block_index != 0 {
            disk.read_sector(start + block_index, &mut block)?;
        }
        let sector = block_index / blocks;
        if (1..=8).contains(&sector)
            && block_index % blocks == blocks - 1
            && le32(&block, BLOCK - 4) != 0xaa55_0000
        {
            return Err(EINVAL);
        }
        for (index, byte) in block.iter().copied().enumerate() {
            if block_index != 0 || !matches!(index, 106 | 107 | 112) {
                checksum = checksum.rotate_right(1).wrapping_add(u32::from(byte));
            }
        }
    }
    for block_index in checksum_start..BOOT_SECTORS * blocks {
        disk.read_sector(start + block_index, &mut block)?;
        if block
            .chunks_exact(4)
            .any(|word| word != checksum.to_le_bytes())
        {
            return Err(EINVAL);
        }
    }
    Ok(geometry)
}

/// Restore a damaged primary boot region from a validated exFAT backup.
/// This offline operation retains a dirty flag until allocation is checked.
pub fn restore_primary_boot<D: BlockDevice>(
    disk: &mut D,
    start: u64,
    blocks: u64,
) -> Result<bool, u32> {
    if disk.read_only() {
        return Err(EROFS);
    }
    let geometry = Volume::<D>::probe_boot(disk, start, blocks, true)?;
    restore_boot_region(disk, start, geometry)
}

/// Restore the first exFAT volume on an offline raw or partitioned image.
pub fn restore_disk_primary_boot<D: BlockDevice>(disk: &mut D) -> Result<bool, u32> {
    let (geometry, selected) = boot_repair_target(disk)?;
    restore_boot_region(disk, selected.start, geometry)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BootRepair {
    Primary,
    Backup,
    None,
}

/// Repair a boot region of the first exFAT volume on an offline image.
pub fn repair_disk_boot<D: BlockDevice>(disk: &mut D) -> Result<BootRepair, u32> {
    let (geometry, selected) = boot_repair_target(disk)?;
    if geometry.from_backup {
        restore_boot_region(disk, selected.start, geometry)?;
        return Ok(BootRepair::Primary);
    }
    repair_backup_boot(disk, selected, geometry)
}

fn boot_repair_target<D: BlockDevice>(
    disk: &mut D,
) -> Result<(Geometry, partition::Partition), u32> {
    if disk.read_only() {
        return Err(EROFS);
    }
    let (geometry, selected) = Volume::<D>::select_volume(disk, true)?;
    if selected.recovered {
        return Err(EROFS);
    }
    Ok((geometry, selected))
}

fn repair_backup_boot<D: BlockDevice>(
    disk: &mut D,
    selected: partition::Partition,
    geometry: Geometry,
) -> Result<BootRepair, u32> {
    let start = selected.start;
    let region_blocks = BOOT_SECTORS << (geometry.sector_shift - 9);
    let backup = start + region_blocks;
    let mut primary = [0; BLOCK];
    disk.read_sector(start, &mut primary)?;
    match boot_region(
        disk,
        start,
        start + selected.blocks,
        backup,
        geometry.sector_shift,
        true,
    ) {
        Ok(_) => {
            let mut block = [0; BLOCK];
            disk.read_sector(backup, &mut block)?;
            if primary[64..106] == block[64..106] && primary[108..111] == block[108..111] {
                return Ok(BootRepair::None);
            }
        }
        Err(EINVAL | ENODEV) => {}
        Err(error) => return Err(error),
    }
    disk.write_sector(backup, &[0; BLOCK])?;
    disk.flush()?;
    copy_boot_body(disk, start, backup, region_blocks)?;
    // The backup does not carry current allocation state.
    primary[106..108].fill(0);
    primary[112] = 255;
    disk.write_sector(backup, &primary)?;
    disk.flush()?;
    Ok(BootRepair::Backup)
}

fn restore_boot_region<D: BlockDevice>(
    disk: &mut D,
    start: u64,
    geometry: Geometry,
) -> Result<bool, u32> {
    if !geometry.from_backup {
        return Ok(false);
    }
    let region_blocks = BOOT_SECTORS << (geometry.sector_shift - 9);
    let backup = start + region_blocks;
    let mut block = [0; BLOCK];
    let mut keep_primary = false;
    if geometry.fat_count == 2 {
        let mut saved = [0; BLOCK];
        disk.read_sector(start, &mut block)?;
        if block == [0; BLOCK] {
            verify_equal_texfat_pairs(disk, start, geometry)?;
        } else {
            disk.read_sector(backup, &mut saved)?;
            if block[..106] != saved[..106]
                || block[108..112] != saved[108..112]
                || block[113..] != saved[113..]
            {
                return Err(EINVAL);
            }
            // Preserve the current selector and durably mark the volume dirty
            // before repairing the rest of the region.
            let flags = le16(&block, 106) | 2;
            block[106..108].copy_from_slice(&flags.to_le_bytes());
            block[112] = 255;
            keep_primary = true;
        }
    }
    if keep_primary || geometry.fat_count == 1 {
        disk.write_sector(start, &block)?;
        disk.flush()?;
    }
    copy_boot_body(disk, backup, start, region_blocks)?;
    if keep_primary {
        return Ok(true);
    }
    disk.read_sector(backup, &mut block)?;
    block[106..108].copy_from_slice(&2u16.to_le_bytes());
    block[112] = 255;
    disk.write_sector(start, &block)?;
    disk.flush()?;
    Ok(true)
}

fn copy_boot_body<D: BlockDevice>(
    disk: &mut D,
    source: u64,
    destination: u64,
    blocks: u64,
) -> Result<(), u32> {
    let mut block = [0; BLOCK];
    for offset in 1..blocks {
        disk.read_sector(source + offset, &mut block)?;
        disk.write_sector(destination + offset, &block)?;
    }
    disk.flush()
}

fn verify_equal_texfat_pairs<D: BlockDevice>(
    disk: &mut D,
    start: u64,
    geometry: Geometry,
) -> Result<(), u32> {
    let mut first = [0; BLOCK];
    let mut second = [0; BLOCK];
    for offset in 0..geometry.fat_blocks {
        let lba = geometry.fat_start + offset;
        disk.read_sector(lba, &mut first)?;
        disk.read_sector(lba + geometry.fat_blocks, &mut second)?;
        if first != second {
            return Err(EINVAL);
        }
    }

    let mut volume = Volume::with_geometry(disk, geometry, start, true);
    let [Some(first_bitmap), Some(second_bitmap)] =
        super::directory::read_system_files(&mut volume)?.bitmaps
    else {
        return Err(EIO);
    };
    let bytes = u64::from(geometry.cluster_count).div_ceil(8);
    let mut tails = [0; 2];
    for (bitmap, tail) in [first_bitmap, second_bitmap].into_iter().zip(&mut tails) {
        if bitmap.data_length < bytes {
            return Err(EIO);
        }
        volume.validate_stream(bitmap)?;
        *tail = volume.cluster_at(bitmap, volume.stream_clusters(bitmap)? - 1)?;
    }
    if tails[0] == tails[1] {
        return Err(EIO);
    }
    for offset in (0..bytes).step_by(BLOCK) {
        let len = (bytes - offset).min(BLOCK as u64) as usize;
        let first = &mut first[..len];
        let second = &mut second[..len];
        if volume.read(first_bitmap, offset, first)? != len
            || volume.read(second_bitmap, offset, second)? != len
        {
            return Err(EIO);
        }
        let remaining = geometry.cluster_count % 8;
        if offset + len as u64 == bytes && remaining != 0 {
            let mask = (1 << remaining) - 1;
            first[len - 1] &= mask;
            second[len - 1] &= mask;
        }
        if first != second {
            return Err(EINVAL);
        }
    }
    Ok(())
}

/// Allocation information shared by files, directories and system streams.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Stream {
    pub first_cluster: u32,
    pub data_length: u64,
    pub valid_data_length: u64,
    pub contiguous: bool,
}

pub struct Volume<D> {
    disk: D,
    geometry: Geometry,
    start: u64,
    write_blocked: bool,
}

impl<D: BlockDevice> Volume<D> {
    /// Mount a volume at the specified 512-byte LBA, within its partition.
    pub fn mount(mut disk: D, start: u64, blocks: u64) -> Result<Self, u32> {
        let geometry = Self::probe(&mut disk, start, blocks)?;
        Ok(Self::with_geometry(disk, geometry, start, false))
    }

    pub(super) fn mount_disk(mut disk: D) -> Result<Self, u32> {
        let (geometry, selected) = Self::select_volume(&mut disk, false)?;
        Ok(Self::with_geometry(
            disk,
            geometry,
            selected.start,
            selected.recovered,
        ))
    }

    /// Open the first exFAT volume for offline repair, within its verified extent.
    pub fn mount_disk_for_repair(disk: D) -> Result<Self, u32> {
        if disk.read_only() {
            return Err(EROFS);
        }
        Self::mount_disk_for_inspection(disk)
    }

    /// Open the first exFAT volume on an image with authoritative boot metadata.
    pub fn mount_disk_for_inspection(mut disk: D) -> Result<Self, u32> {
        let (geometry, selected) = Self::select_volume(&mut disk, false)?;
        if selected.recovered || geometry.from_backup {
            return Err(EROFS);
        }
        Ok(Self::with_geometry(disk, geometry, selected.start, false))
    }

    fn select_volume(
        disk: &mut D,
        allow_texfat_backup: bool,
    ) -> Result<(Geometry, partition::Partition), u32> {
        let blocks = disk.capacity();
        match Self::probe_boot(disk, 0, blocks, allow_texfat_backup) {
            Ok(geometry) => {
                return Ok((
                    geometry,
                    partition::Partition {
                        start: 0,
                        blocks,
                        recovered: false,
                    },
                ))
            }
            Err(ENODEV) => (),
            Err(error) => return Err(error),
        }

        let mut geometry = None;
        let selected = partition::find(disk, |disk, p| {
            match Self::probe_boot(disk, p.start, p.blocks, allow_texfat_backup) {
                Ok(found) => {
                    geometry = Some(found);
                    Ok(true)
                }
                Err(ENODEV) => Ok(false),
                Err(error) => Err(error),
            }
        })?;
        Ok((geometry.ok_or(ENODEV)?, selected))
    }

    fn with_geometry(disk: D, geometry: Geometry, start: u64, readonly: bool) -> Self {
        let write_blocked = readonly || geometry.flags & 6 != 0;
        Self {
            disk,
            geometry,
            start,
            write_blocked,
        }
    }

    pub fn probe(disk: &mut D, start: u64, blocks: u64) -> Result<Geometry, u32> {
        Self::probe_boot(disk, start, blocks, false)
    }

    fn probe_boot(
        disk: &mut D,
        start: u64,
        blocks: u64,
        allow_texfat_backup: bool,
    ) -> Result<Geometry, u32> {
        let limit = start.checked_add(blocks).ok_or(EINVAL)?;
        if limit > disk.capacity() {
            return Err(EINVAL);
        }
        if blocks < BOOT_SECTORS * 2 {
            return Err(ENODEV);
        }
        let mut first = [0; BLOCK];
        disk.read_sector(start, &mut first)?;
        let main = if (9..=12).contains(&first[108]) {
            boot_region(disk, start, limit, start, first[108], false)
        } else if &first[3..11] == b"EXFAT   " {
            Err(EINVAL)
        } else {
            Err(ENODEV)
        };
        if main.is_ok() {
            return main;
        }
        let mut error = main.unwrap_err();
        for shift in 9..=12 {
            let region_size = BOOT_SECTORS << (shift - 9);
            if blocks >= region_size * 2 {
                match boot_region(disk, start, limit, start + region_size, shift, true) {
                    Ok(geometry) if geometry.fat_count == 1 || allow_texfat_backup => {
                        return Ok(geometry);
                    }
                    // A mount cannot select the active pair from stale flags.
                    Ok(_) if error == ENODEV => error = EINVAL,
                    Ok(_) => {}
                    Err(err) if error == ENODEV && err != ENODEV => error = err,
                    Err(_) => {}
                }
            }
        }
        Err(error)
    }

    pub fn geometry(&self) -> Geometry {
        self.geometry
    }

    pub(super) fn fat_next(&mut self, cluster: u32) -> Result<Option<u32>, u32> {
        self.fat_next_at(self.geometry.fat_start, cluster)
    }

    pub(super) fn inactive_fat_next(&mut self, cluster: u32) -> Result<Option<u32>, u32> {
        self.fat_next_at(self.inactive_fat_start(), cluster)
    }

    fn fat_next_at(&mut self, start: u64, cluster: u32) -> Result<Option<u32>, u32> {
        let next = self.fat_entry_at(start, cluster)?;
        if next == END_OF_CHAIN {
            Ok(None)
        } else {
            self.geometry.check_cluster(next)?;
            Ok(Some(next))
        }
    }

    pub(super) fn fat_entry(&mut self, cluster: u32) -> Result<u32, u32> {
        self.fat_entry_at(self.geometry.fat_start, cluster)
    }

    fn fat_entry_at(&mut self, start: u64, cluster: u32) -> Result<u32, u32> {
        self.geometry.check_cluster(cluster)?;
        let index = u64::from(cluster) * 4;
        let mut block = [0; BLOCK];
        let lba = start + index / BLOCK as u64;
        self.disk.read_sector(lba, &mut block)?;
        Ok(le32(&block, (index % BLOCK as u64) as usize))
    }

    pub(super) fn stream_clusters(&self, stream: Stream) -> Result<u32, u32> {
        let clusters = stream
            .data_length
            .div_ceil(u64::from(self.geometry.cluster_size()));
        if stream.valid_data_length > stream.data_length
            || clusters > u64::from(self.geometry.cluster_count)
            || (clusters == 0) != (stream.first_cluster == 0)
        {
            return Err(EIO);
        }
        if clusters != 0 {
            self.geometry.check_cluster(stream.first_cluster)?;
            if stream.contiguous
                && u64::from(stream.first_cluster) + clusters - 1
                    > u64::from(self.geometry.cluster_count) + 1
            {
                return Err(EIO);
            }
        }
        Ok(clusters as u32)
    }

    /// Determine a FAT-chained directory length or validate a known stream.
    pub(super) fn chain_length(&mut self, first: u32, max_clusters: u32) -> Result<u32, u32> {
        let mut cluster = first;
        for count in 1..=max_clusters.min(self.geometry.cluster_count) {
            match self.fat_next(cluster)? {
                Some(next) => cluster = next,
                None => return Ok(count),
            }
        }
        Err(EIO)
    }

    pub fn validate_stream(&mut self, stream: Stream) -> Result<(), u32> {
        let expected = self.stream_clusters(stream)?;
        if expected != 0
            && !stream.contiguous
            && self.chain_length(stream.first_cluster, expected)? != expected
        {
            return Err(EIO);
        }
        Ok(())
    }

    pub fn read_only(&self) -> bool {
        self.disk.read_only()
            || self.geometry.from_backup
            || self.geometry.revision != 0x0100
            || self.geometry.fat_count != 1
            || self.write_blocked
    }

    pub(super) fn permits_texfat_update(&self) -> bool {
        self.geometry.fat_count == 2
            && self.geometry.revision == 0x0100
            && !self.geometry.from_backup
            && !self.write_blocked
            && !self.disk.read_only()
    }

    pub(super) fn freeze(&mut self) {
        self.write_blocked = true;
    }

    pub(super) fn begin_offline_repair(&mut self) -> Result<bool, u32> {
        if self.geometry.flags & 4 != 0
            || self.geometry.from_backup
            || self.geometry.revision != 0x0100
            || self.geometry.fat_count != 1
            || self.disk.read_only()
        {
            return Err(EROFS);
        }
        let dirty = self.geometry.flags & 2 != 0;
        self.write_blocked = false;
        self.begin_update()?;
        Ok(dirty)
    }

    fn inactive_fat_start(&self) -> u64 {
        if self.geometry.active_fat == 0 {
            self.geometry.fat_start + self.geometry.fat_blocks
        } else {
            self.geometry.fat_start - self.geometry.fat_blocks
        }
    }

    // None means the destination needs its chain from the inactive FAT.
    pub(super) fn texfat_bitmap_destination(
        &mut self,
        mut stream: Stream,
    ) -> Result<Option<Stream>, u32> {
        let count = self.stream_clusters(stream)?;
        if count == 0 {
            return Err(EIO);
        }
        if count > 1 {
            let mut cluster = stream.first_cluster;
            let mut checkpoint = cluster;
            let mut checkpoint_interval = 1u32;
            let mut since_checkpoint = 0;
            for index in 0..count {
                let next = self.fat_entry(cluster)?;
                if index + 1 == count {
                    if next == END_OF_CHAIN {
                        return Ok(Some(stream));
                    }
                    break;
                }
                if self.geometry.check_cluster(next).is_err() || next == checkpoint {
                    break;
                }
                // Check for cycles with exponentially spaced checkpoints.
                since_checkpoint += 1;
                if since_checkpoint == checkpoint_interval {
                    checkpoint = next;
                    checkpoint_interval = checkpoint_interval.saturating_mul(2);
                    since_checkpoint = 0;
                }
                cluster = next;
            }
        }

        // A single cluster is located by its directory entry. For a longer
        // fallback extent confirm every link in the other FAT before using it.
        stream.contiguous = true;
        if self.stream_clusters(stream).is_err() {
            return Ok(None);
        }
        let last = stream.first_cluster + count - 1;
        let inactive = self.inactive_fat_start();
        for cluster in stream.first_cluster..=last {
            let expected = if cluster == last {
                END_OF_CHAIN
            } else {
                cluster + 1
            };
            if count > 1 && self.fat_entry_at(inactive, cluster)? != expected {
                return Ok(None);
            }
            if self.fat_entry(cluster)? == BAD_CLUSTER {
                if count > 1 {
                    return Ok(None);
                }
                return Err(EIO);
            }
        }
        Ok(Some(stream))
    }

    // The caller must prove both bitmap allocations are disjoint from all
    // other live streams and that the destination is already allocated.
    pub(super) fn stage_texfat_pair(
        &mut self,
        source: Stream,
        target: Stream,
        preserve: &[u8],
    ) -> Result<(), u32> {
        if self.geometry.flags & 4 != 0
            || self.geometry.from_backup
            || self.geometry.revision != 0x0100
            || self.geometry.fat_count != 2
            || self.disk.read_only()
        {
            return Err(EROFS);
        }
        if self.geometry.flags & 8 != 0 {
            self.write_flags(self.geometry.flags & !8, None)?;
            self.flush()?;
        }
        let mut block = [0; BLOCK];
        let mut old = [0; BLOCK];
        let inactive = self.inactive_fat_start();
        let first = u64::from(target.first_cluster);
        let end = first + u64::from(self.stream_clusters(target)?);
        for offset in 0..self.geometry.fat_blocks {
            self.disk
                .read_sector(self.geometry.fat_start + offset, &mut block)?;
            if !preserve.is_empty() {
                let sector_first = offset * (BLOCK / 4) as u64;
                let mut loaded = false;
                for (index, entry) in block.chunks_exact_mut(4).enumerate() {
                    let cluster = sector_first + index as u64;
                    if let Some(bit) = cluster.checked_sub(2) {
                        if preserve
                            .get((bit / 8) as usize)
                            .is_some_and(|byte| byte & (1 << (bit % 8)) != 0)
                        {
                            if !loaded {
                                self.disk.read_sector(inactive + offset, &mut old)?;
                                loaded = true;
                            }
                            entry.copy_from_slice(&old[index * 4..][..4]);
                        }
                    }
                }
            } else if target.contiguous {
                // Preserve the destination links in the same sector write
                // as the copy, so a failed staging attempt can be retried.
                let entries = (BLOCK / 4) as u64;
                let sector_first = offset * entries;
                for cluster in first.max(sector_first)..end.min(sector_first + entries) {
                    let next = if cluster + 1 == end {
                        END_OF_CHAIN
                    } else {
                        cluster as u32 + 1
                    };
                    let at = ((cluster - sector_first) * 4) as usize;
                    block[at..at + 4].copy_from_slice(&next.to_le_bytes());
                }
            }
            self.disk.write_sector(inactive + offset, &block)?;
        }
        let mut offset = 0;
        while offset < source.data_length {
            let count = self.read(source, offset, &mut block)?;
            self.write_inactive_bitmap(target, offset, &block[..count])?;
            offset += count as u64;
        }
        Ok(())
    }

    pub(super) fn with_inactive_fat<T>(
        &mut self,
        operation: impl FnOnce(&mut Self) -> Result<T, u32>,
    ) -> Result<T, u32> {
        let active = self.geometry.fat_start;
        self.geometry.fat_start = self.inactive_fat_start();
        let result = operation(self);
        self.geometry.fat_start = active;
        result
    }

    pub(super) fn write_inactive_bitmap(
        &mut self,
        bitmap: Stream,
        offset: u64,
        data: &[u8],
    ) -> Result<(), u32> {
        self.with_inactive_fat(|volume| {
            volume.write_bytes(bitmap, offset, data.len() as u64, Some(data))
        })
    }

    pub(super) fn mark_inactive_cluster(
        &mut self,
        bitmap: Stream,
        cluster: u32,
        used: bool,
    ) -> Result<(), u32> {
        self.with_inactive_fat(|volume| volume.mark_cluster(bitmap, cluster, used))
    }

    pub(super) fn publish_texfat_pair(&mut self, keep_dirty: bool) -> Result<(), u32> {
        self.flush()?;
        let active_start = self.inactive_fat_start();
        // ActiveFat and PercentInUse are excluded from the boot checksum.
        let flags = ((self.geometry.flags ^ 1) & !(2 | 8)) | (u16::from(keep_dirty) << 1);
        self.write_flags(flags, Some(255))?;
        self.geometry.active_fat ^= 1;
        self.geometry.fat_start = active_start;
        self.flush()?;
        self.write_blocked = false;
        Ok(())
    }

    pub(super) fn begin_update(&mut self) -> Result<(), u32> {
        if self.read_only() {
            return Err(EROFS);
        }
        self.mark_dirty(Some(255))
    }

    pub(super) fn begin_directory_update(&mut self) -> Result<(), u32> {
        if self.read_only() && !self.permits_texfat_update() {
            return Err(EROFS);
        }
        self.mark_dirty(None)
    }

    pub(super) fn begin_offline_directory_repair(&mut self) -> Result<bool, u32> {
        if self.geometry.from_backup
            || self.geometry.revision != 0x0100
            || self.geometry.flags & 4 != 0
            || self.disk.read_only()
        {
            return Err(EROFS);
        }
        let keep_dirty = self.geometry.flags & 2 != 0;
        self.mark_dirty(None)?;
        Ok(keep_dirty)
    }

    fn mark_dirty(&mut self, usage: Option<u8>) -> Result<(), u32> {
        self.write_blocked = true;
        if self.geometry.flags & 2 != 0 {
            return Ok(());
        }
        // Legacy ClearToZero needs clearing before any other change. PercentInUse
        // becomes unknown rather than publishing a stale utilization percentage.
        self.write_flags((self.geometry.flags | 2) & !8, usage)?;
        self.flush()
    }

    pub(super) fn finish_update(&mut self, keep_dirty: bool) -> Result<(), u32> {
        self.flush()?;
        if !keep_dirty {
            self.write_flags(self.geometry.flags & !2, None)?;
            self.flush()?;
        }
        self.write_blocked = false;
        Ok(())
    }

    pub(super) fn scan_unowned_clusters(
        &mut self,
        bitmap: Stream,
        claimed: &[u8],
        mut orphan: impl FnMut(u32) -> Result<(), u32>,
    ) -> Result<(), u32> {
        const ENTRIES_PER_BLOCK: u32 = (BLOCK / 4) as u32;
        let mut fat = [0; BLOCK];
        let mut bits = [0; BLOCK];
        self.disk.read_sector(self.geometry.fat_start, &mut fat)?;
        for index in 0..self.geometry.cluster_count {
            let cluster = index + 2;
            if cluster % ENTRIES_PER_BLOCK == 0 {
                self.disk.read_sector(
                    self.geometry.fat_start + u64::from(cluster / ENTRIES_PER_BLOCK),
                    &mut fat,
                )?;
            }
            let byte = (index / 8) as usize;
            if index % (BLOCK as u32 * 8) == 0 {
                let len = (claimed.len() - byte).min(BLOCK);
                if self.read(bitmap, byte as u64, &mut bits[..len])? != len {
                    return Err(EIO);
                }
            }
            let bad = le32(&fat, (cluster % ENTRIES_PER_BLOCK) as usize * 4) == BAD_CLUSTER;
            let mask = 1 << (index % 8);
            let owned = claimed[byte] & mask != 0;
            let allocated = bits[byte % BLOCK] & mask != 0;
            if (bad && owned) || ((bad || owned) && !allocated) {
                return Err(EIO);
            }
            if allocated && !bad && !owned {
                orphan(cluster)?;
            }
        }
        Ok(())
    }

    pub(super) fn cluster_lba(&self, cluster: u32) -> u64 {
        self.geometry.block_in_cluster(cluster, 0)
    }

    pub(super) fn clear_verified_dirty_flag(&mut self) -> Result<bool, u32> {
        if self.geometry.from_backup || self.geometry.flags & 4 != 0 || self.disk.read_only() {
            return Err(EROFS);
        }
        if self.geometry.flags & 2 == 0 {
            return Ok(false);
        }
        self.finish_update(false)?;
        Ok(true)
    }

    pub fn flush(&mut self) -> Result<(), u32> {
        self.disk.flush()
    }

    fn write_flags(&mut self, flags: u16, usage: Option<u8>) -> Result<(), u32> {
        let mut sector = [0; BLOCK];
        self.disk.read_sector(self.start, &mut sector)?;
        sector[106..108].copy_from_slice(&flags.to_le_bytes());
        if let Some(usage) = usage {
            sector[112] = usage;
        }
        self.disk.write_sector(self.start, &sector)?;
        self.geometry.flags = flags;
        Ok(())
    }

    pub(super) fn cluster_at(&mut self, stream: Stream, index: u32) -> Result<u32, u32> {
        self.cluster_at_fat(self.geometry.fat_start, stream, index)
    }

    pub(super) fn inactive_cluster_at(&mut self, stream: Stream, index: u32) -> Result<u32, u32> {
        self.cluster_at_fat(self.inactive_fat_start(), stream, index)
    }

    fn cluster_at_fat(&mut self, start: u64, stream: Stream, index: u32) -> Result<u32, u32> {
        if index >= self.stream_clusters(stream)? {
            return Err(EIO);
        }
        if stream.contiguous {
            return Ok(stream.first_cluster + index);
        }
        let mut cluster = stream.first_cluster;
        for _ in 0..index {
            cluster = self.fat_next_at(start, cluster)?.ok_or(EIO)?;
        }
        Ok(cluster)
    }

    pub(super) fn set_fat(&mut self, cluster: u32, next: Option<u32>) -> Result<(), u32> {
        self.set_fat_at(self.geometry.fat_start, cluster, next)
    }

    pub(super) fn set_inactive_fat(&mut self, cluster: u32, next: Option<u32>) -> Result<(), u32> {
        self.set_fat_at(self.inactive_fat_start(), cluster, next)
    }

    fn set_fat_at(&mut self, start: u64, cluster: u32, next: Option<u32>) -> Result<(), u32> {
        self.geometry.check_cluster(cluster)?;
        if let Some(next) = next {
            self.geometry.check_cluster(next)?;
        }
        let index = u64::from(cluster) * 4;
        let lba = start + index / BLOCK as u64;
        let mut block = [0; BLOCK];
        self.disk.read_sector(lba, &mut block)?;
        let at = (index % BLOCK as u64) as usize;
        block[at..at + 4].copy_from_slice(&next.unwrap_or(END_OF_CHAIN).to_le_bytes());
        self.disk.write_sector(lba, &block)
    }

    pub(super) fn copy_cluster(&mut self, source: u32, target: u32) -> Result<(), u32> {
        self.geometry.check_cluster(source)?;
        self.geometry.check_cluster(target)?;
        let mut block = [0; BLOCK];
        let from = self.geometry.block_in_cluster(source, 0);
        let to = self.geometry.block_in_cluster(target, 0);
        for offset in 0..u64::from(self.geometry.cluster_size()) / BLOCK as u64 {
            self.disk.read_sector(from + offset, &mut block)?;
            self.disk.write_sector(to + offset, &block)?;
        }
        Ok(())
    }

    pub(super) fn mark_cluster(
        &mut self,
        bitmap: Stream,
        cluster: u32,
        used: bool,
    ) -> Result<(), u32> {
        self.geometry.check_cluster(cluster)?;
        let index = cluster - 2;
        let offset = u64::from(index / 8);
        let mut byte = [0];
        if self.read(bitmap, offset, &mut byte)? != 1 {
            return Err(EIO);
        }
        let mask = 1 << (index % 8);
        if used {
            byte[0] |= mask;
        } else {
            byte[0] &= !mask;
        }
        self.write_bytes(bitmap, offset, 1, Some(&byte))
    }

    /// Write within an existing allocation. None zero-fills the selected range.
    pub(super) fn write_bytes(
        &mut self,
        stream: Stream,
        offset: u64,
        count: u64,
        input: Option<&[u8]>,
    ) -> Result<(), u32> {
        self.write_input(stream, offset, count, input.map(|bytes| (WriteData::Bytes(bytes), 0)))
    }

    pub(super) fn write_input(
        &mut self,
        stream: Stream,
        offset: u64,
        count: u64,
        input: Option<(WriteData<'_>, usize)>,
    ) -> Result<(), u32> {
        if offset > stream.data_length || count > stream.data_length - offset {
            return Err(EIO);
        }
        if input.is_some_and(|(data, start)| start > data.len() || count > (data.len() - start) as u64) {
            return Err(EIO);
        }
        if count == 0 {
            return Ok(());
        }
        let size = u64::from(self.geometry.cluster_size());
        let mut cluster = self.cluster_at(stream, (offset / size) as u32)?;
        let mut within = (offset % size) as usize;
        let mut written = 0;
        let mut block = [0; BLOCK];
        while written < count {
            let start = within % BLOCK;
            let lba = self.geometry.block_in_cluster(cluster, within);
            let remaining = (size - within as u64).min(count - written);
            let sectors = (remaining / BLOCK as u64).min(crate::block::BATCH_SECTORS as u64) as usize;
            let bytes = if let Some((WriteData::Bytes(data), base)) = input.filter(|_| start == 0 && sectors >= 2) {
                let n = sectors * BLOCK;
                let at = base + written as usize;
                self.disk.write_sectors(lba, data[at..at + n].as_chunks::<BLOCK>().0)?;
                n
            } else {
                let n = ((BLOCK - start) as u64).min(count - written) as usize;
                if n < BLOCK { self.disk.read_sector(lba, &mut block)?; }
                let target = &mut block[start..start + n];
                if let Some((data, begin)) = input { data.copy_into(begin + written as usize, target); }
                else { target.fill(0); }
                self.disk.write_sector(lba, &block)?;
                n
            };
            within += bytes;
            written += bytes as u64;
            if written < count && within as u64 == size {
                within = 0;
                cluster = self.next_in_stream(stream, cluster)?;
            }
        }
        Ok(())
    }

    fn next_in_stream(&mut self, stream: Stream, cluster: u32) -> Result<u32, u32> {
        if stream.contiguous {
            Ok(cluster + 1)
        } else {
            self.fat_next(cluster)?.ok_or(EIO)
        }
    }

    /// Read bytes up to DataLength and synthesize zeroes beyond ValidDataLength.
    /// The caller validates the allocation chain when decoding its directory entry.
    pub fn read(&mut self, stream: Stream, offset: u64, output: &mut [u8]) -> Result<usize, u32> {
        self.stream_clusters(stream)?;
        let count = stream
            .data_length
            .saturating_sub(offset)
            .min(output.len() as u64) as usize;
        let initialized = stream
            .valid_data_length
            .saturating_sub(offset)
            .min(count as u64) as usize;
        if initialized != 0 {
            let size = u64::from(self.geometry.cluster_size());
            let mut cluster = self.cluster_at(stream, (offset / size) as u32)?;
            let mut within = (offset % size) as usize;
            let mut read = 0;
            let mut block = [0; BLOCK];
            while read < initialized {
                let lba = self.geometry.block_in_cluster(cluster, within);
                let start = within % BLOCK;
                let remaining = ((size - within as u64) as usize).min(initialized - read);
                let sectors = (remaining / BLOCK).min(crate::block::BATCH_SECTORS);
                let n = sectors * BLOCK;
                let bulk = if start == 0 && sectors >= 2 {
                    self.disk.read_sectors_direct(lba, output[read..read + n].as_chunks_mut::<BLOCK>().0)
                } else { None };
                let bytes = if let Some(result) = bulk {
                    result?;
                    n
                } else {
                    self.disk.read_sector(lba, &mut block)?;
                    let n = (BLOCK - start).min(initialized - read);
                    output[read..read + n].copy_from_slice(&block[start..start + n]);
                    n
                };
                within += bytes;
                read += bytes;
                if read < initialized && within as u64 == size {
                    within = 0;
                    cluster = self.next_in_stream(stream, cluster)?;
                }
            }
        }
        output[initialized..count].fill(0);
        Ok(count)
    }
}
