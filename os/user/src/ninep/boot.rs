//! Dispatch between the boot filesystem exports in one authenticated session.
use super::{
    tmpfs::ExportNode, ArchiveExport, Create, DirectoryEntry, Qid,
    SetAttributes, StatFs, TmpExport, Tree,
};
use crate::{archive::BlockDevice, stat::Stat, EXDEV};

#[derive(Clone, Copy)]
pub enum BootNode<N> {
    Root(N),
    Tmp(ExportNode),
}

/// The POSIX service is the sole caller of the boot endpoint. It applies
/// the individual process credentials before accessing these exports.
pub struct BootTrees<'a, A: Tree> {
    root: A,
    tmp: TmpExport<'a>,
}

pub type BootExports<'a, D> = BootTrees<'a, ArchiveExport<'a, D>>;

impl<'a, D: BlockDevice> BootExports<'a, D> {
    pub const fn new(disk: D, ram: &'a mut [u8]) -> Self {
        Self::with_root(ArchiveExport::new(disk, 0, 0, &[]), ram)
    }
}

impl<'a, A: Tree> BootTrees<'a, A> {
    // Archive root, 13 open files and two walks, plus the mutable root and
    // up to two fids per tmpfs inode, with room for temporary walks.
    pub const FID_CAPACITY: usize = 96;

    pub const fn with_root(root: A, ram: &'a mut [u8]) -> Self {
        Self {
            root,
            tmp: TmpExport::new(ram, 0, 0, &[]),
        }
    }

    pub const fn with_clock(mut self, clock: fn() -> Result<crate::stat::Timespec, u32>) -> Self {
        self.tmp = self.tmp.with_clock(clock);
        self
    }

    pub fn with_shared_tmpfs(mut self, ram: crate::SharedTmpRam) -> Result<Self, u32> {
        self.tmp.install_shared_ram(ram)?;
        Ok(self)
    }
}

macro_rules! visit {
    ($self:ident, $node:ident, $method:ident $(, $arg:expr)*) => {
        match $node {
            BootNode::Root(id) => $self.root.$method(id $(, $arg)*),
            BootNode::Tmp(id) => $self.tmp.$method(id $(, $arg)*),
        }
    };
}

