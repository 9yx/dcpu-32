//! Dispatch between the boot filesystem exports in one authenticated session.
use super::{
    archive::ArchiveNode, tmpfs::ExportNode, ArchiveExport, Create, DirectoryEntry, Qid,
    SetAttributes, TmpExport, Tree,
};
use crate::{archive::BlockDevice, stat::Stat, EROFS, EXDEV};

#[derive(Clone, Copy)]
pub enum BootNode {
    Archive(ArchiveNode),
    Tmp(ExportNode),
}

/// The POSIX service is the sole caller of the boot endpoint. It applies
/// the individual process credentials before accessing these exports.
pub struct BootExports<'a, D: BlockDevice> {
    archive: ArchiveExport<'a, D>,
    tmp: TmpExport<'a>,
}

impl<'a, D: BlockDevice> BootExports<'a, D> {
    // Archive root, 13 open files and two walks, plus the mutable root and
    // up to two fids per tmpfs inode, with room for temporary walks.
    pub const FID_CAPACITY: usize = 96;

    pub const fn new(disk: D, ram: &'a mut [u8]) -> Self {
        Self {
            archive: ArchiveExport::new(disk, 0, 0, &[]),
            tmp: TmpExport::new(ram, 0, 0, &[]),
        }
    }

    pub const fn with_clock(mut self, clock: fn() -> Result<crate::stat::Timespec, u32>) -> Self {
        self.tmp = self.tmp.with_clock(clock);
        self
    }
}

macro_rules! visit {
    ($self:ident, $node:ident, $method:ident $(, $arg:expr)*) => {
        match $node {
            BootNode::Archive(id) => $self.archive.$method(id $(, $arg)*),
            BootNode::Tmp(id) => $self.tmp.$method(id $(, $arg)*),
        }
    };
}

impl<D: BlockDevice> Tree for BootExports<'_, D> {
    type Node = BootNode;

    fn attach(&mut self, user: &[u8], uid: u32, export: &[u8]) -> Result<BootNode, u32> {
        if export == b"tmp" {
            self.tmp.attach(user, uid, b"").map(BootNode::Tmp)
        } else {
            self.archive.attach(user, uid, export).map(BootNode::Archive)
        }
    }

    fn walk(&mut self, parent: BootNode, name: &[u8]) -> Result<BootNode, u32> {
        match parent {
            BootNode::Archive(id) => self.archive.walk(id, name).map(BootNode::Archive),
            BootNode::Tmp(id) => self.tmp.walk(id, name).map(BootNode::Tmp),
        }
    }

    fn qid(&self, node: BootNode) -> Qid {
        let mut qid = visit!(self, node, qid);
        // Qid.path identifies objects across both trees in the session.
        if matches!(node, BootNode::Tmp(_)) {
            qid.path |= 1 << 63;
        }
        qid
    }

    fn stat(&self, node: BootNode) -> Stat {
        visit!(self, node, stat)
    }

    fn read_link(&mut self, node: BootNode, output: &mut [u8]) -> Result<usize, u32> {
        visit!(self, node, read_link, output)
    }

    fn open(&mut self, node: BootNode, flags: u32) -> Result<(), u32> {
        visit!(self, node, open, flags)
    }

    fn read(&mut self, node: BootNode, offset: u64, output: &mut [u8]) -> Result<usize, u32> {
        visit!(self, node, read, offset, output)
    }

    fn write(&mut self, node: BootNode, offset: u64, input: &[u8]) -> Result<usize, u32> {
        visit!(self, node, write, offset, input)
    }

    fn append(&mut self, node: BootNode, input: &[u8]) -> Result<usize, u32> {
        visit!(self, node, append, input)
    }

    fn create(&mut self, node: BootNode, request: Create<'_>) -> Result<BootNode, u32> {
        let BootNode::Tmp(id) = node else { return Err(EROFS); };
        self.tmp.create(id, request).map(BootNode::Tmp)
    }

    fn unlink(&mut self, node: BootNode, name: &[u8], directory: bool) -> Result<(), u32> {
        visit!(self, node, unlink, name, directory)
    }

    fn mknod_socket(&mut self, node: BootNode, name: &[u8], mode: u32, gid: u32) -> Result<BootNode, u32> {
        let BootNode::Tmp(id) = node else { return Err(EROFS); };
        self.tmp.mknod_socket(id, name, mode, gid).map(BootNode::Tmp)
    }

    fn mknod_fifo(&mut self, node: BootNode, name: &[u8], mode: u32, gid: u32) -> Result<BootNode, u32> {
        let BootNode::Tmp(id) = node else { return Err(EROFS); };
        self.tmp.mknod_fifo(id, name, mode, gid).map(BootNode::Tmp)
    }

    fn symlink(&mut self, node: BootNode, name: &[u8], target: &[u8], gid: u32) -> Result<BootNode, u32> {
        let BootNode::Tmp(id) = node else { return Err(EROFS); };
        self.tmp.symlink(id, name, target, gid).map(BootNode::Tmp)
    }

    fn link(&mut self, directory: BootNode, target: BootNode, name: &[u8]) -> Result<(), u32> {
        match (directory, target) {
            (BootNode::Tmp(directory), BootNode::Tmp(target)) => self.tmp.link(directory, target, name),
            (BootNode::Archive(_), BootNode::Archive(_)) => Err(EROFS),
            _ => Err(EXDEV),
        }
    }

    fn rename(&mut self, old: (BootNode, &[u8]), new: (BootNode, &[u8])) -> Result<(), u32> {
        match (old, new) {
            ((BootNode::Tmp(old), from), (BootNode::Tmp(new), to)) => self.tmp.rename((old, from), (new, to)),
            ((BootNode::Archive(_), _), (BootNode::Archive(_), _)) => Err(EROFS),
            _ => Err(EXDEV),
        }
    }

    fn setattr(&mut self, node: BootNode, request: SetAttributes, writable: Option<bool>) -> Result<(), u32> {
        visit!(self, node, setattr, request, writable)
    }

    fn sync(&mut self, node: BootNode, data_only: bool) -> Result<(), u32> {
        visit!(self, node, sync, data_only)
    }

    fn close(&mut self, node: BootNode) {
        visit!(self, node, close)
    }

    fn retain(&mut self, node: BootNode) {
        visit!(self, node, retain)
    }

    fn release(&mut self, node: BootNode) {
        visit!(self, node, release)
    }

    fn visit_directory(
        &mut self, node: BootNode, offset: u64, mut emit: impl FnMut(DirectoryEntry<'_>) -> bool,
    ) -> Result<(), u32> {
        match node {
            BootNode::Archive(id) => self.archive.visit_directory(id, offset, emit),
            BootNode::Tmp(id) => self.tmp.visit_directory(id, offset, |mut entry| {
                entry.qid.path |= 1 << 63;
                emit(entry)
            }),
        }
    }
}
