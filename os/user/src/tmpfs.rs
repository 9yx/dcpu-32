//! Volatile files and directories mounted under /tmp. The service owns the metadata,
//! and its entry point supplies the bounded RAM backing.
use crate::{
    config::{signed_file_size_bits, VolumeLimit},
    credentials::FileAccess,
    dirent::{DirEntry, DIRENT_BYTES, DT_BLK, DT_CHR, DT_DIR, DT_FIFO, DT_LNK, DT_REG, DT_SOCK},
    stat::{Stat, TimeUpdate, Timespec, SET_ID, S_IFBLK, S_IFCHR, S_IFDIR, S_IFIFO, S_IFLNK, S_IFMT, S_IFREG, S_IFSOCK},
    EEXIST, EFBIG, EINVAL, EISDIR, EMLINK, ENAMETOOLONG, ENOENT, ENOSPC, ENOTDIR, ENOTEMPTY, EPERM,
};
mod memfd;
mod ram;
use ram::Ram;
pub use ram::{SharedExtent, SharedTmpRam};

pub(crate) const FILES: usize = 16;
pub(crate) const DIRECTORY_END: usize = FILES + 16;
pub(crate) const SEMAPHORES: usize = dcpu32_os_abi::vm::VOLATILE_MAPPING_SLOTS;
const MQUEUE_START: usize = DIRECTORY_END + SEMAPHORES;
const MQUEUES: usize = crate::named_message_queue::QUEUES_MAX;
pub(crate) const NODES: usize = MQUEUE_START + MQUEUES;
pub(crate) const FILE_BYTES: usize = 64 * 1024;
const SEMAPHORE_PAGE: usize = dcpu32_os_abi::vm::PAGE_SIZE as usize;
const FILE_RAM_BYTES: usize = FILES * FILE_BYTES;
const MQUEUE_RAM_START: usize = FILE_RAM_BYTES + SEMAPHORES * SEMAPHORE_PAGE;
pub const TMPFS_BYTES: usize = MQUEUE_RAM_START + MQUEUES * FILE_BYTES;
const ENTRIES: usize = 64;
const LINK_MAX: u32 = 32;
pub(crate) const NAME_BYTES: usize = 255;
pub(crate) const ROOTS: usize = 4;
const EXPORTS: [&[u8]; ROOTS] = [b"tmp", b"shm", b"sem", b"mqueue"];
const DEVICE: u32 = 4;

/// Temporary inodes with a live name-independent reference.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TmpPins([u64; NODES.div_ceil(64)]);

impl TmpPins {
    pub(crate) const EMPTY: Self = Self([0; NODES.div_ceil(64)]);

    pub(crate) fn insert(&mut self, node: TmpNode) {
        if !node.is_root() {
            self.0[node.0 / 64] |= 1 << (node.0 % 64);
        }
    }

    pub(crate) fn contains(&self, node: TmpNode) -> bool {
        !node.is_root() && self.0[node.0 / 64] & (1 << (node.0 % 64)) != 0
    }

    pub(crate) fn ordinary_files(self) -> u64 {
        self.0[0] & ((1 << FILES) - 1)
    }
}

impl core::ops::BitOr for TmpPins {
    type Output = Self;

    fn bitor(mut self, other: Self) -> Self {
        self |= other;
        self
    }
}

