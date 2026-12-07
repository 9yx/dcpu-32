//! 9P export for the exFAT storage service.

mod links;
mod mapping;

use super::{wire::OPEN_LARGEFILE, Create, DirectoryEntry, Qid, SetAttributes, StatFs, Tree};
use crate::{
    block::BlockDevice,
    dirent::{DT_BLK, DT_CHR, DT_DIR, DT_FIFO, DT_LNK, DT_REG, DT_SOCK},
    exfat::{
        encode_name, stream_and_checksum_fit_sector, validate_symlink_target, validate_timestamp, Device, Entry, EntryParent,
        Filesystem, Links, Resize, UnixMetadata, WriteData,
    },
    stat::{Stat, TimeUpdate, S_IFBLK, S_IFCHR, S_IFDIR, S_IFIFO, S_IFLNK, S_IFMT, S_IFREG, S_IFSOCK},
    EACCES, EEXIST, EINVAL, EIO, EISDIR, ELOOP, ENFILE, ENOENT, ENOTDIR, ENOTSUP, EOVERFLOW, EROFS,
    O_APPEND, O_CREAT, O_DIRECTORY, O_EXCL, O_NOFOLLOW, O_NONBLOCK, O_RDWR, O_TRUNC, O_WRONLY,
};

// Hold the ancestry of a full-length path plus the maximum live fid table.
const NODES: usize = crate::PATH_MAX / 2 + 96;
const ROOT: ExfatNode = ExfatNode(0);
const OPEN_FLAGS: u32 =
    O_WRONLY | O_RDWR | O_APPEND | O_TRUNC | O_DIRECTORY | O_NOFOLLOW | O_NONBLOCK | OPEN_LARGEFILE;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ExfatNode(u16);

#[derive(Clone, Copy)]
struct Node {
    parent: ExfatNode,
    entry: Entry,
    qid: u64,
    pins: u8,
    linked: bool,
    orphan: bool,
}

pub struct ExfatExport<'a, D> {
    filesystem: Filesystem<'a, D>,
    nodes: &'a mut [Option<Node>; NODES],
    next_qid: u64,
    link_store: Option<ExfatNode>,
    checked_link_store: bool,
    windows: &'a mut [Option<mapping::Window>; super::server::MAX_FIDS],
    window_count: usize,
    allocate_window: fn(usize) -> Result<crate::SharedRam, u32>,
}

pub struct ExfatNodes {
    nodes: [Option<Node>; NODES],
    windows: [Option<mapping::Window>; super::server::MAX_FIDS],
}

impl ExfatNodes {
    pub const fn new() -> Self {
        Self { nodes: [None; NODES], windows: [const { None }; super::server::MAX_FIDS] }
    }
}

impl<'a, D: BlockDevice> ExfatExport<'a, D> {
    pub fn new(filesystem: Filesystem<'a, D>, storage: &'a mut ExfatNodes) -> Self {
        let nodes = &mut storage.nodes;
        nodes.fill(None);
        nodes[0] = Some(Node {
            parent: ROOT,
            entry: Entry {
                stream: filesystem.root(),
                attributes: 0x10,
                offset: 0,
                next_offset: 0,
                name_length: 0,
                timestamps: [0; 17],
                unix: None,
                ctime: None,
            },
            qid: 1,
            pins: 0,
            linked: true,
            orphan: false,
        });
        Self {
            filesystem,
            nodes,
            next_qid: 1 << 62,
            link_store: None,
            checked_link_store: false,
            windows: &mut storage.windows,
            window_count: 0,
            allocate_window: |_| Err(ENOTSUP),
        }
    }

    pub fn with_shared_mappings(mut self, allocate: fn(usize) -> Result<crate::SharedRam, u32>) -> Self {
        self.allocate_window = allocate;
        self
    }

    fn node(&self, node: ExfatNode) -> Node {
        self.nodes[node.0 as usize].unwrap()
    }

    fn intern(&mut self, parent: ExfatNode, entry: Entry) -> Result<ExfatNode, u32> {
        if let Some(index) = self.cached(parent, entry) {
            return Ok(ExfatNode(index as u16));
        }
        let slot = self.free_slot(parent)?;
        self.install(slot, parent, entry)?;
        Ok(ExfatNode(slot as u16))
    }

    fn cached(&self, parent: ExfatNode, entry: Entry) -> Option<usize> {
        self.nodes
            .iter()
            .enumerate()
            .skip(1)
            .find_map(|(index, node)| {
                node.filter(|node| {
                    node.linked && node.parent == parent && node.entry.offset == entry.offset
                })
                .map(|_| index)
            })
    }

    fn free_slot(&self, parent: ExfatNode) -> Result<usize, u32> {
        self.nodes
            .iter()
            .position(Option::is_none)
            .or_else(|| {
                self.nodes
                    .iter()
                    .enumerate()
                    .skip(1)
                    .position(|(index, node)| {
                        let id = ExfatNode(index as u16);
                        id != parent
                            && Some(id) != self.link_store
                            && node.unwrap().pins == 0
                            && !self.nodes.iter().flatten().any(|node| node.parent == id)
                    })
                    .map(|position| position + 1)
            })
            .ok_or(ENFILE)
    }

    fn install(&mut self, slot: usize, parent: ExfatNode, entry: Entry) -> Result<(), u32> {
        let location = location_qid(self.node(parent).entry, entry);
        let qid = if entry.links() == Links::Store {
            location
        } else {
            self.allocate_qid(location)?
        };
        self.install_with_qid(slot, parent, entry, qid);
        Ok(())
    }