impl<A: Tree> Tree for BootTrees<'_, A> {
    type Node = BootNode<A::Node>;

    fn attach(&mut self, user: &[u8], uid: u32, export: &[u8]) -> Result<Self::Node, u32> {
        if export == b"tmp" {
            self.tmp.attach(user, uid, b"").map(BootNode::Tmp)
        } else {
            self.root.attach(user, uid, export).map(BootNode::Root)
        }
    }

    fn walk(&mut self, parent: Self::Node, name: &[u8]) -> Result<Self::Node, u32> {
        match parent {
            BootNode::Root(id) => self.root.walk(id, name).map(BootNode::Root),
            BootNode::Tmp(id) => self.tmp.walk(id, name).map(BootNode::Tmp),
        }
    }

    fn qid(&self, node: Self::Node) -> Qid {
        let mut qid = visit!(self, node, qid);
        // Qid.path identifies objects across both trees in the session.
        if matches!(node, BootNode::Tmp(_)) {
            qid.path |= 1 << 63;
        }
        qid
    }

    fn stat(&self, node: Self::Node) -> Stat {
        visit!(self, node, stat)
    }

    fn stat_fs(&mut self, node: Self::Node) -> Result<StatFs, u32> {
        visit!(self, node, stat_fs)
    }

    fn shared_extent(&mut self, node: Self::Node, acquire: bool, writable: bool) -> Result<crate::SharedExtent, u32> {
        visit!(self, node, shared_extent, acquire, writable)
    }

    fn release_extent(&mut self, node: Self::Node) -> Result<(), u32> {
        visit!(self, node, release_extent)
    }

    fn write_extent(&mut self, node: Self::Node, range: core::ops::Range<u32>) -> Result<(), u32> {
        visit!(self, node, write_extent, range)
    }

    fn allocate(&mut self, node: Self::Node, range: core::ops::Range<u64>) -> Result<(), u32> {
        visit!(self, node, allocate, range)
    }

    fn read_link(&mut self, node: Self::Node, output: &mut [u8]) -> Result<usize, u32> {
        visit!(self, node, read_link, output)
    }

    fn open(&mut self, node: Self::Node, flags: u32) -> Result<(), u32> {
        visit!(self, node, open, flags)
    }

    fn read(&mut self, node: Self::Node, offset: u64, output: &mut [u8]) -> Result<usize, u32> {
        visit!(self, node, read, offset, output)
    }

    fn write(&mut self, node: Self::Node, offset: u64, input: &[u8]) -> Result<usize, u32> {
        visit!(self, node, write, offset, input)
    }

    fn append(&mut self, node: Self::Node, input: &[u8]) -> Result<usize, u32> {
        visit!(self, node, append, input)
    }

    fn create(&mut self, node: Self::Node, request: Create<'_>) -> Result<Self::Node, u32> {
        match node {
            BootNode::Root(id) => self.root.create(id, request).map(BootNode::Root),
            BootNode::Tmp(id) => self.tmp.create(id, request).map(BootNode::Tmp),
        }
    }

    fn unlink(&mut self, node: Self::Node, name: &[u8], directory: bool) -> Result<(), u32> {
        visit!(self, node, unlink, name, directory)
    }

    fn mknod_socket(
        &mut self, node: Self::Node, name: &[u8], mode: u32, gid: u32,
    ) -> Result<Self::Node, u32> {
        match node {
            BootNode::Root(id) => self.root.mknod_socket(id, name, mode, gid).map(BootNode::Root),
            BootNode::Tmp(id) => self.tmp.mknod_socket(id, name, mode, gid).map(BootNode::Tmp),
        }
    }

    fn mknod_fifo(
        &mut self, node: Self::Node, name: &[u8], mode: u32, gid: u32,
    ) -> Result<Self::Node, u32> {
        match node {
            BootNode::Root(id) => self.root.mknod_fifo(id, name, mode, gid).map(BootNode::Root),
            BootNode::Tmp(id) => self.tmp.mknod_fifo(id, name, mode, gid).map(BootNode::Tmp),
        }
    }

    fn symlink(&mut self, node: Self::Node, name: &[u8], target: &[u8], gid: u32) -> Result<Self::Node, u32> {
        match node {
            BootNode::Root(id) => self.root.symlink(id, name, target, gid).map(BootNode::Root),
            BootNode::Tmp(id) => self.tmp.symlink(id, name, target, gid).map(BootNode::Tmp),
        }
    }

    fn link(&mut self, directory: Self::Node, target: Self::Node, name: &[u8]) -> Result<(), u32> {
        match (directory, target) {
            (BootNode::Tmp(directory), BootNode::Tmp(target)) => self.tmp.link(directory, target, name),
            (BootNode::Root(directory), BootNode::Root(target)) => self.root.link(directory, target, name),
            _ => Err(EXDEV),
        }
    }

    fn rename(&mut self, old: (Self::Node, &[u8]), new: (Self::Node, &[u8])) -> Result<(), u32> {
        match (old, new) {
            ((BootNode::Tmp(old), from), (BootNode::Tmp(new), to)) => self.tmp.rename((old, from), (new, to)),
            ((BootNode::Root(old), from), (BootNode::Root(new), to)) => self.root.rename((old, from), (new, to)),
            _ => Err(EXDEV),
        }
    }

    fn setattr(&mut self, node: Self::Node, request: SetAttributes, writable: Option<bool>) -> Result<(), u32> {
        visit!(self, node, setattr, request, writable)
    }

    fn sync(&mut self, node: Self::Node, data_only: bool) -> Result<(), u32> {
        visit!(self, node, sync, data_only)
    }

    fn close(&mut self, node: Self::Node) {
        visit!(self, node, close)
    }

    fn retain(&mut self, node: Self::Node) {
        visit!(self, node, retain)
    }

    fn release(&mut self, node: Self::Node) {
        visit!(self, node, release)
    }

    fn visit_directory(
        &mut self, node: Self::Node, offset: u64, mut emit: impl FnMut(DirectoryEntry<'_>) -> bool,
    ) -> Result<(), u32> {
        match node {
            BootNode::Root(id) => self.root.visit_directory(id, offset, emit),
            BootNode::Tmp(id) => self.tmp.visit_directory(id, offset, |mut entry| {
                entry.qid.path |= 1 << 63;
                emit(entry)
            }),
        }
    }
}