impl core::ops::BitOrAssign for TmpPins {
    fn bitor_assign(&mut self, other: Self) {
        for (word, other) in self.0.iter_mut().zip(other.0) {
            *word |= other;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TmpNode(pub(crate) usize);

impl TmpNode {
    pub(crate) const ROOT: Self = Self(NODES);
    pub(crate) const SHM_ROOT: Self = Self(NODES + 1);
    pub(crate) const SEM_ROOT: Self = Self(NODES + 2);
    pub(crate) const MQUEUE_ROOT: Self = Self(NODES + 3);

    pub(crate) fn for_export(export: &[u8]) -> Option<Self> {
        EXPORTS.iter().position(|&name| name == export).map(|index| Self(NODES + index))
    }

    pub(crate) fn export(self) -> Option<&'static [u8]> {
        EXPORTS.get(self.0.checked_sub(NODES)?).copied()
    }

    pub(crate) fn is_root(self) -> bool {
        self.0 >= NODES
    }

    pub(crate) fn path_limit(self, limit: VolumeLimit) -> u32 {
        match limit {
            VolumeLimit::NameBytes => NAME_BYTES as u32,
            VolumeLimit::CreateSymlinks => 1,
            VolumeLimit::Links if self == Self::ROOT => (2 + DIRECTORY_END - FILES) as u32,
            VolumeLimit::Links if self.is_directory() => (1 + DIRECTORY_END - FILES) as u32,
            VolumeLimit::Links => LINK_MAX,
            VolumeLimit::SymlinkBytes => FILE_BYTES.min(crate::PATH_MAX - 1) as u32,
            VolumeLimit::FileSizeBits => signed_file_size_bits(self.capacity() as u64),
            VolumeLimit::TimestampResolution => 1,
            VolumeLimit::AllocationBytes => self.capacity() as u32,
        }
    }

    pub(crate) fn is_directory(self) -> bool {
        self.is_root() || (FILES..DIRECTORY_END).contains(&self.0)
    }

    pub(crate) fn pin(self) -> TmpPins {
        let mut pins = TmpPins::EMPTY;
        pins.insert(self);
        pins
    }

    pub(crate) fn is_semaphore(self) -> bool {
        (DIRECTORY_END..MQUEUE_START).contains(&self.0)
    }

    pub(crate) fn mqueue_slot(self) -> Option<usize> {
        self.0.checked_sub(MQUEUE_START).filter(|&slot| slot < MQUEUES)
    }

    fn storage_offset(self) -> usize {
        if self.is_semaphore() {
            FILE_RAM_BYTES + (self.0 - DIRECTORY_END) * SEMAPHORE_PAGE
        } else if let Some(slot) = self.mqueue_slot() {
            MQUEUE_RAM_START + slot * FILE_BYTES
        } else {
            self.0 * FILE_BYTES
        }
    }

    fn capacity(self) -> usize {
        if self.is_semaphore() { SEMAPHORE_PAGE } else { FILE_BYTES }
    }

    pub(crate) fn child_slots(self, directory: bool) -> core::ops::Range<usize> {
        if directory {
            FILES..DIRECTORY_END
        } else if self == Self::SEM_ROOT {
            DIRECTORY_END..MQUEUE_START
        } else if self == Self::MQUEUE_ROOT {
            MQUEUE_START..NODES
        } else {
            0..FILES
        }
    }
}

#[derive(Clone, Copy)]
struct Inode {
    seals: Option<u32>,
    allocated: bool,
    links: u32,
    number: u64,
    access: FileAccess,
    device: u32,
    size: usize,
    birth: Timespec,
    times: [Timespec; 3], // atime, mtime, ctime
}

impl Inode {
    const EMPTY: Self = Self {
        seals: None, allocated: false, links: 0, number: 0, access: FileAccess::root(0), device: 0, size: 0,
        birth: Timespec::new(0, 0), times: [Timespec::new(0, 0); 3],
    };
    const ROOT: Self = Self { number: 1, access: FileAccess::root(S_IFDIR | 0o777), ..Self::EMPTY };
    const SHM_ROOT: Self = Self { number: 2, access: FileAccess::root(S_IFDIR | 0o1777), ..Self::EMPTY };
    const SEM_ROOT: Self = Self { number: 3, ..Self::SHM_ROOT };
    const MQUEUE_ROOT: Self = Self { number: 4, ..Self::SHM_ROOT };

    fn set_modified(&mut self, now: Timespec) {
        self.times[1] = now;
        self.times[2] = now;
    }
}

#[derive(Clone, Copy)]
struct Entry {
    name: [u8; NAME_BYTES],
    len: usize,
    parent: TmpNode,
    node: TmpNode,
}

impl Entry {
    const EMPTY: Self = Self {
        name: [0; NAME_BYTES], len: 0, parent: TmpNode::ROOT, node: TmpNode::ROOT,
    };

    fn set_name(&mut self, name: &[u8]) {
        self.name[..name.len()].copy_from_slice(name);
        self.len = name.len();
    }
}

pub(crate) struct TmpFs<'a> {
    nodes: [Inode; NODES],
    roots: [Inode; ROOTS],
    entries: [Entry; ENTRIES + SEMAPHORES + MQUEUES],
    next_inode: u64,
    ram: Ram<'a>,
    memfds: [memfd::MemfdBytes; FILES],
    clock: fn() -> Result<Timespec, u32>,
}

impl<'a> TmpFs<'a> {
    pub(crate) const fn new(ram: &'a mut [u8]) -> Self {
        Self {
            nodes: [Inode::EMPTY; NODES], roots: [Inode::ROOT, Inode::SHM_ROOT, Inode::SEM_ROOT, Inode::MQUEUE_ROOT],
            entries: [Entry::EMPTY; ENTRIES + SEMAPHORES + MQUEUES], next_inode: ROOTS as u64 + 1, ram: Ram::Private(ram),
            memfds: [const { memfd::MemfdBytes::new() }; FILES],
            clock: || Ok(Timespec::new(0, 0)),
        }
    }