    fn install_with_qid(&mut self, slot: usize, parent: ExfatNode, entry: Entry, qid: u64) {
        self.nodes[slot] = Some(Node {
            entry,
            parent,
            qid,
            pins: 0,
            linked: true,
            orphan: false,
        });
    }

    fn ensure_ctime(&mut self, node: ExfatNode) -> Result<(), u32> {
        if self.filesystem.geometry().fat_count == 2 {
            return Ok(());
        }
        let file = self.node(node);
        if file.linked && file.entry.ctime.is_none() && self.filesystem.has_clock() {
            // The extra record consumes directory space on a legacy volume.
            // An existing allocation remains writable if that space is unavailable.
            match self.update_unix(
                node,
                file.entry.unix.unwrap_or_default(),
                Some(file.entry.change_time()),
            ) {
                Err(crate::ENOSPC) if !self.filesystem.read_only() => (),
                result => result?,
            }
        }
        Ok(())
    }

    fn make_special(
        &mut self, parent: ExfatNode, name: &[u8], unix: UnixMetadata,
    ) -> Result<ExfatNode, u32> {
        let directory = self.node(parent);
        if !directory.entry.is_directory() {
            return Err(ENOTDIR);
        }
        if !directory.linked {
            return Err(ENOENT);
        }
        let name = core::str::from_utf8(name).map_err(|_| EINVAL)?;
        let slot = self.free_slot(parent)?;
        let read_only = unix.mode.is_some_and(|mode| mode & 0o222 == 0);
        let entry = self.create_child(parent, name, |fs, entry, backing| {
            fs.create_entry(entry, backing, name, false, read_only, unix, None)
        })?;
        self.install(slot, parent, entry)?;
        Ok(ExfatNode(slot as u16))
    }

    fn resize(&mut self, node: ExfatNode, resize: Resize) -> Result<(), u32> {
        let file = self.node(node);
        let changed = file.entry.stream.data_length != resize.length();
        let update = changed
            || (matches!(resize, Resize::TruncateOnOpen) && self.filesystem.has_clock());
        if update {
            self.ensure_ctime(node)?;
        }
        let prepare_parent = update && !self.texfat_update_can_skip_conversion(file, changed);
        self.update_entry(node, prepare_parent, |fs, parent, entry| {
            fs.resize_data(parent, entry, resize)
        })?;
        self.mirror_resize(node, file.entry.stream.data_length);
        Ok(())
    }

    fn write_disk(&mut self, node: ExfatNode, offset: u64, input: WriteData<'_>) -> Result<usize, u32> {
        let file = self.node(node);
        let changed = !input.is_empty();
        if !changed
            && file.linked
            && !file.entry.is_directory()
            && self.texfat_can_write_entry(file.parent, file.entry)
        {
            return Ok(0);
        }
        if changed && !file.entry.is_directory() {
            if self.filesystem.texfat_writable()
                && (file.orphan
                    || (file.linked && self.texfat_can_write_entry(file.parent, file.entry)))
            {
                let end = offset.checked_add(input.len() as u64).ok_or(crate::EFBIG)?;
                self.filesystem.validate_texfat_length(end)?;
            }
            self.ensure_ctime(node)?;
        }
        let prepare_parent = changed && !self.texfat_update_can_skip_conversion(file, true);
        self.update_entry(node, prepare_parent, |fs, parent, entry| {
            fs.write_data(parent, entry, offset, input)
        })
    }

    fn record_access(&mut self, node: ExfatNode) {
        // The volume root has no directory entry with timestamps.
        if node == ROOT {
            return;
        }
        let file = self.node(node);
        let parent = file.linked.then(|| self.node(file.parent).entry.stream);
        let entry = &mut self.nodes[node.0 as usize].as_mut().unwrap().entry;
        // A metadata update failure must preserve the result of a completed read.
        let _ = self.filesystem.touch_access(parent, entry);
    }

    fn update_entry<T>(
        &mut self,
        node: ExfatNode,
        prepare_parent: bool,
        operation: impl FnOnce(
            &mut Filesystem<'a, D>,
            Option<EntryParent<'_>>,
            &mut Entry,
        ) -> Result<T, u32>,
    ) -> Result<T, u32> {
        let file = self.node(node);
        if file.linked && prepare_parent {
            self.prepare_texfat_entry_parent(file.parent, file.entry)?;
        }
        let mut parent = file.linked.then(|| {
            let parent = self.node(file.parent);
            let grandparent = (file.parent != ROOT).then(|| self.node(parent.parent).entry.stream);
            (parent.entry, grandparent)
        });
        let entry = &mut self.nodes[node.0 as usize].as_mut().unwrap().entry;
        let result = operation(
            &mut self.filesystem,
            parent
                .as_mut()
                .map(|(entry, grandparent)| EntryParent::Directory(entry, *grandparent)),
            entry,
        );
        if let Some((parent, _)) = parent {
            self.nodes[file.parent.0 as usize].as_mut().unwrap().entry = parent;
        }
        result
    }

