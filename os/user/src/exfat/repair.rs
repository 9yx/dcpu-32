//! Offline recovery after a complete allocation ownership scan.

use super::{
    directory::{checksum16, read_set, Directory, SetRepair, UpcaseTable},
    mutation::store_entry_records,
    volume::{le16, le32, le64, BAD_CLUSTER, END_OF_CHAIN},
    Entry, Filesystem, Links, Stream, UnixMetadata, Volume, LINK_STORE_NAME,
};
use crate::{block::BlockDevice, EIO, ENOMEM, ENOSPC, ENOTSUP, EROFS};
use core::ops::Range;

const RECORD: u64 = 32;
const TEXFAT_PADDING: u8 = 0xa1;

#[derive(Clone, Copy, Default)]
pub struct RepairCursor {
    stream: Option<Stream>,
    offset: u64,
    // Exclusive cluster boundaries for the last padding set and name repair.
    padding_end: u64,
    repair_end: u64,
}

impl RepairCursor {
    pub const fn new() -> Self {
        Self {
            stream: None,
            offset: 0,
            padding_end: 0,
            repair_end: 0,
        }
    }
}

#[derive(Clone, Copy, Default)]
pub enum RepairEdit {
    #[default]
    Unused,
    FatEnd(u32),
    NameHash {
        directory: Stream,
        offset: u64,
        hash: u16,
        checksum: u16,
    },
}

// One record per backing entry or visible alias during a clean-volume check.
#[derive(Clone, Copy, Default)]
pub struct RepairLink {
    inode: u64,
    count: Option<u32>,
    offset: u32,
    checksum_mismatch: bool,
}

struct CleanLinks<'a> {
    entries: &'a mut [RepairLink],
    len: usize,
    store: Option<Stream>,
    resume_counts: bool,
}

impl CleanLinks<'_> {
    fn observe<D: BlockDevice>(
        &mut self,
        fs: &mut Filesystem<'_, D>,
        parent: Stream,
        entry: Entry,
        name: &[u16],
        checksum_mismatch: bool,
    ) -> Result<(), u32> {
        let mut utf8 = [0; 255 * 3];
        let mut length = 0;
        for character in char::decode_utf16(name.iter().copied()) {
            length += character
                .map_err(|_| EIO)?
                .encode_utf8(&mut utf8[length..])
                .len();
        }
        let name = core::str::from_utf8(&utf8[..length]).map_err(|_| EIO)?;
        // The first case-insensitive match must be this very record.
        let in_store = self.store == Some(parent);
        if !in_store && fs.lookup(parent, name)?.offset != entry.offset {
            return Err(EIO);
        }
        if entry.is_symlink() {
            let mut target = [0; crate::PATH_MAX - 1];
            let length = entry.stream.data_length as usize;
            if fs.read(entry, 0, &mut target[..length])? != length || target[..length].contains(&0)
            {
                return Err(EIO);
            }
        }
        let link = match entry.links() {
            Links::None if !in_store => return Ok(()),
            Links::Store if parent == fs.root && self.store.is_none() => {
                if fs.lookup(parent, LINK_STORE_NAME)?.offset != entry.offset {
                    return Err(EIO);
                }
                self.store = Some(entry.stream);
                return Ok(());
            }
            Links::Alias(inode) if !in_store => RepairLink {
                inode,
                ..RepairLink::default()
            },
            Links::Backing(count) if in_store && name.len() == 16 => {
                if !name.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                    return Err(EIO);
                }
                let inode = u64::from_str_radix(name, 16).map_err(|_| EIO)?;
                // Duplicate names in the store sort into the same inode group.
                RepairLink {
                    inode,
                    count: Some(count),
                    offset: u32::try_from(entry.offset).map_err(|_| EIO)?,
                    checksum_mismatch,
                }
            }
            _ => return Err(EIO),
        };
        *self.entries.get_mut(self.len).ok_or(ENOMEM)? = link;
        self.len += 1;
        Ok(())
    }

    fn check_counts(
        &mut self,
        mut mismatch: impl FnMut(RepairLink, u32) -> Result<(), u32>,
    ) -> Result<usize, u32> {
        let mut changed = 0;
        self.visit_backings(|backing, count, expected| {
            if expected == 0 {
                return Err(EIO);
            }
            if count != expected || backing.checksum_mismatch {
                mismatch(backing, expected)?;
                changed += 1;
            }
            Ok(())
        })?;
        Ok(changed)
    }

    fn visit_backings(
        &mut self,
        mut visit: impl FnMut(RepairLink, u32, u32) -> Result<(), u32>,
    ) -> Result<(), u32> {
        let entries = &mut self.entries[..self.len];
        entries.sort_unstable_by_key(|entry| (entry.inode, entry.count));
        for group in entries.chunk_by(|a, b| a.inode == b.inode) {
            let (backing, aliases) = group.split_last().ok_or(EIO)?;
            let count = backing.count.ok_or(EIO)?;
            if aliases.iter().any(|entry| entry.count.is_some()) {
                return Err(EIO);
            }
            let expected = u32::try_from(aliases.len()).map_err(|_| EIO)?;
            visit(*backing, count, expected)?;
        }
        Ok(())
    }
}

/// Clear VolumeDirty only after all reachable metadata and allocation ownership agree.
/// Link scratch requires one record per visible alias and backing entry.
pub fn repair_clean<D: BlockDevice>(
    volume: Volume<D>,
    upcase: &mut UpcaseTable,
    claimed: &mut [u8],
    stack: &mut [RepairCursor],
    links: &mut [RepairLink],
) -> Result<bool, u32> {
    let mut fs = Filesystem::from_volume(volume, upcase, false)?;
    fs.volume_label()?;
    let mut links = CleanLinks {
        entries: links,
        len: 0,
        store: None,
        resume_counts: false,
    };
    let (claimed, _) =
        inspect_allocations(&mut fs, claimed, stack, None, &[], None, Some(&mut links))?;
    links.check_counts(|_, _| Err(EIO))?;
    fs.volume
        .scan_unowned_clusters(fs.bitmap, claimed, |_| Err(EIO))?;
    fs.volume.clear_verified_dirty_flag()
}