    pub(crate) fn install_shared_ram(&mut self, ram: SharedTmpRam) -> Result<(), u32> {
        if self.ram.len() != 0 {
            return Err(crate::EBUSY);
        }
        self.ram = Ram::Shared(ram);
        Ok(())
    }

    fn file_slots(&self) -> usize {
        FILES.min(self.ram.len() / FILE_BYTES)
    }

    pub(crate) fn statvfs(&self, live: TmpPins) -> crate::statvfs::StatVfs {
        let free = |range: core::ops::Range<usize>| {
            range.filter(|&index| {
                self.nodes[index].links == 0 && !live.contains(TmpNode(index))
            }).count() as u64
        };
        let blocks = self.file_slots();
        let blocks_free = free(0..blocks);
        let files_free = blocks_free + free(FILES..DIRECTORY_END);
        crate::statvfs::StatVfs {
            f_bsize: FILE_BYTES as u32,
            f_frsize: FILE_BYTES as u32,
            f_blocks: blocks as u64,
            f_bfree: blocks_free,
            f_bavail: blocks_free,
            f_files: (blocks + DIRECTORY_END - FILES) as u64,
            f_ffree: files_free,
            f_favail: files_free,
            f_fsid: DEVICE,
            f_namemax: NAME_BYTES as u32,
            ..Default::default()
        }
    }

    pub(crate) fn shared_extent(&mut self, node: TmpNode) -> Result<SharedExtent, u32> {
        if node.is_directory() || self.inode(node).access.mode & S_IFMT != S_IFREG {
            return Err(crate::ENODEV);
        }
        let file = self.inode(node);
        let extent = if file.seals.is_some() {
            self.memfds[node.0].extent(file.size)?
        } else {
            self.ram.extent(node.storage_offset(), file.size)?
        };
        self.mark_accessed(node)?;
        Ok(extent)
    }

    pub(crate) fn find(&self, path: &[u8]) -> Result<TmpNode, u32> {
        let (parent, name) = self.parent_name(path)?;
        self.find_entry(parent, name).map(|index| self.entries[index].node).ok_or(ENOENT)
    }

    pub(crate) fn walk(&self, parent: TmpNode, name: &[u8]) -> Result<TmpNode, u32> {
        if !parent.is_directory() {
            return Err(ENOTDIR);
        }
        Self::check_name(name)?;
        if name == b".." {
            return if parent.is_root() {
                Ok(parent)
            } else {
                self.directory_entry(parent).map(|entry| entry.parent)
            };
        }
        self.find_entry(parent, name).map(|index| self.entries[index].node).ok_or(ENOENT)
    }

    fn parent_name<'b>(&self, path: &'b [u8]) -> Result<(TmpNode, &'b [u8]), u32> {
        let mut components = path.split(|&byte| byte == b'/').peekable();
        let mut parent = TmpNode::ROOT;
        while let Some(part) = components.next() {
            if components.peek().is_none() {
                return Ok((parent, part));
            }
            let index = self.find_entry(parent, part).ok_or(ENOENT)?;
            parent = self.entries[index].node;
            if !parent.is_directory() {
                return Err(ENOTDIR);
            }
        }
        Err(ENOENT)
    }

    fn find_entry(&self, parent: TmpNode, name: &[u8]) -> Option<usize> {
        self.entries.iter().position(|entry| {
            entry.len != 0 && entry.parent == parent && entry.name[..entry.len] == *name
        })
    }

    fn children(&self, parent: TmpNode) -> impl Iterator<Item = &Entry> {
        self.entries.iter().filter(move |entry| entry.len != 0 && entry.parent == parent)
    }

    fn directory_entry(&self, directory: TmpNode) -> Result<&Entry, u32> {
        self.entries.iter().find(|entry| entry.len != 0 && entry.node == directory).ok_or(ENOENT)
    }

    pub(crate) fn check_name(name: &[u8]) -> Result<(), u32> {
        if name.is_empty() || name.len() > NAME_BYTES {
            Err(crate::ENAMETOOLONG)
        } else {
            Ok(())
        }
    }

    fn name_slots(&self, parent: TmpNode) -> core::ops::Range<usize> {
        match parent {
            TmpNode::SEM_ROOT => ENTRIES..ENTRIES + SEMAPHORES,
            TmpNode::MQUEUE_ROOT => ENTRIES + SEMAPHORES..self.entries.len(),
            _ => 0..ENTRIES,
        }
    }