    fn prepare_texfat_directory(&mut self, node: ExfatNode) -> Result<(), u32> {
        if self.filesystem.geometry().fat_count != 2 || !self.node(node).entry.stream.contiguous {
            return Ok(());
        }
        if !self.filesystem.texfat_writable() {
            return Err(EROFS);
        }
        let mut pending = [ROOT; NODES];
        let mut count = 0;
        self.visit_contiguous_ancestors(node, |node| {
            pending[count] = node;
            count += 1;
        })?;
        for &node in pending[..count].iter().rev() {
            let parent = self.node(node).parent;
            let backing = self.node(parent).entry.stream;
            self.filesystem.prepare_texfat_directory_chain(
                &mut self.nodes[node.0 as usize].as_mut().unwrap().entry,
                Some(backing),
            )?;
        }
        Ok(())
    }

    fn visit_contiguous_ancestors(
        &self,
        mut node: ExfatNode,
        mut visit: impl FnMut(ExfatNode),
    ) -> Result<(), u32> {
        let size = u64::from(self.filesystem.cluster_size());
        for _ in 0..NODES {
            let directory = self.node(node);
            if !directory.entry.stream.contiguous {
                return Ok(());
            }
            if node == ROOT
                || (directory.entry.offset < size
                    && !stream_and_checksum_fit_sector(directory.entry))
            {
                return Err(ENOTSUP);
            }
            visit(node);
            node = directory.parent;
        }
        Err(EIO)
    }

    fn prepare_texfat_entry_parent(&mut self, parent: ExfatNode, entry: Entry) -> Result<(), u32> {
        if entry.offset >= u64::from(self.filesystem.cluster_size()) {
            self.prepare_texfat_directory(parent)?;
        }
        Ok(())
    }

    fn create_child(
        &mut self,
        directory: ExfatNode,
        name: &str,
        mut create: impl FnMut(&mut Filesystem<'a, D>, &mut Entry, Option<crate::exfat::Stream>)
            -> Result<Entry, u32>,
    ) -> Result<Entry, u32> {
        let node = self.node(directory);
        let parent = self.node(node.parent);
        if !self.texfat_conversion_blocked(node.parent) {
            self.prepare_texfat_entry_parent(node.parent, node.entry)?;
        }
        let backing = (directory != ROOT).then(|| self.node(node.parent).entry.stream);
        let result = create(
            &mut self.filesystem,
            &mut self.nodes[directory.0 as usize].as_mut().unwrap().entry,
            backing,
        );
        let (Err(ENOTSUP), Some(backing)) = (result, backing) else {
            return result;
        };
        let entry = self.node(directory).entry;
        if !self.filesystem.texfat_create_needs_directory_growth(entry, backing, name)? {
            return result;
        }
        let mut updated_parent = self.node(node.parent).entry;
        let grandparent = (node.parent != ROOT).then(|| self.node(parent.parent).entry.stream);
        let moved = self.filesystem.prepare_texfat_move_source(
            &mut updated_parent,
            grandparent,
            &mut self.nodes[directory.0 as usize].as_mut().unwrap().entry,
        );
        self.nodes[node.parent.0 as usize].as_mut().unwrap().entry = updated_parent;
        moved?;
        create(
            &mut self.filesystem,
            &mut self.nodes[directory.0 as usize].as_mut().unwrap().entry,
            Some(updated_parent.stream),
        )
    }

    fn texfat_can_write_entry(&self, parent: ExfatNode, entry: Entry) -> bool {
        let directory = self.node(parent);
        self.filesystem
            .texfat_data_entry_writable(directory.entry.stream, entry)
            || (directory.entry.stream.contiguous
                && entry.offset >= u64::from(self.filesystem.cluster_size())
                && self.filesystem.texfat_writable()
                && self.visit_contiguous_ancestors(parent, |_| {}).is_ok())
            || self.filesystem.texfat_may_move_data_entry(
                directory.entry,
                (parent != ROOT).then(|| self.node(directory.parent).entry.stream),
                entry,
            )
    }

    fn texfat_conversion_blocked(&self, directory: ExfatNode) -> bool {
        matches!(self.visit_contiguous_ancestors(directory, |_| {}), Err(ENOTSUP))
    }

    fn texfat_update_can_skip_conversion(&self, file: Node, changes_stream: bool) -> bool {
        // An update confined to one directory block can still run when the
        // parent's NoFatChain flag cannot be changed safely.
        file.linked
            && self.texfat_conversion_blocked(file.parent)
            && (!changes_stream
                || self.filesystem.texfat_data_entry_writable(
                    self.node(file.parent).entry.stream,
                    file.entry,
                ))
    }

    fn prepare_texfat_source(&mut self, parent: ExfatNode, source: &mut Entry) -> Result<(), u32> {
        self.prepare_texfat_sources(parent, source, None)
    }

    fn prepare_texfat_sources(
        &mut self,
        parent: ExfatNode,
        source: &mut Entry,
        mut target: Option<&mut Entry>,
    ) -> Result<(), u32> {
        let node = self.node(parent);
        let mut directory = node.entry;
        let backing = (parent != ROOT).then(|| self.node(node.parent).entry.stream);
        let cached = self.cached(parent, *source);
        let replaced = target.as_deref().and_then(|entry| self.cached(parent, *entry));
        let result = self.filesystem.prepare_texfat_move_entries(
            &mut directory, backing, source, target.as_deref_mut(),
        );
        self.nodes[parent.0 as usize].as_mut().unwrap().entry = directory;
        if let Some(index) = cached {
            self.nodes[index].as_mut().unwrap().entry = *source;
        }
        if let Some((index, entry)) = replaced.zip(target) {
            self.nodes[index].as_mut().unwrap().entry = *entry;
        }
        result
    }

    fn rename_raw(
        &mut self,
        from: ExfatNode,
        to: ExfatNode,
        mut source: Entry,
        mut target: Option<Entry>,
        to_name: &str,
        unix: Option<UnixMetadata>,
        alias_body: Option<ExfatNode>,
    ) -> Result<(), u32> {
        let mut units = [0; 255];
        let units = encode_name(to_name, &mut units)?;
        if let Some(entry) = target.filter(|entry| from != to || entry.offset != source.offset) {
            self.filesystem.validate_rename_replacement(source, entry)?;
        }
        if from != to || !self.texfat_conversion_blocked(from) {
            self.prepare_texfat_directory(from)?;
        }
        if from != to {
            self.prepare_texfat_directory(to)?;
            if self.filesystem.texfat_writable() {
                if let Some(entry) = &mut target {
                    self.prepare_texfat_source(to, entry)?;
                }
                self.prepare_texfat_source(from, &mut source)?;
            }
        }
        if let Some(body) = alias_body.filter(|_| self.filesystem.texfat_writable()) {
            self.prepare_texfat_backing(body)?;
        }
        let old_parent = self.node(from);
        let parent = self.node(to);
        let cached = self.cached(from, source);
        let replaced = target
            .filter(|entry| alias_body.is_none() && (from != to || entry.offset != source.offset))
            .and_then(|entry| self.cached(to, entry));
        let keep = replaced.is_some_and(|index| self.nodes[index].unwrap().pins != 0);
        let grandparent = (to != ROOT).then(|| self.node(parent.parent).entry.stream);
        let old_grandparent = (from != ROOT).then(|| self.node(old_parent.parent).entry.stream);
        let removed_alias = alias_body.map(|body| {
            let file = self.node(body);
            (
                self.node(file.parent).entry.stream,
                file.entry,
                file.pins != 0,
            )
        });
        let rename_entry = |export: &mut Self, entry, target: Option<Entry>| {
            let parent = export.node(from).entry;
            export.filesystem.rename(
                (parent, old_grandparent, entry),
                &mut export.nodes[to.0 as usize].as_mut().unwrap().entry,
                grandparent,
                target.map(|entry| (entry, keep)),
                units,
                unix,
                None,
                removed_alias,
            )
        };
        let renamed = match rename_entry(self, source, target) {
            Err(ENOTSUP)
                if from == to
                    && self.filesystem.texfat_writable()
                    && !old_parent.entry.stream.contiguous
                    && !self.filesystem.texfat_entry_writable(old_parent.entry.stream, source) =>
            {
                let same_entry = target.is_some_and(|entry| entry.offset == source.offset);
                let companion = target.as_mut().filter(|_| !same_entry);
                self.prepare_texfat_sources(from, &mut source, companion)?;
                if same_entry {
                    target = Some(source);
                }
                rename_entry(self, source, target)?
            }
            result => result?,
        };
        self.nodes[from.0 as usize].as_mut().unwrap().entry = renamed.old_parent;
        if let Some(index) = replaced {
            self.mark_unlinked(index, keep);
        }
        if let Some(index) = cached {
            let node = self.nodes[index].as_mut().unwrap();
            node.parent = to;
            node.entry = renamed.entry;
        }
        if let Some(body) = alias_body {
            self.apply_alias_removal(body, renamed.remaining_body);
        }
        renamed.publication
    }

    fn mark_unlinked(&mut self, slot: usize, keep: bool) {
        let removed = self.nodes[slot].as_mut().unwrap();
        removed.linked = false;
        removed.orphan = keep;
        if !keep {
            dispose(removed);
        }
    }
}

impl<D: BlockDevice> Tree for ExfatExport<'_, D> {
    type Node = ExfatNode;

