//! A user-space namespace that places an exFAT export at a configured path.

use super::{Create, DirectoryEntry, Qid, SetAttributes, StatFs, Tree};
use crate::{
    dirent::DT_DIR,
    stat::{Stat, S_IFDIR},
    EBUSY, EINVAL, EISDIR, ENOENT, ENOTSUP, EROFS, EXDEV, O_ACCMODE, O_SEARCH, O_TRUNC,
};

pub(super) const DISK_QID: u64 = 1 << 61;
const ANCESTOR_QID: u64 = 1 << 60;
pub(super) const DISK_DEVICE: u32 = 3;
pub(super) const NAMESPACE_SUPER_MAGIC: u32 = u32::from_le_bytes(*b"NMSP");

pub(super) fn mounted_device(qid: Qid, device: u32) -> u32 {
    if device == 1 {
        if super::boot::cgroup_inode(qid.path) {return super::boot::CGROUP_DEVICE;}
        if qid.path & super::boot::HOST_QID != 0 { return super::boot::HOST_DEVICE; }
        if qid.path & super::boot::PROC_QID != 0 {
            return super::boot::PROC_DEVICE;
        }
        if qid.path & DISK_QID != 0 {
            return DISK_DEVICE;
        }
    }
    device
}

pub(super) fn mounted_stat(qid: Qid, mut stat: Stat) -> Stat {
    stat.st_dev = mounted_device(qid, stat.st_dev);
    stat
}

#[derive(Clone, Copy)]
pub enum PlacedNode<N> {
    Ancestor(u16),
    Disk(N),
}

impl<N> PlacedNode<N> {
    fn disk(self, error: u32) -> Result<N, u32> {
        match self {
            Self::Disk(node) => Ok(node),
            Self::Ancestor(_) => Err(error),
        }
    }
}

pub struct PlacedTree<'a, T: Tree> {
    tree: T,
    // Byte offsets in this canonical member path identify synthetic ancestors.
    path: &'a [u8],
    root: Option<T::Node>,
}

impl<'a, T: Tree> PlacedTree<'a, T> {
    pub fn new(tree: T, path: &'a [u8]) -> Result<Self, u32> {
        let path = dcpu32_os_abi::boot_mount_member(path).ok_or(EINVAL)?;
        Ok(Self {
            tree,
            path,
            root: None,
        })
    }

    fn child(&self, offset: u16) -> Result<(&[u8], PlacedNode<T::Node>), u32> {
        let suffix = &self.path[usize::from(offset)..];
        Ok(match suffix.iter().position(|&byte| byte == b'/') {
            Some(end) => (
                &suffix[..end],
                PlacedNode::Ancestor(offset + end as u16 + 1),
            ),
            None => (suffix, PlacedNode::Disk(self.root.ok_or(ENOENT)?)),
        })
    }

    fn edit_directory(&self, node: PlacedNode<T::Node>, name: &[u8]) -> Result<T::Node, u32> {
        match node {
            PlacedNode::Disk(node) => Ok(node),
            PlacedNode::Ancestor(offset) if self.child(offset)?.0 == name => Err(EBUSY),
            PlacedNode::Ancestor(_) => Err(EROFS),
        }
    }

    fn disk_qid(&self, mut qid: Qid) -> Qid {
        if !self.path.is_empty() {
            qid.path |= DISK_QID;
        }
        qid
    }
}

