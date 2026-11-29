use super::*;
use crate::EMLINK;

#[derive(Clone, Copy)]
struct DirectoryChange {
    original: Entry,
    updated: Entry,
    backing: Option<Stream>,
    reserved: Option<(u64, bool)>,
}

pub(super) struct AliasRemoval {
    pub(super) store: Stream,
    pub(super) body: Entry,
    pub(super) remaining: Option<Entry>,
    pub(super) orphan: bool,
    pub(super) count: (u64, u32),
}

impl<D: BlockDevice> Filesystem<'_, D> {
    pub(crate) fn validate_texfat_link_space(
        &mut self,
        directory: Stream,
        name: &[u16],
    ) -> Result<(), u32> {
        self.find_texfat_sector_space(directory, alias_bytes(name))?;
        Ok(())
    }

    /// Publish a backing entry and its names together. The hidden store may
    /// already exist as an empty directory from a previous attempt.
    pub(crate) fn link_texfat(
        &mut self,
        parents: [(Entry, Option<Stream>); 3],
        file: Entry,
        inode: u64,
        object_name: &str,
        (name, target_units): (&str, &[u16]),
    ) -> Result<([Entry; 3], Entry, Result<(), u32>), u32> {
        if !self.texfat_entry_writable(parents[0].0.stream, file) {
            return Err(EROFS);
        }
        match self.lookup(parents[1].0.stream, name) {
            Ok(_) => return Err(EEXIST),
            Err(ENOENT) => (),
            Err(error) => return Err(error),
        }
        let mut directories = parents.map(|(entry, backing)| DirectoryChange {
            original: entry,
            updated: entry,
            backing,
            reserved: None,
        });
        // Source, destination and store can share a parent stream.
        let indices = parents.map(|(entry, _)| {
            parents
                .iter()
                .position(|(other, _)| entry.stream == other.stream)
                .unwrap()
        });
        let [source, destination, store] = indices;
        let source_stream = parents[0].0.stream;
        let owner = file.unix.unwrap_or_default();
        let first_link = match owner.links {
            Links::None => true,
            Links::Backing(_) if source == store => false,
            _ => return Err(EIO),
        };
        let count = match owner.links {
            Links::Backing(count) => count.checked_add(1).ok_or(EMLINK)?,
            _ => 2,
        };
        let alias = UnixMetadata {
            links: Links::Alias(inode),
            ..UnixMetadata::default()
        };
        let mut body = Entry {
            unix: Some(UnixMetadata {
                links: Links::Backing(count),
                ..owner
            }),
            ..file
        };
        if first_link || file.ctime.is_some() {
            body.ctime = self.change_time(file, None)?;
        }
        let mut source_units = [0; 255];
        let mut body_units = [0; 255];
        let mut original_name = [0; 765];
        let mut original_alias = None;
        let mut body_place = None;
        let mut body_primary = [0; ENTRY_SIZE];
        let mut body_extension = [0; ENTRY_SIZE];
        if first_link {
            let original = self.entry_name(source_stream, file, &mut original_name)?;
            let units = encode_name(original, &mut source_units)?;
            let bytes = alias_bytes(units);
            let place = if file.next_offset - file.offset >= bytes {
                self.mark_modified(&mut directories[source].updated)?;
                Placement {
                    offset: file.offset,
                    end: file.offset + bytes,
                    end_marker: false,
                    length: source_stream.data_length,
                    growth: 0,
                }
            } else {
                self.reserve_link_set(&mut directories[source], bytes, true)?
            };
            original_alias = Some((place, units));

            if self.lookup(parents[2].0.stream, object_name) != Err(ENOENT) {
                return Err(EIO);
            }
            let units = encode_name(object_name, &mut body_units)?;
            let bytes = (2 + units.len().div_ceil(15)) as u64 * ENTRY_SIZE as u64
                + (file.next_offset - extra_start(file))
                + (u64::from(file.unix.is_none())
                    + u64::from(file.ctime.is_none() && body.ctime.is_some()))
                    * ENTRY_SIZE as u64;
            if bytes > 256 * ENTRY_SIZE as u64 {
                return Err(ENOSPC);
            }
            let place = self.reserve_link_set(&mut directories[store], bytes, true)?;
            body.offset = place.offset;
            body.next_offset = place.end;
            body.name_length = units.len() as u8;
            body_place = Some((place, units));
            if self
                .volume
                .read(source_stream, file.offset, &mut body_primary)?
                != ENTRY_SIZE
                || self.volume.read(
                    source_stream,
                    file.offset + ENTRY_SIZE as u64,
                    &mut body_extension,
                )? != ENTRY_SIZE
            {
                return Err(EIO);
            }
        }
        let directory = &mut directories[destination];
        let allow_sector = destination != source
            && destination != store
            && directory.backing.is_some_and(|backing| {
                !self.texfat_entry_writable(backing, directory.original)
            });
        let (primary, extension) = create_records(Entry {
            stream: EMPTY,
            attributes: 0x20,
            unix: Some(alias),
            ctime: None,
            ..file
        });
        let bytes = alias_bytes(target_units);
        let (target, target_block) = match self.reserve_link_set(directory, bytes, !allow_sector) {
            Ok(place) => (place, None),
            Err(ENOTSUP | ENOSPC) if allow_sector => {
                let stream = directory.original.stream;
                let place = self.place_texfat_sector(stream, bytes)?;
                self.mark_modified(&mut directory.updated)?;
                let sector = place.offset / 512 * 512;
                let mut block = [0; 512];
                if self.volume.read(stream, sector, &mut block)? != block.len() {
                    return Err(EIO);
                }
                (place, Some((sector, block)))
            }
            Err(error) => return Err(error),
        };
        let stable_target = target_block.is_some();

        let mut protected = core::array::from_fn::<_, 7, _>(|_| (EMPTY, 0..0));
        protected[0] = (source_stream, file.offset..file.next_offset);
        let mut ranges = 1;
        for (index, place) in [
            (destination, (!stable_target).then_some(&target)),
            (source, original_alias.as_ref().map(|(place, _)| place)),
            (store, body_place.as_ref().map(|(place, _)| place)),
        ] {
            if let Some(place) = place {
                let directory = directories[index];
                let end = if place.end_marker && place.end < directory.updated.stream.data_length {
                    place.end + ENTRY_SIZE as u64
                } else {
                    place.end
                };
                protected[ranges] = (directory.original.stream, place.offset..end);
                ranges += 1;
            }
        }
        let mut stable_backings = [None; 3];
        for (index, directory) in directories.iter().enumerate() {
            if indices[index] == index && directory.updated != directory.original {
                if let Some(backing) = directory.backing {
                    if !self.texfat_entry_writable(backing, directory.original) {
                        if directory.updated.stream != directory.original.stream {
                            return Err(ENOTSUP);
                        }
                        self.build_texfat_entry_sector(
                            backing, directory.original, directory.updated, None, None,
                        )?;
                        stable_backings[index] = Some(backing);
                        continue;
                    }
                    protected[ranges] = (
                        backing,
                        directory.original.offset..directory.original.next_offset,
                    );
                    ranges += 1;
                }
            }
        }
        let protected = &protected[..ranges];
        let expected = if first_link { 0 } else { count - 1 };
        let (mut directories, mut publication) = self.texfat_transaction_with_dirty(
            protected,
            self.orphaned,
            Some((inode, expected)),
            stable_target,
            |fs, copies| {
                for (index, directory) in directories.iter_mut().enumerate() {
                    if indices[index] == index {
                        directory.updated.stream = copies.grow_directory(
                            fs,
                            directory.original.stream,
                            directory.updated.stream.data_length,
                        )?;
                    }
                }
                for (stream, range) in protected {
                    copies.copy_directory_range(fs, *stream, range.clone())?;
                }
                let store_stream = directories[store].updated.stream;
                if let Some((place, units)) = body_place {
                    Self::publish_set(
                        &mut fs.volume,
                        fs.upcase,
                        store_stream,
                        &place,
                        body_primary,
                        body_extension,
                        units,
                        Some((source_stream, extra_start(file)..file.next_offset)),
                        body.unix,
                        body.ctime,
                        SetDestination::Inactive,
                    )?;
                    fs.volume.with_inactive_fat(|volume| {
                        disable_entry_records(volume, source_stream, file.offset..file.next_offset)
                    })?;
                } else {
                    fs.volume.with_inactive_fat(|volume| {
                        store_entry_records(volume, store_stream, file, body)
                    })?;
                }
                if let Some((place, units)) = original_alias {
                    Self::publish_set(
                        &mut fs.volume,
                        fs.upcase,
                        directories[source].updated.stream,
                        &place,
                        primary,
                        extension,
                        units,
                        None,
                        Some(alias),
                        None,
                        SetDestination::Inactive,
                    )?;
                }
                if !stable_target {
                    Self::publish_set(
                        &mut fs.volume,
                        fs.upcase,
                        directories[destination].updated.stream,
                        &target,
                        primary,
                        extension,
                        target_units,
                        None,
                        Some(alias),
                        None,
                        SetDestination::Inactive,
                    )?;
                }
                fs.volume.with_inactive_fat(|volume| {
                    for (index, directory) in directories.iter().enumerate() {
                        if indices[index] == index
                            && directory.original != directory.updated
                            && stable_backings[index].is_none()
                        {
                            if let Some(backing) = directory.backing {
                                store_entry_records(
                                    volume,
                                    backing,
                                    directory.original,
                                    directory.updated,
                                )?;
                            }
                        }
                    }
                    Ok(())
                })?;
                Ok(directories)
            },
        )?;
        for directory in &directories {
            if directory.original.stream == self.root {
                self.root = directory.updated.stream;
                break;
            }
        }
        if let Some((sector, mut block)) = target_block {
            let mut written = false;
            publication = publication.and_then(|()| {
                let stream = directories[destination].updated.stream;
                let hidden_tail = target.end > sector + block.len() as u64;
                self.volume.begin_directory_update()?;
                Self::publish_set(
                    &mut self.volume,
                    self.upcase,
                    stream,
                    &target,
                    primary,
                    extension,
                    target_units,
                    None,
                    Some(alias),
                    None,
                    SetDestination::Sector { offset: sector, bytes: &mut block, hidden_tail },
                )?;
                if hidden_tail {
                    self.volume.flush()?;
                }
                self.volume.write_bytes(stream, sector, 512, Some(&block))?;
                written = true;
                self.volume.finish_update(self.orphaned != 0)
            });
            if !written {
                self.volume.freeze();
                body.unix = Some(UnixMetadata {
                    links: Links::Backing(count - 1),
                    ..owner
                });
            }
        }
        // The name and its backing are already consistent. Stable records
        // that only change timestamps can follow without changing either stream.
        for (directory, backing) in directories.iter_mut().zip(stable_backings) {
            if let Some(backing) = backing {
                let updated = directory.updated;
                directory.updated = directory.original;
                if publication.is_ok() {
                    publication = self
                        .update_texfat_entry_sector(backing, &mut directory.updated, updated)
                        .and_then(core::convert::identity);
                }
            }
        }
        Ok((
            indices.map(|index| directories[index].updated),
            body,
            publication,
        ))
    }

    pub(crate) fn unlink_texfat_alias(
        &mut self,
        parent: &mut Entry,
        grandparent: Option<Stream>,
        alias: Entry,
        store: Stream,
        body: Entry,
        keep: bool,
    ) -> Result<(Option<Entry>, Result<(), u32>), u32> {
        if !self.texfat_writable() {
            return Err(EROFS);
        }
        let removal = self.prepare_alias_removal(alias, store, body, keep)?;
        let publication = self.remove_texfat_entry(parent, grandparent, alias, false, Some(&removal))?;
        Ok((removal.remaining, publication))
    }

    pub(super) fn prepare_alias_removal(
        &self,
        alias: Entry,
        store: Stream,
        body: Entry,
        keep: bool,
    ) -> Result<AliasRemoval, u32> {
        if !self.texfat_entry_writable(store, body) {
            return Err(EROFS);
        }
        let owner = body.unix.ok_or(EIO)?;
        let (Links::Backing(count), Links::Alias(inode)) = (owner.links, alias.links()) else {
            return Err(EIO);
        };
        let remaining = match count.checked_sub(1).ok_or(EIO)? {
            0 => None,
            count => Some(Entry {
                unix: Some(UnixMetadata {
                    links: Links::Backing(count),
                    ..owner
                }),
                ctime: if body.ctime.is_some() {
                    self.change_time(body, None)?
                } else {
                    None
                },
                ..body
            }),
        };
        Ok(AliasRemoval {
            store,
            body,
            remaining,
            orphan: remaining.is_none() && keep,
            count: (inode, count),
        })
    }

    pub(super) fn stage_alias_removal(&mut self, removal: &AliasRemoval) -> Result<(), u32> {
        let AliasRemoval {
            store,
            body,
            remaining,
            orphan,
            ..
        } = *removal;
        if let Some(updated) = remaining {
            self.volume
                .with_inactive_fat(|volume| store_entry_records(volume, store, body, updated))
        } else {
            self.release_staged_entry(store, body, orphan)?;
            self.volume.with_inactive_fat(|volume| {
                disable_entry_records(volume, store, body.offset..body.next_offset)
            })
        }
    }

    fn reserve_link_set(
        &mut self,
        directory: &mut DirectoryChange,
        bytes: u64,
        allow_growth: bool,
    ) -> Result<Placement, u32> {
        if directory.original.stream.contiguous {
            return Err(ENOTSUP);
        }
        let size = u64::from(self.cluster_size());
        let (offset, end_marker) = match directory.reserved {
            Some((offset, true)) => (offset, true),
            Some((offset, false)) => self.find_entry_space(directory.original.stream, bytes, offset)?,
            None => match self.find_entry_space(directory.original.stream, bytes, size) {
                Err(ENOTSUP) => {
                    self.prepare_legacy_texfat_directory(
                        directory.original,
                        directory.backing,
                        bytes,
                    )?;
                    self.find_entry_space(directory.original.stream, bytes, size)?
                }
                result => result?,
            },
        };
        let end = offset + bytes;
        let length = end
            .next_multiple_of(size)
            .max(directory.updated.stream.data_length);
        if length > MAX_DIRECTORY {
            return Err(ENOSPC);
        }
        if !allow_growth && length != directory.original.stream.data_length {
            return Err(ENOTSUP);
        }
        // The disk still contains the old marker until the whole transaction
        // is published. Once consumed, continue appending in reserved space.
        directory.reserved = Some((end, end_marker));
        directory.updated.stream.data_length = length;
        directory.updated.stream.valid_data_length = length;
        self.mark_modified(&mut directory.updated)?;
        Ok(Placement {
            offset,
            end,
            end_marker,
            length,
            growth: 0,
        })
    }
}

fn alias_bytes(name: &[u16]) -> u64 {
    (3 + name.len().div_ceil(15)) as u64 * ENTRY_SIZE as u64
}