/// Recount unambiguous hard links on an exclusively held offline volume.
/// Missing aliases or backing entries fail the entire scan before writes.
pub fn repair_links<D: BlockDevice>(
    volume: Volume<D>,
    upcase: &mut UpcaseTable,
    claimed: &mut [u8],
    stack: &mut [RepairCursor],
    links: &mut [RepairLink],
) -> Result<usize, u32> {
    let mut fs = Filesystem::from_volume(volume, upcase, false)?;
    let mut links = CleanLinks {
        entries: links,
        len: 0,
        store: None,
        resume_counts: fs.geometry().flags & 2 != 0,
    };
    let (claimed, preserve) =
        inspect_allocations(&mut fs, claimed, stack, None, &[], None, Some(&mut links))?;
    fs.volume
        .scan_unowned_clusters(fs.bitmap, claimed, |_| Ok(()))?;
    let store = links.store;
    let texfat = fs.inactive_bitmap.is_some();
    let size = u64::from(fs.cluster_size());
    let mut stage_pair = false;
    let mut in_place = false;
    let changed = links.check_counts(|backing, count| {
        let store = store.ok_or(EIO)?;
        let entry = read_link_backing(&mut fs, store, backing.offset)?;
        let (count_offset, _) = plan_link_count(&mut fs.volume, store, entry, count)?;
        let copy = texfat && !stable_texfat_cluster(store, entry.offset, size);
        if backing.checksum_mismatch && (copy || entry.offset / 512 == count_offset / 512) {
            return Err(EIO);
        }
        if copy {
            check_texfat_link_edit(&mut fs, store, entry)?;
            stage_pair = true;
        } else {
            in_place = true;
        }
        Ok(())
    })?;
    if changed == 0 {
        return Ok(0);
    }
    let store = store.ok_or(EIO)?;
    let mut dirty = fs.geometry().flags & 2 != 0;
    if in_place {
        dirty = if texfat {
            fs.volume.begin_offline_directory_repair()?
        } else {
            fs.volume.begin_offline_repair()?
        };
        links.check_counts(|backing, count| {
            let entry = read_link_backing(&mut fs, store, backing.offset)?;
            if texfat && !stable_texfat_cluster(store, entry.offset, size) {
                return Ok(());
            }
            write_link_count(&mut fs.volume, store, entry, count)
        })?;
    }
    if stage_pair {
        let inactive_bitmap = fs.inactive_bitmap.ok_or(EIO)?;
        fs.volume
            .stage_texfat_pair(fs.bitmap, inactive_bitmap, preserve)?;
        let mut copies = ClusterCopies {
            inactive_bitmap,
            claimed,
            next_free: 2,
        };
        links.check_counts(|backing, count| {
            let entry = read_link_backing(&mut fs, store, backing.offset)?;
            if stable_texfat_cluster(store, entry.offset, size) {
                return Ok(());
            }
            copies.copy_directory_range(&mut fs, store, entry.offset..entry.next_offset)?;
            let mut updated = entry;
            updated.unix.as_mut().ok_or(EIO)?.links = Links::Backing(count);
            fs.volume
                .with_inactive_fat(|volume| store_entry_records(volume, store, entry, updated))
        })?;
        fs.volume.publish_texfat_pair(dirty)?;
    } else {
        fs.volume.finish_update(dirty)?;
    }
    Ok(changed)
}

fn read_link_backing<D: BlockDevice>(
    fs: &mut Filesystem<'_, D>,
    store: Stream,
    offset: u32,
) -> Result<Entry, u32> {
    let mut directory = Directory::new(store, u64::from(offset))?;
    let primary = directory.next(&mut fs.volume)?.ok_or(EIO)?;
    if primary[0] != 0x85 {
        return Err(EIO);
    }
    let (entry, supported) = read_set(
        &mut fs.volume,
        &mut directory,
        &primary,
        fs.upcase,
        &mut [0; 255],
        SetRepair::LinkCount(&mut false),
    )?;
    if !supported || !matches!(entry.links(), Links::Backing(_)) {
        return Err(EIO);
    }
    Ok(entry)
}

fn check_texfat_link_edit<D: BlockDevice>(
    fs: &mut Filesystem<'_, D>,
    store: Stream,
    entry: Entry,
) -> Result<(), u32> {
    let size = u64::from(fs.cluster_size());
    let start = entry.offset / size * size;
    let end = entry.next_offset.next_multiple_of(size);
    // A padding set can start before the copied clusters and extend into them.
    let scan_start = start.saturating_sub(u64::from(u8::MAX) * RECORD);
    let mut directory = Directory::new(store, scan_start)?;
    for offset in (scan_start..end).step_by(RECORD as usize) {
        let Some(record) = directory.next(&mut fs.volume)? else {
            break;
        };
        if record[0] == TEXFAT_PADDING && offset + (1 + u64::from(record[1])) * RECORD > start {
            return Err(ENOTSUP);
        }
    }
    Ok(())
}

fn plan_link_count<D: BlockDevice>(
    volume: &mut Volume<D>,
    store: Stream,
    entry: Entry,
    count: u32,
) -> Result<(u64, u16), u32> {
    let mut record = [0; 32];
    if volume.read(store, entry.offset, &mut record)? != record.len() {
        return Err(EIO);
    }
    let stored = le16(&record, 2);
    let mut current = checksum16(checksum16(0, &record[..2]), &record[4..]);
    let mut corrected = current;
    let mut count_offset = None;
    for at in (entry.offset + RECORD..entry.next_offset).step_by(RECORD as usize) {
        if volume.read(store, at, &mut record)? != record.len() {
            return Err(EIO);
        }
        current = checksum16(current, &record);
        if UnixMetadata::matches(&record) {
            record[28..32].copy_from_slice(&count.to_le_bytes());
            count_offset = Some(at + 28);
        }
        corrected = checksum16(corrected, &record);
    }
    if stored != current && stored != corrected {
        return Err(EIO);
    }
    Ok((count_offset.ok_or(EIO)?, corrected))
}

