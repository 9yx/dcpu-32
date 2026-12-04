//! The standard device tree used by the text profile and the HGC export.

use super::{pty::{PtyExport, PtyNode}, DirectoryEntry, Qid, SetAttributes, StatFs, Tree};
use crate::{
    dirent::{DT_CHR, DT_DIR}, filesystem::{ENTROPY_RDEV, NULL_RDEV}, pty::PtyControl, stat::{Stat, Timespec, S_IFCHR, S_IFDIR}, terminal::{TerminalDevice, CONSOLE_RDEV, TTY_RDEV},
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
    Pty(PtyNode),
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
            Self::Pty(PtyNode::Multiplexer) => b"ptmx",
            Self::Pty(PtyNode::Slaves) => b"pts",
            Self::Pty(_) => unreachable!(),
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
            Self::Pty(_) => unreachable!(),
        };
        Qid { kind, version: 0, path }
    }

    pub(super) fn stat(self) -> Stat {
        let mode = match self {
            Self::Root => S_IFDIR | 0o755,
            Self::Null | Self::Tty => S_IFCHR | 0o666,
            Self::Console => S_IFCHR | 0o200,
            Self::Entropy => S_IFCHR | 0o444,
            Self::Pty(_) => unreachable!(),
        };
        let mut stat = Stat::device(0, self.qid().path, mode);
        stat.st_rdev = match self {
            Self::Tty => TTY_RDEV,
            Self::Console => CONSOLE_RDEV,
            Self::Null => NULL_RDEV,
            Self::Entropy => ENTROPY_RDEV,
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
    ptys: Option<&'static mut PtyExport>,
    console_mode: u32,
    console_ctime: Timespec,
    clock: fn() -> Result<Timespec, u32>,
}

pub type EntropySource = fn(&mut [u8]) -> Result<(), u32>;

impl StandardDevices {
    pub const EMPTY: Self = Self { entropy: None, ptys: None, console_mode: 0o200,
        console_ctime: Timespec::new(0, 0), clock: || Err(crate::ENOSYS) };

    pub const fn with_entropy(entropy: EntropySource) -> Self {
        Self { entropy: Some(entropy), ..Self::EMPTY }
    }

    pub const fn with_clock(mut self, clock: fn() -> Result<Timespec, u32>) -> Self {
        self.clock = clock;
        self
    }

    pub const fn with_ptys(mut self, ptys: &'static mut PtyExport) -> Self {
        self.ptys = Some(ptys);
        self
    }

    pub(super) fn children(&self) -> impl Iterator<Item = DeviceNode> + '_ {
        let count = DeviceNode::CHILDREN.len() - usize::from(self.entropy.is_none());
        let ptys = self.ptys.is_some().then_some([
            DeviceNode::Pty(PtyNode::Multiplexer),
            DeviceNode::Pty(PtyNode::Slaves),
        ]);
        DeviceNode::CHILDREN[..count].iter().copied().chain(ptys.into_iter().flatten())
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
        if let DeviceNode::Pty(parent) = parent {
            let node = self.ptys.as_mut().unwrap().walk(parent, name)?;
            return Ok(if node == PtyNode::Root { DeviceNode::Root } else { DeviceNode::Pty(node) });
        }
        if parent != DeviceNode::Root {
            return Err(ENOTDIR);
        }
        if name == b".." {
            return Ok(DeviceNode::Root);
        }
        self.children().find(|node| node.name() == name).ok_or(ENOENT)
    }

    fn qid(&self, node: DeviceNode) -> Qid {
        match node {
            DeviceNode::Pty(node) => self.ptys.as_ref().unwrap().qid(node),
            _ => node.qid(),
        }
    }

    fn stat(&self, node: DeviceNode) -> Stat {
        match node {
            DeviceNode::Pty(node) => self.ptys.as_ref().unwrap().stat(node),
            DeviceNode::Console => {
                let mut stat = node.stat();
                stat.st_mode = S_IFCHR | self.console_mode;
                stat.st_ctim = self.console_ctime;
                stat
            }
            _ => node.stat(),
        }
    }

    fn getattr(&self, node: DeviceNode) -> Result<Stat, u32> {
        match node {
            DeviceNode::Pty(node) => self.ptys.as_ref().unwrap().getattr(node),
            _ => Ok(self.stat(node)),
        }
    }

    fn stat_open(&self, node: DeviceNode, io: DeviceNode) -> Result<Stat, u32> {
        match (node, io) {
            (DeviceNode::Pty(node), DeviceNode::Pty(io)) => self.ptys.as_ref().unwrap().stat_open(node, io),
            _ => self.getattr(node),
        }
    }

    fn setattr(&mut self, node: DeviceNode, request: SetAttributes, writable: Option<bool>) -> Result<(), u32> {
        match node {
            DeviceNode::Pty(node) => self.ptys.as_mut().unwrap().setattr(node, request, writable),
            DeviceNode::Console => {
                self.console_mode = request.device_mode()?;
                if let Ok(now) = (self.clock)() {
                    self.console_ctime = now;
                }
                Ok(())
            }
            _ => Err(crate::EROFS),
        }
    }

    fn stat_fs(&mut self, _: DeviceNode) -> Result<StatFs, u32> {
        Ok(device_statistics(self.children().count()))
    }

    fn read_link(&mut self, _node: DeviceNode, _output: &mut [u8]) -> Result<usize, u32> {
        Err(EINVAL)
    }

    fn open(&mut self, node: DeviceNode, flags: u32) -> Result<(), u32> {
        match node {
            DeviceNode::Pty(node) => self.ptys.as_mut().unwrap().open(node, flags),
            _ => node.open(flags),
        }
    }

    fn open_io(&mut self, node: DeviceNode, flags: u32, process: u32) -> Result<DeviceNode, u32> {
        if let DeviceNode::Pty(node) = node {
            return self.ptys.as_mut().unwrap().open_io(node, flags, process).map(DeviceNode::Pty);
        }
        self.open(node, flags)?;
        Ok(node)
    }

    fn close(&mut self, node: DeviceNode) {
        if let DeviceNode::Pty(node) = node {
            self.ptys.as_mut().unwrap().close(node);
        }
    }

    fn pty_read_state(&self, node: DeviceNode) -> Result<Option<crate::pty::PtyReadState>, u32> {
        let DeviceNode::Pty(node) = node else { return Err(crate::ENOTTY) };
        self.ptys.as_ref().unwrap().pty_read_state(node)
    }

    fn pty_attrs(
        &mut self, node: DeviceNode, change: Option<(u32, crate::termios::Termios)>,
    ) -> Result<crate::termios::Termios, u32> {
        let DeviceNode::Pty(node) = node else { return Err(crate::ENOTTY) };
        self.ptys.as_mut().unwrap().pty_attrs(node, change)
    }

    fn pty_peek(&mut self, node: DeviceNode, output: &mut [u8]) -> Result<usize, u32> {
        let DeviceNode::Pty(node) = node else { return Err(crate::ENOTTY) };
        self.ptys.as_mut().unwrap().pty_peek(node, output)
    }

    fn pty_control(&mut self, node: DeviceNode, control: PtyControl) -> Result<u32, u32> {
        let DeviceNode::Pty(node) = node else { return Err(crate::ENOTTY) };
        self.ptys.as_mut().unwrap().pty_control(node, control)
    }

    fn read(&mut self, node: DeviceNode, offset: u64, output: &mut [u8]) -> Result<usize, u32> {
        match node {
            DeviceNode::Pty(node) => self.ptys.as_mut().unwrap().read(node, offset, output),
            DeviceNode::Null => Ok(0),
            DeviceNode::Entropy => {
                self.entropy.ok_or(crate::ENOSYS)?(output)?;
                Ok(output.len())
            }
            DeviceNode::Tty | DeviceNode::Console => Err(ENXIO),
            DeviceNode::Root => Err(EISDIR),
        }
    }

    fn write(&mut self, node: DeviceNode, offset: u64, input: &[u8]) -> Result<usize, u32> {
        match node {
            DeviceNode::Pty(node) => self.ptys.as_mut().unwrap().write(node, offset, input),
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
        if let DeviceNode::Pty(node) = node {
            return self.ptys.as_mut().unwrap().visit_directory(node, offset, visit);
        }
        if node != DeviceNode::Root {
            return Err(ENOTDIR);
        }
        for (index, node) in self.children().enumerate() {
            if (index as u64) < offset {
                continue;
            }
            let kind = if node == DeviceNode::Pty(PtyNode::Slaves) { DT_DIR } else { DT_CHR };
            if !visit(DirectoryEntry { qid: self.qid(node), next: index as u64 + 1, kind, name: node.name() }) {
                break;
            }
        }
        Ok(())
    }
}