    fn attach(&mut self, _user: &[u8], uid: u32, export: &[u8]) -> Result<ExfatNode, u32> {
        if uid != 0 {
            return Err(EACCES);
        }
        if !export.is_empty() {
            return Err(ENOENT);
        }
        self.find_store()?;
        Ok(ROOT)
    }

    fn walk(&mut self, parent: ExfatNode, name: &[u8]) -> Result<ExfatNode, u32> {
        let directory = self.node(parent);
        if !directory.entry.is_directory() {
            return Err(ENOTDIR);
        }
        if name == b".." {
            return Ok(directory.parent);
        }
        if !directory.linked {
            return Err(ENOENT);
        }
        let name = core::str::from_utf8(name).map_err(|_| EINVAL)?;
        let entry = self.visible_entry(parent, name)?;
        self.intern_visible(parent, entry)
    }

    fn qid(&self, node: ExfatNode) -> Qid {
        let node = self.node(node);
        Qid::from_dirent(kind(node.entry), node.qid)
    }

    fn stat(&self, node: ExfatNode) -> Stat {
        let root = node == ROOT;
        let node = self.node(node);
        // exFAT stores no Unix execute bit. The boot root permits execution
        // of binaries from the supplied volume, subject to the POSIX service.
        let unix = node.entry.unix.unwrap_or_default();
        let kind = if node.entry.is_directory() {
            S_IFDIR
        } else if node.entry.is_symlink() {
            S_IFLNK
        } else if let Some(device) = unix.device {
            if device.block { S_IFBLK } else { S_IFCHR }
        } else if node.entry.is_socket() {
            S_IFSOCK
        } else if node.entry.is_fifo() {
            S_IFIFO
        } else {
            S_IFREG
        };
        let fallback = if node.entry.is_symlink() {
            0o777
        } else {
            0o755
        };
        let mut mode = unix.mode.map_or(fallback, u32::from);
        let writable = !self.filesystem.read_only()
            || (root && self.filesystem.texfat_writable())
            || (node.linked && self.texfat_can_write_entry(node.parent, node.entry));
        if node.entry.attributes & 1 != 0 || (unix.mode.is_none() && !writable) {
            mode &= !0o222;
        }
        let mut stat = Stat::device(3, node.qid, kind | mode);
        stat.st_rdev = unix.device.map_or(0, |device| device.number);
        stat.st_uid = unix.uid;
        stat.st_gid = unix.gid;
        stat.st_nlink = match (node.linked, node.entry.links()) {
            (false, _) => 0,
            (true, Links::Backing(count)) => count,
            (true, _) => 1,
        };
        stat.st_size = node.entry.stream.data_length as i64;
        stat.st_blksize = self.filesystem.cluster_size() as i32;
        stat.st_blocks = node
            .entry
            .stream
            .data_length
            .div_ceil(stat.st_blksize as u64) as i64
            * i64::from(stat.st_blksize / 512);
        let [accessed, modified, _] = node.entry.times();
        stat.st_atim = accessed;
        stat.st_mtim = modified;
        stat.st_ctim = node.entry.change_time();
        stat
    }