    fn vacant_entry(&self, parent: TmpNode, name: &[u8]) -> Result<usize, u32> {
        Self::check_name(name)?;
        self.name_slots(parent).find(|&index| self.entries[index].len == 0).ok_or(ENOSPC)
    }

    fn insert_entry(&mut self, index: usize, parent: TmpNode, name: &[u8], node: TmpNode, now: Timespec) {
        let entry = &mut self.entries[index];
        entry.parent = parent;
        entry.node = node;
        entry.set_name(name);
        let file = &mut self.nodes[node.0];
        file.links += 1;
        file.times[2] = now;
        self.inode_mut(parent).set_modified(now);
    }

    fn remove_entry(&mut self, index: usize, now: Timespec) {
        let entry = &mut self.entries[index];
        let file = &mut self.nodes[entry.node.0];
        file.links -= 1;
        file.times[2] = now;
        let parent = entry.parent;
        entry.len = 0;
        self.inode_mut(parent).set_modified(now);
    }

    pub(crate) fn create_at(
        &mut self, parent: TmpNode, name: &[u8], access: FileAccess,
        directory: bool, live: impl FnOnce() -> TmpPins,
    ) -> Result<TmpNode, u32> {
        if !parent.is_directory() {
            return Err(ENOTDIR);
        }
        if !self.attached(parent) {
            return Err(ENOENT);
        }
        if self.find_entry(parent, name).is_some() {
            return Err(EEXIST);
        }
        let entry = self.vacant_entry(parent, name)?;
        let (node, now) = self.allocate_inode(parent, access, directory, live)?;
        self.insert_entry(entry, parent, name, node, now);
        Ok(node)
    }

    pub(crate) fn create_unnamed(&mut self, access: FileAccess, live: impl FnOnce() -> TmpPins) -> Result<TmpNode, u32> {
        self.allocate_inode(TmpNode::ROOT, access, false, live).map(|(node, _)| node)
    }

    fn allocate_inode(
        &mut self, parent: TmpNode, mut access: FileAccess, directory: bool, live: impl FnOnce() -> TmpPins,
    ) -> Result<(TmpNode, Timespec), u32> {
        let mut range = parent.child_slots(directory);
        if !directory {
            let first = TmpNode(range.start);
            let backed = self.ram.len().saturating_sub(first.storage_offset()) / first.capacity();
            range.end = range.start + range.len().min(backed);
        }
        let slots = &self.nodes[range.clone()];
        let index = slots.iter().position(|entry| !entry.allocated).or_else(|| {
            if !slots.iter().any(|file| file.links == 0) {
                return None;
            }
            let pinned = live();
            slots.iter().enumerate()
                .position(|(index, file)| file.links == 0 && !pinned.contains(TmpNode(range.start + index)))
        }).ok_or(ENOSPC)? + range.start;
        let node = TmpNode(index);
        access.mode |= if directory { S_IFDIR } else { S_IFREG };
        let number = self.next_inode;
        let next = number.checked_add(1).ok_or(crate::EOVERFLOW)?;
        let now = self.now()?;
        self.next_inode = next;
        if index < FILES && self.nodes[index].seals.is_some() {
            self.memfds[index] = memfd::MemfdBytes::new();
        }
        if node.is_semaphore() {
            let start = node.storage_offset();
            self.ram.zero(start, start + node.capacity());
        }
        self.nodes[index] = Inode { allocated: true, access, number, birth: now, times: [now; 3], ..Inode::EMPTY };
        Ok((node, now))
    }

    pub(crate) fn create_special_at(
        &mut self, parent: TmpNode, name: &[u8], access: FileAccess, kind: u32, device: u32, live: impl FnOnce() -> TmpPins,
    ) -> Result<TmpNode, u32> {
        let node = self.create_at(parent, name, access, false, live)?;
        let inode = self.inode_mut(node);
        inode.access.mode = (access.mode & !S_IFMT) | kind;
        inode.device = device;
        Ok(node)
    }

    pub(crate) fn symlink_at(
        &mut self, parent: TmpNode, name: &[u8], target: &[u8],
        access: FileAccess, live: impl FnOnce() -> TmpPins,
    ) -> Result<TmpNode, u32> {
        if target.len() > if parent == TmpNode::SEM_ROOT { SEMAPHORE_PAGE } else { FILE_BYTES } {
            return Err(ENAMETOOLONG);
        }
        let node = self.create_at(parent, name, access, false, live)?;
        let start = node.storage_offset();
        self.ram.write(start, target);
        let inode = &mut self.nodes[node.0];
        inode.size = target.len();
        inode.access.mode = S_IFLNK | 0o777;
        Ok(node)
    }