impl<T: Tree> Tree for PlacedTree<'_, T>
where
    T::Node: PartialEq,
{
    type Node = PlacedNode<T::Node>;

    fn attach(&mut self, user: &[u8], uid: u32, export: &[u8]) -> Result<Self::Node, u32> {
        let root = self.tree.attach(user, uid, export)?;
        self.root = Some(root);
        Ok(if self.path.is_empty() {
            PlacedNode::Disk(root)
        } else {
            PlacedNode::Ancestor(0)
        })
    }

    fn walk(&mut self, parent: Self::Node, name: &[u8]) -> Result<Self::Node, u32> {
        match parent {
            PlacedNode::Disk(node) => {
                if name == b".." && !self.path.is_empty() && Some(node) == self.root {
                    let offset = self
                        .path
                        .iter()
                        .rposition(|&byte| byte == b'/')
                        .map_or(0, |i| i + 1);
                    return Ok(PlacedNode::Ancestor(offset as u16));
                }
                self.tree.walk(node, name).map(PlacedNode::Disk)
            }
            PlacedNode::Ancestor(offset) if name == b".." => {
                let prefix = &self.path[..usize::from(offset).saturating_sub(1)];
                let previous = prefix
                    .iter()
                    .rposition(|&byte| byte == b'/')
                    .map_or(0, |i| i + 1);
                Ok(PlacedNode::Ancestor(previous as u16))
            }
            PlacedNode::Ancestor(offset) => {
                let (child, node) = self.child(offset)?;
                if child == name {
                    Ok(node)
                } else {
                    Err(ENOENT)
                }
            }
        }
    }

    fn qid(&self, node: Self::Node) -> Qid {
        match node {
            PlacedNode::Disk(node) => self.disk_qid(self.tree.qid(node)),
            PlacedNode::Ancestor(offset) => Qid::from_dirent(
                DT_DIR,
                if offset == 0 {
                    1
                } else {
                    ANCESTOR_QID | u64::from(offset)
                },
            ),
        }
    }

    fn stat(&self, node: Self::Node) -> Stat {
        let inode = self.qid(node).path;
        match node {
            PlacedNode::Disk(node) => {
                let mut stat = self.tree.stat(node);
                stat.st_ino = inode;
                stat
            }
            PlacedNode::Ancestor(offset) => {
                // The root advertises whether the session has a writable export.
                let writable = offset == 0
                    && self
                        .root
                        .is_some_and(|root| self.tree.stat(root).st_mode & 0o222 != 0);
                Stat::device(0, inode, S_IFDIR | if writable { 0o755 } else { 0o555 })
            }
        }
    }

    fn link_count(&mut self, node: Self::Node) -> Result<Option<u32>, u32> {
        match node {
            PlacedNode::Disk(node) => self.tree.link_count(node),
            PlacedNode::Ancestor(_) => Ok(None),
        }
    }

    fn stat_fs(&mut self, node: Self::Node) -> Result<StatFs, u32> {
        match node {
            PlacedNode::Disk(node) => self.tree.stat_fs(node),
            PlacedNode::Ancestor(_) => Ok(StatFs {
                kind: NAMESPACE_SUPER_MAGIC,
                block_size: dcpu32_os_abi::vm::PAGE_SIZE,
                blocks: 0,
                blocks_free: 0,
                blocks_available: 0,
                files: self.path.split(|&byte| byte == b'/').count() as u64,
                files_free: 0,
                id: 1,
                name_max: crate::dirent::NAME_MAX as u32,
            }),
        }
    }

    fn seek_region(&self, node: Self::Node, offset: u64, whence: u32) -> Result<u64, u32> {
        self.tree.seek_region(node.disk(EINVAL)?, offset, whence)
    }

    fn boot_mount(&self, node: Self::Node) -> Result<(&[u8], bool), u32> {
        match node {
            PlacedNode::Ancestor(0) if !self.path.is_empty() => Ok((self.path, false)),
            PlacedNode::Disk(node) if self.path.is_empty() && self.root == Some(node) => Ok((b"", false)),
            _ => Err(EINVAL),
        }
    }

    fn shared_extent(&mut self, node: Self::Node, acquire: bool, writable: bool) -> Result<crate::SharedExtent, u32> {
        self.tree.shared_extent(node.disk(ENOTSUP)?, acquire, writable)
    }

    fn release_extent(&mut self, node: Self::Node) -> Result<(), u32> {
        self.tree.release_extent(node.disk(ENOTSUP)?)
    }

    fn write_extent(&mut self, node: Self::Node, range: core::ops::Range<u32>) -> Result<(), u32> {
        self.tree.write_extent(node.disk(ENOTSUP)?, range)
    }

    fn allocate(&mut self, node: Self::Node, range: core::ops::Range<u64>) -> Result<(), u32> {
        self.tree.allocate(node.disk(crate::EOPNOTSUPP)?, range)
    }

    fn supports_allocation(&self, node: Self::Node) -> bool {
        node.disk(crate::EOPNOTSUPP).is_ok_and(|node| self.tree.supports_allocation(node))
    }

    fn read_link(&mut self, node: Self::Node, output: &mut [u8]) -> Result<usize, u32> {
        self.tree.read_link(node.disk(EINVAL)?, output)
    }

    fn open(&mut self, node: Self::Node, flags: u32) -> Result<(), u32> {
        match node {
            PlacedNode::Disk(node) => self.tree.open(node, flags),
            PlacedNode::Ancestor(_)
                if !matches!(flags & O_ACCMODE, 0 | O_SEARCH) || flags & O_TRUNC != 0 =>
            {
                Err(EISDIR)
            }
            PlacedNode::Ancestor(_) => Ok(()),
        }
    }

    fn read(&mut self, node: Self::Node, offset: u64, output: &mut [u8]) -> Result<usize, u32> {
        self.tree.read(node.disk(EISDIR)?, offset, output)
    }

    fn create(&mut self, directory: Self::Node, request: Create<'_>) -> Result<Self::Node, u32> {
        self.tree
            .create(directory.disk(EROFS)?, request)
            .map(PlacedNode::Disk)
    }

    fn mknod_device(
        &mut self, parent: Self::Node, name: &[u8], mode: u32, gid: u32, device: u32,
    ) -> Result<Self::Node, u32> {
        self.tree.mknod_device(parent.disk(EROFS)?, name, mode, gid, device).map(PlacedNode::Disk)
    }

    fn mknod_socket(&mut self, parent: Self::Node, name: &[u8], mode: u32, gid: u32) -> Result<Self::Node, u32> {
        self.tree.mknod_socket(parent.disk(EROFS)?, name, mode, gid).map(PlacedNode::Disk)
    }

    fn mknod_fifo(&mut self, parent: Self::Node, name: &[u8], mode: u32, gid: u32) -> Result<Self::Node, u32> {
        self.tree.mknod_fifo(parent.disk(EROFS)?, name, mode, gid).map(PlacedNode::Disk)
    }

    fn write(&mut self, node: Self::Node, offset: u64, input: &[u8]) -> Result<usize, u32> {
        self.tree.write(node.disk(EISDIR)?, offset, input)
    }

    fn append(&mut self, node: Self::Node, input: &[u8]) -> Result<usize, u32> {
        self.tree.append(node.disk(EISDIR)?, input)
    }

    fn sync(&mut self, node: Self::Node, data_only: bool) -> Result<(), u32> {
        self.tree.sync(node.disk(EROFS)?, data_only)
    }

    fn close(&mut self, node: Self::Node) {
        if let PlacedNode::Disk(node) = node {
            self.tree.close(node);
        }
    }

    fn unlink(&mut self, directory: Self::Node, name: &[u8], remove_dir: bool) -> Result<(), u32> {
        self.tree
            .unlink(self.edit_directory(directory, name)?, name, remove_dir)
    }

    fn symlink(
        &mut self,
        directory: Self::Node,
        name: &[u8],
        target: &[u8],
        gid: u32,
    ) -> Result<Self::Node, u32> {
        self.tree
            .symlink(directory.disk(EROFS)?, name, target, gid)
            .map(PlacedNode::Disk)
    }

    fn link(&mut self, directory: Self::Node, target: Self::Node, name: &[u8]) -> Result<(), u32> {
        self.tree
            .link(directory.disk(EXDEV)?, target.disk(EXDEV)?, name)
    }

    fn rename(&mut self, old: (Self::Node, &[u8]), new: (Self::Node, &[u8])) -> Result<(), u32> {
        let source = self.edit_directory(old.0, old.1)?;
        let destination = self.edit_directory(new.0, new.1).map_err(|error| {
            if error == EROFS {
                EXDEV
            } else {
                error
            }
        })?;
        self.tree.rename((source, old.1), (destination, new.1))
    }

    fn setattr(
        &mut self,
        node: Self::Node,
        request: SetAttributes,
        writable: Option<bool>,
    ) -> Result<(), u32> {
        self.tree.setattr(node.disk(EROFS)?, request, writable)
    }

    fn retain(&mut self, node: Self::Node) {
        if let PlacedNode::Disk(node) = node {
            self.tree.retain(node);
        }
    }

    fn release(&mut self, node: Self::Node) {
        if let PlacedNode::Disk(node) = node {
            self.tree.release(node);
        }
    }

    fn visit_directory(
        &mut self,
        node: Self::Node,
        offset: u64,
        mut visit: impl FnMut(DirectoryEntry<'_>) -> bool,
    ) -> Result<(), u32> {
        match node {
            PlacedNode::Ancestor(parent) => {
                if offset == 0 {
                    let (name, node) = self.child(parent)?;
                    visit(DirectoryEntry {
                        qid: self.qid(node),
                        next: 1,
                        kind: DT_DIR,
                        name,
                    });
                }
                Ok(())
            }
            PlacedNode::Disk(node) => {
                let placed = !self.path.is_empty();
                self.tree.visit_directory(node, offset, |mut entry| {
                    if placed {
                        entry.qid.path |= DISK_QID;
                    }
                    visit(entry)
                })
            }
        }
    }
}