fn write_link_count<D: BlockDevice>(
    volume: &mut Volume<D>,
    store: Stream,
    entry: Entry,
    count: u32,
) -> Result<(), u32> {
    let (count_offset, checksum) = plan_link_count(volume, store, entry, count)?;
    let checksum_offset = entry.offset + 2;
    if checksum_offset / 512 != count_offset / 512 {
        // A retry proves the saved checksum against the visible aliases.
        volume.write_bytes(store, checksum_offset, 2, Some(&checksum.to_le_bytes()))?;
        volume.flush()?;
        return volume.write_bytes(store, count_offset, 4, Some(&count.to_le_bytes()));
    }
    let sector = checksum_offset / 512 * 512;
    let mut block = [0; 512];
    if volume.read(store, sector, &mut block)? != block.len() {
        return Err(EIO);
    }
    let index = (checksum_offset - sector) as usize;
    block[index..index + 2].copy_from_slice(&checksum.to_le_bytes());
    let index = (count_offset - sector) as usize;
    block[index..index + 4].copy_from_slice(&count.to_le_bytes());
    volume.write_bytes(store, sector, 512, Some(&block))
}

/// A physically contiguous range of allocated clusters without an owner.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OrphanExtent {
    pub first_cluster: u32,
    pub cluster_count: u32,
    pub start_lba: u64,
    pub blocks: u64,
}

/// Find backing files without visible names and return a reader for their validated streams.
/// Discard entries reported through the visitor if validation fails.
pub fn find_unlinked_backings<'a, D: BlockDevice>(
    volume: Volume<D>,
    upcase: &'a mut UpcaseTable,
    claimed: &mut [u8],
    stack: &mut [RepairCursor],
    links: &mut [RepairLink],
    mut visit: impl FnMut(u64, Entry) -> Result<(), u32>,
) -> Result<Filesystem<'a, D>, u32> {
    let mut fs = Filesystem::from_volume(volume, upcase, false)?;
    let mut links = CleanLinks {
        entries: links,
        len: 0,
        store: None,
        resume_counts: false,
    };
    let (claimed, _) =
        inspect_allocations(&mut fs, claimed, stack, None, &[], None, Some(&mut links))?;
    fs.volume
        .scan_unowned_clusters(fs.bitmap, claimed, |_| Ok(()))?;
    let store = links.store;
    links.visit_backings(|backing, _, expected| {
        if expected == 0 {
            let entry = read_link_backing(&mut fs, store.ok_or(EIO)?, backing.offset)?;
            visit(backing.inode, entry)?;
        }
        Ok(())
    })?;
    Ok(fs)
}

/// Locate recoverable raw data without changing allocation or guessing file boundaries.
/// The visitor may collect provisional extents before a later inconsistency is found.
pub fn find_orphan_extents<D: BlockDevice>(
    volume: Volume<D>,
    upcase: &mut UpcaseTable,
    claimed: &mut [u8],
    stack: &mut [RepairCursor],
    mut visit: impl FnMut(OrphanExtent) -> Result<(), u32>,
) -> Result<(), u32> {
    let (mut fs, claimed, _) = inspect(volume, upcase, claimed, stack, None)?;
    let blocks_per_cluster = u64::from(fs.cluster_size() / 512);
    let mut pending: Option<Range<u32>> = None;
    // LBA is linear within the cluster heap. Capture its base before scanning.
    let heap = fs.volume.cluster_lba(2);
    let mut emit = |range: Range<u32>| {
        let cluster_count = range.end - range.start;
        visit(OrphanExtent {
            first_cluster: range.start,
            cluster_count,
            start_lba: heap + u64::from(range.start - 2) * blocks_per_cluster,
            blocks: u64::from(cluster_count) * blocks_per_cluster,
        })
    };
    fs.volume
        .scan_unowned_clusters(fs.bitmap, claimed, |cluster| {
            if let Some(range) = pending.as_mut().filter(|range| range.end == cluster) {
                range.end += 1;
            } else if let Some(range) = pending.replace(cluster..cluster + 1) {
                emit(range)?;
            }
            Ok(())
        })?;
    if let Some(range) = pending {
        emit(range)?;
    }
    Ok(())
}

struct RepairPlan<'a> {
    edits: &'a mut [RepairEdit],
    len: usize,
}

impl RepairPlan<'_> {
    fn push(&mut self, edit: RepairEdit) -> Result<(), u32> {
        *self.edits.get_mut(self.len).ok_or(ENOMEM)? = edit;
        self.len += 1;
        Ok(())
    }
}

/// Repair FAT tails and name hashes whose corrections can be checked against
/// the file's existing metadata. No modifications occur until the scan succeeds.
/// Supply two bitmap-sized blocks of scratch for fragmented TexFAT destinations.
pub fn repair_metadata<D: BlockDevice>(
    volume: Volume<D>,
    upcase: &mut UpcaseTable,
    claimed: &mut [u8],
    stack: &mut [RepairCursor],
    edits: &mut [RepairEdit],
) -> Result<usize, u32> {
    let mut plan = RepairPlan { edits, len: 0 };
    let (mut fs, claimed, preserve) = inspect(volume, upcase, claimed, stack, Some(&mut plan))?;
    if plan.len == 0 {
        return Ok(0);
    }
    let edits = &plan.edits[..plan.len];
    if let Some(inactive) = fs.inactive_bitmap {
        repair_texfat_metadata(&mut fs, inactive, claimed, preserve, edits)?;
        return Ok(edits.len());
    }
    let dirty = fs.volume.begin_offline_repair()?;
    for edit in edits {
        match *edit {
            RepairEdit::FatEnd(cluster) => fs.volume.set_fat(cluster, None)?,
            RepairEdit::NameHash {
                directory,
                offset,
                hash,
                checksum,
            } => write_name_hash_ordered(&mut fs.volume, directory, offset, hash, checksum)?,
            RepairEdit::Unused => return Err(EIO),
        }
    }
    fs.volume.finish_update(dirty)?;
    Ok(plan.len)
}

