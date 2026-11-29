//! Offline formatter for exFAT 1.00 volumes.

use super::directory::label_record;
use crate::{block::BlockDevice, EINVAL, ENOSPC, EROFS};

const BLOCK: u32 = 512;
const BOOT_REGION: u32 = 12;
const END: u32 = u32::MAX;

/// Geometry overrides for an offline exFAT or TexFAT format.
#[derive(Clone, Copy, Debug)]
pub struct FormatOptions {
    pub sector_size: u32,
    pub cluster_size: Option<u32>,
    pub texfat: bool,
}

impl Default for FormatOptions {
    fn default() -> Self {
        Self {
            sector_size: BLOCK,
            cluster_size: None,
            texfat: false,
        }
    }
}

struct Layout {
    blocks: u64,
    sector_shift: u8,
    sector_blocks: u32,
    boot_blocks: u32,
    cluster_shift: u8,
    cluster_blocks: u32,
    fat_blocks: u64,
    fat_count: u8,
    heap: u64,
    clusters: u32,
    bitmap_bytes: u32,
    bitmap_clusters: u32,
    upcase_bytes: u32,
    upcase_first: u32,
    root: u32,
    last_used: u32,
}

impl Layout {
    fn new(blocks: u64, upcase_bytes: u32, options: FormatOptions) -> Result<Self, u32> {
        if blocks < 2048 {
            return Err(ENOSPC);
        }
        let cluster_shift = match (options.cluster_size, blocks) {
            (Some(size), _) => (size / BLOCK).ilog2() as u8,
            (None, 0..=2_097_152) => 3,
            (None, 2_097_153..=67_108_864) => 6,
            (None, _) => 8,
        };
        let cluster_blocks = 1 << cluster_shift;
        let sector_size = options.sector_size;
        let sector_blocks = sector_size / BLOCK;
        let fat_count = 1 + u8::from(options.texfat);
        let boot_blocks = BOOT_REGION * sector_blocks;
        let fat_start = 2 * boot_blocks;
        let max_clusters = (blocks - u64::from(fat_start)) / u64::from(cluster_blocks);
        let fat_blocks = (max_clusters + 2)
            .div_ceil(u64::from(BLOCK / 4))
            .next_multiple_of(u64::from(sector_blocks));
        let heap = (u64::from(fat_start) + fat_blocks * u64::from(fat_count))
            .next_multiple_of(u64::from(cluster_blocks));
        let clusters = blocks.checked_sub(heap).ok_or(ENOSPC)? / u64::from(cluster_blocks);
        if clusters > 0xffff_fff5 || heap / u64::from(sector_blocks) > u64::from(u32::MAX) {
            return Err(EINVAL);
        }
        let clusters = clusters as u32;
        let bitmap_bytes = clusters.div_ceil(8);
        let cluster_bytes = cluster_blocks * BLOCK;
        let bitmap_clusters = bitmap_bytes.div_ceil(cluster_bytes);
        let upcase_first = 2 + bitmap_clusters * u32::from(fat_count);
        let root = upcase_first + upcase_bytes.div_ceil(cluster_bytes);
        let last_used = root + u32::from(fat_count == 2);
        if last_used - 1 >= clusters {
            return Err(ENOSPC);
        }
        Ok(Self {
            blocks,
            sector_shift: sector_size.ilog2() as u8,
            sector_blocks,
            boot_blocks,
            cluster_shift,
            cluster_blocks,
            fat_blocks,
            fat_count,
            heap,
            clusters,
            bitmap_bytes,
            bitmap_clusters,
            upcase_bytes,
            upcase_first,
            root,
            last_used,
        })
    }

    fn lba(&self, first: u32) -> u64 {
        self.heap + u64::from(first - 2) * u64::from(self.cluster_blocks)
    }

    fn bitmap_first(&self, index: u8) -> u32 {
        2 + u32::from(index) * self.bitmap_clusters
    }
}

/// Create an empty exFAT 1.00 filesystem in the specified offline extent.
/// The caller grants exclusive access to the device for the entire operation.
pub fn format<D: BlockDevice>(
    device: &mut D,
    start: u64,
    blocks: u64,
    serial: u32,
    label: &str,
) -> Result<(), u32> {
    format_with_sector_size(device, start, blocks, serial, label, BLOCK, false)
}

/// Create an empty TexFAT volume with two allocation pairs and a stable root
/// cluster. The caller grants exclusive access to the offline extent.
pub fn format_texfat<D: BlockDevice>(
    device: &mut D,
    start: u64,
    blocks: u64,
    serial: u32,
    label: &str,
) -> Result<(), u32> {
    format_with_sector_size(device, start, blocks, serial, label, BLOCK, true)
}