    pub(crate) fn is_symlink(&self, node: TmpNode) -> bool {
        self.access(node).mode & S_IFMT == S_IFLNK
    }

    pub(crate) fn link_at(&mut self, node: TmpNode, parent: TmpNode, name: &[u8]) -> Result<(), u32> {
        if node.is_directory() {
            return Err(EPERM);
        }
        if !parent.child_slots(false).contains(&node.0) {
            return Err(crate::EXDEV);
        }
        if !parent.is_directory() {
            return Err(ENOTDIR);
        }
        if !self.attached(parent) || !self.attached(node) {
            return Err(ENOENT);
        }
        if self.find_entry(parent, name).is_some() {
            return Err(EEXIST);
        }
        if self.inode(node).links >= LINK_MAX {
            Self::check_name(name)?;
            return Err(EMLINK);
        }
        let entry = self.vacant_entry(parent, name)?;
        let now = self.now()?;
        self.insert_entry(entry, parent, name, node, now);
        Ok(())
    }

    pub(crate) fn rename_at(
        &mut self, (old_parent, old_name): (TmpNode, &[u8]), (new_parent, new_name): (TmpNode, &[u8]),
    ) -> Result<(), u32> {
        if !old_parent.is_directory() {
            return Err(ENOTDIR);
        }
        if old_parent.child_slots(false) != new_parent.child_slots(false) {
            return Err(crate::EXDEV);
        }
        let source = self.find_entry(old_parent, old_name).ok_or(ENOENT)?;
        if !new_parent.is_directory() {
            return Err(ENOTDIR);
        }
        Self::check_name(new_name)?;
        if !self.attached(new_parent) {
            return Err(ENOENT);
        }
        let node = self.entries[source].node;
        if node.is_directory() {
            self.check_move(node, new_parent)?;
        }
        let target = self.find_entry(new_parent, new_name);
        if let Some(target) = target {
            let replaced = self.entries[target].node;
            if node == replaced {
                return Ok(());
            }
            match (node.is_directory(), replaced.is_directory()) {
                (true, false) => return Err(ENOTDIR),
                (false, true) => return Err(EISDIR),
                _ => (),
            }
            if replaced.is_directory() && self.children(replaced).next().is_some() {
                return Err(ENOTEMPTY);
            }
        }
        let now = self.now()?;
        if let Some(target) = target {
            self.remove_entry(target, now);
        }
        self.entries[source].parent = new_parent;
        self.entries[source].set_name(new_name);
        self.inode_mut(node).times[2] = now;
        self.inode_mut(old_parent).set_modified(now);
        self.inode_mut(new_parent).set_modified(now);
        Ok(())
    }

    fn check_move(&self, node: TmpNode, mut parent: TmpNode) -> Result<(), u32> {
        while !parent.is_root() {
            if parent == node {
                return Err(EINVAL);
            }
            parent = self.directory_entry(parent)?.parent;
        }
        Ok(())
    }

    fn attached(&self, node: TmpNode) -> bool {
        node.is_root() || self.nodes[node.0].links != 0
    }

    fn inode(&self, node: TmpNode) -> &Inode {
        if node.is_root() { &self.roots[node.0 - NODES] } else { &self.nodes[node.0] }
    }

    pub(crate) fn access(&self, node: TmpNode) -> FileAccess {
        self.inode(node).access
    }

    fn inode_mut(&mut self, node: TmpNode) -> &mut Inode {
        if node.is_root() { &mut self.roots[node.0 - NODES] } else { &mut self.nodes[node.0] }
    }

    pub(crate) fn chmod(&mut self, node: TmpNode, mode: u32, now: Timespec) {
        let file = self.inode_mut(node);
        file.access.mode = (file.access.mode & S_IFMT) | mode;
        file.times[2] = now;
    }

    pub(crate) fn chown(&mut self, node: TmpNode, uid: u32, gid: u32, now: Timespec) {
        let file = self.inode_mut(node);
        if !node.is_directory() || file.access.uid != uid || file.access.gid != gid {
            file.access.mode &= !SET_ID;
        }
        file.access.uid = uid;
        file.access.gid = gid;
        file.times[2] = now;
    }

    pub(crate) const fn set_clock(&mut self, clock: fn() -> Result<Timespec, u32>) {
        self.clock = clock;
    }

    pub(crate) fn now(&self) -> Result<Timespec, u32> {
        (self.clock)()
    }