fn write_name_hash_ordered<D: BlockDevice>(
    volume: &mut Volume<D>,
    directory: Stream,
    offset: u64,
    hash: u16,
    checksum: u16,
) -> Result<(), u32> {
    // The repair scan can prove the corrected hash from either checksum.
    volume.write_bytes(directory, offset + 2, 2, Some(&checksum.to_le_bytes()))?;
    volume.flush()?;
    volume.write_bytes(directory, offset + RECORD + 4, 2, Some(&hash.to_le_bytes()))
}

fn repair_texfat_metadata<D: BlockDevice>(
    fs: &mut Filesystem<'_, D>,
    inactive_bitmap: Stream,
    claimed: &[u8],
    preserve: &[u8],
    edits: &[RepairEdit],
) -> Result<(), u32> {
    let cluster_size = u64::from(fs.cluster_size());
    let mut in_place = false;
    let mut stage_pair = false;
    for edit in edits {
        match *edit {
            RepairEdit::NameHash {
                directory, offset, ..
            } if stable_texfat_cluster(directory, offset, cluster_size) => {
                in_place = true;
            }
            RepairEdit::FatEnd(_) | RepairEdit::NameHash { .. } => stage_pair = true,
            RepairEdit::Unused => return Err(EIO),
        }
    }

    if stage_pair {
        fs.volume
            .stage_texfat_pair(fs.bitmap, inactive_bitmap, preserve)?;
        for edit in edits {
            if let RepairEdit::FatEnd(cluster) = *edit {
                fs.volume.set_inactive_fat(cluster, None)?;
            }
        }
    }

    let mut dirty = fs.geometry().flags & 2 != 0;
    if in_place {
        dirty = fs.volume.begin_offline_directory_repair()?;
        for edit in edits {
            if let RepairEdit::NameHash {
                directory,
                offset,
                hash,
                checksum,
            } = *edit
            {
                if stable_texfat_cluster(directory, offset, cluster_size) {
                    if offset / 512 != (offset + RECORD + 4) / 512 {
                        write_name_hash_ordered(&mut fs.volume, directory, offset, hash, checksum)?;
                        continue;
                    }
                    let sector = offset / 512 * 512;
                    let primary = (offset - sector) as usize;
                    let name_hash = primary + RECORD as usize + 4;
                    let mut block = [0; 512];
                    if fs.volume.read(directory, sector, &mut block)? != block.len() {
                        return Err(EIO);
                    }
                    block[primary + 2..primary + 4].copy_from_slice(&checksum.to_le_bytes());
                    block[name_hash..name_hash + 2].copy_from_slice(&hash.to_le_bytes());
                    fs.volume
                        .write_bytes(directory, sector, 512, Some(&block))?;
                }
            }
        }
    }
    if stage_pair {
        // A stable entry's stream extension can lie in a cluster that also
        // needs copying for a different entry. Copy the corrected bytes.
        let mut copies = ClusterCopies {
            inactive_bitmap,
            claimed,
            next_free: 2,
        };
        for edit in edits {
            if let RepairEdit::NameHash {
                directory,
                offset,
                hash,
                checksum,
            } = *edit
            {
                if !stable_texfat_cluster(directory, offset, cluster_size) {
                    copies.write(fs, directory, offset + 2, checksum.to_le_bytes())?;
                    copies.write(fs, directory, offset + RECORD + 4, hash.to_le_bytes())?;
                }
            }
        }
        fs.volume.publish_texfat_pair(dirty)
    } else {
        fs.volume.finish_update(dirty)
    }
}

fn stable_texfat_cluster(directory: Stream, offset: u64, cluster_size: u64) -> bool {
    directory.contiguous || offset < cluster_size
}

pub(super) struct ClusterCopies<'a> {
    inactive_bitmap: Stream,
    claimed: &'a [u8],
    next_free: u32,
}