/// Format an offline volume with the selected logical sector size in bytes.
/// The extent still uses the block device's 512-byte address space.
pub fn format_with_sector_size<D: BlockDevice>(
    device: &mut D,
    start: u64,
    blocks: u64,
    serial: u32,
    label: &str,
    sector_size: u32,
    texfat: bool,
) -> Result<(), u32> {
    format_with_options(
        device,
        start,
        blocks,
        serial,
        label,
        FormatOptions {
            sector_size,
            texfat,
            ..FormatOptions::default()
        },
    )
}

/// Format an offline volume with the supplied geometry overrides.
pub fn format_with_options<D: BlockDevice>(
    device: &mut D,
    start: u64,
    blocks: u64,
    serial: u32,
    label: &str,
    options: FormatOptions,
) -> Result<(), u32> {
    if device.read_only() {
        return Err(EROFS);
    }
    if !matches!(options.sector_size, 512 | 1024 | 2048 | 4096)
        || options.cluster_size.is_some_and(|size| {
            !size.is_power_of_two() || !(options.sector_size..=32 * 1024 * 1024).contains(&size)
        })
    {
        return Err(EINVAL);
    }
    let sector_blocks = options.sector_size / BLOCK;
    if start % u64::from(sector_blocks) != 0 || blocks % u64::from(sector_blocks) != 0 {
        return Err(EINVAL);
    }
    if start
        .checked_add(blocks)
        .is_none_or(|end| end > device.capacity())
    {
        return Err(EINVAL);
    }
    let label = label_record(label)?;
    let mut upcase_bytes = 0;
    let mut upcase_checksum = 0;
    for unit in Upcase::new() {
        upcase_bytes += 2;
        upcase_checksum = checksum(upcase_checksum, &unit.to_le_bytes());
    }
    let layout = Layout::new(blocks, upcase_bytes, options)?;
    let fat_count = layout.fat_count;

    // Hide the previous filesystem before replacing its allocation metadata.
    device.write_sector(start, &[0; 512])?;
    device.write_sector(start + u64::from(layout.boot_blocks), &[0; 512])?;
    device.flush()?;

    let mut block = [0; 512];
    for offset in 0..layout.fat_blocks {
        for (index, target) in block.chunks_exact_mut(4).enumerate() {
            let cluster = offset * u64::from(BLOCK / 4) + index as u64;
            let entry = match cluster {
                0 => 0xffff_fff8,
                1 => END,
                cluster if cluster == u64::from(layout.root - 1) || cluster == u64::from(layout.last_used) => END,
                cluster
                    if cluster < u64::from(layout.upcase_first)
                        && (cluster - 1) % u64::from(layout.bitmap_clusters) == 0 =>
                {
                    END
                }
                cluster if cluster < u64::from(layout.last_used) => cluster as u32 + 1,
                _ => 0,
            };
            target.copy_from_slice(&entry.to_le_bytes());
        }
        for index in 0..fat_count {
            device.write_sector(
                start + 2 * u64::from(layout.boot_blocks) + u64::from(index) * layout.fat_blocks + u64::from(offset),
                &block,
            )?;
        }
    }

    let used = layout.last_used - 1;
    for offset in 0..layout.bitmap_clusters * layout.cluster_blocks {
        for (index, byte) in block.iter_mut().enumerate() {
            let bit = u64::from(offset) * u64::from(BLOCK) * 8 + index as u64 * 8;
            let occupied = u64::from(used).saturating_sub(bit).min(8);
            *byte = ((1u16 << occupied) - 1) as u8;
        }
        for index in 0..fat_count {
            device.write_sector(
                start + layout.lba(layout.bitmap_first(index)) + u64::from(offset),
                &block,
            )?;
        }
    }

    let mut table = Upcase::new();
    for offset in 0..(layout.root - layout.upcase_first) * layout.cluster_blocks {
        for target in block.chunks_exact_mut(2) {
            target.copy_from_slice(&table.next().unwrap_or_default().to_le_bytes());
        }
        device.write_sector(start + layout.lba(layout.upcase_first) + u64::from(offset), &block)?;
    }

    block.fill(0);
    for index in 0..fat_count {
        let entry = usize::from(index) * 32;
        block[entry] = 0x81;
        block[entry + 1] = index;
        store32(&mut block, entry + 20, layout.bitmap_first(index));
        store64(&mut block, entry + 24, u64::from(layout.bitmap_bytes));
    }
    let upcase = usize::from(fat_count) * 32;
    block[upcase] = 0x82;
    store32(&mut block, upcase + 4, upcase_checksum);
    store32(&mut block, upcase + 20, layout.upcase_first);
    store64(&mut block, upcase + 24, u64::from(layout.upcase_bytes));
    let mut end = upcase + 32;
    if label[1] != 0 {
        block[end..end + label.len()].copy_from_slice(&label);
        end += label.len();
    }
    if fat_count == 2 {
        // Unused records keep the end marker out of the stable first cluster.
        for record in block[end..].chunks_exact_mut(32) {
            record[0] = 1;
        }
    }
    let root_blocks = (layout.last_used - layout.root + 1) * layout.cluster_blocks;
    for offset in 0..root_blocks {
        device.write_sector(start + layout.lba(layout.root) + u64::from(offset), &block)?;
        block.fill(0);
        if fat_count == 2 && offset + 1 < layout.cluster_blocks {
            for record in block.chunks_exact_mut(32) {
                record[0] = 1;
            }
        }
    }
    device.flush()?;

    for offset in [layout.boot_blocks, 0] {
        boot(device, start + u64::from(offset), start, &layout, serial)?;
        device.flush()?;
    }
    Ok(())
}