    fn stat_fs(&mut self, _node: ExfatNode) -> Result<StatFs, u32> {
        let geometry = self.filesystem.geometry();
        let free = u64::from(self.filesystem.free_clusters()?);
        Ok(StatFs {
            kind: super::EXFAT_SUPER_MAGIC,
            block_size: geometry.cluster_size(),
            blocks: u64::from(geometry.cluster_count),
            blocks_free: free,
            blocks_available: free,
            files: 0,
            files_free: 0,
            id: u64::from(geometry.serial),
            name_max: crate::dirent::NAME_MAX as u32,
        })
    }

    fn read_link(&mut self, node: ExfatNode, output: &mut [u8]) -> Result<usize, u32> {
        let entry = self.node(node).entry;
        if !entry.is_symlink() {
            return Err(EINVAL);
        }
        if entry.stream.data_length > output.len() as u64 {
            return Err(EOVERFLOW);
        }
        let count = self.filesystem.read(entry, 0, output)?;
        if count as u64 != entry.stream.data_length || output[..count].contains(&0) {
            return Err(EIO);
        }
        self.record_access(node);
        Ok(count)
    }

    fn open(&mut self, node: ExfatNode, flags: u32) -> Result<(), u32> {
        if flags & !OPEN_FLAGS != 0 {
            return Err(EINVAL);
        }
        let file = self.node(node);
        let entry = file.entry;
        if entry.is_symlink() {
            return Err(ELOOP);
        }
        let writes = flags & (O_WRONLY | O_RDWR) != 0;
        if entry.is_directory() && (writes || flags & O_TRUNC != 0) {
            return Err(EISDIR);
        }
        if flags & O_DIRECTORY != 0 && !entry.is_directory() {
            return Err(ENOTDIR);
        }
        if entry.is_socket() {
            return Err(crate::ENXIO);
        }
        if entry.is_special() {
            // A read-only fid pins inode metadata. Data I/O takes a separate path.
            return if flags & (O_RDWR | O_WRONLY | O_TRUNC) == 0 { Ok(()) } else { Err(crate::ENXIO) };
        }
        let texfat_writable = file.linked && self.texfat_can_write_entry(file.parent, entry);
        if writes
            && ((self.filesystem.read_only() && !texfat_writable) || entry.attributes & 1 != 0)
        {
            return Err(EROFS);
        }
        if flags & O_TRUNC != 0 {
            if !writes {
                return Err(EINVAL);
            }
            self.resize(node, Resize::TruncateOnOpen)?;
        }
        Ok(())
    }

    fn read(&mut self, node: ExfatNode, offset: u64, output: &mut [u8]) -> Result<usize, u32> {
        let file = self.node(node);
        if file.entry.is_directory() {
            return Err(EISDIR);
        }
        if file.entry.is_special() {
            return Err(crate::ENXIO);
        }
        let prefix = self.read_mapping(node, offset, output);
        let count = if prefix == output.len() {
            prefix
        } else {
            match self.filesystem.read(file.entry, offset + prefix as u64, &mut output[prefix..]) {
                Ok(count) => prefix + count,
                Err(_) if prefix != 0 => prefix,
                Err(error) => return Err(error),
            }
        };
        if !output.is_empty() {
            self.record_access(node);
        }
        Ok(count)
    }

    fn seek_region(&self, node: ExfatNode, offset: u64, whence: u32) -> Result<u64, u32> {
        let entry = self.node(node).entry;
        if entry.is_directory() || entry.is_symlink() || entry.is_special() {
            return crate::filesystem::seek_dense(self.stat(node), offset, whence);
        }
        let size = entry.stream.data_length;
        // A writable shared window can contain updates beyond the on-disk prefix.
        let data_end = if self.has_writable_mapping(node) { size } else { entry.stream.valid_data_length };
        crate::filesystem::seek_prefix(size, data_end, offset, whence)
    }

    fn shared_extent(&mut self, node: ExfatNode, acquire: bool, writable: bool) -> Result<crate::SharedExtent, u32> {
        if self.node(node).entry.is_special() {
            return Err(ENOTSUP);
        }
        self.acquire_mapping(node, acquire, writable)
    }