impl ClusterCopies<'_> {
    fn validate_orphan<D: BlockDevice>(
        &self,
        fs: &mut Filesystem<'_, D>,
        stream: Stream,
    ) -> Result<(), u32> {
        fs.validate_allocation(stream)?;
        let count = fs.volume.stream_clusters(stream)?;
        let mut cluster = stream.first_cluster;
        for index in 0..count {
            let bit = cluster - 2;
            if self.claimed[(bit / 8) as usize] & (1 << (bit % 8)) != 0 {
                return Err(EIO);
            }
            if index + 1 < count {
                cluster = if stream.contiguous {
                    cluster + 1
                } else {
                    fs.volume.fat_next(cluster)?.ok_or(EIO)?
                };
            }
        }
        Ok(())
    }

    pub(super) fn reclaim_orphan<D: BlockDevice>(
        &mut self,
        fs: &mut Filesystem<'_, D>,
        stream: Stream,
    ) -> Result<(), u32> {
        self.validate_orphan(fs, stream)?;
        fs.free_staged_stream(stream)
    }

    fn allocate<D: BlockDevice>(&mut self, fs: &mut Filesystem<'_, D>) -> Result<u32, u32> {
        let cluster = self.take_free(fs)?;
        fs.volume
            .mark_inactive_cluster(self.inactive_bitmap, cluster, true)?;
        Ok(cluster)
    }

    fn write<D: BlockDevice>(
        &mut self,
        fs: &mut Filesystem<'_, D>,
        directory: Stream,
        offset: u64,
        value: [u8; 2],
    ) -> Result<(), u32> {
        let size = u64::from(fs.cluster_size());
        let index = (offset / size) as u32;
        let cluster = self.copy_cluster(fs, directory, index)?;
        let copy = Stream {
            first_cluster: cluster,
            data_length: size,
            valid_data_length: size,
            contiguous: true,
        };
        fs.volume
            .write_bytes(copy, offset % size, value.len() as u64, Some(&value))
    }

    fn copy_cluster<D: BlockDevice>(
        &mut self,
        fs: &mut Filesystem<'_, D>,
        directory: Stream,
        index: u32,
    ) -> Result<u32, u32> {
        let original = fs.volume.cluster_at(directory, index)?;
        let mut cluster = fs.volume.inactive_cluster_at(directory, index)?;
        if cluster == original {
            cluster = self.allocate(fs)?;
            let previous = fs.volume.inactive_cluster_at(directory, index - 1)?;
            let next = fs.volume.inactive_fat_next(original)?;
            fs.volume.copy_cluster(original, cluster)?;
            fs.volume.set_inactive_fat(cluster, next)?;
            fs.volume.set_inactive_fat(previous, Some(cluster))?;
            fs.volume
                .mark_inactive_cluster(self.inactive_bitmap, original, false)?;
        }
        Ok(cluster)
    }

    fn take_free<D: BlockDevice>(&mut self, fs: &mut Filesystem<'_, D>) -> Result<u32, u32> {
        for cluster in self.next_free..=fs.geometry().cluster_count + 1 {
            let bit = cluster - 2;
            if self.claimed[(bit / 8) as usize] & (1 << (bit % 8)) == 0
                && !fs.cluster_allocated(cluster)?
                && fs.volume.fat_entry(cluster)? != BAD_CLUSTER
            {
                self.next_free = cluster + 1;
                return Ok(cluster);
            }
        }
        Err(ENOSPC)
    }

    pub(super) fn update_file<D: BlockDevice>(
        &mut self,
        fs: &mut Filesystem<'_, D>,
        old: Stream,
        mut updated: Stream,
        patch: Option<(u64, &[u8])>,
    ) -> Result<Stream, u32> {
        let size = u64::from(fs.cluster_size());
        let old_count = fs.volume.stream_clusters(old)?;
        let count = updated.data_length.div_ceil(size) as u32;
        if count == old_count && patch.is_none() && (!old.contiguous || updated.contiguous) {
            return Ok(updated);
        }
        let mut original = old.first_cluster;
        let mut previous = None;
        updated.first_cluster = 0;
        updated.contiguous = false;
        for index in 0..count.max(old_count) {
            let next = if index + 1 < old_count {
                if old.contiguous {
                    original + 1
                } else {
                    fs.volume.fat_next(original)?.ok_or(EIO)?
                }
            } else {
                0
            };
            let start = u64::from(index) * size;
            let end = start + size;
            let touched = patch.filter(|&(offset, data)| {
                start < offset + data.len() as u64 && end > offset.min(old.valid_data_length)
            });
            let cluster = if index >= count {
                0
            } else if original == 0 || touched.is_some() {
                let replacement = self.allocate(fs)?;
                if let Some((offset, data)) = touched {
                    if original != 0 {
                        fs.volume.copy_cluster(original, replacement)?;
                    }
                    let target = Stream {
                        first_cluster: replacement,
                        data_length: size,
                        valid_data_length: size,
                        contiguous: true,
                    };
                    let zero_start = start.max(old.valid_data_length);
                    let zero_end = end.min(offset);
                    if zero_start < zero_end {
                        fs.volume.write_bytes(
                            target,
                            zero_start - start,
                            zero_end - zero_start,
                            None,
                        )?;
                    }
                    let data_start = start.max(offset);
                    let data_end = end.min(offset + data.len() as u64);
                    if data_start < data_end {
                        fs.volume.write_bytes(
                            target,
                            data_start - start,
                            data_end - data_start,
                            Some(
                                &data[(data_start - offset) as usize..(data_end - offset) as usize],
                            ),
                        )?;
                    }
                }
                replacement
            } else {
                original
            };
            if original != 0 && original != cluster {
                fs.volume
                    .mark_inactive_cluster(self.inactive_bitmap, original, false)?;
            }
            if cluster != 0 {
                if let Some((cluster_before, previous_link)) = previous {
                    if previous_link != cluster {
                        fs.volume.set_inactive_fat(cluster_before, Some(cluster))?;
                    }
                } else {
                    updated.first_cluster = cluster;
                }
                let existing_link = if cluster == original && !old.contiguous {
                    if next == 0 {
                        END_OF_CHAIN
                    } else {
                        next
                    }
                } else {
                    0
                };
                previous = Some((cluster, existing_link));
            }
            original = next;
        }
        if let Some((last, link)) = previous {
            if link != END_OF_CHAIN {
                fs.volume.set_inactive_fat(last, None)?;
            }
        }
        Ok(updated)
    }

    pub(super) fn copy_directory_range<D: BlockDevice>(
        &mut self,
        fs: &mut Filesystem<'_, D>,
        directory: Stream,
        bytes: Range<u64>,
    ) -> Result<(), u32> {
        let size = u64::from(fs.cluster_size());
        let end = bytes.end.min(directory.data_length).div_ceil(size);
        for index in bytes.start / size..end {
            self.copy_cluster(fs, directory, index as u32)?;
        }
        Ok(())
    }

    pub(super) fn grow_directory<D: BlockDevice>(
        &mut self,
        fs: &mut Filesystem<'_, D>,
        old: Stream,
        length: u64,
    ) -> Result<Stream, u32> {
        let updated = Stream {
            data_length: length,
            valid_data_length: length,
            ..old
        };
        let stream = self.update_file(fs, old, updated, None)?;
        fs.volume.with_inactive_fat(|volume| {
            volume.write_bytes(stream, old.data_length, length - old.data_length, None)
        })?;
        Ok(stream)
    }
}

