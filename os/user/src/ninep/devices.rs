//! The standard device tree used by the text profile and the HGC export.

use super::{DirectoryEntry, Qid, StatFs, Tree};
use crate::{
    dirent::DT_CHR, stat::{Stat, S_IFCHR, S_IFDIR}, terminal::{TerminalDevice, CONSOLE_RDEV, TTY_RDEV},
    EACCES, EINVAL, EISDIR, ENOENT, ENOTDIR, ENXIO, EPERM,
    O_ACCMODE, O_DIRECTORY, O_RDONLY, O_RDWR, O_WRONLY,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DeviceNode {
    Root,
    Null,
    Tty,
    Console,
    Entropy,
}

impl DeviceNode {
    const CHILDREN: [Self; 4] = [Self::Null, Self::Tty, Self::Console, Self::Entropy];

    pub(super) const fn terminal(device: TerminalDevice) -> Self {
        match device {
            TerminalDevice::Controlling => Self::Tty,
            TerminalDevice::SystemConsole => Self::Console,
        }
    }

    pub(super) fn name(self) -> &'static [u8] {
        match self {
            Self::Root => b"",
            Self::Null => b"null",
            Self::Entropy => b"urandom",
            Self::Tty => terminal_member(TerminalDevice::Controlling),
            Self::Console => terminal_member(TerminalDevice::SystemConsole),
        }
    }

    pub(super) fn qid(self) -> Qid {
        let (kind, path) = match self {
            Self::Root => (0x80, 1),
            Self::Null => (0, 7),
            Self::Tty => (0, 8),
            Self::Console => (0, 9),
            Self::Entropy => (0, 0x1_0000),
        };
        Qid { kind, version: 0, path }
    }

    pub(super) fn stat(self) -> Stat {
        let mode = match self {
            Self::Root => S_IFDIR | 0o755,
            Self::Null | Self::Tty => S_IFCHR | 0o666,
            Self::Console => S_IFCHR | 0o200,
            Self::Entropy => S_IFCHR | 0o444,
        };
        let mut stat = Stat::device(0, self.qid().path, mode);
        stat.st_rdev = match self {
            Self::Tty => TTY_RDEV,
            Self::Console => CONSOLE_RDEV,
            _ => 0,
        };
        stat
    }

    pub(super) fn open(self, flags: u32) -> Result<(), u32> {
        match self {
            Self::Root if flags == O_RDONLY || flags == O_DIRECTORY => Ok(()),
            Self::Root => Err(EISDIR),
            _ if flags & O_DIRECTORY != 0 => Err(ENOTDIR),
            Self::Entropy if flags & (O_ACCMODE | crate::O_TRUNC) != O_RDONLY => Err(EACCES),
            Self::Console if flags & O_ACCMODE != O_WRONLY => Err(EACCES),
            _ if matches!(flags & O_ACCMODE, O_RDONLY | O_WRONLY | O_RDWR) => Ok(()),
            _ => Err(EINVAL),
        }
    }
}

fn terminal_member(device: TerminalDevice) -> &'static [u8] {
    crate::protocol::terminal_path(device).to_bytes()
        .strip_prefix(b"/dev/").expect("terminal path in device tree")
}

pub struct StandardDevices {
    entropy: Option<EntropySource>,
}

pub type EntropySource = fn(&mut [u8]) -> Result<(), u32>;

impl StandardDevices {
    pub const EMPTY: Self = Self { entropy: None };

    pub const fn with_entropy(entropy: EntropySource) -> Self {
        Self { entropy: Some(entropy) }
    }

    pub(super) fn children(&self) -> &'static [DeviceNode] {
        let count = DeviceNode::CHILDREN.len() - usize::from(self.entropy.is_none());
        &DeviceNode::CHILDREN[..count]
    }
}

pub(super) fn device_statistics(children: usize) -> StatFs {
    StatFs {
        kind: u32::from_le_bytes(*b"DEVS"),
        block_size: dcpu32_os_abi::vm::PAGE_SIZE,
        blocks: 0,
        blocks_free: 0,
        blocks_available: 0,
        files: children as u64 + 1,
        files_free: 0,
        id: u64::from(crate::filesystem::DEV_MOUNT_ID),
        name_max: crate::dirent::NAME_MAX as u32,
    }
}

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
        if name == b".." {
            return Ok(DeviceNode::Root);
        }
        self.children().iter().copied().find(|node| node.name() == name).ok_or(ENOENT)
    }

    fn qid(&self, node: DeviceNode) -> Qid { node.qid() }

    fn stat(&self, node: DeviceNode) -> Stat { node.stat() }

    fn stat_fs(&mut self, _: DeviceNode) -> Result<StatFs, u32> {
        Ok(device_statistics(self.children().len()))
    }

    fn read_link(&mut self, _node: DeviceNode, _output: &mut [u8]) -> Result<usize, u32> {
        Err(EINVAL)
    }

    fn open(&mut self, node: DeviceNode, flags: u32) -> Result<(), u32> {
        node.open(flags)
    }

    fn read(&mut self, node: DeviceNode, _offset: u64, output: &mut [u8]) -> Result<usize, u32> {
        match node {
            DeviceNode::Null => Ok(0),
            DeviceNode::Entropy => {
                self.entropy.ok_or(crate::ENOSYS)?(output)?;
                Ok(output.len())
            }
            DeviceNode::Tty | DeviceNode::Console => Err(ENXIO),
            DeviceNode::Root => Err(EISDIR),
        }
    }

    fn write(&mut self, node: DeviceNode, _offset: u64, input: &[u8]) -> Result<usize, u32> {
        match node {
            DeviceNode::Null => Ok(input.len()),
            DeviceNode::Entropy => Err(EACCES),
            DeviceNode::Tty | DeviceNode::Console => Err(ENXIO),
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
        let entries = self.children();
        for (index, node) in entries.iter().copied().enumerate().skip(offset.min(entries.len() as u64) as usize) {
            if !visit(DirectoryEntry { qid: node.qid(), next: index as u64 + 1, kind: DT_CHR, name: node.name() }) {
                break;
            }
        }
        Ok(())
    }
}