    fn release_extent(&mut self, node: ExfatNode) -> Result<(), u32> {
        self.release_mapping(node)
    }

    fn write_extent(&mut self, node: ExfatNode, range: core::ops::Range<u32>) -> Result<(), u32> {
        self.write_mapping(node, range)
    }

    fn create(&mut self, parent: ExfatNode, request: Create<'_>) -> Result<ExfatNode, u32> {
        let directory = request.flags.is_none();
        let flags = request.flags.unwrap_or_default();
        if flags & !(OPEN_FLAGS | O_CREAT | O_EXCL) != 0
            || flags & O_DIRECTORY != 0
            || (flags & O_TRUNC != 0 && flags & (O_WRONLY | O_RDWR) == 0)
        {
            return Err(EINVAL);
        }
        let path = core::str::from_utf8(request.name).map_err(|_| EINVAL)?;
        let containing = self.node(parent);
        if !containing.entry.is_directory() {
            return Err(ENOTDIR);
        }
        if !containing.linked {
            return Err(ENOENT);
        }
        match self.filesystem.lookup(containing.entry.stream, path) {
            Ok(_) if directory || flags & O_EXCL != 0 => return Err(EEXIST),
            Ok(entry) => {
                let node = self.intern_visible(parent, entry)?;
                self.open(node, flags & !(O_CREAT | O_EXCL))?;
                return Ok(node);
            }
            Err(ENOENT) => (),
            Err(error) => return Err(error),
        }
        encode_name(path, &mut [0; 255])?;
        let slot = self.free_slot(parent)?;
        let entry = self.create_child(parent, path, |fs, entry, backing| fs.create_entry(
            entry,
            backing,
            path,
            directory,
            request.mode & 0o222 == 0,
            UnixMetadata {
                gid: request.gid,
                mode: Some((request.mode & 0o7777) as u16),
                ..Default::default()
            },
            None,
        ))?;
        self.install(slot, parent, entry)?;
        Ok(ExfatNode(slot as u16))
    }

    fn mknod_fifo(&mut self, parent: ExfatNode, name: &[u8], mode: u32, gid: u32) -> Result<ExfatNode, u32> {
        self.make_special(parent, name, UnixMetadata {
            gid, mode: Some((mode & 0o777) as u16), fifo: true, ..Default::default()
        })
    }

    fn mknod_socket(&mut self, parent: ExfatNode, name: &[u8], mode: u32, gid: u32) -> Result<ExfatNode, u32> {
        self.make_special(parent, name, UnixMetadata {
            gid, mode: Some((mode & 0o777) as u16), socket: true, ..Default::default()
        })
    }

    fn mknod_device(
        &mut self, parent: ExfatNode, name: &[u8], mode: u32, gid: u32, number: u32,
    ) -> Result<ExfatNode, u32> {
        let block = match mode & S_IFMT {
            S_IFBLK => true,
            S_IFCHR => false,
            _ => return Err(EINVAL),
        };
        self.make_special(parent, name, UnixMetadata {
            gid, mode: Some((mode & 0o777) as u16),
            device: Some(Device { block, number }), ..Default::default()
        })
    }

    fn write(&mut self, node: ExfatNode, offset: u64, input: &[u8]) -> Result<usize, u32> {
        if self.node(node).entry.is_special() {
            return Err(crate::ENXIO);
        }
        let old_size = self.node(node).entry.stream.data_length;
        let written = self.write_disk(node, offset, WriteData::Bytes(input))?;
        self.mirror_write(node, old_size, offset, &input[..written]);
        Ok(written)
    }

    fn append(&mut self, node: ExfatNode, input: &[u8]) -> Result<usize, u32> {
        self.write(node, self.node(node).entry.stream.data_length, input)
    }

    fn sync(&mut self, _node: ExfatNode, _data_only: bool) -> Result<(), u32> {
        self.filesystem.flush()
    }

    fn supports_allocation(&self, _: ExfatNode) -> bool {
        self.filesystem.geometry().fat_count == 1 && !self.filesystem.read_only()
    }

    fn allocate(&mut self, node: ExfatNode, range: core::ops::Range<u64>) -> Result<(), u32> {
        if self.node(node).entry.is_special() {
            return Err(crate::ENXIO);
        }
        // TexFAT may need fresh clusters to replace already allocated data.
        if self.filesystem.geometry().fat_count != 1 {
            return Err(crate::EOPNOTSUPP);
        }
        if self.filesystem.read_only() {
            return Err(EROFS);
        }
        if range.end > self.node(node).entry.stream.data_length {
            self.resize(node, Resize::Length(range.end))?;
        }
        Ok(())
    }