impl<D: BlockDevice> Filesystem<'_, D> {
    pub(super) fn verify_texfat_metadata_update(&mut self) -> Result<(), u32> {
        let (scratch, stack) = self.texfat_workspace.take().ok_or(EROFS)?;
        let result = self.verify_texfat_allocations(scratch, stack, &[], None);
        let result = result.map(|_| ());
        self.texfat_workspace = Some((scratch, stack));
        result
    }

    pub(super) fn rewrite_texfat_entry(
        &mut self,
        parent: Option<Stream>,
        entry: &mut Entry,
        updated: Entry,
        patch: Option<(u64, &[u8])>,
    ) -> Result<(), u32> {
        if updated == *entry && patch.is_none() {
            return Ok(());
        }
        let size = u64::from(self.cluster_size());
        if parent.is_some_and(|stream| stream.contiguous || entry.offset < size) {
            return Err(ENOTSUP);
        }
        if parent.is_none() && self.orphaned == 0 {
            return Err(EROFS);
        }
        let original = *entry;
        let bytes = original.offset..original.next_offset;
        let protected = parent.map(|stream| (stream, bytes.clone()));
        let (updated, published) =
            self.texfat_transaction(protected.as_slice(), self.orphaned, None, |fs, copies| {
                if let Some(parent) = parent {
                    copies.copy_directory_range(fs, parent, bytes)?;
                } else {
                    copies.validate_orphan(fs, original.stream)?;
                }
                let mut updated = updated;
                updated.stream = copies.update_file(fs, original.stream, updated.stream, patch)?;
                if let Some(parent) = parent {
                    fs.volume.with_inactive_fat(|volume| {
                        store_entry_records(volume, parent, original, updated)
                    })?;
                }
                Ok(updated)
            })?;
        *entry = updated;
        published
    }

    // The second result covers a failed final flush after ActiveFat was
    // written. Callers still apply the returned in-memory state in that case.
    pub(super) fn texfat_transaction<T>(
        &mut self,
        protected: &[(Stream, Range<u64>)],
        remaining_orphans: u32,
        alias_count: Option<(u64, u32)>,
        operation: impl FnOnce(&mut Self, &mut ClusterCopies<'_>) -> Result<T, u32>,
    ) -> Result<(T, Result<(), u32>), u32> {
        self.texfat_transaction_with_dirty(protected, remaining_orphans, alias_count, false, operation)
    }

    pub(super) fn texfat_transaction_with_dirty<T>(
        &mut self,
        protected: &[(Stream, Range<u64>)],
        remaining_orphans: u32,
        alias_count: Option<(u64, u32)>,
        keep_dirty: bool,
        operation: impl FnOnce(&mut Self, &mut ClusterCopies<'_>) -> Result<T, u32>,
    ) -> Result<(T, Result<(), u32>), u32> {
        if !self.texfat_writable() {
            return Err(EROFS);
        }
        let (scratch, stack) = self.texfat_workspace.take().ok_or(EROFS)?;
        let result = self.texfat_transaction_with_workspace(
            protected,
            remaining_orphans,
            alias_count,
            keep_dirty,
            operation,
            scratch,
            stack,
        );
        self.texfat_workspace = Some((scratch, stack));
        result
    }

    fn texfat_transaction_with_workspace<T>(
        &mut self,
        protected: &[(Stream, Range<u64>)],
        remaining_orphans: u32,
        alias_count: Option<(u64, u32)>,
        keep_dirty: bool,
        operation: impl FnOnce(&mut Self, &mut ClusterCopies<'_>) -> Result<T, u32>,
        scratch: &mut [u8],
        stack: &mut [RepairCursor],
    ) -> Result<(T, Result<(), u32>), u32> {
        let (claimed, preserve) =
            self.verify_texfat_allocations(scratch, stack, protected, alias_count)?;
        let inactive = self.inactive_bitmap.ok_or(EIO)?;
        self.volume
            .stage_texfat_pair(self.bitmap, inactive, preserve)?;
        let mut copies = ClusterCopies {
            inactive_bitmap: inactive,
            claimed,
            next_free: 2,
        };
        let value = operation(self, &mut copies)?;
        let active = self.geometry().active_fat;
        let result = self.volume.publish_texfat_pair(keep_dirty || remaining_orphans != 0);
        if self.geometry().active_fat != active {
            self.inactive_bitmap = Some(self.bitmap);
            self.bitmap = inactive;
            self.orphaned = remaining_orphans;
        }
        if result.is_err() {
            self.volume.freeze();
        }
        if self.geometry().active_fat == active {
            result?;
            return Err(EIO);
        }
        Ok((value, result))
    }

    fn verify_texfat_allocations<'b>(
        &mut self,
        scratch: &'b mut [u8],
        stack: &mut [RepairCursor],
        protected: &[(Stream, Range<u64>)],
        alias_count: Option<(u64, u32)>,
    ) -> Result<(&'b [u8], &'b [u8]), u32> {
        let (claimed, preserve) =
            inspect_allocations(self, scratch, stack, None, protected, alias_count, None)?;
        let mut block = [0; 512];
        for (index, bits) in claimed.chunks(block.len()).enumerate() {
            let bytes = &mut block[..bits.len()];
            if self.volume.read(self.bitmap, index as u64 * 512, bytes)? != bits.len()
                || bits
                    .iter()
                    .zip(bytes)
                    .any(|(owned, used)| owned & !*used != 0)
            {
                return Err(EIO);
            }
        }
        Ok((claimed, preserve))
    }
}

/// Restore missing allocated bits after checking every supported directory
/// entry and rejecting shared cluster chains. The device must be offline.
/// Occupied bits without a known owner and a pre-existing dirty flag are kept.
/// Supply two bitmap-sized blocks of scratch for fragmented TexFAT destinations.
pub fn repair_allocation_bitmap<D: BlockDevice>(
    volume: Volume<D>,
    upcase: &mut UpcaseTable,
    claimed: &mut [u8],
    stack: &mut [RepairCursor],
) -> Result<u32, u32> {
    let (mut fs, claimed, preserve) = inspect(volume, upcase, claimed, stack, None)?;
    let mut block = [0; 512];
    let mut repaired = 0;
    let mut dirty = None;
    let mut staged = false;
    for (index, bits) in claimed.chunks(512).enumerate() {
        let offset = index as u64 * 512;
        let bytes = &mut block[..bits.len()];
        if fs.volume.read(fs.bitmap, offset, bytes)? != bits.len() {
            return Err(EIO);
        }
        let mut changed = 0;
        for (byte, &owned) in bytes.iter_mut().zip(bits) {
            changed += (owned & !*byte).count_ones();
            *byte |= owned;
        }
        if changed != 0 {
            if let Some(inactive) = fs.inactive_bitmap {
                if !staged {
                    fs.volume.stage_texfat_pair(fs.bitmap, inactive, preserve)?;
                    staged = true;
                }
                fs.volume.write_inactive_bitmap(inactive, offset, bytes)?;
            } else {
                if dirty.is_none() {
                    dirty = Some(fs.volume.begin_offline_repair()?);
                }
                fs.volume
                    .write_bytes(fs.bitmap, offset, bytes.len() as u64, Some(bytes))?;
            }
            repaired += changed;
        }
    }
    if let Some(keep_dirty) = dirty {
        fs.volume.finish_update(keep_dirty)?;
    }
    if staged {
        fs.volume
            .publish_texfat_pair(fs.geometry().flags & 2 != 0)?;
    }
    Ok(repaired)
}

fn inspect<'a, 'b, D: BlockDevice>(
    volume: Volume<D>,
    upcase: &'a mut UpcaseTable,
    claimed: &'b mut [u8],
    stack: &mut [RepairCursor],
    plan: Option<&mut RepairPlan<'_>>,
) -> Result<(Filesystem<'a, D>, &'b [u8], &'b [u8]), u32> {
    let mut fs = Filesystem::from_volume(volume, upcase, false)?;
    let (claimed, preserve) = inspect_allocations(&mut fs, claimed, stack, plan, &[], None, None)?;
    Ok((fs, claimed, preserve))
}

fn inspect_allocations<'b, D: BlockDevice>(
    fs: &mut Filesystem<'_, D>,
    claimed: &'b mut [u8],
    stack: &mut [RepairCursor],
    mut plan: Option<&mut RepairPlan<'_>>,
    protected: &[(Stream, Range<u64>)],
    alias_count: Option<(u64, u32)>,
    clean: Option<&mut CleanLinks<'_>>,
) -> Result<(&'b [u8], &'b [u8]), u32> {
    let geometry = fs.geometry();
    if geometry.revision != 0x0100 {
        return Err(ENOTSUP);
    }
    let length = geometry.cluster_count.div_ceil(8) as usize;
    let (claimed, scratch) = claimed.split_at_mut_checked(length).ok_or(ENOMEM)?;
    claimed.fill(0);
    claim(&mut fs.volume, claimed, fs.root, None)?;
    for stream in [fs.bitmap, fs.upcase_stream] {
        claim(&mut fs.volume, claimed, stream, plan.as_deref_mut())?;
    }
    let mut preserve: &[u8] = &[];
    if let Some(inactive) = fs.inactive_bitmap {
        if inactive.data_length != fs.bitmap.data_length {
            return Err(ENOTSUP);
        }
        if let Some(target) = fs.volume.texfat_bitmap_destination(inactive)? {
            claim(&mut fs.volume, claimed, target, None)?;
            fs.validate_allocation(target)?;
            fs.inactive_bitmap = Some(target);
        } else {
            let scratch = scratch.get_mut(..length).ok_or(ENOMEM)?;
            claim_inactive_bitmap(fs, inactive, claimed, scratch)?;
            preserve = scratch;
        }
    }
    scan_tree(fs, claimed, stack, plan, protected, alias_count, clean)?;

    Ok((claimed, preserve))
}