    pub(crate) fn apply_times(&mut self, node: TmpNode, times: [TimeUpdate; 2], now: Timespec) {
        let file = self.inode_mut(node);
        for (field, update) in file.times.iter_mut().zip(times) {
            if let Some(value) = update.resolve(now) {
                *field = value;
            }
        }
        file.times[2] = now;
    }

    pub(crate) fn birth_time(&self, node: TmpNode) -> Option<Timespec> {
        // Boot roots precede the installation of the service clock.
        self.inode(node).allocated.then(|| self.inode(node).birth)
    }

    pub(crate) fn stat(&self, node: TmpNode) -> Stat {
        let file = self.inode(node);
        let mut stat = Stat::device(DEVICE, file.number, file.access.mode);
        stat.st_uid = file.access.uid;
        stat.st_rdev = file.device;
        stat.st_gid = file.access.gid;
        [stat.st_atim, stat.st_mtim, stat.st_ctim] = file.times;
        if node.is_directory() {
            stat.st_nlink = if self.attached(node) {
                2 + self.children(node).filter(|entry| entry.node.is_directory()).count() as u32
            } else { 0 };
            return stat;
        }
        stat.st_nlink = file.links;
        stat.st_size = file.size as i64;
        stat.st_blocks = file.size.div_ceil(512) as i64;
        stat.st_blksize = 4096;
        stat
    }

    pub(crate) fn unlink_at(&mut self, parent: TmpNode, name: &[u8], directory: bool) -> Result<(), u32> {
        if !parent.is_directory() {
            return Err(ENOTDIR);
        }
        let entry = self.find_entry(parent, name).ok_or(ENOENT)?;
        let node = self.entries[entry].node;
        match (node.is_directory(), directory) {
            (true, false) => return Err(EISDIR),
            (false, true) => return Err(ENOTDIR),
            _ => (),
        }
        if directory && self.children(node).next().is_some() {
            return Err(ENOTEMPTY);
        }
        let now = self.now()?;
        self.remove_entry(entry, now);
        Ok(())
    }