    fn unlink(&mut self, parent: ExfatNode, name: &[u8], directory: bool) -> Result<(), u32> {
        let path = core::str::from_utf8(name).map_err(|_| EINVAL)?;
        let containing = self.node(parent);
        if !containing.entry.is_directory() {
            return Err(ENOTDIR);
        }
        if !containing.linked {
            return Err(ENOENT);
        }
        let entry = self.visible_entry(parent, path)?;
        if entry.is_directory() != directory {
            return Err(if directory { ENOTDIR } else { EISDIR });
        }
        let texfat = self.filesystem.geometry().fat_count == 2;
        if texfat && !matches!(entry.links(), Links::Alias(_)) {
            self.filesystem.validate_texfat_removal(entry)?;
        }
        if !texfat || !self.texfat_conversion_blocked(parent) {
            self.prepare_texfat_entry_parent(parent, entry)?;
        }
        if let Links::Alias(inode) = entry.links() {
            let body = self.resolve_alias(inode)?;
            if texfat {
                return self.unlink_texfat_alias(parent, entry, body);
            }
            return self.link_update(
                |export| export.remove_raw(parent, entry, false, false),
                |export, ()| export.drop_alias(body),
            );
        }
        let cached = self.cached(parent, entry);
        let keep = cached.is_some_and(|index| self.nodes[index].unwrap().pins != 0);
        let publication = if texfat {
            let grandparent = (parent != ROOT).then(|| self.node(containing.parent).entry.stream);
            self.filesystem.remove_texfat(
                &mut self.nodes[parent.0 as usize].as_mut().unwrap().entry,
                grandparent,
                entry,
                keep,
            )?
        } else {
            self.remove_raw(parent, entry, directory, keep)?;
            Ok(())
        };
        if let Some(index) = cached {
            self.mark_unlinked(index, keep);
        }
        publication
    }

    fn rename(&mut self, old: (ExfatNode, &[u8]), new: (ExfatNode, &[u8])) -> Result<(), u32> {
        let (from, from_name) = old;
        let (to, to_name) = new;
        let from_name = core::str::from_utf8(from_name).map_err(|_| EINVAL)?;
        let to_name = core::str::from_utf8(to_name).map_err(|_| EINVAL)?;
        let old_parent = self.node(from);
        let parent = self.node(to);
        if !old_parent.entry.is_directory() || !parent.entry.is_directory() {
            return Err(ENOTDIR);
        }
        if !old_parent.linked || !parent.linked {
            return Err(ENOENT);
        }
        let source = self.visible_entry(from, from_name)?;
        if from == to && from_name == to_name {
            return Ok(());
        }
        let cached = self.cached(from, source);
        if source.is_directory() {
            let mut ancestor = to;
            while ancestor != ROOT {
                if cached == Some(usize::from(ancestor.0)) {
                    return Err(EINVAL);
                }
                ancestor = self.node(ancestor).parent;
            }
        }
        let target = match self.filesystem.lookup(parent.entry.stream, to_name) {
            Ok(entry) if entry.links() == Links::Store => return Err(EACCES),
            Ok(entry) => Some(entry),
            Err(ENOENT) => None,
            Err(error) => return Err(error),
        };
        if let Some(entry) = target.filter(|entry| from != to || entry.offset != source.offset) {
            if let Links::Alias(inode) = entry.links() {
                if source.links() == Links::Alias(inode) {
                    return Ok(());
                }
                let body = self.resolve_alias(inode)?;
                if self.filesystem.geometry().fat_count == 2 {
                    return self.rename_raw(
                        from,
                        to,
                        source,
                        Some(entry),
                        to_name,
                        None,
                        Some(body),
                    );
                }
                return self.link_update(
                    |export| export.rename_raw(from, to, source, Some(entry), to_name, None, None),
                    |export, ()| export.drop_alias(body),
                );
            }
        }
        self.rename_raw(from, to, source, target, to_name, None, None)
    }

    fn symlink(
        &mut self,
        directory: ExfatNode,
        name: &[u8],
        target: &[u8],
        gid: u32,
    ) -> Result<ExfatNode, u32> {
        let containing = self.node(directory);
        if !containing.entry.is_directory() {
            return Err(ENOTDIR);
        }
        if !containing.linked {
            return Err(ENOENT);
        }
        let name = core::str::from_utf8(name).map_err(|_| EINVAL)?;
        validate_symlink_target(target)?;
        encode_name(name, &mut [0; 255])?;
        match self.filesystem.lookup(containing.entry.stream, name) {
            Ok(_) => return Err(EEXIST),
            Err(ENOENT) => (),
            Err(error) => return Err(error),
        }
        let slot = self.free_slot(directory)?;
        let entry = self.create_child(directory, name, |fs, entry, backing| fs.create_entry(
            entry,
            backing,
            name,
            false,
            false,
            UnixMetadata {
                gid,
                ..Default::default()
            },
            Some(target),
        ))?;
        self.install(slot, directory, entry)?;
        Ok(ExfatNode(slot as u16))
    }

    fn link(&mut self, directory: ExfatNode, target: ExfatNode, name: &[u8]) -> Result<(), u32> {
        let name = core::str::from_utf8(name).map_err(|_| EINVAL)?;
        self.create_hard_link(directory, target, name)
    }