fn claim_inactive_bitmap<D: BlockDevice>(
    fs: &mut Filesystem<'_, D>,
    bitmap: Stream,
    claimed: &mut [u8],
    preserve: &mut [u8],
) -> Result<(), u32> {
    preserve.fill(0);
    let count = fs.volume.stream_clusters(bitmap)?;
    let mut cluster = bitmap.first_cluster;
    for index in 0..count {
        if !fs.cluster_allocated(cluster)? || fs.volume.fat_entry(cluster)? == BAD_CLUSTER {
            return Err(EIO);
        }
        claim_cluster(claimed, cluster)?;
        let bit = cluster - 2;
        preserve[(bit / 8) as usize] |= 1 << (bit % 8);
        match fs.volume.inactive_fat_next(cluster)? {
            Some(next) if index + 1 < count => cluster = next,
            None if index + 1 == count => return Ok(()),
            _ => return Err(EIO),
        }
    }
    Err(EIO)
}

fn scan_tree<D: BlockDevice>(
    fs: &mut Filesystem<'_, D>,
    claimed: &mut [u8],
    stack: &mut [RepairCursor],
    mut plan: Option<&mut RepairPlan<'_>>,
    protected: &[(Stream, Range<u64>)],
    mut alias_count: Option<(u64, u32)>,
    mut clean: Option<&mut CleanLinks<'_>>,
) -> Result<(), u32> {
    *stack.first_mut().ok_or(ENOMEM)? = RepairCursor {
        stream: Some(fs.root),
        ..RepairCursor::default()
    };
    let texfat = fs.geometry().fat_count == 2;
    let cluster_size = u64::from(fs.cluster_size());
    let mut depth = 1;
    let mut name = [0; 255];
    while depth != 0 {
        let cursor = &mut stack[depth - 1];
        let stream = cursor.stream.ok_or(EIO)?;
        let mut directory = Directory::new(stream, cursor.offset)?;
        let Some(record) = directory.next(&mut fs.volume)? else {
            depth -= 1;
            continue;
        };
        let offset = cursor.offset;
        cursor.offset += RECORD;
        match record[0] {
            1..=0x7f => (),
            0x81..=0x83 if depth == 1 => (),
            0xa0..=0xbf => {
                claim_benign_set(fs, claimed, stream, offset, &record, &mut directory)?;
                cursor.offset += u64::from(record[1]) * RECORD;
                if texfat && record[0] == TEXFAT_PADDING {
                    if offset < cursor.repair_end
                        || protected.iter().any(|(parent, range)| {
                            *parent == stream
                                && offset < range.end.next_multiple_of(cluster_size)
                                && cursor.offset > range.start / cluster_size * cluster_size
                        })
                    {
                        return Err(ENOTSUP);
                    }
                    cursor.padding_end = cursor.offset.div_ceil(cluster_size) * cluster_size;
                }
            }
            0x85 => {
                let mut hash = None;
                let mut checksum_mismatch = false;
                let repair = if plan.is_some() {
                    SetRepair::NameHash(&mut hash)
                } else if clean
                    .as_ref()
                    .is_some_and(|scan| scan.resume_counts && scan.store == Some(stream))
                {
                    SetRepair::LinkCount(&mut checksum_mismatch)
                } else {
                    SetRepair::None
                };
                let (entry, supported) = read_set(
                    &mut fs.volume,
                    &mut directory,
                    &record,
                    fs.upcase,
                    &mut name,
                    repair,
                )?;
                if !supported {
                    return Err(ENOTSUP);
                }
                if let Some(clean) = clean.as_deref_mut() {
                    clean.observe(
                        fs,
                        stream,
                        entry,
                        &name[..entry.name_length as usize],
                        checksum_mismatch,
                    )?;
                }
                if let Some((inode, remaining)) = alias_count.as_mut() {
                    if entry.links() == Links::Alias(*inode) {
                        *remaining = remaining.checked_sub(1).ok_or(EIO)?;
                    }
                }
                claim(&mut fs.volume, claimed, entry.stream, plan.as_deref_mut())?;
                if let Some((hash, checksum)) = hash {
                    if texfat && !stable_texfat_cluster(stream, entry.offset, cluster_size) {
                        if entry.offset < cursor.padding_end {
                            return Err(ENOTSUP);
                        }
                        // Include the hash in the stream extension record.
                        cursor.repair_end =
                            (entry.offset + RECORD + 6).div_ceil(cluster_size) * cluster_size;
                    }
                    plan.as_deref_mut().ok_or(EIO)?.push(RepairEdit::NameHash {
                        directory: stream,
                        offset: entry.offset,
                        hash,
                        checksum,
                    })?;
                }
                let extras =
                    entry.offset + (2 + u64::from(entry.name_length).div_ceil(15)) * RECORD;
                for offset in (extras..entry.next_offset).step_by(RECORD as usize) {
                    let mut secondary = [0; RECORD as usize];
                    if fs.volume.read(stream, offset, &mut secondary)? != secondary.len() {
                        return Err(EIO);
                    }
                    if let Some(auxiliary) = auxiliary_stream(&secondary, secondary[1]) {
                        claim(&mut fs.volume, claimed, auxiliary, plan.as_deref_mut())?;
                    }
                }
                cursor.offset = entry.next_offset;
                if entry.is_directory() {
                    *stack.get_mut(depth).ok_or(ENOMEM)? = RepairCursor {
                        stream: Some(entry.stream),
                        ..RepairCursor::default()
                    };
                    depth += 1;
                }
            }
            _ => return Err(ENOTSUP),
        }
    }
    if alias_count.is_some_and(|(_, remaining)| remaining != 0) {
        return Err(EIO);
    }
    Ok(())
}

