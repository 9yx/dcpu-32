mod texfat_links;

use super::{
    repair::ClusterCopies,
    directory::{
        attributes_for_mode, checksum16, name_hash, valid_name_unit, ChangeTime, Directory,
    },
    timestamp::{self, Kind, TIMESTAMP_BYTES},
    volume::{le16, le32, le64, WriteData},
    Entry, Filesystem, Links, Stream, UnixMetadata, UpcaseTable, Volume,
};
use crate::{
    block::BlockDevice,
    stat::{TimeUpdate, Timespec},
    EEXIST, EFBIG, EINVAL, EIO, EISDIR, ENAMETOOLONG, ENOENT, ENOSPC, ENOTDIR, ENOTEMPTY, ENOTSUP,
    EROFS,
};

const ENTRY_SIZE: usize = 32;
const MAX_DIRECTORY: u64 = 256 * 1024 * 1024;
struct Placement {
    offset: u64,
    end: u64,
    end_marker: bool,
    length: u64,
    growth: u32,
}

enum SetDestination<'a> {
    Active,
    Inactive,
    Sector { offset: u64, bytes: &'a mut [u8; 512], hidden_tail: bool },
}

struct RenameSet<'a> {
    place: Placement,
    units: &'a [u16],
    primary: [u8; ENTRY_SIZE],
    extension: [u8; ENTRY_SIZE],
    renamed: Entry,
    metadata_only: bool,
    patch: Option<(u64, WriteData<'a>)>,
}

pub(crate) enum EntryParent<'a> {
    Stream(Stream),
    Directory(&'a mut Entry, Option<Stream>),
}

#[derive(Clone, Copy)]
pub(crate) enum Resize {
    Length(u64),
    TruncateOnOpen,
}

impl Resize {
    pub(crate) fn length(self) -> u64 {
        match self {
            Self::Length(length) => length,
            Self::TruncateOnOpen => 0,
        }
    }

    fn apply_mode(self, entry: &mut Entry) {
        if matches!(self, Self::Length(_)) {
            clear_set_id(entry);
        }
    }
}

impl EntryParent<'_> {
    fn stream(&self) -> Stream {
        match self {
            Self::Stream(stream) => *stream,
            Self::Directory(entry, _) => entry.stream,
        }
    }
}

pub(crate) struct RenameResult {
    pub entry: Entry,
    pub old_parent: Entry,
    pub remaining_body: Option<Entry>,
    pub publication: Result<(), u32>,
}

#[derive(Clone, Copy)]
enum AllocationAction {
    Validate,
    Release,
    ReleaseStaged,
}

const EMPTY: Stream = Stream {
    first_cluster: 0,
    data_length: 0,
    valid_data_length: 0,
    contiguous: false,
};