fn boot<D: BlockDevice>(
    device: &mut D,
    lba: u64,
    volume: u64,
    layout: &Layout,
    serial: u32,
) -> Result<(), u32> {
    let mut first = [0; 512];
    first[..11].copy_from_slice(b"\xeb\x76\x90EXFAT   ");
    store64(&mut first, 64, volume / u64::from(layout.sector_blocks));
    store64(
        &mut first,
        72,
        layout.blocks / u64::from(layout.sector_blocks),
    );
    store32(&mut first, 80, 2 * BOOT_REGION);
    store32(&mut first, 84, (layout.fat_blocks / u64::from(layout.sector_blocks)) as u32);
    store32(&mut first, 88, (layout.heap / u64::from(layout.sector_blocks)) as u32);
    store32(&mut first, 92, layout.clusters);
    store32(&mut first, 96, layout.root);
    store32(&mut first, 100, serial);
    first[104..106].copy_from_slice(&0x0100u16.to_le_bytes());
    let cluster_shift = layout.cluster_shift - (layout.sector_shift - 9);
    first[108..112].copy_from_slice(&[layout.sector_shift, cluster_shift, layout.fat_count, 0x80]);
    first[112] = ((layout.last_used - 1) * 100 / layout.clusters) as u8;
    first[120..510].fill(0xf4);
    first[510..].copy_from_slice(&[0x55, 0xaa]);

    let mut sum = checksum(0, &first[..106]);
    sum = checksum(sum, &first[108..112]);
    sum = checksum(sum, &first[113..]);
    let mut block = [0; 512];
    let checksum_start = (BOOT_REGION - 1) * layout.sector_blocks;
    for offset in 1..checksum_start {
        let extended = (1..=8).contains(&(offset / layout.sector_blocks));
        block.fill(0);
        if extended && (offset + 1) % layout.sector_blocks == 0 {
            block[508..].copy_from_slice(&[0, 0, 0x55, 0xaa]);
        }
        device.write_sector(lba + u64::from(offset), &block)?;
        sum = checksum(sum, &block);
    }
    for word in block.chunks_exact_mut(4) {
        word.copy_from_slice(&sum.to_le_bytes());
    }
    for offset in checksum_start..layout.boot_blocks {
        device.write_sector(lba + u64::from(offset), &block)?;
    }
    device.write_sector(lba, &first)
}

fn store32(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn store64(bytes: &mut [u8], offset: usize, value: u64) {
    bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
}

fn checksum(sum: u32, bytes: &[u8]) -> u32 {
    bytes.iter().fold(sum, |sum, &byte| {
        sum.rotate_right(1).wrapping_add(u32::from(byte))
    })
}

struct Upcase {
    unit: u32,
    run: Option<u16>,
}

impl Upcase {
    fn new() -> Self {
        Self { unit: 0, run: None }
    }
}

impl Iterator for Upcase {
    type Item = u16;

    fn next(&mut self) -> Option<Self::Item> {
        if let Some(run) = self.run.take() {
            return Some(run);
        }
        let start = u16::try_from(self.unit).ok()?;
        let upper = upper(self.unit);
        if upper == start && start != u16::MAX {
            let mut end = self.unit + 1;
            while end <= u32::from(u16::MAX) && upper_at_identity(end) {
                end += 1;
            }
            let count = end - self.unit;
            if count > 2 {
                self.unit = end;
                self.run = Some(count as u16);
                return Some(u16::MAX);
            }
        }
        self.unit += 1;
        Some(upper)
    }
}

fn upper_at_identity(unit: u32) -> bool {
    upper(unit) == unit as u16
}

fn upper(unit: u32) -> u16 {
    let Some(character) = char::from_u32(unit) else {
        return unit as u16;
    };
    let mut chars = character.to_uppercase();
    let first = chars.next().unwrap();
    if chars.next().is_none() && first.len_utf16() == 1 {
        first as u16
    } else {
        unit as u16
    }
}