    pub(crate) fn directory_path<'b>(
        &self, mut node: TmpNode, mount: &[u8], output: &'b mut [u8],
    ) -> Result<&'b [u8], u32> {
        let mut start = output.len();
        while !node.is_root() {
            let entry = self.directory_entry(node)?;
            let name = start.checked_sub(entry.len).ok_or(ENAMETOOLONG)?;
            output[name..start].copy_from_slice(&entry.name[..entry.len]);
            start = name.checked_sub(1).ok_or(ENAMETOOLONG)?;
            output[start] = b'/';
            node = entry.parent;
        }
        let mount_start = start.checked_sub(mount.len()).ok_or(ENAMETOOLONG)?;
        output[mount_start..start].copy_from_slice(mount);
        Ok(&output[mount_start..])
    }

    pub(crate) fn file_seals(&mut self, node: TmpNode, op: u32, arg: u32) -> Result<u32, u32> {
        use crate::memfd::*;
        if node.0 >= FILES {
            return Err(EINVAL);
        }
        let inode = self.inode_mut(node);
        match op {
            INIT if inode.links == 0 && inode.size == 0 && inode.access.mode & S_IFMT == S_IFREG && inode.seals.is_none() => {
                validate_flags(arg)?;
                let nx = arg & MFD_NOEXEC_SEAL != 0;
                let seals = if nx { F_SEAL_EXEC } else if arg & MFD_ALLOW_SEALING == 0 { F_SEAL_SEAL } else { 0 };
                inode.seals = Some(seals);
                inode.access.mode = S_IFREG | if nx { 0o666 } else { 0o777 };
                Ok(seals)
            }
            F_GET_SEALS => inode.seals.ok_or(EINVAL),
            F_ADD_SEALS => {
                let seals = merged(inode.seals.ok_or(EINVAL)?, arg, inode.access.mode & 0o111 != 0)?;
                inode.seals = Some(seals);
                Ok(seals)
            }
            _ => Err(EINVAL)
        }
    }

    pub(crate) fn release_memfd(&mut self, node: TmpNode) -> bool {
        if node.0 < FILES && self.nodes[node.0].seals.is_some() && self.nodes[node.0].links == 0 {
            self.memfds[node.0] = memfd::MemfdBytes::new();
            self.nodes[node.0] = Inode::EMPTY;
            return true;
        }
        false
    }

    pub(crate) fn check_chmod(&self, node: TmpNode, mode: u32) -> Result<(), u32> {
        let inode = self.inode(node);
        if inode.seals.unwrap_or(0) & crate::memfd::F_SEAL_EXEC != 0
            && (inode.access.mode ^ mode) & 0o111 != 0 { return Err(EPERM); }
        Ok(())
    }

    pub(crate) fn resize(&mut self, node: TmpNode, length: u64, now: Timespec) -> Result<(), u32> {
        self.set_size(node, length, now)?;
        self.inode_mut(node).access.mode &= !SET_ID;
        Ok(())
    }

    pub(crate) fn truncate_on_open(&mut self, node: TmpNode) -> Result<(), u32> {
        self.set_size(node, 0, self.now()?)
    }

    fn set_size(&mut self, node: TmpNode, length: u64, now: Timespec) -> Result<(), u32> {
        if matches!(self.inode(node).access.mode & S_IFMT, S_IFBLK | S_IFCHR) {
            return Err(EINVAL);
        }
        let inode = self.inode(node);
        let seals = inode.seals.unwrap_or(0);
        if (length < inode.size as u64 && seals & crate::memfd::F_SEAL_SHRINK != 0)
            || (length > inode.size as u64 && seals & crate::memfd::F_SEAL_GROW != 0) { return Err(EPERM); }
        if inode.seals.is_some() {
            let old = inode.size;
            let length = usize::try_from(length).map_err(|_| EFBIG)?;
            self.memfds[node.0].resize(node.0, old, length)?;
            let file = &mut self.nodes[node.0];
            file.size = length;
            file.set_modified(now);
            return Ok(());
        }
        if length > node.capacity() as u64 {
            return Err(EFBIG);
        }
        let length = length as usize;
        let file = &mut self.nodes[node.0];
        let base = node.storage_offset();
        self.ram.zero(base + file.size.min(length), base + file.size.max(length));
        file.size = length;
        file.set_modified(now);
        Ok(())
    }

    pub(crate) fn allocate(&mut self, node: TmpNode, end: u64) -> Result<(), u32> {
        if end > self.nodes[node.0].size as u64 {
            self.resize(node, end, self.now()?)?;
        }
        Ok(())
    }

    pub(crate) fn mark_accessed(&mut self, node: TmpNode) -> Result<(), u32> {
        self.inode_mut(node).times[0] = self.now()?;
        Ok(())
    }

    pub(crate) fn read_link(&mut self, node: TmpNode, output: &mut [u8]) -> Result<usize, u32> {
        if !self.is_symlink(node) {
            return Err(EINVAL);
        }
        if output.is_empty() {
            self.mark_accessed(node)?;
            return Ok(0);
        }
        self.read(node, 0, output)
    }

    pub(crate) fn read(&mut self, node: TmpNode, offset: u64, output: &mut [u8]) -> Result<usize, u32> {
        if output.is_empty() {
            return Ok(0);
        }
        self.mark_accessed(node)?;
        let end = self.nodes[node.0].size;
        let start = offset.min(end as u64) as usize;
        let count = output.len().min(end - start);
        let base = node.storage_offset();
        if self.nodes[node.0].seals.is_some() {
            self.memfds[node.0].read(start, &mut output[..count]);
        } else {
            self.ram.read(base + start, &mut output[..count]);
        }
        Ok(count)
    }

    pub(crate) fn write(
        &mut self, node: TmpNode, offset: u64, bytes: &[u8], append: bool,
    ) -> Result<(usize, u64), u32> {
        if bytes.is_empty() {
            return Ok((0, offset));
        }
        let start = if append { self.nodes[node.0].size as u64 } else { offset };
        let seals = self.nodes[node.0].seals.unwrap_or(0);
        if seals & crate::memfd::WRITE_SEALS != 0
            || (seals & crate::memfd::F_SEAL_GROW != 0
                && start.saturating_add(bytes.len() as u64) > self.nodes[node.0].size as u64) { return Err(EPERM); }
        if self.nodes[node.0].seals.is_some() {
            let now = self.now()?;
            let start = usize::try_from(start).map_err(|_| EFBIG)?;
            let end = start.checked_add(bytes.len()).ok_or(EFBIG)?;
            let file = &mut self.nodes[node.0];
            if end > file.size {
                self.memfds[node.0].resize(node.0, file.size, end)?;
                file.size = end;
            }
            self.memfds[node.0].write(start, bytes);
            file.access.mode &= !SET_ID;
            file.set_modified(now);
            return Ok((bytes.len(), end as u64));
        }
        if start >= node.capacity() as u64 {
            return Err(EFBIG);
        }
        let now = self.now()?;
        let file = &mut self.nodes[node.0];
        let start = start as usize;
        let count = bytes.len().min(node.capacity() - start);
        let end = start + count;
        let base = node.storage_offset();
        self.ram.zero(base + file.size.min(start), base + start);
        self.ram.write(base + start, &bytes[..count]);
        file.size = file.size.max(end);
        file.access.mode &= !SET_ID;
        file.set_modified(now);
        Ok((count, end as u64))
    }

    pub(crate) fn read_dir(
        &mut self, node: TmpNode, cursor: u64, output: &mut [u8], mount_parent: u64,
    ) -> Result<(usize, u64), u32> {
        let mut written = 0;
        let mut after_last = cursor;
        let next = self.visit_dir(node, cursor, mount_parent, |inode, next, kind, name| {
            let Some(slot) = output.get_mut(written..written + DIRENT_BYTES) else { return false; };
            DirEntry::encode(slot, inode, kind, name);
            written += DIRENT_BYTES;
            after_last = next;
            true
        })?;
        let next = if output.len() - written < DIRENT_BYTES { after_last } else { next };
        Ok((written, next))
    }

    pub(crate) fn visit_dir(
        &mut self, node: TmpNode, mut cursor: u64, mount_parent: u64,
        mut visit: impl FnMut(u64, u64, u8, &[u8]) -> bool,
    ) -> Result<u64, u32> {
        if !node.is_directory() {
            return Err(ENOTDIR);
        }
        let slots = self.name_slots(node);
        let start = slots.start as u64 + 2;
        let end = slots.end as u64 + 2;
        if cursor > end {
            return Err(ENOENT);
        }
        if !self.attached(node) {
            return Ok(end);
        }
        let parent_inode = if node == TmpNode::ROOT {
            mount_parent
        } else if node.is_root() {
            self.inode(node).number
        } else {
            self.inode(self.directory_entry(node)?.parent).number
        };
        let mut read_entry = false;
        while cursor < end {
            let (inode, kind, name): (_, _, &[u8]) = match cursor {
                0 => (self.inode(node).number, DT_DIR, b"."),
                1 => (parent_inode, DT_DIR, b".."),
                index => {
                    if index < start {
                        cursor = start;
                        continue;
                    }
                    let entry = &self.entries[index as usize - 2];
                    if entry.len == 0 || entry.parent != node {
                        cursor += 1;
                        continue;
                    }
                    let inode = self.inode(entry.node);
                    let kind = match inode.access.mode & S_IFMT {
                        S_IFDIR => DT_DIR,
                        S_IFLNK => DT_LNK,
                        S_IFIFO => DT_FIFO,
                        S_IFSOCK => DT_SOCK,
                        S_IFCHR => DT_CHR,
                        S_IFBLK => DT_BLK,
                        _ => DT_REG,
                    };
                    (inode.number, kind, &entry.name[..entry.len])
                }
            };
            if !visit(inode, cursor + 1, kind, name) {
                break;
            }
            read_entry = true;
            cursor += 1;
        }
        // A request at EOF is still a directory read.
        if read_entry || cursor == end {
            self.mark_accessed(node)?;
        }
        Ok(cursor)
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::*;

    #[test]
    fn semaphore_storage_is_recycled_only_after_the_last_pin_and_zeroed() {
        let mut bytes = std::vec![0; TMPFS_BYTES];
        let mut fs = TmpFs::new(&mut bytes);
        let root = TmpNode::SEM_ROOT;
        let access = FileAccess::root(0o600);
        for index in 1..SEMAPHORES {
            let name = std::format!("sem-{index}");
            fs.create_at(root, name.as_bytes(), access, false, || TmpPins::EMPTY).unwrap();
        }
        let original = fs.create_at(root, b"old", access, false, || TmpPins::EMPTY).unwrap();
        let old_inode = fs.stat(original).st_ino;
        assert_eq!(original.0, MQUEUE_START - 1);
        let offset = original.storage_offset();
        // A writable page includes the padding past the four-byte value.
        fs.ram.write(offset + SEMAPHORE_PAGE - 1, &[0xa5]);
        fs.unlink_at(root, b"old", false).unwrap();
        assert_eq!(fs.create_at(root, b"new", access, false, || original.pin()), Err(ENOSPC));
        let replacement = fs.create_at(root, b"new", access, false, || TmpPins::EMPTY).unwrap();
        assert_eq!(replacement, original);
        assert_ne!(fs.stat(replacement).st_ino, old_inode);
        let mut page = [0xff; SEMAPHORE_PAGE];
        fs.ram.read(offset, &mut page);
        assert_eq!(page, [0; SEMAPHORE_PAGE]);
    }
}