impl<D: BlockDevice> Filesystem<'_, D> {
    pub fn read_only(&self) -> bool {
        self.volume.read_only()
    }

    pub(crate) fn texfat_writable(&self) -> bool {
        self.volume.permits_texfat_update() && self.texfat_workspace.is_some()
    }

    pub(crate) fn texfat_entry_writable(&self, parent: Stream, entry: Entry) -> bool {
        self.texfat_writable()
            && !parent.contiguous
            && entry.offset >= u64::from(self.cluster_size())
    }

    pub(crate) fn texfat_data_entry_writable(&self, parent: Stream, entry: Entry) -> bool {
        self.texfat_entry_writable(parent, entry)
            || (self.texfat_writable()
                && stream_and_checksum_fit_sector(entry)
                && !entry.is_directory()
                && !entry.is_symlink()
                && matches!(entry.links(), Links::None | Links::Backing(_)))
    }

    pub(crate) fn texfat_may_move_data_entry(
        &self,
        parent: Entry,
        backing: Option<Stream>,
        entry: Entry,
    ) -> bool {
        let size = u64::from(self.cluster_size());
        self.texfat_writable()
            && !parent.stream.contiguous
            && entry.offset < size
            && !stream_and_checksum_fit_sector(entry)
            && entry.next_offset - entry.offset < 512
            && !entry.is_directory()
            && !entry.is_symlink()
            && matches!(entry.links(), Links::None | Links::Backing(_))
            && (parent.stream.data_length >= 2 * size
                || parent.stream == self.root
                || backing.is_some_and(|backing| self.texfat_entry_writable(backing, parent)))
    }

    pub fn flush(&mut self) -> Result<(), u32> {
        self.volume.flush()
    }

    /// Create an entry and, if needed, extend its containing directory.
    /// A non-root directory is identified by its entry in the grandparent stream.
    pub fn create(
        &mut self,
        parent: &mut Entry,
        grandparent: Option<Stream>,
        name: &str,
        directory: bool,
        read_only: bool,
    ) -> Result<Entry, u32> {
        self.create_entry(
            parent,
            grandparent,
            name,
            directory,
            read_only,
            UnixMetadata::default(),
            None,
        )
    }

    pub(crate) fn create_entry(
        &mut self,
        parent: &mut Entry,
        grandparent: Option<Stream>,
        name: &str,
        directory: bool,
        read_only: bool,
        mut unix: UnixMetadata,
        target: Option<&[u8]>,
    ) -> Result<Entry, u32> {
        unix.symlink = target.is_some();
        if ((unix.fifo || unix.socket || unix.device.is_some()) && (directory || unix.symlink))
            || (unix.socket && (unix.fifo || unix.mode.is_none()))
            || (unix.device.is_some()
                && (unix.fifo || unix.socket || unix.mode.is_none() || !matches!(unix.links, Links::None)))
        {
            return Err(EINVAL);
        }
        if let Some(target) = target {
            if directory {
                return Err(EINVAL);
            }
            validate_symlink_target(target)?;
        }
        if !parent.is_directory() {
            return Err(ENOTDIR);
        }
        let texfat = self.geometry().fat_count == 2;
        if self.read_only() && !self.texfat_writable() {
            return Err(EROFS);
        }
        let link_store = directory && unix.links == Links::Store && parent.stream == self.root;
        if texfat && unix.links != Links::None && !link_store {
            return Err(ENOTSUP);
        }
        let mut units = [0; 255];
        let units = encode_name(name, &mut units)?;
        match self.lookup(parent.stream, name) {
            Ok(_) => return Err(EEXIST),
            Err(ENOENT) => (),
            Err(error) => return Err(error),
        }

        let now = self.now()?;
        let ctime = now.filter(|_| matches!(unix.links, Links::None | Links::Backing(_)));
        let bytes = (3 + units.len().div_ceil(15) + usize::from(ctime.is_some())
            + usize::from(unix.device.is_some())) as u64
            * ENTRY_SIZE as u64;
        let cluster_size = u64::from(self.cluster_size());
        let stable_backing =
            grandparent.filter(|&backing| texfat && !self.texfat_entry_writable(backing, *parent));
        let sector_only = stable_backing.is_some()
            && (parent.stream.data_length == cluster_size
                || (parent.stream.contiguous && !stream_and_checksum_fit_sector(*parent)));
        let (placement, sector_backing) = if sector_only {
            (self.place_texfat_sector(parent.stream, bytes)?, stable_backing)
        } else {
            self.prepare_texfat_directory_chain(parent, grandparent)?;
            match self.place(*parent, grandparent, bytes, None) {
                Ok(place) if place.growth == 0 || stable_backing.is_none() => (place, None),
                Ok(_) | Err(ENOTSUP | ENOSPC) if stable_backing.is_some() => {
                    (self.place_texfat_sector(parent.stream, bytes)?, stable_backing)
                }
                Ok(_) => return Err(ENOTSUP),
                Err(error) => return Err(error),
            }
        };
        let now = now.unwrap_or_else(|| timestamp::clock_time(Timespec::default()));
        let mut timestamps = [0; TIMESTAMP_BYTES];
        for kind in [Kind::Created, Kind::Modified, Kind::Accessed] {
            timestamp::encode(&mut timestamps, kind, now)?;
        }
        let attributes = (if directory { 0x10u16 } else { 0x20u16 })
            | if unix.links == Links::Store { 0x06 } else { 0 }
            | u16::from(read_only);
        let mut entry = Entry {
            stream: EMPTY,
            attributes,
            offset: placement.offset,
            next_offset: placement.end,
            name_length: units.len() as u8,
            timestamps,
            unix: Some(unix),
            ctime,
        };
        if let Some(backing) = sector_backing {
            return self.create_texfat_sector_entry(
                parent, backing, &placement, units, entry, target,
            );
        }
        if texfat {
            return self.create_texfat_entry(parent, grandparent, &placement, units, entry, target);
        }
        let length = target.map_or(if directory { cluster_size } else { 0 }, |target| {
            target.len() as u64
        });
        let growth = length.div_ceil(cluster_size) as u32;
        let required = placement.growth + growth;
        if required != 0 && self.find_free(2, required)?.is_none() {
            return Err(ENOSPC);
        }
        let mut updated_parent = *parent;
        self.mark_modified(&mut updated_parent)?;

        self.volume.begin_update()?;
        let parent_stream = self.grow_directory(parent.stream, &placement)?;
        updated_parent.stream = parent_stream;
        let mut stream = EMPTY;
        if growth != 0 {
            stream = self.grow(stream, growth, length)?;
            stream.valid_data_length = length;
            self.volume.write_bytes(stream, 0, length, target)?;
        }
        self.volume.flush()?;

        entry.stream = stream;
        let (primary, extension) = create_records(entry);
        Self::publish_set(
            &mut self.volume,
            self.upcase,
            parent_stream,
            &placement,
            primary,
            extension,
            units,
            None,
            Some(unix),
            ctime,
            SetDestination::Active,
        )?;
        self.store_parent(grandparent, *parent, updated_parent)?;
        self.finish_update()?;
        self.update_parent(parent, grandparent, updated_parent);
        Ok(entry)
    }

    pub(crate) fn texfat_create_needs_directory_growth(
        &mut self,
        directory: Entry,
        backing: Stream,
        name: &str,
    ) -> Result<bool, u32> {
        if !self.texfat_writable()
            || directory.stream.contiguous
            || self.texfat_entry_writable(backing, directory)
        {
            return Ok(false);
        }
        let units = encode_name(name, &mut [0; 255])?.len();
        let bytes = (3 + units.div_ceil(15) + usize::from(self.clock.is_some())) as u64
            * ENTRY_SIZE as u64;
        let first_mutable = u64::from(self.cluster_size());
        let stream = directory.stream;
        let offset = match self.find_entry_space(stream, bytes, first_mutable) {
            Ok((offset, _)) => offset,
            Err(ENOTSUP) => first_mutable,
            Err(error) => return Err(error),
        };
        Ok(offset + bytes > stream.data_length)
    }

    pub(crate) fn prepare_texfat_directory_chain(
        &mut self,
        directory: &mut Entry,
        backing: Option<Stream>,
    ) -> Result<(), u32> {
        if self.geometry().fat_count != 2 || !directory.stream.contiguous {
            return Ok(());
        }
        if !self.texfat_writable() {
            return Err(EROFS);
        }
        let backing = backing.ok_or(ENOTSUP)?;
        let original = *directory;
        let copy = self.texfat_entry_writable(backing, original);
        if !copy && !stream_and_checksum_fit_sector(original) {
            return Err(ENOTSUP);
        }
        let bytes = original.offset..original.next_offset;
        let protected = copy.then_some((backing, bytes.clone()));
        let (updated, publication) =
            self.texfat_transaction(protected.as_slice(), self.orphaned, None, |fs, copies| {
                let mut updated = original;
                updated.stream.contiguous = false;
                updated.stream = copies.update_file(fs, original.stream, updated.stream, None)?;
                if copy {
                    copies.copy_directory_range(fs, backing, bytes)?;
                    fs.volume.with_inactive_fat(|volume| {
                        store_entry_records(volume, backing, original, updated)
                    })?;
                }
                Ok(updated)
            })?;
        if !copy {
            // NoFatChain still resolves the same clusters while the newly
            // published chain is unused. Change the flag only afterwards.
            publication?;
            return self.update_texfat_entry_sector(backing, directory, updated)?;
        }
        *directory = updated;
        publication
    }

    fn create_texfat_entry(
        &mut self,
        parent: &mut Entry,
        grandparent: Option<Stream>,
        placement: &Placement,
        units: &[u16],
        mut entry: Entry,
        target: Option<&[u8]>,
    ) -> Result<Entry, u32> {
        let original_parent = *parent;
        let mut updated_parent = original_parent;
        self.mark_modified(&mut updated_parent)?;
        let grandparent =
            grandparent.filter(|_| placement.growth != 0 || updated_parent != original_parent);
        let mut stable_parent = None;
        let mut stable_written = false;
        let grandparent = if let Some(backing) =
            grandparent.filter(|&backing| !self.texfat_entry_writable(backing, original_parent))
        {
            if placement.growth != 0 {
                return Err(ENOTSUP);
            }
            let (sector, block, updated) = self.build_texfat_entry_sector(
                backing, original_parent, updated_parent, None, None,
            )?;
            stable_parent = Some((backing, sector, block, updated));
            None
        } else {
            grandparent
        };
        let modified_end = if placement.end_marker && placement.end < placement.length {
            placement.end + ENTRY_SIZE as u64
        } else {
            placement.end
        };
        let mut protected = [
            (parent.stream, placement.offset..modified_end),
            (EMPTY, 0..0),
        ];
        let mut protected_count = 1;
        if let Some(stream) = grandparent {
            protected[1] = (stream, parent.offset..parent.next_offset);
            protected_count += 1;
        }
        let result = self.texfat_transaction(
            &protected[..protected_count],
            self.orphaned,
            None,
            |fs, copies| {
                let directory = original_parent.stream;
                updated_parent.stream = copies.grow_directory(fs, directory, placement.length)?;
                copies.copy_directory_range(fs, directory, placement.offset..modified_end)?;
                if let Some(backing) = grandparent {
                    copies.copy_directory_range(
                        fs,
                        backing,
                        original_parent.offset..original_parent.next_offset,
                    )?;
                }
                entry.stream = fs.allocate_texfat_child(copies, entry, target)?;
                let (primary, extension) = create_records(entry);
                let upcase = fs.upcase;
                fs.volume.with_inactive_fat(|volume| {
                    if let Some(backing) = grandparent {
                        store_entry_records(volume, backing, original_parent, updated_parent)?;
                    }
                    Ok(())
                })?;
                Self::publish_set(
                    &mut fs.volume,
                    upcase,
                    updated_parent.stream,
                    placement,
                    primary,
                    extension,
                    units,
                    None,
                    entry.unix,
                    entry.ctime,
                    SetDestination::Inactive,
                )?;
                if let Some((backing, sector, block, _)) = &stable_parent {
                    fs.volume.begin_directory_update()?;
                    fs.volume.write_bytes(*backing, *sector, 512, Some(block))?;
                    stable_written = true;
                }
                Ok(updated_parent)
            },
        );
        if let Some((_, _, _, updated)) = stable_parent.filter(|_| stable_written) {
            *parent = updated;
        }
        let (updated_parent, publication) = result?;
        *parent = updated_parent;
        if original_parent.stream == self.root {
            self.root = parent.stream;
        }
        publication?;
        Ok(entry)
    }

    fn allocate_texfat_child(
        &mut self,
        copies: &mut ClusterCopies<'_>,
        mut entry: Entry,
        target: Option<&[u8]>,
    ) -> Result<Stream, u32> {
        let size = u64::from(self.cluster_size());
        if entry.is_directory() {
            entry.stream = copies.grow_directory(self, EMPTY, 2 * size)?;
            let mut padding = [0; 512];
            for record in padding.chunks_exact_mut(ENTRY_SIZE) {
                record[0] = 1;
            }
            self.volume.with_inactive_fat(|volume| {
                for offset in (0..size).step_by(padding.len()) {
                    volume.write_bytes(
                        entry.stream,
                        offset,
                        padding.len() as u64,
                        Some(&padding),
                    )?;
                }
                Ok(())
            })?;
        } else if let Some(target) = target {
            let length = target.len() as u64;
            let stream = Stream {
                data_length: length,
                valid_data_length: length,
                ..EMPTY
            };
            entry.stream = copies.update_file(self, EMPTY, stream, Some((0, WriteData::Bytes(target))))?;
        }
        Ok(entry.stream)
    }

    fn create_texfat_sector_entry(
        &mut self,
        parent: &mut Entry,
        backing: Stream,
        placement: &Placement,
        units: &[u16],
        mut entry: Entry,
        target: Option<&[u8]>,
    ) -> Result<Entry, u32> {
        let mut updated = *parent;
        self.mark_modified(&mut updated)?;
        if updated != *parent {
            self.build_texfat_entry_sector(backing, *parent, updated, None, None)?;
        }
        let sector = placement.offset / 512 * 512;
        let stream = parent.stream;
        let mut block = [0; 512];
        if self.volume.read(stream, sector, &mut block)? != block.len() {
            return Err(EIO);
        }

        // Until the name is written, any new stream is an orphan. Publish its
        // allocation with VolumeDirty set, then publish the name in one block.
        let allocated = entry.is_directory() || target.is_some();
        if allocated {
            let (allocated, publication) =
                self.texfat_transaction(&[], self.orphaned + 1, None, |fs, copies| {
                    fs.allocate_texfat_child(copies, entry, target)
                })?;
            publication?;
            entry.stream = allocated;
        } else {
            self.verify_texfat_metadata_update()?;
        }
        let hidden_tail = placement.end > sector + block.len() as u64;
        self.volume.begin_directory_update()?;
        let (primary, extension) = create_records(entry);
        Self::publish_set(
            &mut self.volume,
            self.upcase,
            stream,
            placement,
            primary,
            extension,
            units,
            None,
            entry.unix,
            entry.ctime,
            SetDestination::Sector {
                offset: sector,
                bytes: &mut block,
                hidden_tail,
            },
        )?;
        if hidden_tail {
            // The old marker still hides all records outside the primary block.
            self.volume.flush()?;
        }
        self.volume.write_bytes(stream, sector, 512, Some(&block))?;
        self.orphaned -= u32::from(allocated);
        self.volume.finish_update(self.orphaned != 0)?;
        if updated != *parent {
            self.update_texfat_entry_sector(backing, parent, updated)??;
        }
        Ok(entry)
    }

    fn place(
        &mut self,
        parent: Entry,
        backing: Option<Stream>,
        bytes: u64,
        replace: Option<Entry>,
    ) -> Result<Placement, u32> {
        let directory = parent.stream;
        let texfat = self.geometry().fat_count == 2;
        let (offset, end_marker) = match replace {
            Some(entry) if entry.next_offset - entry.offset >= bytes => (entry.offset, false),
            _ => {
                let minimum = if texfat {
                    u64::from(self.cluster_size())
                } else {
                    0
                };
                match self.find_entry_space(directory, bytes, minimum) {
                    Err(ENOTSUP) if texfat => {
                        self.prepare_legacy_texfat_directory(parent, backing, bytes)?;
                        self.find_entry_space(directory, bytes, minimum)?
                    }
                    result => result?,
                }
            }
        };
        let end = offset + bytes;
        let length = end
            .next_multiple_of(u64::from(self.cluster_size()))
            .max(directory.data_length);
        if length > MAX_DIRECTORY {
            return Err(ENOSPC);
        }
        let growth = self.check_resize(directory, length)?;
        Ok(Placement {
            offset,
            end,
            end_marker,
            length,
            growth,
        })
    }

    fn prepare_legacy_texfat_directory(
        &mut self,
        parent: Entry,
        backing: Option<Stream>,
        bytes: u64,
    ) -> Result<(), u32> {
        let directory = parent.stream;
        let size = u64::from(self.cluster_size());
        let length = (size + bytes)
            .next_multiple_of(size)
            .max(directory.data_length);
        if directory != self.root
            && !backing.is_some_and(|stream| self.texfat_entry_writable(stream, parent))
            && length != directory.data_length
        {
            return Err(ENOTSUP);
        }
        if length > MAX_DIRECTORY {
            return Err(ENOSPC);
        }
        self.check_resize(directory, length)?;
        let mut records = Directory::new(directory, 0)?;
        let mut marker = 0;
        while marker < size && records.next(&mut self.volume)?.is_some() {
            marker += ENTRY_SIZE as u64;
        }
        if marker == size {
            return Err(ENOTSUP);
        }
        self.verify_texfat_metadata_update()?;
        self.volume.begin_directory_update()?;

        // Everything after the old marker is hidden. Make the replacement
        // end of directory durable before making the old marker reusable.
        if size < directory.data_length {
            self.volume.write_bytes(directory, size, 1, Some(&[0]))?;
        }
        let mut deleted = [0; 512];
        for record in deleted.chunks_exact_mut(ENTRY_SIZE) {
            record[0] = 1;
        }
        let mut offset = marker + ENTRY_SIZE as u64;
        while offset < size {
            let count = (deleted.len() as u64 - offset % deleted.len() as u64) as usize;
            self.volume
                .write_bytes(directory, offset, count as u64, Some(&deleted[..count]))?;
            offset += count as u64;
        }
        self.volume.flush()?;
        self.volume.write_bytes(directory, marker, 1, Some(&[1]))?;
        self.volume.finish_update(self.orphaned != 0)
    }

    fn grow_directory(&mut self, directory: Stream, place: &Placement) -> Result<Stream, u32> {
        let mut stream = self.grow(directory, place.growth, place.length)?;
        stream.valid_data_length = place.length;
        if place.growth != 0 {
            let old_length = directory.data_length;
            self.volume
                .write_bytes(stream, old_length, place.length - old_length, None)?;
            self.volume.flush()?;
        }
        Ok(stream)
    }

    fn store_parent(
        &mut self,
        backing: Option<Stream>,
        parent: Entry,
        updated: Entry,
    ) -> Result<(), u32> {
        if let Some(backing) = backing.filter(|_| updated != parent) {
            self.store_entry(backing, parent, updated)?;
        }
        Ok(())
    }

    fn update_parent(&mut self, parent: &mut Entry, grandparent: Option<Stream>, updated: Entry) {
        *parent = updated;
        if grandparent.is_none() {
            self.root = updated.stream;
        }
    }

    fn publish_set(
        volume: &mut Volume<D>,
        upcase: &UpcaseTable,
        directory: Stream,
        place: &Placement,
        mut primary: [u8; ENTRY_SIZE],
        mut extension: [u8; ENTRY_SIZE],
        units: &[u16],
        extra: Option<(Stream, core::ops::Range<u64>)>,
        mut unix: Option<UnixMetadata>,
        mut ctime: Option<Timespec>,
        mut destination: SetDestination<'_>,
    ) -> Result<(), u32> {
        const SIZE: u64 = ENTRY_SIZE as u64;
        primary[1] = ((place.end - place.offset) / SIZE - 1) as u8;
        extension[3] = units.len() as u8;
        extension[4..6].copy_from_slice(&name_hash(upcase, units).to_le_bytes());
        let mut checksum = checksum16(checksum16(0, &primary[..2]), &primary[4..]);
        checksum = checksum16(checksum, &extension);
        let mut write = |volume: &mut Volume<D>, offset, record: &[u8; ENTRY_SIZE]| {
            match &mut destination {
                SetDestination::Inactive => volume.with_inactive_fat(|volume| {
                    volume.write_bytes(directory, offset, SIZE, Some(record))
                }),
                SetDestination::Active => volume.write_bytes(directory, offset, SIZE, Some(record)),
                SetDestination::Sector { offset: sector, bytes, hidden_tail } => {
                    let start = offset.checked_sub(*sector).ok_or(EIO)? as usize;
                    if *hidden_tail && start >= bytes.len() {
                        return volume.write_bytes(directory, offset, SIZE, Some(record));
                    }
                    bytes.get_mut(start..start + ENTRY_SIZE).ok_or(EIO)?.copy_from_slice(record);
                    Ok(())
                }
            }
        };
        let mut offset = place.offset + SIZE;
        write(volume, offset, &extension)?;
        offset += SIZE;
        for units in units.chunks(15) {
            let record = name_record(units);
            checksum = checksum16(checksum, &record);
            write(volume, offset, &record)?;
            offset += SIZE;
        }
        let new_device = extra.is_none().then(|| unix.and_then(|unix| unix.device)).flatten();
        if let Some((source, records)) = extra {
            let mut record = [0; ENTRY_SIZE];
            for from in records.step_by(ENTRY_SIZE) {
                if volume.read(source, from, &mut record)? != ENTRY_SIZE {
                    return Err(EIO);
                }
                if UnixMetadata::matches(&record) {
                    if let Some(replacement) = unix.take() {
                        record = replacement.encode();
                    }
                }
                if ChangeTime::matches(&record) {
                    if let Some(time) = ctime.take() {
                        record = ChangeTime::encode(time);
                    }
                }
                checksum = checksum16(checksum, &record);
                write(volume, offset, &record)?;
                offset += SIZE;
            }
        }
        for record in [
            unix.map(UnixMetadata::encode),
            new_device.map(super::Device::encode),
            ctime.map(ChangeTime::encode),
        ]
        .into_iter()
        .flatten()
        {
            checksum = checksum16(checksum, &record);
            write(volume, offset, &record)?;
            offset += SIZE;
        }
        if place.end_marker && offset < directory.data_length {
            write(volume, offset, &[0; ENTRY_SIZE])?;
        }
        primary[2..4].copy_from_slice(&checksum.to_le_bytes());
        write(volume, place.offset, &primary)
    }

    fn find_entry_space(
        &mut self,
        directory: Stream,
        bytes: u64,
        minimum: u64,
    ) -> Result<(u64, bool), u32> {
        let mut free = 0;
        let mut block = [0; 512];
        for offset in (0..directory.data_length).step_by(block.len()) {
            if self.volume.read(directory, offset, &mut block)? != block.len() {
                return Err(EIO);
            }
            for index in (0..block.len()).step_by(ENTRY_SIZE) {
                let position = offset + index as u64;
                if position < minimum {
                    if block[index] == 0 {
                        return Err(ENOTSUP);
                    }
                    continue;
                }
                match block[index] {
                    0 => return Ok((position - free, true)),
                    1..=0x7f => {
                        free += ENTRY_SIZE as u64;
                        if free == bytes {
                            return Ok((position + ENTRY_SIZE as u64 - free, false));
                        }
                    }
                    _ => free = 0,
                }
            }
        }
        Ok((directory.data_length - free, true))
    }

    fn place_texfat_sector(
        &mut self,
        directory: Stream,
        bytes: u64,
    ) -> Result<Placement, u32> {
        let (place, old_marker) = self.find_texfat_sector_space(directory, bytes)?;
        if let Some(marker) = old_marker {
            let sector = marker / 512 * 512;
            let mut block = [0; 512];
            if self.volume.read(directory, sector, &mut block)? != block.len() {
                return Err(EIO);
            }
            // Keep the next block hidden until its new end marker is durable.
            self.texfat_marker_in_block(directory, sector, place.offset)?;
            let start = (marker - sector) as usize;
            for record in block[start..].chunks_exact_mut(ENTRY_SIZE) {
                record[0] = 1;
            }
            self.write_texfat_entry_sector(directory, sector, &block)??;
        }
        if place.end > place.offset / 512 * 512 + 512 {
            Ok(place)
        } else {
            self.prepare_texfat_placement_marker(directory, place)
        }
    }

    fn find_texfat_sector_space(
        &mut self,
        directory: Stream,
        bytes: u64,
    ) -> Result<(Placement, Option<u64>), u32> {
        let mut block = [0; 512];
        let block_size = block.len() as u64;
        let limit = if directory.contiguous {
            directory.data_length
        } else {
            directory.data_length.min(u64::from(self.cluster_size()))
        };
        for sector in (0..limit).step_by(block.len()) {
            if self.volume.read(directory, sector, &mut block)? != block.len() {
                return Err(EIO);
            }
            let Some(place) = Self::find_texfat_block_space(&block, sector, directory, bytes) else {
                continue;
            };
            if place.end > directory.data_length {
                return Err(ENOTSUP);
            }
            let next = sector + block_size;
            // A set larger than a block can only have been placed at the end
            // marker. The allocated tail stays hidden until the primary write.
            if place.end <= next || bytes > block_size {
                return Ok((place, None));
            }
            if !directory.contiguous || next >= limit {
                return Err(ENOTSUP);
            }
            let index = block.chunks_exact(ENTRY_SIZE)
                .position(|record| record[0] == 0).ok_or(EIO)?;
            return Ok((
                Placement { offset: next, end: next + bytes, ..place },
                Some(sector + (index * ENTRY_SIZE) as u64),
            ));
        }
        Err(ENOTSUP)
    }

    fn find_texfat_block_space(
        block: &[u8; 512],
        sector: u64,
        directory: Stream,
        bytes: u64,
    ) -> Option<Placement> {
        let placement = |offset, end_marker| Placement {
            offset,
            end: offset + bytes,
            end_marker,
            length: directory.data_length,
            growth: 0,
        };
        let mut free = 0;
        for index in (0..block.len()).step_by(ENTRY_SIZE) {
            let offset = sector + index as u64;
            match block[index] {
                0 => return Some(placement(offset - free, true)),
                1..=0x7f => {
                    free += ENTRY_SIZE as u64;
                    if free == bytes {
                        return Some(placement(offset + ENTRY_SIZE as u64 - bytes, false));
                    }
                }
                _ => free = 0,
            }
        }
        None
    }

    fn prepare_texfat_placement_marker(
        &mut self,
        directory: Stream,
        mut place: Placement,
    ) -> Result<Placement, u32> {
        if place.end_marker {
            let sector = place.offset / 512 * 512;
            place.end_marker = self.texfat_marker_in_block(directory, sector, place.end)?;
        }
        Ok(place)
    }

    fn texfat_marker_in_block(
        &mut self,
        directory: Stream,
        sector: u64,
        end: u64,
    ) -> Result<bool, u32> {
        let block_end = sector + 512;
        if end > block_end || end > directory.data_length {
            return Err(ENOTSUP);
        }
        if end == directory.data_length {
            return Ok(false);
        }
        if end < block_end {
            return Ok(true);
        }
        let mut marker = [0];
        if self.volume.read(directory, end, &mut marker)? != marker.len() {
            return Err(EIO);
        }
        if marker[0] != 0 {
            // The caller found an end marker inside the old block. The next
            // block is hidden until that block is replaced, so its marker
            // can be prepared and flushed first.
            self.verify_texfat_metadata_update()?;
            self.volume.begin_directory_update()?;
            self.volume.write_bytes(directory, end, 1, Some(&[0]))?;
            self.volume.finish_update(self.orphaned != 0)?;
        }
        Ok(false)
    }

    pub(crate) fn prepare_texfat_move_source(
        &mut self,
        parent: &mut Entry,
        backing: Option<Stream>,
        file: &mut Entry,
    ) -> Result<(), u32> {
        self.prepare_texfat_move_entries(parent, backing, file, None)
    }

    pub(crate) fn prepare_texfat_move_entries(
        &mut self,
        parent: &mut Entry,
        backing: Option<Stream>,
        file: &mut Entry,
        companion: Option<&mut Entry>,
    ) -> Result<(), u32> {
        let original = parent.stream;
        if self.texfat_entry_writable(original, *file) {
            return Ok(());
        }
        let size = u64::from(self.cluster_size());
        if original.contiguous
            || file.links() == Links::Store
            || file.offset >= size
            || (!entry_fits_sector(*file) && companion.is_some())
        {
            return Err(ENOTSUP);
        }
        let sector = file.offset / 512 * 512;
        let other = companion.as_deref().copied();
        if other.is_some_and(|entry| {
            entry.links() == Links::Store
                || !entry_fits_sector(entry)
                || entry.offset / 512 * 512 != sector
                || (entry.offset < file.next_offset && file.offset < entry.next_offset)
        }) {
            return Err(ENOTSUP);
        }
        let target_end = size
            + (file.next_offset - file.offset)
            + other.map_or(0, |entry| entry.next_offset - entry.offset);
        let length = original.data_length.max(2 * size);
        let root = original == self.root;
        let grow_parent = length != original.data_length && !root;
        let original_parent = *parent;
        let backing = backing.filter(|&backing| {
            grow_parent && self.texfat_entry_writable(backing, original_parent)
        });
        if grow_parent && backing.is_none() {
            return Err(ENOTSUP);
        }
        let mut block = [0; 512];
        if self.volume.read(original, sector, &mut block)? != block.len() {
            return Err(EIO);
        }
        if !entry_fits_sector(*file) {
            self.compact_texfat_tail(original, sector, &mut block, file)?;
        }
        let entries = [Some(*file), other];
        let end = (file.next_offset.max(other.map_or(0, |entry| entry.next_offset)) - sector) as usize;
        let marker = (end..block.len())
            .step_by(ENTRY_SIZE)
            .find(|&index| block[index] == 0);
        let move_marker = marker.is_none();
        let marker = marker.unwrap_or(block.len() - ENTRY_SIZE);
        if move_marker {
            if marker < end || block[marker] & 0x80 != 0 {
                return Err(ENOTSUP);
            }
            let mut tail = Directory::new(original, sector + block.len() as u64)?;
            while let Some(record) = tail.next(&mut self.volume)? {
                if record[0] & 0x80 != 0 {
                    return Err(ENOTSUP);
                }
            }
        }
        let marker_end = target_end + u64::from(target_end < length) * ENTRY_SIZE as u64;
        let mut protected = [(original, size..marker_end), (EMPTY, 0..0)];
        let protected = if let Some(backing) = backing {
            protected[1] = (backing, original_parent.offset..original_parent.next_offset);
            &protected[..]
        } else {
            &protected[..1]
        };
        let (directory, publication) = self.texfat_transaction_with_dirty(
            protected,
            self.orphaned,
            None,
            true,
            |fs, copies| {
                let directory = copies.grow_directory(fs, original, length)?;
                for (stream, range) in protected {
                    copies.copy_directory_range(fs, *stream, range.clone())?;
                }
                fs.volume.with_inactive_fat(|volume| {
                    if let Some(backing) = backing {
                        let updated = Entry { stream: directory, ..original_parent };
                        store_entry_records(volume, backing, original_parent, updated)?;
                    }
                    let mut offset = size;
                    for entry in entries.into_iter().flatten() {
                        let bytes = entry.next_offset - entry.offset;
                        let start = (entry.offset - sector) as usize;
                        volume.write_bytes(
                            directory, offset, bytes, Some(&block[start..start + bytes as usize]),
                        )?;
                        offset += bytes;
                    }
                    if target_end < length {
                        volume.write_bytes(directory, target_end, ENTRY_SIZE as u64, None)?;
                    }
                    Ok(())
                })?;
                if move_marker {
                    // This earlier marker hides only unused records and
                    // must be durable before the prepared pair is selected.
                    fs.volume.begin_directory_update()?;
                    fs.volume.write_bytes(original, sector + marker as u64, 1, Some(&[0]))?;
                }
                Ok(directory)
            },
        )?;
        parent.stream = directory;
        if root {
            self.root = directory;
        }
        publication?;

        // The old marker still hides the relocated set. Prepare the hidden
        // padding, then disable the old set and marker in the same block.
        self.volume.begin_directory_update()?;
        let mut deleted = [0; 512];
        for record in deleted.chunks_exact_mut(ENTRY_SIZE) {
            record[0] = 1;
        }
        for offset in (sector + 512..size).step_by(deleted.len()) {
            self.volume.write_bytes(directory, offset, 512, Some(&deleted))?;
        }
        if sector + 512 < size {
            self.volume.flush()?;
        }
        for entry in entries.into_iter().flatten() {
            disable_texfat_sector_entry(sector, &mut block, entry)?;
        }
        block[marker..].copy_from_slice(&deleted[marker..]);
        self.volume.write_bytes(directory, sector, 512, Some(&block))?;
        let mut offset = size;
        for entry in core::iter::once(file).chain(companion) {
            let bytes = entry.next_offset - entry.offset;
            entry.offset = offset;
            offset += bytes;
            entry.next_offset = offset;
        }
        self.volume.finish_update(self.orphaned != 0)
    }

    fn compact_texfat_tail(
        &mut self,
        directory: Stream,
        sector: u64,
        block: &mut [u8; 512],
        entry: &mut Entry,
    ) -> Result<(), u32> {
        let bytes = usize::try_from(entry.next_offset - entry.offset).map_err(|_| EIO)?;
        let start = (entry.offset - sector) as usize;
        let mut free = 0;
        let mut destination = None;
        for (index, record) in block[..start].chunks_exact(ENTRY_SIZE).enumerate() {
            free = if (1..=0x7f).contains(&record[0]) { free + ENTRY_SIZE } else { 0 };
            if free == bytes {
                destination = Some((index + 1) * ENTRY_SIZE - bytes);
                break;
            }
        }
        // The final free run can also reuse the visible prefix of this set.
        let adjacent = start - free;
        let destination = destination
            .or_else(|| (adjacent + bytes + ENTRY_SIZE <= block.len()).then_some(adjacent))
            .ok_or(ENOTSUP)?;
        self.hide_texfat_sector_tail(directory, sector, block, *entry)?;
        let end = destination + bytes;
        let records = &mut block[destination..end];
        if self.volume.read(directory, entry.offset, records)? != bytes {
            return Err(EIO);
        }
        block[start.max(end)] = 0;
        let publication = self.write_texfat_entry_sector(directory, sector, block)?;
        entry.offset = sector + destination as u64;
        entry.next_offset = entry.offset + bytes as u64;
        publication
    }

    pub(crate) fn validate_rename_replacement(
        &mut self,
        source: Entry,
        target: Entry,
    ) -> Result<(), u32> {
        if target.is_directory() != source.is_directory() {
            return Err(if target.is_directory() { EISDIR } else { ENOTDIR });
        }
        if target.is_directory()
            && !self.directory_empty(target.stream, AllocationAction::Validate)?
        {
            return Err(ENOTEMPTY);
        }
        Ok(())
    }

    pub(crate) fn rename(
        &mut self,
        source: (Entry, Option<Stream>, Entry),
        parent: &mut Entry,
        grandparent: Option<Stream>,
        destination: Option<(Entry, bool)>,
        units: &[u16],
        unix: Option<UnixMetadata>,
        change_time: Option<Timespec>,
        replaced_alias: Option<(Stream, Entry, bool)>,
    ) -> Result<RenameResult, u32> {
        let texfat = self.geometry().fat_count == 2;
        if self.read_only() && !self.texfat_writable() {
            return Err(EROFS);
        }
        let (old_parent, old_grandparent, file) = source;
        let old_dir = old_parent.stream;
        let overwrite = destination
            .filter(|(entry, _)| old_dir != parent.stream || entry.offset != file.offset);
        let sector_rename = texfat
            && !self.texfat_entry_writable(old_dir, file)
            && old_dir == parent.stream
            && overwrite.is_none_or(|(entry, _)| entry.offset / 512 == file.offset / 512);
        if texfat
            && ((!sector_rename && !self.texfat_entry_writable(old_dir, file))
                || (!sector_rename && parent.stream.contiguous)
                || matches!(file.links(), Links::Backing(_) | Links::Store)
                || overwrite.is_some_and(|(entry, _)| {
                    (!sector_rename && !self.texfat_entry_writable(parent.stream, entry))
                        || match entry.links() {
                            Links::None => replaced_alias.is_some(),
                            Links::Alias(_) => replaced_alias.is_none(),
                            _ => true,
                        }
                }))
        {
            return Err(ENOTSUP);
        }
        if let Some((entry, _)) = overwrite {
            self.validate_allocation(entry.stream)?;
            self.auxiliary_allocations(parent.stream, entry, AllocationAction::Validate)?;
        }
        let ctime = self.change_time(file, change_time)?;
        let extras_start = extra_start(file);
        let attributes = if unix.is_some_and(|unix| unix.mode != file.unix.and_then(|old| old.mode))
        {
            attributes_for_mode(file.attributes, unix)
        } else {
            file.attributes
        };
        let updated = Entry {
            attributes,
            unix: unix.or(file.unix),
            ctime,
            ..file
        };
        if sector_rename {
            let removal = if let Some((store, body, keep)) = replaced_alias {
                Some(self.prepare_alias_removal(overwrite.ok_or(EIO)?.0, store, body, keep)?)
            } else {
                None
            };
            let original_parent = *parent;
            let mut updated_parent = original_parent;
            self.mark_modified(&mut updated_parent)?;
            let metadata = grandparent
                .filter(|_| updated_parent != original_parent)
                .map(|backing| (backing, original_parent, updated_parent));
            let stable = metadata.filter(|&(backing, original, _)| {
                !self.texfat_entry_writable(backing, original)
            });
            if let Some((backing, original, updated)) = stable {
                self.build_texfat_entry_sector(backing, original, updated, None, None)?;
            }
            let metadata = metadata.filter(|_| stable.is_none());
            let (sector, block, renamed) = self.build_texfat_rename_sector(
                old_dir,
                file,
                updated,
                units,
                overwrite.map(|(entry, _)| entry),
            )?;
            let active = self.geometry().active_fat;
            let mut publication = if overwrite.is_some() || metadata.is_some() {
                self.publish_texfat_directory_sector(
                    old_dir,
                    sector,
                    &block,
                    overwrite,
                    metadata,
                    removal.as_ref(),
                )?
            } else {
                self.write_texfat_entry_sector(old_dir, sector, &block)?
            };
            if let Some((backing, _, updated)) = stable {
                publication = publication.and_then(|()| {
                    self.update_texfat_entry_sector(backing, parent, updated)?
                });
            } else if metadata.is_none() || self.geometry().active_fat != active {
                *parent = updated_parent;
            }
            return Ok(RenameResult {
                entry: renamed,
                old_parent: *parent,
                remaining_body: removal.and_then(|removal| removal.remaining),
                publication,
            });
        }
        let set = self.prepare_replacement(
            old_dir,
            (*parent, grandparent),
            file,
            updated,
            units,
            destination.map(|(entry, _)| entry),
        )?;
        if texfat {
            return self.rename_texfat(source, parent, grandparent, overwrite, replaced_alias, set);
        }
        let RenameSet {
            place: placement,
            primary,
            extension,
            renamed,
            ..
        } = set;
        let mut updated_parent = *parent;
        let mut updated_old_parent = old_parent;
        self.mark_modified(&mut updated_parent)?;
        if old_dir != parent.stream {
            self.mark_modified(&mut updated_old_parent)?;
        }

        self.volume.begin_update()?;
        let new_dir = self.grow_directory(parent.stream, &placement)?;
        updated_parent.stream = new_dir;
        if let Some((entry, keep_allocation)) = overwrite {
            self.remove_set(new_dir, entry)?;
            self.volume.flush()?;
            if entry.is_directory() {
                self.directory_empty(entry.stream, AllocationAction::Release)?;
            }
            self.auxiliary_allocations(new_dir, entry, AllocationAction::Release)?;
            if keep_allocation {
                self.orphaned += 1;
            } else {
                self.free_stream(entry.stream)?;
            }
        }
        Self::publish_set(
            &mut self.volume,
            self.upcase,
            new_dir,
            &placement,
            primary,
            extension,
            units,
            Some((old_dir, extras_start..file.next_offset)),
            unix,
            ctime,
            SetDestination::Active,
        )?;
        if old_dir == parent.stream && placement.offset == file.offset {
            self.disable_records(new_dir, placement.end..file.next_offset)?;
        } else {
            self.remove_set(old_dir, file)?;
        }
        if old_dir == parent.stream {
            updated_old_parent = updated_parent;
        } else {
            self.store_parent(old_grandparent, old_parent, updated_old_parent)?;
        }
        self.store_parent(grandparent, *parent, updated_parent)?;
        self.finish_update()?;
        self.update_parent(parent, grandparent, updated_parent);
        Ok(RenameResult {
            entry: renamed,
            old_parent: updated_old_parent,
            remaining_body: None,
            publication: Ok(()),
        })
    }

    fn prepare_replacement<'a>(
        &mut self,
        old_dir: Stream,
        destination_parent: (Entry, Option<Stream>),
        file: Entry,
        updated: Entry,
        units: &'a [u16],
        destination: Option<Entry>,
    ) -> Result<RenameSet<'a>, u32> {
        let bytes = (2 + units.len().div_ceil(15)) as u64 * ENTRY_SIZE as u64
            + (file.next_offset - extra_start(file))
            + (u64::from(updated.unix.is_some() && file.unix.is_none())
                + u64::from(updated.ctime.is_some() && file.ctime.is_none()))
                * ENTRY_SIZE as u64;
        if bytes > 256 * ENTRY_SIZE as u64 {
            return Err(ENOSPC);
        }
        let (parent, backing) = destination_parent;
        let placement = self.place(parent, backing, bytes, destination)?;
        let mut primary = [0; ENTRY_SIZE];
        let mut extension = [0; ENTRY_SIZE];
        if self.volume.read(old_dir, file.offset, &mut primary)? != ENTRY_SIZE
            || self
                .volume
                .read(old_dir, file.offset + ENTRY_SIZE as u64, &mut extension)?
                != ENTRY_SIZE
        {
            return Err(EIO);
        }
        primary[4..6].copy_from_slice(&updated.attributes.to_le_bytes());
        primary[8..25].copy_from_slice(&updated.timestamps);
        let renamed = Entry {
            offset: placement.offset,
            next_offset: placement.end,
            name_length: units.len() as u8,
            ..updated
        };
        Ok(RenameSet {
            place: placement,
            units,
            primary,
            extension,
            renamed,
            metadata_only: false,
            patch: None,
        })
    }

    fn rename_texfat(
        &mut self,
        source: (Entry, Option<Stream>, Entry),
        parent: &mut Entry,
        grandparent: Option<Stream>,
        overwrite: Option<(Entry, bool)>,
        replaced_alias: Option<(Stream, Entry, bool)>,
        mut set: RenameSet<'_>,
    ) -> Result<RenameResult, u32> {
        let (old_parent, old_grandparent, file) = source;
        let new_parent = *parent;
        let same_parent = old_parent.stream == new_parent.stream;
        let mut updated_parent = new_parent;
        let mut updated_old_parent = old_parent;
        if !set.metadata_only {
            self.mark_modified(&mut updated_parent)?;
            if !same_parent {
                self.mark_modified(&mut updated_old_parent)?;
            }
        }
        let grandparent =
            grandparent.filter(|_| set.place.growth != 0 || updated_parent != new_parent);
        let old_grandparent =
            old_grandparent.filter(|_| !same_parent && updated_old_parent != old_parent);
        let stable_destination =
            grandparent.filter(|&stream| !self.texfat_entry_writable(stream, new_parent));
        let stable_source =
            old_grandparent.filter(|&stream| !self.texfat_entry_writable(stream, old_parent));
        if let Some(backing) = stable_destination {
            if set.place.growth != 0 {
                return Err(ENOTSUP);
            }
            self.build_texfat_entry_sector(backing, new_parent, updated_parent, None, None)?;
        }
        if let Some(backing) = stable_source {
            self.build_texfat_entry_sector(backing, old_parent, updated_old_parent, None, None)?;
        }
        let grandparent = grandparent.filter(|_| stable_destination.is_none());
        let old_grandparent = old_grandparent.filter(|_| stable_source.is_none());
        let removal = if let Some((store, body, keep)) = replaced_alias {
            Some(self.prepare_alias_removal(overwrite.ok_or(EIO)?.0, store, body, keep)?)
        } else {
            None
        };
        let new_end = if set.place.end_marker && set.place.end < set.place.length {
            set.place.end + ENTRY_SIZE as u64
        } else {
            set.place.end
        };
        let mut protected = [
            (new_parent.stream, set.place.offset..new_end),
            (old_parent.stream, file.offset..file.next_offset),
            (EMPTY, 0..0),
            (EMPTY, 0..0),
            (EMPTY, 0..0),
            (EMPTY, 0..0),
        ];
        let mut len = 2;
        if let Some((entry, _)) = overwrite {
            protected[len] = (new_parent.stream, entry.offset..entry.next_offset);
            len += 1;
        }
        if let Some(stream) = grandparent {
            protected[len] = (stream, new_parent.offset..new_parent.next_offset);
            len += 1;
        }
        if let Some(stream) = old_grandparent {
            protected[len] = (stream, old_parent.offset..old_parent.next_offset);
            len += 1;
        }
        if let Some(removal) = &removal {
            protected[len] = (removal.store, removal.body.offset..removal.body.next_offset);
            len += 1;
        }
        let protected = &protected[..len];
        let keep = removal
            .as_ref()
            .map_or(overwrite.is_some_and(|(_, keep)| keep), |removal| {
                removal.orphan
            });
        let orphans = self.orphaned + u32::from(keep);
        let alias_count = removal.as_ref().map(|removal| removal.count);
        let ((updated_parent, mut updated_old_parent), mut publication) =
            self.texfat_transaction(protected, orphans, alias_count, |fs, copies| {
                let directory = copies.grow_directory(fs, new_parent.stream, set.place.length)?;
                updated_parent.stream = directory;
                for (stream, range) in protected {
                    copies.copy_directory_range(fs, *stream, range.clone())?;
                }
                if set.renamed.stream != file.stream || set.patch.is_some() {
                    set.renamed.stream =
                        copies.update_file(fs, file.stream, set.renamed.stream, set.patch)?;
                    encode_stream(&mut set.extension, set.renamed.stream);
                }
                if let Some((entry, keep)) = overwrite {
                    fs.release_staged_entry(new_parent.stream, entry, keep && removal.is_none())?;
                    if let Some(removal) = &removal {
                        fs.stage_alias_removal(removal)?;
                    }
                    fs.volume.with_inactive_fat(|volume| {
                        disable_entry_records(volume, directory, entry.offset..entry.next_offset)
                    })?;
                }
                Self::publish_set(
                    &mut fs.volume,
                    fs.upcase,
                    directory,
                    &set.place,
                    set.primary,
                    set.extension,
                    set.units,
                    Some((old_parent.stream, extra_start(file)..file.next_offset)),
                    set.renamed.unix,
                    set.renamed.ctime,
                    SetDestination::Inactive,
                )?;
                fs.volume.with_inactive_fat(|volume| {
                    let start = if same_parent && set.place.offset == file.offset {
                        set.place.end
                    } else {
                        file.offset
                    };
                    disable_entry_records(volume, old_parent.stream, start..file.next_offset)?;
                    if let Some(backing) = grandparent {
                        store_entry_records(volume, backing, new_parent, updated_parent)?;
                    }
                    if let Some(backing) = old_grandparent {
                        store_entry_records(volume, backing, old_parent, updated_old_parent)?;
                    }
                    Ok(())
                })?;
                if same_parent {
                    updated_old_parent = updated_parent;
                }
                Ok((updated_parent, updated_old_parent))
            })?;
        *parent = updated_parent;
        if new_parent.stream == self.root {
            self.root = updated_parent.stream;
        }
        if let Some(backing) = stable_destination {
            *parent = new_parent;
            publication = publication.and_then(|()| {
                self.update_texfat_entry_sector(backing, parent, updated_parent)?
            });
        }
        if same_parent {
            updated_old_parent = *parent;
        } else if let Some(backing) = stable_source {
            let updated = updated_old_parent;
            updated_old_parent = old_parent;
            publication = publication.and_then(|()| {
                self.update_texfat_entry_sector(backing, &mut updated_old_parent, updated)?
            });
        }
        Ok(RenameResult {
            entry: set.renamed,
            old_parent: updated_old_parent,
            remaining_body: removal.and_then(|removal| removal.remaining),
            publication,
        })
    }

    /// The entry belongs to the supplied parent directory and is replaced on success.
    pub fn write_file(
        &mut self,
        parent: Stream,
        entry: &mut Entry,
        offset: u64,
        data: &[u8],
    ) -> Result<usize, u32> {
        if entry.attributes & 1 != 0 {
            return Err(EROFS);
        }
        self.write_data(Some(EntryParent::Stream(parent)), entry, offset, WriteData::Bytes(data))
    }

    pub(crate) fn write_data(
        &mut self,
        parent: Option<EntryParent<'_>>,
        entry: &mut Entry,
        offset: u64,
        data: WriteData<'_>,
    ) -> Result<usize, u32> {
        if self.geometry().fat_count == 2 {
            if entry.is_directory() {
                return Err(EISDIR);
            }
            if !self.texfat_writable()
                || parent
                    .as_ref()
                    .is_some_and(|parent| {
                        !self.texfat_data_entry_writable(parent.stream(), *entry)
                            && !matches!(parent, EntryParent::Directory(directory, backing)
                                if self.texfat_may_move_data_entry(**directory, *backing, *entry))
                    })
                || (parent.is_none() && self.orphaned == 0)
            {
                return Err(EROFS);
            }
            if data.is_empty() {
                return Ok(0);
            }
            let end = offset.checked_add(data.len() as u64).ok_or(EFBIG)?;
            let mut updated = *entry;
            self.set_texfat_length(&mut updated, entry.stream.data_length.max(end))?;
            updated.stream.valid_data_length = entry.stream.valid_data_length.max(end);
            clear_set_id(&mut updated);
            self.mark_modified(&mut updated)?;
            if updated.ctime.is_none() && !matches!(parent, Some(EntryParent::Stream(_))) {
                updated.ctime = self.change_time(*entry, None)?;
            }
            self.rewrite_texfat_with_parent(parent, entry, updated, Some((offset, data)))?;
            return Ok(data.len());
        }
        self.check_file(*entry)?;
        if data.is_empty() {
            return Ok(0);
        }
        let end = offset.checked_add(data.len() as u64).ok_or(EFBIG)?;
        let old = entry.stream;
        self.validate_allocation(old)?;
        let size = u64::from(self.cluster_size());
        let old_clusters = self.volume.stream_clusters(old)?;
        let desired = end.div_ceil(size).saturating_sub(u64::from(old_clusters));
        let free = if desired == 0 {
            0
        } else {
            self.scan_free(2, desired.min(u64::from(u32::MAX)) as u32)?
                .0
        };
        let limit = (u64::from(old_clusters) + u64::from(free)) * size;
        if offset >= limit {
            return Err(ENOSPC);
        }
        let end = end.min(limit);
        let written = (end - offset) as usize;
        let length = old.data_length.max(end);
        let growth = length.div_ceil(size) as u32 - old_clusters;
        let mut updated = *entry;
        clear_set_id(&mut updated);
        self.mark_modified(&mut updated)?;

        self.volume.begin_update()?;
        let mut stream = self.grow(old, growth, length)?;
        if offset > old.valid_data_length {
            self.volume.write_bytes(
                stream,
                old.valid_data_length,
                offset - old.valid_data_length,
                None,
            )?;
        }
        self.volume
            .write_input(stream, offset, written as u64, Some((data, 0)))?;
        stream.valid_data_length = old.valid_data_length.max(end);
        updated.stream = stream;
        if let Some(parent) = parent.as_ref().map(EntryParent::stream) {
            if updated != *entry {
                self.volume.flush()?;
                self.store_entry(parent, *entry, updated)?;
            }
        }
        self.finish_update()?;
        *entry = updated;
        Ok(written)
    }

    pub fn resize_file(
        &mut self,
        parent: Stream,
        entry: &mut Entry,
        length: u64,
    ) -> Result<(), u32> {
        if entry.attributes & 1 != 0 {
            return Err(EROFS);
        }
        self.resize_data(Some(EntryParent::Stream(parent)), entry, Resize::Length(length))
    }

    pub(crate) fn resize_data(
        &mut self,
        parent: Option<EntryParent<'_>>,
        entry: &mut Entry,
        resize: Resize,
    ) -> Result<(), u32> {
        if self.geometry().fat_count == 2 {
            return self.set_texfat_attributes(
                parent,
                entry,
                None,
                Some(resize),
                [TimeUpdate::Omit; 2],
                false,
            );
        }
        self.set_attributes(
            parent.as_ref().map(EntryParent::stream),
            entry,
            Some(resize),
            [TimeUpdate::Omit; 2],
            true,
        )
    }

    pub(crate) fn set_unix(
        &mut self,
        parent: Option<(&mut Entry, Option<Stream>)>,
        entry: &mut Entry,
        unix: UnixMetadata,
        change_time: Option<Timespec>,
    ) -> Result<(), u32> {
        if self.read_only() {
            return Err(EROFS);
        }
        let ctime = self.change_time(*entry, change_time)?;
        let mut updated = Entry {
            attributes: if unix.mode != entry.unix.and_then(|old| old.mode) {
                attributes_for_mode(entry.attributes, Some(unix))
            } else {
                entry.attributes
            },
            unix: Some(unix),
            ctime,
            ..*entry
        };
        if let Some((parent, grandparent)) = parent {
            if entry.unix.is_none() || (entry.ctime.is_none() && ctime.is_some()) {
                let mut utf8 = [0; 255 * 3];
                let name = self.entry_name(parent.stream, *entry, &mut utf8)?;
                let mut units = [0; 255];
                let units = encode_name(name, &mut units)?;
                let renamed = self.rename(
                    (*parent, grandparent, *entry),
                    parent,
                    grandparent,
                    None,
                    units,
                    Some(unix),
                    ctime,
                    None,
                )?;
                renamed.publication?;
                updated = renamed.entry;
            } else {
                self.volume.begin_update()?;
                self.store_entry(parent.stream, *entry, updated)?;
                self.finish_update()?;
            }
        }
        *entry = updated;
        Ok(())
    }

    pub(crate) fn entry_name<'n>(
        &mut self,
        directory: Stream,
        entry: Entry,
        output: &'n mut [u8; 255 * 3],
    ) -> Result<&'n str, u32> {
        let mut name = [0; 255];
        let found = self
            .next_entry(directory, entry.offset, &mut name)?
            .ok_or(EIO)?;
        if found.offset != entry.offset {
            return Err(EIO);
        }
        let mut length = 0;
        for character in char::decode_utf16(name[..usize::from(found.name_length)].iter().copied())
        {
            length += character
                .map_err(|_| EIO)?
                .encode_utf8(&mut output[length..])
                .len();
        }
        core::str::from_utf8(&output[..length]).map_err(|_| EIO)
    }

    pub(crate) fn begin_group(&mut self) -> Result<(), u32> {
        self.volume.begin_update()?;
        self.volume.finish_update(true)?;
        self.grouped_update = true;
        Ok(())
    }

    pub(crate) fn finish_group(&mut self) -> Result<(), u32> {
        self.volume.begin_update()?;
        self.grouped_update = false;
        self.finish_update()
    }

    pub(crate) fn abandon_group(&mut self) {
        self.volume.freeze();
        self.grouped_update = false;
    }

    pub(crate) fn set_attributes(
        &mut self,
        parent: Option<Stream>,
        entry: &mut Entry,
        resize: Option<Resize>,
        times: [TimeUpdate; 2],
        status_changed: bool,
    ) -> Result<(), u32> {
        if self.read_only() {
            return Err(EROFS);
        }
        if resize.is_some() {
            self.check_file(*entry)?;
        }
        let mut updated = *entry;
        if status_changed {
            self.mark_status(&mut updated)?;
        }
        let changed_size = resize.filter(|resize| resize.length() != entry.stream.data_length);
        let opening = matches!(resize, Some(Resize::TruncateOnOpen));
        if (changed_size.is_some() || opening) && times[1] == TimeUpdate::Omit {
            self.mark_modified(&mut updated)?;
        }
        self.apply_times(&mut updated, times)?;
        if let Some(resize) = changed_size {
            resize.apply_mode(&mut updated);
            return self.resize_entry(parent, entry, updated, resize.length());
        }
        if updated == *entry {
            return Ok(());
        }
        self.volume.begin_update()?;
        if let Some(parent) = parent {
            self.store_entry(parent, *entry, updated)?;
        }
        self.finish_update()?;
        *entry = updated;
        Ok(())
    }

    pub(crate) fn set_texfat_attributes(
        &mut self,
        mut parent: Option<EntryParent<'_>>,
        entry: &mut Entry,
        unix: Option<UnixMetadata>,
        resize: Option<Resize>,
        times: [TimeUpdate; 2],
        status_changed: bool,
    ) -> Result<(), u32> {
        let mut updated =
            self.prepare_texfat_attributes(*entry, unix, resize, times, status_changed)?;
        if entry.ctime.is_none() && matches!(parent, Some(EntryParent::Stream(_))) {
            updated.ctime = None;
        }
        if let Some(stream) = parent.as_ref().map(EntryParent::stream) {
            if (stream.contiguous || entry.offset < u64::from(self.cluster_size()))
                && updated.stream == entry.stream
                && updated != *entry
            {
                let may_need_move = needs_extra_records(*entry, updated) || !entry_fits_sector(*entry);
                match self.update_texfat_entry_sector(stream, entry, updated) {
                    Err(ENOTSUP) if may_need_move => {
                        let Some(EntryParent::Directory(directory, backing)) = parent.as_mut() else {
                            return Err(ENOTSUP);
                        };
                        self.prepare_texfat_move_source(directory, *backing, entry)?;
                        updated.offset = entry.offset;
                        updated.next_offset = entry.next_offset;
                    }
                    result => return result?,
                }
            }
        }
        self.rewrite_texfat_with_parent(parent, entry, updated, None)
    }

    fn update_texfat_entry_sector(
        &mut self,
        parent: Stream,
        entry: &mut Entry,
        updated: Entry,
    ) -> Result<Result<(), u32>, u32> {
        let (sector, block, updated) =
            self.build_texfat_entry_sector(parent, *entry, updated, None, None)?;
        let publication = self.write_texfat_entry_sector(parent, sector, &block)?;
        *entry = updated;
        Ok(publication)
    }

    fn write_texfat_entry_sector(
        &mut self,
        parent: Stream,
        sector: u64,
        block: &[u8; 512],
    ) -> Result<Result<(), u32>, u32> {
        self.verify_texfat_metadata_update()?;
        self.volume.begin_directory_update()?;
        self.volume.write_bytes(parent, sector, 512, Some(block))?;
        Ok(self.volume.finish_update(self.orphaned != 0))
    }

    fn build_texfat_rename_sector(
        &mut self,
        directory: Stream,
        source: Entry,
        updated: Entry,
        name: &[u16],
        target: Option<Entry>,
    ) -> Result<(u64, [u8; 512], Entry), u32> {
        match self.build_texfat_entry_sector(directory, source, updated, Some(name), target) {
            Err(ENOTSUP) => self.build_texfat_relocated_sector(directory, source, updated, name, target),
            result => result,
        }
    }

    fn build_texfat_relocated_sector(
        &mut self,
        directory: Stream,
        source: Entry,
        mut updated: Entry,
        name: &[u16],
        target: Option<Entry>,
    ) -> Result<(u64, [u8; 512], Entry), u32> {
        let bytes = (2 + name.len().div_ceil(15)) as u64 * ENTRY_SIZE as u64
            + source.next_offset - extra_start(source)
            + (u64::from(source.unix.is_none() && updated.unix.is_some())
                + u64::from(source.ctime.is_none() && updated.ctime.is_some()))
                * ENTRY_SIZE as u64;
        let sector = source.offset / 512 * 512;
        let mut block = [0; 512];
        if self.volume.read(directory, sector, &mut block)? != block.len() {
            return Err(EIO);
        }
        disable_texfat_sector_entry(sector, &mut block, source)?;
        if let Some(target) = target {
            disable_texfat_sector_entry(sector, &mut block, target)?;
        }
        let place = if let Some(target) = target.filter(|target| target.offset + bytes <= target.next_offset) {
            Placement {
                offset: target.offset,
                end: target.offset + bytes,
                end_marker: false,
                length: directory.data_length,
                growth: 0,
            }
        } else {
            let place = Self::find_texfat_block_space(&block, sector, directory, bytes)
                .ok_or(ENOTSUP)?;
            self.prepare_texfat_placement_marker(directory, place)?
        };
        let start = (source.offset - sector) as usize;
        let mut primary: [u8; ENTRY_SIZE] = block[start..start + ENTRY_SIZE].try_into().unwrap();
        let mut extension: [u8; ENTRY_SIZE] =
            block[start + ENTRY_SIZE..start + 2 * ENTRY_SIZE].try_into().unwrap();
        primary[0] = 0x85;
        extension[0] = 0xc0;
        if updated.stream != source.stream {
            encode_stream(&mut extension, updated.stream);
        }
        update_entry_primary(&mut primary, updated);
        Self::publish_set(
            &mut self.volume,
            self.upcase,
            directory,
            &place,
            primary,
            extension,
            name,
            Some((directory, extra_start(source)..source.next_offset)),
            updated.unix,
            updated.ctime,
            SetDestination::Sector { offset: sector, bytes: &mut block, hidden_tail: false },
        )?;
        updated.offset = place.offset;
        updated.next_offset = place.end;
        updated.name_length = name.len() as u8;
        Ok((sector, block, updated))
    }

    fn build_texfat_entry_sector(
        &mut self,
        parent: Stream,
        entry: Entry,
        updated: Entry,
        name: Option<&[u16]>,
        overwrite: Option<Entry>,
    ) -> Result<(u64, [u8; 512], Entry), u32> {
        if !entry_fits_sector(entry)
            && !needs_extra_records(entry, updated)
            && name.is_none_or(|units| {
                units.len().div_ceil(15) == usize::from(entry.name_length).div_ceil(15)
            })
        {
            let (sector, mut block, updated) =
                self.build_texfat_split_sector(parent, entry, updated, name)?;
            if let Some(target) = overwrite {
                disable_texfat_sector_entry(sector, &mut block, target)?;
            }
            return Ok((sector, block, updated));
        }
        let result = self.build_texfat_inline_sector(parent, entry, updated, name, overwrite);
        if !matches!(result, Err(ENOTSUP))
            || name.is_some()
            || !needs_extra_records(entry, updated)
        {
            return result;
        }
        let mut units = [0; 255];
        if self.next_entry(parent, entry.offset, &mut units)?.ok_or(EIO)? != entry {
            return Err(EIO);
        }
        self.build_texfat_relocated_sector(
            parent,
            entry,
            updated,
            &units[..usize::from(entry.name_length)],
            None,
        )
    }

    fn build_texfat_split_sector(
        &mut self,
        directory: Stream,
        entry: Entry,
        mut updated: Entry,
        name: Option<&[u16]>,
    ) -> Result<(u64, [u8; 512], Entry), u32> {
        let sector = entry.offset / 512 * 512;
        let mut block = [0; 512];
        if self.volume.read(directory, sector, &mut block)? != block.len() {
            return Err(EIO);
        }
        let start = (entry.offset - sector) as usize;
        let primary = &mut block[start..start + ENTRY_SIZE];
        let step = ENTRY_SIZE as u64;
        if primary[0] != 0x85 || entry.next_offset - entry.offset != step * (1 + u64::from(primary[1])) {
            return Err(EIO);
        }
        let stored = le16(primary, 2);
        let mut original = checksum16(checksum16(0, &primary[..2]), &primary[4..]);
        update_entry_primary(primary, updated);
        let mut checksum = checksum16(checksum16(0, &primary[..2]), &primary[4..]);
        let extension = entry.offset + step;
        let names_end = extra_start(entry);
        let mut names = name.map(|units| units.chunks(15));
        let mut records = Directory::new(directory, extension)?;
        for offset in (extension..entry.next_offset).step_by(ENTRY_SIZE) {
            let mut record = records.next(&mut self.volume)?.ok_or(EIO)?;
            original = checksum16(original, &record);
            let before = record;
            if offset == extension {
                if record[0] != 0xc0 {
                    return Err(EIO);
                }
                if updated.stream != entry.stream {
                    encode_stream(&mut record, updated.stream);
                }
                if let Some(units) = name {
                    updated.name_length = units.len() as u8;
                    record[3] = updated.name_length;
                    record[4..6].copy_from_slice(&name_hash(self.upcase, units).to_le_bytes());
                }
            } else if offset < names_end {
                if let Some(units) = names.as_mut() {
                    if record[0] != 0xc1 {
                        return Err(EIO);
                    }
                    record = name_record(units.next().ok_or(EIO)?);
                }
            } else {
                update_entry_secondary(&mut record, entry, updated)?;
            }
            if record != before {
                let start = (offset - sector) as usize;
                block.get_mut(start..start + ENTRY_SIZE).ok_or(ENOTSUP)?.copy_from_slice(&record);
            }
            checksum = checksum16(checksum, &record);
        }
        if stored != original {
            return Err(EIO);
        }
        block[start + 2..start + 4].copy_from_slice(&checksum.to_le_bytes());
        Ok((sector, block, updated))
    }

    fn build_texfat_inline_sector(
        &mut self,
        parent: Stream,
        entry: Entry,
        mut updated: Entry,
        name: Option<&[u16]>,
        overwrite: Option<Entry>,
    ) -> Result<(u64, [u8; 512], Entry), u32> {
        let sector = entry.offset / 512 * 512;
        let start = (entry.offset - sector) as usize;
        let old_end =
            usize::try_from(entry.next_offset.checked_sub(sector).ok_or(EIO)?).map_err(|_| EIO)?;
        let add_unix = entry.unix.is_none() && updated.unix.is_some();
        let add_ctime = entry.ctime.is_none() && updated.ctime.is_some();
        let mut block = [0; 512];
        if old_end > block.len() {
            return Err(ENOTSUP);
        }
        let old_names_end = usize::try_from(extra_start(entry) - sector).map_err(|_| EIO)?;
        let name_length = name.map_or(usize::from(entry.name_length), <[u16]>::len);
        let names_end = start + (2 + name_length.div_ceil(15)) * ENTRY_SIZE;
        let extras = old_end.checked_sub(old_names_end).ok_or(EIO)?;
        let end =
            names_end + extras + (usize::from(add_unix) + usize::from(add_ctime)) * ENTRY_SIZE;
        if end > block.len() {
            return Err(ENOTSUP);
        }
        if self.volume.read(parent, sector, &mut block)? != block.len() {
            return Err(EIO);
        }
        let primary = &block[start..start + ENTRY_SIZE];
        if primary[0] != 0x85 || old_end != start + (1 + usize::from(primary[1])) * ENTRY_SIZE {
            return Err(EIO);
        }
        if let Some(target) = overwrite {
            if entry_fits_sector(target) {
                disable_texfat_sector_entry(sector, &mut block, target)?;
            } else {
                // The target still needs its secondary records until this block
                // is published, so the new end marker cannot use the next block.
                if end == block.len() {
                    return Err(ENOTSUP);
                }
                self.hide_texfat_sector_tail(parent, sector, &mut block, target)?;
            }
        }
        let mut consumed_end_marker = false;
        for record in block[old_end..end.max(old_end)].chunks_exact(ENTRY_SIZE) {
            if !consumed_end_marker && record[0] >= 0x80 {
                return Err(ENOTSUP);
            }
            consumed_end_marker |= record[0] == 0;
        }
        if consumed_end_marker && self.texfat_marker_in_block(parent, sector, sector + end as u64)? {
            block[end] = 0;
        }
        if let Some(units) = name {
            block.copy_within(old_names_end..old_end, names_end);
            for index in (end..old_end).step_by(ENTRY_SIZE) {
                block[index] = 1;
            }
            let extension = &mut block[start + ENTRY_SIZE..start + 2 * ENTRY_SIZE];
            extension[3] = name_length as u8;
            extension[4..6].copy_from_slice(&name_hash(self.upcase, units).to_le_bytes());
            for (record, units) in block[start + 2 * ENTRY_SIZE..names_end]
                .chunks_exact_mut(ENTRY_SIZE)
                .zip(units.chunks(15))
            {
                record.copy_from_slice(&name_record(units));
            }
            updated.name_length = name_length as u8;
        }
        let (primary, secondaries) = block[start..end].split_at_mut(ENTRY_SIZE);
        if secondaries.first() != Some(&0xc0) {
            return Err(EIO);
        }
        if updated.stream != entry.stream {
            encode_stream(
                (&mut secondaries[..ENTRY_SIZE]).try_into().unwrap(),
                updated.stream,
            );
        }
        primary[1] = (secondaries.len() / ENTRY_SIZE) as u8;
        update_entry_primary(primary, updated);
        let extras_start = names_end - start - ENTRY_SIZE;
        let mut offset = extras_start + extras;
        for record in secondaries[extras_start..offset].chunks_exact_mut(ENTRY_SIZE) {
            update_entry_secondary(record.try_into().unwrap(), entry, updated)?;
        }
        if add_unix {
            secondaries[offset..offset + ENTRY_SIZE]
                .copy_from_slice(&updated.unix.ok_or(EIO)?.encode());
            offset += ENTRY_SIZE;
        }
        if add_ctime {
            secondaries[offset..offset + ENTRY_SIZE]
                .copy_from_slice(&ChangeTime::encode(updated.ctime.ok_or(EIO)?));
        }
        let sum = checksum16(
            checksum16(checksum16(0, &primary[..2]), &primary[4..]),
            secondaries,
        );
        primary[2..4].copy_from_slice(&sum.to_le_bytes());
        updated.next_offset = sector + end as u64;
        Ok((sector, block, updated))
    }

    fn rewrite_texfat_with_parent<'a>(
        &mut self,
        mut parent: Option<EntryParent<'_>>,
        entry: &mut Entry,
        mut updated: Entry,
        patch: Option<(u64, WriteData<'a>)>,
    ) -> Result<(), u32> {
        let adds_record = needs_extra_records(*entry, updated);
        if let Some(stream) = parent.as_ref().map(EntryParent::stream) {
            if !self.texfat_entry_writable(stream, *entry)
                && (updated.stream != entry.stream || patch.is_some())
            {
                let needs_move = (adds_record || !entry_fits_sector(*entry))
                    && matches!(parent, Some(EntryParent::Directory(..)))
                    && (!stream_and_checksum_fit_sector(*entry)
                        || match self.build_texfat_entry_sector(stream, *entry, updated, None, None) {
                            Ok(_) => false,
                            Err(ENOTSUP) => true,
                            Err(error) => return Err(error),
                        });
                if !needs_move {
                    return self.replace_texfat_file_stream(stream, entry, updated, patch);
                }
                if let Some(EntryParent::Directory(directory, backing)) = parent.as_mut() {
                    self.prepare_texfat_move_source(directory, *backing, entry)?;
                    updated.offset = entry.offset;
                    updated.next_offset = entry.next_offset;
                }
            }
        }
        if adds_record {
            if let Some(EntryParent::Directory(parent, grandparent)) = parent {
                if !self.texfat_entry_writable(parent.stream, *entry) {
                    return Err(ENOTSUP);
                }
                let mut utf8 = [0; 255 * 3];
                let name = self.entry_name(parent.stream, *entry, &mut utf8)?;
                let mut units = [0; 255];
                let units = encode_name(name, &mut units)?;
                let mut set = self.prepare_replacement(
                    parent.stream,
                    (*parent, grandparent),
                    *entry,
                    updated,
                    units,
                    None,
                )?;
                set.metadata_only = true;
                set.patch = patch;
                let result = self.rename_texfat(
                    (*parent, grandparent, *entry),
                    parent,
                    grandparent,
                    None,
                    None,
                    set,
                )?;
                *entry = result.entry;
                return result.publication;
            }
        }
        self.rewrite_texfat_entry(
            parent.as_ref().map(EntryParent::stream),
            entry,
            updated,
            patch,
        )
    }

    fn replace_texfat_file_stream(
        &mut self,
        parent: Stream,
        entry: &mut Entry,
        mut updated: Entry,
        patch: Option<(u64, WriteData<'_>)>,
    ) -> Result<(), u32> {
        if !self.texfat_data_entry_writable(parent, *entry) {
            return Err(ENOTSUP);
        }
        let original = *entry;
        let size = u64::from(self.cluster_size());
        if patch.is_none_or(|(offset, _)| offset >= original.stream.valid_data_length) {
            let old_count = self.volume.stream_clusters(original.stream)?;
            let new_count = updated.stream.data_length.div_ceil(size) as u32;
            if new_count == old_count {
                if let Some(patch) = patch {
                    self.build_texfat_entry_sector(parent, original, updated, None, None)?;
                    self.verify_texfat_metadata_update()?;
                    Self::write_texfat_uninitialized(
                        &mut self.volume,
                        updated.stream,
                        original.stream.valid_data_length,
                        patch,
                    )?;
                    self.volume.flush()?;
                }
                return self.update_texfat_entry_sector(parent, entry, updated)?;
            }
            if new_count < old_count {
                if let Some(tail) = self.texfat_truncated_tail(original.stream, new_count, size)? {
                    updated.stream.contiguous = new_count != 0;
                    if new_count == 0 {
                        updated.stream = EMPTY;
                    }
                    self.build_texfat_entry_sector(parent, original, updated, None, None)?;
                    self.orphaned += 1;
                    return self.finish_texfat_stream_replacement(
                        parent,
                        entry,
                        updated,
                        Some(tail),
                    );
                }
            } else if old_count == 0
                || self
                    .texfat_contiguous_prefix_end(original.stream, old_count)?
                    .is_some()
            {
                return self.extend_texfat_file_stream(parent, entry, updated, patch);
            }
        }
        self.build_texfat_entry_sector(parent, original, updated, None, None)?;
        // Keep both allocations until the directory block durably selects one.
        let (stream, publication) =
            self.texfat_transaction(&[], self.orphaned + 1, None, |fs, copies| {
                let target = Stream {
                    data_length: updated.stream.data_length,
                    valid_data_length: updated.stream.valid_data_length,
                    ..EMPTY
                };
                let stream = copies.update_file(fs, EMPTY, target, None)?;
                let size = u64::from(fs.cluster_size());
                let old = original.stream;
                let mut source = old.first_cluster;
                let mut target = stream.first_cluster;
                let mut block = [0; 512];
                for offset in (0..stream.valid_data_length).step_by(block.len()) {
                    let within = offset % size;
                    if offset != 0 && within == 0 {
                        target = fs.volume.inactive_fat_next(target)?.ok_or(EIO)?;
                        if offset < old.valid_data_length {
                            source = if old.contiguous {
                                source + 1
                            } else {
                                fs.volume.fat_next(source)?.ok_or(EIO)?
                            };
                        }
                    }
                    let len = (stream.valid_data_length - offset).min(block.len() as u64);
                    let data = &mut block[..len as usize];
                    data.fill(0);
                    if offset < old.valid_data_length {
                        let cluster = Stream {
                            first_cluster: source,
                            data_length: size,
                            valid_data_length: (old.valid_data_length - (offset - within))
                                .min(size),
                            contiguous: true,
                        };
                        fs.volume.read(cluster, within, data)?;
                    }
                    if let Some((start, patch)) = patch {
                        let from = offset.max(start);
                        let to = (offset + len).min(start + patch.len() as u64);
                        if from < to {
                            patch.copy_into(
                                (from - start) as usize,
                                &mut data[(from - offset) as usize..(to - offset) as usize],
                            );
                        }
                    }
                    let cluster = Stream {
                        first_cluster: target,
                        data_length: size,
                        valid_data_length: size,
                        contiguous: true,
                    };
                    fs.volume.write_bytes(cluster, within, len, Some(data))?;
                }
                Ok(stream)
            })?;
        updated.stream = stream;
        publication?;
        self.finish_texfat_stream_replacement(parent, entry, updated, Some(original.stream))
    }

    fn extend_texfat_file_stream(
        &mut self,
        parent: Stream,
        entry: &mut Entry,
        mut updated: Entry,
        patch: Option<(u64, WriteData<'_>)>,
    ) -> Result<(), u32> {
        self.build_texfat_entry_sector(parent, *entry, updated, None, None)?;
        if entry.stream.first_cluster != 0 && !entry.stream.contiguous {
            let mut contiguous = *entry;
            contiguous.stream.contiguous = true;
            self.update_texfat_entry_sector(parent, entry, contiguous)??;
        }
        let old = entry.stream;
        // The old entry still uses its original contiguous extent. The
        // extended chain becomes visible only after the directory write.
        let (stream, publication) =
            self.texfat_transaction(&[], self.orphaned + 1, None, |fs, copies| {
                let stream = copies.update_file(fs, old, updated.stream, None)?;
                if let Some(patch) = patch {
                    fs.volume.with_inactive_fat(|volume| {
                        Self::write_texfat_uninitialized(
                            volume,
                            stream,
                            old.valid_data_length,
                            patch,
                        )
                    })?;
                }
                Ok(stream)
            })?;
        publication?;
        updated.stream = stream;
        self.finish_texfat_stream_replacement(parent, entry, updated, None)
    }

    fn write_texfat_uninitialized(
        volume: &mut Volume<D>,
        stream: Stream,
        initialized: u64,
        (start, data): (u64, WriteData<'_>),
    ) -> Result<(), u32> {
        volume.write_bytes(stream, initialized, start - initialized, None)?;
        volume.write_input(stream, start, data.len() as u64, Some((data, 0)))
    }

    fn texfat_contiguous_prefix_end(
        &mut self,
        stream: Stream,
        count: u32,
    ) -> Result<Option<u32>, u32> {
        let mut last = stream.first_cluster;
        if stream.contiguous {
            return Ok(Some(last + count - 1));
        }
        for _ in 1..count {
            let next = self.volume.fat_next(last)?.ok_or(EIO)?;
            if next != last + 1 {
                return Ok(None);
            }
            last = next;
        }
        Ok(Some(last))
    }

    fn texfat_truncated_tail(
        &mut self,
        stream: Stream,
        retained: u32,
        cluster_size: u64,
    ) -> Result<Option<Stream>, u32> {
        let tail = if retained == 0 {
            stream.first_cluster
        } else {
            let Some(last) = self.texfat_contiguous_prefix_end(stream, retained)? else {
                return Ok(None);
            };
            if stream.contiguous {
                last + 1
            } else {
                self.volume.fat_next(last)?.ok_or(EIO)?
            }
        };
        let start = u64::from(retained) * cluster_size;
        Ok(Some(Stream {
            first_cluster: tail,
            data_length: stream.data_length - start,
            valid_data_length: stream.valid_data_length.saturating_sub(start),
            ..stream
        }))
    }

    fn finish_texfat_stream_replacement(
        &mut self,
        parent: Stream,
        entry: &mut Entry,
        updated: Entry,
        retired: Option<Stream>,
    ) -> Result<(), u32> {
        let original = *entry;
        let result = self
            .update_texfat_entry_sector(parent, entry, updated)
            .and_then(|publication| publication)
            .and_then(|()| match retired {
                Some(stream) => self.reclaim(Entry { stream, ..original }),
                None => {
                    self.orphaned -= 1;
                    self.finish_update()
                }
            });
        if result.is_err() {
            self.volume.freeze();
        }
        result
    }

    fn prepare_texfat_attributes(
        &self,
        entry: Entry,
        unix: Option<UnixMetadata>,
        resize: Option<Resize>,
        times: [TimeUpdate; 2],
        status_changed: bool,
    ) -> Result<Entry, u32> {
        if !self.texfat_writable() {
            return Err(EROFS);
        }
        let mut updated = entry;
        if let Some(unix) = unix {
            if unix.mode != entry.unix.and_then(|previous| previous.mode) {
                updated.attributes = attributes_for_mode(entry.attributes, Some(unix));
            }
            updated.unix = Some(unix);
        }
        let changed_length = resize.filter(|resize| resize.length() != entry.stream.data_length);
        let opening = matches!(resize, Some(Resize::TruncateOnOpen));
        if status_changed || unix.is_some() || changed_length.is_some() || opening {
            updated.ctime = self.change_time(entry, None)?;
        }
        if let Some(resize) = changed_length {
            if entry.is_directory() {
                return Err(EISDIR);
            }
            self.set_texfat_length(&mut updated, resize.length())?;
            resize.apply_mode(&mut updated);
        }
        if changed_length.is_some() || opening {
            if times[1] == TimeUpdate::Omit {
                self.mark_modified(&mut updated)?;
            } else {
                self.mark_status(&mut updated)?;
            }
        }
        self.apply_times(&mut updated, times)?;
        Ok(updated)
    }

    fn set_texfat_length(&self, entry: &mut Entry, length: u64) -> Result<(), u32> {
        self.validate_texfat_length(length)?;
        entry.stream.data_length = length;
        entry.stream.valid_data_length = entry.stream.valid_data_length.min(length);
        Ok(())
    }

    pub(crate) fn validate_texfat_length(&self, length: u64) -> Result<(), u32> {
        if length.div_ceil(u64::from(self.cluster_size()))
            > u64::from(self.geometry().cluster_count)
        {
            return Err(EFBIG);
        }
        Ok(())
    }

    fn apply_times(&self, entry: &mut Entry, times: [TimeUpdate; 2]) -> Result<(), u32> {
        let now = if times.contains(&TimeUpdate::Now) {
            self.now()?.ok_or(EIO)?
        } else {
            Timespec::default()
        };
        for (kind, update) in [Kind::Accessed, Kind::Modified].into_iter().zip(times) {
            if let Some(time) = update.resolve(now) {
                timestamp::encode(&mut entry.timestamps, kind, time)?;
            }
        }
        Ok(())
    }

    pub(crate) fn touch_access(
        &mut self,
        parent: Option<Stream>,
        entry: &mut Entry,
    ) -> Result<(), u32> {
        let texfat = self.geometry().fat_count == 2;
        if (texfat && !self.texfat_writable()) || (!texfat && self.read_only()) {
            return Ok(());
        }
        let Some(now) = self.now()? else {
            return Ok(());
        };
        let times = [TimeUpdate::Explicit(now), TimeUpdate::Omit];
        let Some(parent) = parent else {
            // An unlinked file still has metadata on its live fid.
            return self.apply_times(entry, times);
        };
        if !texfat {
            return self.set_attributes(Some(parent), entry, None, times, false);
        }

        let mut updated = *entry;
        self.apply_times(&mut updated, times)?;
        // Encoding rounds to the exFAT access-time tick. Skip identical entries.
        if updated == *entry {
            return Ok(());
        }
        if !self.texfat_entry_writable(parent, *entry) {
            return self.update_texfat_entry_sector(parent, entry, updated)?;
        }
        let size = u64::from(self.cluster_size());
        let clusters = (entry.next_offset.div_ceil(size) - entry.offset / size) as u32;
        // Avoid staging the allocation pair for an optional update
        // when the directory copies cannot fit.
        if self.find_free(2, clusters)?.is_some() {
            self.rewrite_texfat_entry(Some(parent), entry, updated, None)?;
        }
        Ok(())
    }

    fn now(&self) -> Result<Option<Timespec>, u32> {
        self.clock
            .map(|clock| clock().map(timestamp::clock_time))
            .transpose()
    }

    pub(crate) fn has_clock(&self) -> bool {
        self.clock.is_some()
    }

    fn change_time(
        &self,
        entry: Entry,
        requested: Option<Timespec>,
    ) -> Result<Option<Timespec>, u32> {
        if requested.is_some() {
            Ok(requested)
        } else if matches!(entry.links(), Links::None | Links::Backing(_)) {
            Ok(self.now()?.or(entry.ctime))
        } else {
            Ok(entry.ctime)
        }
    }

    fn mark_status(&self, entry: &mut Entry) -> Result<(), u32> {
        if entry.ctime.is_some() {
            entry.ctime = self.now()?.or(entry.ctime);
        }
        Ok(())
    }

    fn mark_modified(&self, entry: &mut Entry) -> Result<(), u32> {
        if let Some(now) = self.now()? {
            timestamp::encode(&mut entry.timestamps, Kind::Modified, now)?;
            if entry.ctime.is_some() {
                entry.ctime = Some(now);
            }
        }
        Ok(())
    }

    fn resize_entry(
        &mut self,
        parent: Option<Stream>,
        entry: &mut Entry,
        mut updated: Entry,
        length: u64,
    ) -> Result<(), u32> {
        self.check_file(*entry)?;
        let old = entry.stream;
        let growth = self.check_resize(old, length)?;
        let old_clusters = self.volume.stream_clusters(old)?;
        let new_clusters = length.div_ceil(u64::from(self.volume.geometry().cluster_size())) as u32;
        let tail = if new_clusters < old_clusters {
            Some(self.volume.cluster_at(old, new_clusters)?)
        } else {
            None
        };
        let new_end = if tail.is_some() && new_clusters != 0 && !old.contiguous {
            Some(self.volume.cluster_at(old, new_clusters - 1)?)
        } else {
            None
        };

        self.volume.begin_update()?;
        let mut stream = self.grow(old, growth, length)?;
        stream.valid_data_length = old.valid_data_length.min(length);
        if new_clusters == 0 {
            stream.first_cluster = 0;
            stream.contiguous = false;
        }
        updated.stream = stream;
        if let Some(parent) = parent {
            self.volume.flush()?;
            self.store_entry(parent, *entry, updated)?;
        }
        if let Some(first) = tail {
            self.volume.flush()?;
            if let Some(end) = new_end {
                self.volume.set_fat(end, None)?;
            }
            self.free_tail(old.contiguous, first, old_clusters - new_clusters)?;
        }
        self.finish_update()?;
        *entry = updated;
        Ok(())
    }

    pub(crate) fn remove(
        &mut self,
        parent: &mut Entry,
        grandparent: Option<Stream>,
        entry: Entry,
        directory: bool,
        keep_allocation: bool,
    ) -> Result<(), u32> {
        if directory != entry.is_directory() {
            return Err(if directory { ENOTDIR } else { EISDIR });
        }
        if self.read_only() {
            return Err(EROFS);
        }
        self.validate_allocation(entry.stream)?;
        if directory && !self.directory_empty(entry.stream, AllocationAction::Validate)? {
            return Err(ENOTEMPTY);
        }
        self.auxiliary_allocations(parent.stream, entry, AllocationAction::Validate)?;
        let mut updated_parent = *parent;
        self.mark_modified(&mut updated_parent)?;
        self.volume.begin_update()?;
        self.remove_set(parent.stream, entry)?;
        self.volume.flush()?;
        if directory {
            self.directory_empty(entry.stream, AllocationAction::Release)?;
        }
        self.auxiliary_allocations(parent.stream, entry, AllocationAction::Release)?;
        if keep_allocation {
            self.orphaned += 1;
        } else {
            self.free_stream(entry.stream)?;
        }
        self.store_parent(grandparent, *parent, updated_parent)?;
        self.finish_update()?;
        self.update_parent(parent, grandparent, updated_parent);
        Ok(())
    }

    pub(crate) fn validate_texfat_removal(&mut self, entry: Entry) -> Result<(), u32> {
        if !self.texfat_writable() {
            return Err(EROFS);
        }
        if entry.links() != Links::None {
            return Err(ENOTSUP);
        }
        if entry.is_directory() && !self.directory_empty(entry.stream, AllocationAction::Validate)? {
            return Err(ENOTEMPTY);
        }
        Ok(())
    }

    pub(crate) fn remove_texfat(
        &mut self,
        parent: &mut Entry,
        grandparent: Option<Stream>,
        entry: Entry,
        keep: bool,
    ) -> Result<Result<(), u32>, u32> {
        self.remove_texfat_entry(parent, grandparent, entry, keep, None)
    }

    fn remove_texfat_entry(
        &mut self,
        parent: &mut Entry,
        grandparent: Option<Stream>,
        entry: Entry,
        keep: bool,
        alias: Option<&texfat_links::AliasRemoval>,
    ) -> Result<Result<(), u32>, u32> {
        let original_parent = *parent;
        let mut updated_parent = original_parent;
        self.mark_modified(&mut updated_parent)?;
        let grandparent = grandparent.filter(|_| updated_parent != original_parent);
        let stable = grandparent.filter(|&backing| !self.texfat_entry_writable(backing, original_parent));
        if let Some(backing) = stable {
            self.build_texfat_entry_sector(backing, original_parent, updated_parent, None, None)?;
        }
        let copied = grandparent.filter(|_| stable.is_none());
        let directory = parent.stream;
        let active = self.geometry().active_fat;
        let publication = if self.texfat_entry_writable(directory, entry) {
            let range = entry.offset..entry.next_offset;
            let mut protected = [(directory, range.clone()), (EMPTY, 0..0), (EMPTY, 0..0)];
            let mut count = 1;
            if let Some(backing) = copied {
                protected[count] = (backing, parent.offset..parent.next_offset);
                count += 1;
            }
            if let Some(alias) = alias {
                protected[count] = (alias.store, alias.body.offset..alias.body.next_offset);
                count += 1;
            }
            let protected = &protected[..count];
            let orphans = self.orphaned + u32::from(alias.map_or(keep, |alias| alias.orphan));
            let ((), publication) =
                self.texfat_transaction(protected, orphans, alias.map(|alias| alias.count), |fs, copies| {
                    for (stream, range) in protected {
                        copies.copy_directory_range(fs, *stream, range.clone())?;
                    }
                    fs.release_staged_entry(directory, entry, keep)?;
                    if let Some(alias) = alias {
                        fs.stage_alias_removal(alias)?;
                    }
                    fs.volume.with_inactive_fat(|volume| {
                        disable_entry_records(volume, directory, range)?;
                        if let Some(backing) = copied {
                            store_entry_records(volume, backing, original_parent, updated_parent)?;
                        }
                        Ok(())
                    })
                })?;
            publication
        } else {
            let metadata = copied.map(|backing| (backing, original_parent, updated_parent));
            self.remove_texfat_sector_entry(directory, entry, keep, metadata, alias)?
        };
        if let Some(backing) = stable {
            return Ok(publication.and_then(|()| {
                self.update_texfat_entry_sector(backing, parent, updated_parent)?
            }));
        }
        if copied.is_none() || self.geometry().active_fat != active {
            *parent = updated_parent;
        }
        Ok(publication)
    }

    fn remove_texfat_sector_entry(
        &mut self,
        parent: Stream,
        entry: Entry,
        keep: bool,
        metadata: Option<(Stream, Entry, Entry)>,
        alias: Option<&texfat_links::AliasRemoval>,
    ) -> Result<Result<(), u32>, u32> {
        let sector = entry.offset / 512 * 512;
        let mut block = [0; 512];
        if self.volume.read(parent, sector, &mut block)? != block.len() {
            return Err(EIO);
        }
        if entry_fits_sector(entry) {
            disable_texfat_sector_entry(sector, &mut block, entry)?;
        } else {
            self.hide_texfat_sector_tail(parent, sector, &mut block, entry)?;
        }
        self.publish_texfat_directory_sector(
            parent, sector, &block, Some((entry, keep)), metadata, alias,
        )
    }

    fn hide_texfat_sector_tail(
        &mut self,
        parent: Stream,
        sector: u64,
        block: &mut [u8; 512],
        entry: Entry,
    ) -> Result<(), u32> {
        if entry.offset / 512 * 512 != sector {
            return Err(ENOTSUP);
        }
        let start = (entry.offset - sector) as usize;
        if block[start] != 0x85
            || entry.next_offset - entry.offset
                != (1 + u64::from(block[start + 1])) * ENTRY_SIZE as u64
        {
            return Err(EIO);
        }
        // A new marker hides the whole set and must leave every live later record reachable.
        let mut tail = Directory::new(parent, entry.next_offset)?;
        while let Some(record) = tail.next(&mut self.volume)? {
            if record[0] & 0x80 != 0 {
                return Err(ENOTSUP);
            }
        }
        block[start] = 0;
        Ok(())
    }

    fn publish_texfat_directory_sector(
        &mut self,
        parent: Stream,
        sector: u64,
        block: &[u8; 512],
        removal: Option<(Entry, bool)>,
        metadata: Option<(Stream, Entry, Entry)>,
        alias: Option<&texfat_links::AliasRemoval>,
    ) -> Result<Result<(), u32>, u32> {
        let keep = alias.map_or_else(
            || removal.is_some_and(|(_, keep)| keep),
            |alias| alias.orphan,
        );
        let orphans = self.orphaned + u32::from(keep);
        let mut written = false;
        let mut protected = [(EMPTY, 0..0), (EMPTY, 0..0)];
        let mut count = 0;
        if let Some((backing, original, _)) = metadata {
            protected[count] = (backing, original.offset..original.next_offset);
            count += 1;
        }
        if let Some(alias) = alias {
            protected[count] = (alias.store, alias.body.offset..alias.body.next_offset);
            count += 1;
        }
        let result = self.texfat_transaction(
            &protected[..count],
            orphans,
            alias.map(|alias| alias.count),
            |fs, copies| {
                for (stream, range) in &protected[..count] {
                    copies.copy_directory_range(fs, *stream, range.clone())?;
                }
                if let Some((entry, keep)) = removal {
                    fs.release_staged_entry(parent, entry, keep)?;
                }
                if let Some(alias) = alias {
                    fs.stage_alias_removal(alias)?;
                }
                if let Some((backing, original, updated)) = metadata {
                    fs.volume.with_inactive_fat(|volume| {
                        store_entry_records(volume, backing, original, updated)
                    })?;
                }
                fs.volume.begin_directory_update()?;
                fs.volume.write_bytes(parent, sector, 512, Some(block))?;
                written = true;
                Ok(())
            },
        );
        // The visible names follow the written block even when switching FAT
        // fails. The dirty bit protects the old pair in that case.
        if written {
            self.orphaned = orphans;
            return Ok(result.and_then(|(_, publication)| publication));
        }
        result.map(|(_, publication)| publication)
    }

    fn release_staged_entry(
        &mut self,
        parent: Stream,
        entry: Entry,
        keep: bool,
    ) -> Result<(), u32> {
        self.auxiliary_allocations(parent, entry, AllocationAction::ReleaseStaged)?;
        if entry.is_directory() {
            self.directory_empty(entry.stream, AllocationAction::ReleaseStaged)?;
        }
        if !keep {
            self.free_staged_stream(entry.stream)?;
        }
        Ok(())
    }

    pub(crate) fn reclaim(&mut self, entry: Entry) -> Result<(), u32> {
        if self.geometry().fat_count == 2 {
            let orphans = self.orphaned.checked_sub(1).ok_or(EIO)?;
            let ((), publication) = self.texfat_transaction(&[], orphans, None, |fs, copies| {
                copies.reclaim_orphan(fs, entry.stream)
            })?;
            return publication;
        }
        self.volume.begin_update()?;
        self.free_stream(entry.stream)?;
        self.orphaned -= 1;
        self.finish_update()
    }

    fn finish_update(&mut self) -> Result<(), u32> {
        self.volume
            .finish_update(self.grouped_update || self.orphaned != 0)
    }

    fn remove_set(&mut self, parent: Stream, entry: Entry) -> Result<(), u32> {
        self.disable_records(parent, entry.offset..entry.next_offset)
    }

    fn disable_records(&mut self, parent: Stream, range: core::ops::Range<u64>) -> Result<(), u32> {
        disable_entry_records(&mut self.volume, parent, range)
    }

    fn auxiliary_allocations(
        &mut self,
        parent: Stream,
        entry: Entry,
        action: AllocationAction,
    ) -> Result<(), u32> {
        let mut record = [0; ENTRY_SIZE];
        for offset in (extra_start(entry)..entry.next_offset).step_by(ENTRY_SIZE) {
            if self.volume.read(parent, offset, &mut record)? != ENTRY_SIZE {
                return Err(EIO);
            }
            self.auxiliary_record(&record, record[1], action)?;
        }
        Ok(())
    }

    fn auxiliary_record(
        &mut self,
        record: &[u8; ENTRY_SIZE],
        flags: u8,
        action: AllocationAction,
    ) -> Result<(), u32> {
        if flags & 1 == 0 {
            return Ok(());
        }
        let length = le64(record, 24);
        let stream = Stream {
            first_cluster: le32(record, 20),
            data_length: length,
            valid_data_length: length,
            contiguous: flags & 2 != 0,
        };
        match action {
            AllocationAction::Validate => self.validate_allocation(stream),
            AllocationAction::Release => self.free_stream(stream),
            AllocationAction::ReleaseStaged => self.free_staged_stream(stream),
        }
    }

    fn free_stream(&mut self, stream: Stream) -> Result<(), u32> {
        let clusters = self.volume.stream_clusters(stream)?;
        self.free_tail(stream.contiguous, stream.first_cluster, clusters)
    }

    pub(super) fn free_staged_stream(&mut self, stream: Stream) -> Result<(), u32> {
        let bitmap = self.inactive_bitmap.ok_or(EIO)?;
        let count = self.volume.stream_clusters(stream)?;
        let mut cluster = stream.first_cluster;
        for index in 0..count {
            self.volume.mark_inactive_cluster(bitmap, cluster, false)?;
            if index + 1 < count {
                cluster = if stream.contiguous {
                    cluster + 1
                } else {
                    self.volume.fat_next(cluster)?.ok_or(EIO)?
                };
            }
        }
        Ok(())
    }

    fn directory_empty(&mut self, stream: Stream, action: AllocationAction) -> Result<bool, u32> {
        let mut directory = Directory::new(stream, 0)?;
        while let Some(primary) = directory.next(&mut self.volume)? {
            match primary[0] {
                0x00..=0x7f => (),
                0x85 => return Ok(false),
                0xa0..=0xbf => {
                    // Benign records are not POSIX names. Their allocations
                    // still belong to the directory being removed.
                    let mut sum = checksum16(checksum16(0, &primary[..2]), &primary[4..]);
                    self.auxiliary_record(&primary, primary[4], action)?;
                    for _ in 0..primary[1] {
                        let secondary = directory.next(&mut self.volume)?.ok_or(EIO)?;
                        if secondary[0] & 0xc0 != 0xc0 {
                            return Err(EIO);
                        }
                        sum = checksum16(sum, &secondary);
                        self.auxiliary_record(&secondary, secondary[1], action)?;
                    }
                    if primary[1] != 0 && sum != le16(&primary, 2) {
                        return Err(EIO);
                    }
                }
                _ => return Err(EIO),
            }
        }
        Ok(true)
    }

    fn check_file(&self, entry: Entry) -> Result<(), u32> {
        if entry.is_directory() {
            return Err(EISDIR);
        }
        if self.read_only() {
            return Err(EROFS);
        }
        Ok(())
    }

    fn check_resize(&mut self, old: Stream, size: u64) -> Result<u32, u32> {
        let geometry = self.volume.geometry();
        let clusters = size.div_ceil(u64::from(geometry.cluster_size()));
        if clusters > u64::from(geometry.cluster_count) {
            return Err(EFBIG);
        }
        self.validate_allocation(old)?;
        let old_clusters = self.volume.stream_clusters(old)?;
        let growth = (clusters as u32).saturating_sub(old_clusters);
        if growth != 0 && self.find_free(2, growth)?.is_none() {
            return Err(ENOSPC);
        }
        Ok(growth)
    }

    /// Find the Nth free cluster at or above first, scanning bitmap blocks once.
    fn find_free(&mut self, first: u32, needed: u32) -> Result<Option<u32>, u32> {
        self.scan_free(first, needed).map(|(_, cluster)| cluster)
    }

    fn scan_free(&mut self, first: u32, needed: u32) -> Result<(u32, Option<u32>), u32> {
        let mut available = 0;
        let clusters = self.volume.geometry().cluster_count;
        let mut index = first - 2;
        let mut block = [0; 512];
        while index < clusters {
            let sector = u64::from(index / 4096);
            let count = self.volume.read(self.bitmap, sector * 512, &mut block)?;
            let end = u64::from(clusters).min(sector * 4096 + 8 * count as u64) as u32;
            if end <= index {
                return Err(EIO);
            }
            while index < end {
                let bit = index % 4096;
                if block[(bit / 8) as usize] & (1 << (bit % 8)) == 0 {
                    available += 1;
                    if available == needed {
                        return Ok((available, Some(index + 2)));
                    }
                }
                index += 1;
            }
        }
        Ok((available, None))
    }

    fn grow(&mut self, mut stream: Stream, growth: u32, length: u64) -> Result<Stream, u32> {
        if growth != 0 {
            let old_clusters = self.volume.stream_clusters(stream)?;
            let mut previous = if old_clusters == 0 {
                None
            } else {
                Some(self.volume.cluster_at(stream, old_clusters - 1)?)
            };
            if stream.contiguous {
                for index in 1..old_clusters {
                    self.volume.set_fat(
                        stream.first_cluster + index - 1,
                        Some(stream.first_cluster + index),
                    )?;
                }
                stream.contiguous = false;
            }
            let mut search_from = 2;
            for _ in 0..growth {
                let cluster = self.find_free(search_from, 1)?.ok_or(EIO)?;
                search_from = cluster + 1;
                self.volume.set_fat(cluster, None)?;
                if let Some(previous) = previous {
                    self.volume.set_fat(previous, Some(cluster))?;
                } else {
                    stream.first_cluster = cluster;
                }
                self.volume.mark_cluster(self.bitmap, cluster, true)?;
                previous = Some(cluster);
            }
        }
        stream.data_length = length;
        Ok(stream)
    }

    fn free_tail(&mut self, contiguous: bool, mut cluster: u32, length: u32) -> Result<(), u32> {
        for index in 0..length {
            let next = if contiguous {
                Some(cluster + 1)
            } else {
                self.volume.fat_next(cluster)?
            };
            self.volume.mark_cluster(self.bitmap, cluster, false)?;
            if index + 1 < length {
                cluster = next.ok_or(EIO)?;
            }
        }
        Ok(())
    }

    fn store_entry(&mut self, parent: Stream, entry: Entry, updated: Entry) -> Result<(), u32> {
        store_entry_records(&mut self.volume, parent, entry, updated)
    }
}

fn disable_entry_records<D: BlockDevice>(
    volume: &mut Volume<D>,
    parent: Stream,
    range: core::ops::Range<u64>,
) -> Result<(), u32> {
    let mut record = [0];
    for offset in range.step_by(ENTRY_SIZE) {
        if volume.read(parent, offset, &mut record)? != 1 || record[0] & 0x80 == 0 {
            return Err(EIO);
        }
        record[0] &= !0x80;
        volume.write_bytes(parent, offset, 1, Some(&record))?;
    }
    Ok(())
}

fn disable_texfat_sector_entry(
    sector: u64,
    block: &mut [u8; 512],
    entry: Entry,
) -> Result<(), u32> {
    if entry.offset / 512 * 512 != sector || entry.next_offset > sector + block.len() as u64 {
        return Err(ENOTSUP);
    }
    let start = (entry.offset - sector) as usize;
    let end = (entry.next_offset - sector) as usize;
    if block[start] != 0x85 || end != start + (1 + usize::from(block[start + 1])) * ENTRY_SIZE {
        return Err(EIO);
    }
    for record in block[start..end].chunks_exact_mut(ENTRY_SIZE) {
        record[0] &= !0x80;
    }
    Ok(())
}

pub(super) fn store_entry_records<D: BlockDevice>(
    volume: &mut Volume<D>,
    parent: Stream,
    entry: Entry,
    updated: Entry,
) -> Result<(), u32> {
    let mut primary = [0; 32];
    let mut extension = [0; 32];
    let ext_offset = entry.offset + 32;
    if volume.read(parent, entry.offset, &mut primary)? != 32
        || volume.read(parent, ext_offset, &mut extension)? != 32
        || primary[0] != 0x85
        || extension[0] != 0xc0
        || entry.next_offset != ext_offset + u64::from(primary[1]) * 32
    {
        return Err(EIO);
    }
    update_entry_primary(&mut primary, updated);
    encode_stream(&mut extension, updated.stream);
    let mut sum = checksum16(checksum16(0, &primary[..2]), &primary[4..]);
    sum = checksum16(sum, &extension);
    let mut secondary = [0; 32];
    for offset in ((ext_offset + 32)..entry.next_offset).step_by(32) {
        if volume.read(parent, offset, &mut secondary)? != 32 {
            return Err(EIO);
        }
        if update_entry_secondary(&mut secondary, entry, updated)? {
            volume.write_bytes(parent, offset, 32, Some(&secondary))?;
        }
        sum = checksum16(sum, &secondary);
    }
    primary[2..4].copy_from_slice(&sum.to_le_bytes());
    volume.write_bytes(parent, ext_offset, 32, Some(&extension))?;
    volume.write_bytes(parent, entry.offset, 32, Some(&primary))
}

fn update_entry_primary(primary: &mut [u8], updated: Entry) {
    primary[4..6].copy_from_slice(&updated.attributes.to_le_bytes());
    primary[8..25].copy_from_slice(&updated.timestamps);
}

fn update_entry_secondary(
    secondary: &mut [u8; ENTRY_SIZE],
    entry: Entry,
    updated: Entry,
) -> Result<bool, u32> {
    if updated.unix != entry.unix && UnixMetadata::matches(secondary) {
        *secondary = updated.unix.ok_or(EIO)?.encode();
        return Ok(true);
    }
    if updated.ctime != entry.ctime && ChangeTime::matches(secondary) {
        *secondary = ChangeTime::encode(updated.ctime.ok_or(EIO)?);
        return Ok(true);
    }
    Ok(false)
}

fn clear_set_id(entry: &mut Entry) {
    if let Some(unix) = entry.unix.as_mut() {
        unix.mode = unix.mode.map(|mode| mode & !(crate::stat::SET_ID as u16));
    }
}

fn create_records(entry: Entry) -> ([u8; ENTRY_SIZE], [u8; ENTRY_SIZE]) {
    let mut primary = [0; ENTRY_SIZE];
    primary[0] = 0x85;
    primary[4..6].copy_from_slice(&entry.attributes.to_le_bytes());
    primary[8..25].copy_from_slice(&entry.timestamps);
    let mut extension = [0; ENTRY_SIZE];
    extension[..2].copy_from_slice(&[0xc0, 1]);
    encode_stream(&mut extension, entry.stream);
    (primary, extension)
}

fn extra_start(entry: Entry) -> u64 {
    entry.offset + (2 + u64::from(entry.name_length).div_ceil(15)) * ENTRY_SIZE as u64
}

fn needs_extra_records(original: Entry, updated: Entry) -> bool {
    (original.unix.is_none() && updated.unix.is_some())
        || (original.ctime.is_none() && updated.ctime.is_some())
}

fn entry_fits_sector(entry: Entry) -> bool {
    entry.next_offset > entry.offset && entry.offset / 512 == (entry.next_offset - 1) / 512
}

pub(crate) fn stream_and_checksum_fit_sector(entry: Entry) -> bool {
    entry.offset % 512 <= 512 - 2 * ENTRY_SIZE as u64
}

fn name_record(units: &[u16]) -> [u8; ENTRY_SIZE] {
    let mut record = [0; ENTRY_SIZE];
    record[0] = 0xc1;
    for (field, unit) in record[2..].chunks_exact_mut(2).zip(units) {
        field.copy_from_slice(&unit.to_le_bytes());
    }
    record
}

fn encode_stream(extension: &mut [u8; ENTRY_SIZE], stream: Stream) {
    extension[1] = (extension[1] & !2) | (u8::from(stream.contiguous) << 1);
    extension[8..16].copy_from_slice(&stream.valid_data_length.to_le_bytes());
    extension[20..24].copy_from_slice(&stream.first_cluster.to_le_bytes());
    extension[24..32].copy_from_slice(&stream.data_length.to_le_bytes());
}

pub(crate) fn validate_symlink_target(target: &[u8]) -> Result<(), u32> {
    if target.is_empty() || target.contains(&0) {
        return Err(EINVAL);
    }
    if target.len() >= crate::PATH_MAX {
        return Err(ENAMETOOLONG);
    }
    Ok(())
}

pub(crate) fn encode_name<'a>(name: &str, units: &'a mut [u16; 255]) -> Result<&'a [u16], u32> {
    if matches!(name, "" | "." | "..") {
        return Err(EINVAL);
    }
    let mut length = 0;
    for unit in name.encode_utf16() {
        if !valid_name_unit(unit) {
            return Err(EINVAL);
        }
        *units.get_mut(length).ok_or(ENAMETOOLONG)? = unit;
        length += 1;
    }
    Ok(&units[..length])
}