fn claim_benign_set<D: BlockDevice>(
    fs: &mut Filesystem<'_, D>,
    claimed: &mut [u8],
    stream: Stream,
    offset: u64,
    primary: &[u8; RECORD as usize],
    directory: &mut Directory,
) -> Result<(), u32> {
    let mut sum = checksum16(checksum16(0, &primary[..2]), &primary[4..]);
    for _ in 0..primary[1] {
        let secondary = directory.next(&mut fs.volume)?.ok_or(EIO)?;
        if secondary[0] & 0xc0 != 0xc0 {
            return Err(EIO);
        }
        sum = checksum16(sum, &secondary);
    }
    if sum != le16(primary, 2) {
        return Err(EIO);
    }

    claim_benign_allocation(fs, claimed, primary, primary[4])?;
    let mut secondary = [0; RECORD as usize];
    for i in 1..=u64::from(primary[1]) {
        if fs
            .volume
            .read(stream, offset + i * RECORD, &mut secondary)?
            != secondary.len()
        {
            return Err(EIO);
        }
        claim_benign_allocation(fs, claimed, &secondary, secondary[1])?;
    }
    Ok(())
}

fn claim_benign_allocation<D: BlockDevice>(
    fs: &mut Filesystem<'_, D>,
    claimed: &mut [u8],
    record: &[u8; RECORD as usize],
    flags: u8,
) -> Result<(), u32> {
    match auxiliary_stream(record, flags) {
        Some(allocation) if !allocation.contiguous || allocation.data_length != 0 => {
            claim(&mut fs.volume, claimed, allocation, None)?;
            fs.validate_allocation(allocation)
        }
        None if flags & 2 == 0 => Ok(()),
        _ => Err(EIO),
    }
}

fn auxiliary_stream(record: &[u8; RECORD as usize], flags: u8) -> Option<Stream> {
    let length = le64(record, 24);
    (flags & 1 != 0).then(|| Stream {
        first_cluster: le32(record, 20),
        data_length: length,
        valid_data_length: length,
        contiguous: flags & 2 != 0,
    })
}

fn claim<D: BlockDevice>(
    volume: &mut Volume<D>,
    claimed: &mut [u8],
    stream: Stream,
    mut plan: Option<&mut RepairPlan<'_>>,
) -> Result<(), u32> {
    let count = volume.stream_clusters(stream)?;
    let mut cluster = stream.first_cluster;
    for remaining in (0..count).rev() {
        claim_cluster(claimed, cluster)?;
        if stream.contiguous {
            cluster += 1;
        } else if remaining == 0 {
            let tail = volume.fat_entry(cluster)?;
            if tail != END_OF_CHAIN {
                let max = volume.geometry().cluster_count + 1;
                if tail != 0 && !(2..=max).contains(&tail) {
                    return Err(EIO);
                }
                plan.as_deref_mut()
                    .ok_or(EIO)?
                    .push(RepairEdit::FatEnd(cluster))?;
            }
        } else {
            cluster = volume.fat_next(cluster)?.ok_or(EIO)?;
        }
    }
    Ok(())
}

fn claim_cluster(claimed: &mut [u8], cluster: u32) -> Result<(), u32> {
    let bit = cluster - 2;
    let byte = &mut claimed[(bit / 8) as usize];
    let mask = 1 << (bit % 8);
    if *byte & mask != 0 {
        return Err(EIO);
    }
    *byte |= mask;
    Ok(())
}