    fn setattr(
        &mut self,
        node: ExfatNode,
        request: SetAttributes,
        writable: Option<bool>,
    ) -> Result<(), u32> {
        let file = self.node(node);
        let previous = file.entry.unix.unwrap_or_default();
        let uid = request.uid.unwrap_or(previous.uid);
        let gid = request.gid.unwrap_or(previous.gid);
        let owner_requested = request.uid.is_some() || request.gid.is_some();
        let mode = request
            .mode
            .map(|mode| (mode & 0o7777) as u16)
            .or(previous.mode);
        let mode = if owner_requested && !file.entry.is_directory() {
            mode.map(|mode| mode & !(crate::stat::SET_ID as u16))
        } else {
            mode
        };
        let unix = UnixMetadata {
            uid,
            gid,
            mode,
            ..previous
        };
        let set_times = request.times != [TimeUpdate::Omit; 2];
        let access_only = file.entry.is_fifo() && request == SetAttributes::access_now();
        let status_changed = request.ctime || (set_times && !access_only);
        let other_changed = request.size.is_some() || set_times || status_changed;
        if unix == previous && !other_changed {
            return Ok(());
        }
        if node == ROOT {
            return Err(ENOTSUP);
        }
        if file.entry.is_directory() && request.size.is_some() {
            return Err(EISDIR);
        }
        if request.size.is_some() && (file.entry.is_symlink() || file.entry.is_special()) {
            return Err(EINVAL);
        }
        if request.size.is_some()
            && (writable == Some(false) || (writable.is_none() && file.entry.attributes & 1 != 0))
        {
            return Err(EACCES);
        }
        // Metadata preparation can publish records even before times are written.
        for update in request.times {
            if let TimeUpdate::Explicit(time) = update {
                validate_timestamp(time)?;
            }
        }
        if self.filesystem.geometry().fat_count == 2 {
            if !file.linked && !file.orphan {
                return Err(EROFS);
            }
            if let Some(size) = request.size.filter(|_| self.filesystem.texfat_writable()) {
                self.filesystem.validate_texfat_length(size)?;
            }
            let size_changed = request.size.is_some_and(|size| size != file.entry.stream.data_length);
            let changed = unix != previous || status_changed || set_times || size_changed;
            let prepare_parent = changed && !self.texfat_update_can_skip_conversion(file, size_changed);
            self.update_entry(node, prepare_parent, |fs, parent, entry| {
                fs.set_texfat_attributes(
                    parent,
                    entry,
                    (unix != previous).then_some(unix),
                    request.size.map(Resize::Length),
                    request.times,
                    status_changed,
                )
            })?;
            self.mirror_resize(node, file.entry.stream.data_length);
            return Ok(());
        }
        if unix != previous {
            let mut entry = file.entry;
            let parent = self.node(file.parent);
            let grandparent = (file.parent != ROOT).then(|| self.node(parent.parent).entry.stream);
            let backing = file.linked.then(|| {
                (
                    &mut self.nodes[file.parent.0 as usize].as_mut().unwrap().entry,
                    grandparent,
                )
            });
            self.filesystem.set_unix(backing, &mut entry, unix, None)?;
            self.nodes[node.0 as usize].as_mut().unwrap().entry = entry;
        }
        if other_changed {
            if status_changed || request.size.is_some_and(|size| size != file.entry.stream.data_length) {
                self.ensure_ctime(node)?;
            }
            let parent = file.linked.then(|| self.node(file.parent).entry.stream);
            let entry = &mut self.nodes[node.0 as usize].as_mut().unwrap().entry;
            self.filesystem.set_attributes(
                parent,
                entry,
                request.size.map(Resize::Length),
                request.times,
                status_changed,
            )?;
            self.mirror_resize(node, file.entry.stream.data_length);
        }
        Ok(())
    }

    fn retain(&mut self, node: ExfatNode) {
        self.nodes[node.0 as usize].as_mut().unwrap().pins += 1;
    }

    fn release(&mut self, node: ExfatNode) {
        let current = self.nodes[node.0 as usize].as_mut().unwrap();
        current.pins -= 1;
        if current.pins == 0 && current.orphan {
            let _ = self.filesystem.reclaim(current.entry);
            dispose(current);
        }
    }

    fn visit_directory(
        &mut self,
        node: ExfatNode,
        mut offset: u64,
        mut visit: impl FnMut(DirectoryEntry<'_>) -> bool,
    ) -> Result<(), u32> {
        let parent = self.node(node).entry;
        if !parent.is_directory() {
            return Err(ENOTDIR);
        }
        let accessed = offset < parent.stream.data_length;
        let mut utf16 = [0; 255];
        let mut utf8 = [0; 255 * 3];
        while let Some(entry) = self
            .filesystem
            .next_entry(parent.stream, offset, &mut utf16)?
        {
            let mut length = 0;
            for unit in char::decode_utf16(utf16[..entry.name_length as usize].iter().copied()) {
                let character = unit.map_err(|_| EINVAL)?;
                length += character.encode_utf8(&mut utf8[length..]).len();
            }
            offset = entry.next_offset;
            if entry.links() == Links::Store {
                continue;
            }
            let (qid, kind) = self.dirent_qid(node, entry)?;
            if !visit(DirectoryEntry {
                qid,
                next: offset,
                kind,
                name: &utf8[..length],
            }) {
                break;
            }
        }
        // A scan can read the end marker without returning any entries.
        if accessed {
            self.record_access(node);
        }
        Ok(())
    }
}

fn dispose(node: &mut Node) {
    node.orphan = false;
    node.entry.stream.first_cluster = 0;
    node.entry.stream.data_length = 0;
    node.entry.stream.valid_data_length = 0;
    node.entry.stream.contiguous = false;
}

fn location_qid(parent: Entry, entry: Entry) -> u64 {
    (u64::from(parent.stream.first_cluster) << 24) | (entry.offset / 32)
}

fn kind(entry: Entry) -> u8 {
    if entry.is_directory() {
        DT_DIR
    } else if entry.is_symlink() {
        DT_LNK
    } else if let Some(device) = entry.unix.and_then(|unix| unix.device) {
        if device.block { DT_BLK } else { DT_CHR }
    } else if entry.is_socket() {
        DT_SOCK
    } else if entry.is_fifo() {
        DT_FIFO
    } else {
        DT_REG
    }
}
