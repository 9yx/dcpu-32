use super::{kind, location_qid, ExfatExport, ExfatNode, Qid, ROOT};
use crate::{
    block::BlockDevice,
    exfat::{
        encode_name, link_backing_name as backing_name, next_link_count, Entry, Links, Stream, UnixMetadata,
        LINK_STORE_NAME,
    },
    stat::Timespec,
    EACCES, EEXIST, EIO, ENOENT, ENOSPC, ENOTDIR, EPERM, EROFS,
};

impl<D: BlockDevice> ExfatExport<'_, D> {
    pub(super) fn find_store(&mut self) -> Result<Option<ExfatNode>, u32> {
        if !self.checked_link_store {
            match self
                .filesystem
                .lookup(self.node(ROOT).entry.stream, LINK_STORE_NAME)
            {
                Ok(entry) if entry.links() == Links::Store => {
                    self.link_store = Some(self.intern(ROOT, entry)?);
                }
                Ok(_) | Err(ENOENT) => (),
                Err(error) => return Err(error),
            }
            self.checked_link_store = true;
        }
        Ok(self.link_store)
    }

    fn ensure_store(&mut self) -> Result<ExfatNode, u32> {
        if let Some(store) = self.find_store()? {
            return Ok(store);
        }
        let slot = self.free_slot(ROOT)?;
        let metadata = UnixMetadata {
            links: Links::Store,
            ..Default::default()
        };
        let entry = self.create_raw(ROOT, LINK_STORE_NAME, metadata, true)?;
        self.install(slot, ROOT, entry)?;
        let store = ExfatNode(slot as u16);
        self.link_store = Some(store);
        Ok(store)
    }

    fn backing(&mut self, store: ExfatNode, inode: u64) -> Result<Entry, u32> {
        let bytes = backing_name(inode);
        let name = core::str::from_utf8(&bytes).unwrap();
        let entry = self
            .filesystem
            .lookup(self.node(store).entry.stream, name)?;
        if matches!(entry.links(), Links::Backing(_)) {
            Ok(entry)
        } else {
            Err(EIO)
        }
    }

    pub(super) fn resolve_alias(&mut self, inode: u64) -> Result<ExfatNode, u32> {
        let store = self.find_store()?.ok_or(EIO)?;
        let entry =
            self.backing(store, inode)
                .map_err(|error| if error == ENOENT { EIO } else { error })?;
        if let Some(slot) = self.cached(store, entry) {
            return Ok(ExfatNode(slot as u16));
        }
        let slot = self.free_slot(store)?;
        self.install_with_qid(slot, store, entry, inode);
        Ok(ExfatNode(slot as u16))
    }

    pub(super) fn visible_entry(&mut self, directory: ExfatNode, name: &str) -> Result<Entry, u32> {
        let entry = self
            .filesystem
            .lookup(self.node(directory).entry.stream, name)?;
        match entry.links() {
            Links::Store => Err(ENOENT),
            Links::Backing(_) => Err(EIO),
            _ => Ok(entry),
        }
    }

    pub(super) fn intern_visible(
        &mut self,
        parent: ExfatNode,
        entry: Entry,
    ) -> Result<ExfatNode, u32> {
        match entry.links() {
            Links::Alias(inode) => self.resolve_alias(inode),
            Links::None => self.intern(parent, entry),
            _ => Err(EACCES),
        }
    }

    fn qid_available(&mut self, qid: u64) -> Result<bool, u32> {
        if self.nodes.iter().flatten().any(|node| node.qid == qid) {
            return Ok(false);
        }
        match self.find_store()? {
            Some(store) => match self.backing(store, qid) {
                Ok(_) => Ok(false),
                Err(ENOENT) => Ok(true),
                Err(error) => Err(error),
            },
            None => Ok(true),
        }
    }

    pub(super) fn allocate_qid(&mut self, preferred: u64) -> Result<u64, u32> {
        if self.qid_available(preferred)? {
            return Ok(preferred);
        }
        loop {
            let next = self.next_qid;
            self.next_qid += 1;
            if self.qid_available(next)? {
                return Ok(next);
            }
        }
    }

    pub(super) fn dirent_qid(&mut self, directory: ExfatNode, entry: Entry) -> Result<(Qid, u8), u32> {
        if let Links::Alias(inode) = entry.links() {
            let store = self.find_store()?.ok_or(EIO)?;
            let backing = self.backing(store, inode)?;
            let kind = kind(backing);
            return Ok((Qid::from_dirent(kind, inode), kind));
        }
        let kind = kind(entry);
        if let Some(slot) = self.cached(directory, entry) {
            return Ok((Qid::from_dirent(kind, self.nodes[slot].unwrap().qid), kind));
        }
        let location = location_qid(self.node(directory).entry, entry);
        if self.qid_available(location)? {
            return Ok((Qid::from_dirent(kind, location), kind));
        }
        let node = self.intern_visible(directory, entry)?;
        Ok((Qid::from_dirent(kind, self.node(node).qid), kind))
    }

    fn backing_parent(&self, parent: ExfatNode) -> Option<Stream> {
        (parent != ROOT).then(|| self.node(self.node(parent).parent).entry.stream)
    }

    fn create_raw(
        &mut self,
        parent: ExfatNode,
        name: &str,
        unix: UnixMetadata,
        directory: bool,
    ) -> Result<Entry, u32> {
        let grandparent = self.backing_parent(parent);
        self.filesystem.create_entry(
            &mut self.nodes[parent.0 as usize].as_mut().unwrap().entry,
            grandparent,
            name,
            directory,
            false,
            unix,
            None,
        )
    }

    pub(super) fn remove_raw(
        &mut self,
        parent: ExfatNode,
        entry: Entry,
        directory: bool,
        keep: bool,
    ) -> Result<(), u32> {
        let grandparent = self.backing_parent(parent);
        self.filesystem.remove(
            &mut self.nodes[parent.0 as usize].as_mut().unwrap().entry,
            grandparent,
            entry,
            directory,
            keep,
        )
    }

    pub(super) fn update_unix(
        &mut self,
        node: ExfatNode,
        unix: UnixMetadata,
        change_time: Option<Timespec>,
    ) -> Result<(), u32> {
        let file = self.node(node);
        let mut entry = file.entry;
        let grandparent = self.backing_parent(file.parent);
        let parent = &mut self.nodes[file.parent.0 as usize].as_mut().unwrap().entry;
        self.filesystem
            .set_unix(Some((parent, grandparent)), &mut entry, unix, change_time)?;
        self.nodes[node.0 as usize].as_mut().unwrap().entry = entry;
        Ok(())
    }

    pub(super) fn drop_alias(&mut self, body: ExfatNode) -> Result<(), u32> {
        let file = self.node(body);
        let unix = file.entry.unix.ok_or(EIO)?;
        let Links::Backing(count) = unix.links else {
            return Err(EIO);
        };
        if count > 1 {
            self.update_unix(
                body,
                UnixMetadata {
                    links: Links::Backing(count - 1),
                    ..unix
                },
                None,
            )
        } else {
            let keep = file.pins != 0;
            self.remove_raw(file.parent, file.entry, false, keep)?;
            self.mark_unlinked(usize::from(body.0), keep);
            Ok(())
        }
    }

    pub(super) fn prepare_texfat_backing(&mut self, body: ExfatNode) -> Result<(), u32> {
        if !self.filesystem.texfat_writable() {
            return Err(EROFS);
        }
        let file = self.node(body);
        self.prepare_texfat_directory(file.parent)?;
        let mut entry = file.entry;
        self.prepare_texfat_source(file.parent, &mut entry)
    }

    pub(super) fn unlink_texfat_alias(
        &mut self,
        directory: ExfatNode,
        alias: Entry,
        body: ExfatNode,
    ) -> Result<(), u32> {
        self.prepare_texfat_backing(body)?;
        let file = self.node(body);
        let keep = file.pins != 0;
        let store = self.node(file.parent).entry.stream;
        let backing = self.backing_parent(directory);
        let (updated, publication) = self.filesystem.unlink_texfat_alias(
            &mut self.nodes[directory.0 as usize].as_mut().unwrap().entry,
            backing,
            alias,
            store,
            file.entry,
            keep,
        )?;
        self.apply_alias_removal(body, updated);
        publication
    }

    pub(super) fn apply_alias_removal(&mut self, body: ExfatNode, remaining: Option<Entry>) {
        if let Some(entry) = remaining {
            self.nodes[body.0 as usize].as_mut().unwrap().entry = entry;
        } else {
            let keep = self.node(body).pins != 0;
            self.mark_unlinked(usize::from(body.0), keep);
        }
    }

    pub(super) fn link_update<T, U>(
        &mut self,
        first: impl FnOnce(&mut Self) -> Result<T, u32>,
        rest: impl FnOnce(&mut Self, T) -> Result<U, u32>,
    ) -> Result<U, u32> {
        self.filesystem.begin_group()?;
        let value = match first(self) {
            Ok(value) => value,
            Err(error) => {
                if self.filesystem.read_only() {
                    self.filesystem.abandon_group();
                } else {
                    self.filesystem.finish_group()?;
                }
                return Err(error);
            }
        };
        match rest(self, value) {
            Ok(result) => {
                self.filesystem.finish_group()?;
                Ok(result)
            }
            Err(error) => {
                self.filesystem.abandon_group();
                Err(error)
            }
        }
    }

    pub(super) fn create_hard_link(
        &mut self,
        directory: ExfatNode,
        target: ExfatNode,
        name: &str,
    ) -> Result<(), u32> {
        let texfat = self.filesystem.geometry().fat_count == 2;
        if self.filesystem.read_only() && !self.filesystem.texfat_writable() {
            return Err(EROFS);
        }
        let containing = self.node(directory);
        let file = self.node(target);
        if !containing.entry.is_directory() {
            return Err(ENOTDIR);
        }
        if !containing.linked || !file.linked {
            return Err(ENOENT);
        }
        if file.entry.is_directory() {
            return Err(EPERM);
        }
        match self.filesystem.lookup(containing.entry.stream, name) {
            Ok(_) => return Err(EEXIST),
            Err(ENOENT) => (),
            Err(error) => return Err(error),
        }
        let owner = file.entry.unix.unwrap_or_default();
        let count = next_link_count(owner.links)?;
        if texfat {
            let mut units = [0; 255];
            let units = encode_name(name, &mut units)?;
            if directory != file.parent {
                if self.texfat_conversion_blocked(directory) {
                    self.filesystem.validate_texfat_link_space(containing.entry.stream, units)?;
                } else {
                    self.prepare_texfat_directory(directory)?;
                }
            }
            self.prepare_texfat_directory(file.parent)?;
            let mut source = file.entry;
            self.prepare_texfat_source(file.parent, &mut source)?;
            let store = self.ensure_store()?;
            let roles = [file.parent, directory, store];
            let parents = roles.map(|node| (self.node(node).entry, self.backing_parent(node)));
            let object_name = backing_name(file.qid);
            let object_name = core::str::from_utf8(&object_name).unwrap();
            let (updated, body, publication) =
                self.filesystem
                    .link_texfat(parents, source, file.qid, count, object_name, (name, units))?;
            for (node, entry) in roles.into_iter().zip(updated) {
                self.nodes[node.0 as usize].as_mut().unwrap().entry = entry;
            }
            let cached = self.nodes[target.0 as usize].as_mut().unwrap();
            cached.parent = store;
            cached.entry = body;
            return publication;
        }

        let alias = UnixMetadata {
            links: Links::Alias(file.qid),
            ..Default::default()
        };
        if matches!(owner.links, Links::Backing(_)) {
            let links = Links::Backing(count);
            return self.link_update(
                |export| export.create_raw(directory, name, alias, false),
                |export, _| export.update_unix(target, UnixMetadata { links, ..owner }, None),
            );
        }

        // Reserve the extension slot in a legacy source before transferring its stream.
        if file.entry.unix.is_none() {
            self.update_unix(target, owner, None)?;
        }
        let store = self.ensure_store()?;
        let file = self.node(target);
        let mut name_buffer = [0; 255 * 3];
        let old_name = self.filesystem.entry_name(
            self.node(file.parent).entry.stream,
            file.entry,
            &mut name_buffer,
        )?;
        let object_name = backing_name(file.qid);
        let object_name = core::str::from_utf8(&object_name).unwrap();
        self.link_update(
            |export| export.create_raw(directory, name, alias, false),
            |export, added| {
                let owner = UnixMetadata {
                    links: Links::Backing(count),
                    ..owner
                };
                if let Err(error) = export.rename_raw(
                    file.parent,
                    store,
                    file.entry,
                    None,
                    object_name,
                    Some(owner),
                    None,
                ) {
                    if error == ENOSPC && !export.filesystem.read_only() {
                        export.remove_raw(directory, added, false, false)?;
                        return Ok(Err(error));
                    }
                    return Err(error);
                }
                export.create_raw(file.parent, old_name, alias, false)?;
                Ok(Ok(()))
            },
        )?
    }
}
