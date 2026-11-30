//! The standard device tree used by the text profile and the HGC export.

use super::{DirectoryEntry, Qid, Tree};
use crate::{
    dirent::DT_CHR, stat::{Stat, S_IFCHR, S_IFDIR}, terminal::TTY_RDEV,
    EINVAL, EISDIR, ENOENT, ENOTDIR, ENXIO, EPERM,
    O_ACCMODE, O_DIRECTORY, O_RDONLY, O_RDWR, O_WRONLY,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DeviceNode {
    Root,
    Null,
    Tty,
}

impl DeviceNode {
    pub(super) fn qid(self) -> Qid {
        let (kind, path) = match self {
            Self::Root => (0x80, 1),
            Self::Null => (0, 7),
            Self::Tty => (0, 8),
        };
        Qid { kind, version: 0, path }
    }

    pub(super) fn stat(self) -> Stat {
        let mode = match self {
            Self::Root => S_IFDIR | 0o755,
            Self::Null | Self::Tty => S_IFCHR | 0o666,
        };
        let mut stat = Stat::device(0, self.qid().path, mode);
        if self == Self::Tty {
            stat.st_rdev = TTY_RDEV;
        }
        stat
    }

    pub(super) fn open(self, flags: u32) -> Result<(), u32> {
        match self {
            Self::Root if flags == O_RDONLY || flags == O_DIRECTORY => Ok(()),
            Self::Root => Err(EISDIR),
            _ if flags & O_DIRECTORY != 0 => Err(ENOTDIR),
            _ if matches!(flags & O_ACCMODE, O_RDONLY | O_WRONLY | O_RDWR) => Ok(()),
            _ => Err(EINVAL),
        }
    }
}

pub struct StandardDevices;

impl Tree for StandardDevices {
    type Node = DeviceNode;

    fn attach(&mut self, user: &[u8], uid: u32, export: &[u8]) -> Result<DeviceNode, u32> {
        if uid != 0 || user != b"root" {
            return Err(EPERM);
        }
        if !export.is_empty() {
            return Err(ENOENT);
        }
        Ok(DeviceNode::Root)
    }

    fn walk(&mut self, parent: DeviceNode, name: &[u8]) -> Result<DeviceNode, u32> {
        if parent != DeviceNode::Root {
            return Err(ENOTDIR);
        }
        match name {
            b".." => Ok(DeviceNode::Root),
            b"null" => Ok(DeviceNode::Null),
            b"tty" => Ok(DeviceNode::Tty),
            _ => Err(ENOENT),
        }
    }

    fn qid(&self, node: DeviceNode) -> Qid { node.qid() }

    fn stat(&self, node: DeviceNode) -> Stat { node.stat() }

    fn read_link(&mut self, _node: DeviceNode, _output: &mut [u8]) -> Result<usize, u32> {
        Err(EINVAL)
    }

    fn open(&mut self, node: DeviceNode, flags: u32) -> Result<(), u32> {
        node.open(flags)
    }

    fn read(&mut self, node: DeviceNode, _offset: u64, _output: &mut [u8]) -> Result<usize, u32> {
        match node {
            DeviceNode::Null => Ok(0),
            DeviceNode::Tty => Err(ENXIO),
            DeviceNode::Root => Err(EISDIR),
        }
    }

    fn write(&mut self, node: DeviceNode, _offset: u64, input: &[u8]) -> Result<usize, u32> {
        match node {
            DeviceNode::Null => Ok(input.len()),
            DeviceNode::Tty => Err(ENXIO),
            DeviceNode::Root => Err(EISDIR),
        }
    }

    fn append(&mut self, node: DeviceNode, input: &[u8]) -> Result<usize, u32> {
        self.write(node, 0, input)
    }

    fn visit_directory(
        &mut self, node: DeviceNode, offset: u64, mut visit: impl FnMut(DirectoryEntry<'_>) -> bool,
    ) -> Result<(), u32> {
        if node != DeviceNode::Root {
            return Err(ENOTDIR);
        }
        let entries = [(DeviceNode::Null, b"null".as_slice()), (DeviceNode::Tty, b"tty".as_slice())];
        for (index, &(node, name)) in entries.iter().enumerate().skip(offset.min(2) as usize) {
            if !visit(DirectoryEntry { qid: node.qid(), next: index as u64 + 1, kind: DT_CHR, name }) {
                break;
            }
        }
        Ok(())
    }
}
