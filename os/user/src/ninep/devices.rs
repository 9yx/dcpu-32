//! The standard device tree used by the text profile and the HGC export.

use super::{sysmem::VideoBuffers, pty::{PtyExport, PtyNode}, DirectoryEntry, Qid, SetAttributes, StatFs, Tree};
use crate::{
    dirent::{DT_CHR, DT_DIR, DT_REG}, filesystem::{ENTROPY_RDEV, NULL_RDEV}, pty::PtyControl, stat::{Stat, Timespec, S_IFCHR, S_IFDIR, S_IFREG}, terminal::{TerminalDevice, CONSOLE_RDEV, TTY_RDEV},
    EACCES, EINVAL, EISDIR, ENOENT, ENOTDIR, ENXIO, EPERM,
    O_ACCMODE, O_DIRECTORY, O_RDONLY, O_RDWR, O_WRONLY,
};

pub(crate) const TYPED_RAM_QID: u64 = 0x1_0011;
pub const TYPED_RAM_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DeviceNode {
    Root,
    Null,
    Tty,
    Console,
    Entropy,
    Sysname,
    PmSend,
    PmCall(u8),
    Pty(PtyNode),
    SysmemControl,
    SysmemLease(u32),
    SysmemBuffers,
    SysmemBuffer(u32),
    TypedMemory,
    TypedRam,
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
            Self::SysmemControl => b"sysmem",
            Self::SysmemBuffers => b"sysmem-buffers",
            Self::TypedMemory => b"typed-memory",
            Self::TypedRam => b"ram",
            Self::SysmemBuffer(_) | Self::SysmemLease(_) => unreachable!(),
            Self::Sysname => b"sysname",
            Self::PmSend | Self::PmCall(_) => b"pmsend",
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
            Self::PmSend | Self::PmCall(_) => (0, 53),
            Self::Tty => (0, 8),
            Self::Console => (0, 9),
            Self::Entropy => (0, 0x1_0000),
            Self::Sysname => (0, 0x1_0001),
            Self::SysmemControl | Self::SysmemLease(_) => (0, 46),
            Self::SysmemBuffers => (0x80, 48),
            Self::SysmemBuffer(id) => (0, (4u64 << 32) | u64::from(id)),
            Self::TypedMemory => (0x80, 0x1_0010),
            Self::TypedRam => (0, TYPED_RAM_QID),
            Self::Pty(_) => unreachable!(),
        };
        Qid { kind, version: 0, path }
    }

    pub(super) fn stat(self) -> Stat {
        let mode = match self {
            Self::Root => S_IFDIR | 0o755,
            Self::PmSend | Self::PmCall(_) | Self::Sysname | Self::Null | Self::Tty => S_IFCHR | 0o666,
            Self::Console => S_IFCHR | 0o200,
            Self::Entropy => S_IFCHR | 0o444,
            Self::SysmemControl | Self::SysmemLease(_) => S_IFCHR | 0o666,
            Self::SysmemBuffers => S_IFDIR | 0o555,
            Self::SysmemBuffer(_) => crate::stat::S_IFREG | 0o666,
            Self::TypedMemory => S_IFDIR | 0o555,
            Self::TypedRam => S_IFREG | 0o600,
            Self::Pty(_) => unreachable!(),
        };
        let mut stat = Stat::device(0, self.qid().path, mode);
        stat.st_rdev = match self {
            Self::PmSend | Self::PmCall(_) => super::PM_QUEUE_RDEV,
            Self::Tty => TTY_RDEV,
            Self::Console => CONSOLE_RDEV,
            Self::Null => NULL_RDEV,
            Self::Entropy => ENTROPY_RDEV,
            Self::Sysname => crate::filesystem::SYSNAME_RDEV,
            _ => 0,
        };
        stat
    }

    pub(super) fn open(self, flags: u32) -> Result<(), u32> {
        match self {
            Self::Root | Self::SysmemBuffers | Self::TypedMemory
                if flags == O_RDONLY || flags == O_DIRECTORY => Ok(()),
            Self::Root | Self::SysmemBuffers | Self::TypedMemory => Err(EISDIR),
            Self::TypedRam if flags & O_DIRECTORY != 0 => Err(ENOTDIR),
            Self::TypedRam if matches!(flags, O_RDONLY | O_WRONLY | O_RDWR) => Ok(()),
            Self::TypedRam => Err(EACCES),
            Self::PmSend | Self::PmCall(_) | Self::SysmemControl | Self::SysmemLease(_) | Self::SysmemBuffer(_) => Err(EACCES),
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
    pub(super) video_buffers: Option<VideoBuffers>,
    desktop: Option<super::pm_desktop::Desktop>,
    typed_ram: Option<TypedRam>,
    entropy: Option<EntropySource>,
    ptys: Option<&'static mut PtyExport>,
    console_mode: u32,
    console_ctime: Timespec,
    clock: fn() -> Result<Timespec, u32>,
}

pub type EntropySource = fn(&mut [u8]) -> Result<(), u32>;

struct TypedRam {
    bytes: usize,
    allocate: fn(usize) -> Result<crate::SharedRam, u32>,
    backing: Option<crate::SharedRam>,
}

impl TypedRam {
    fn extent(&mut self) -> Result<crate::SharedExtent, u32> {
        if self.backing.is_none() {
            self.backing = Some((self.allocate)(self.bytes)?);
        }
        Ok(self.backing.as_ref().unwrap().extent(0, self.bytes))
    }
}

impl StandardDevices {
    pub const EMPTY: Self = Self { desktop: None, video_buffers: None, typed_ram: None, entropy: None, ptys: None, console_mode: 0o200,
        console_ctime: Timespec::new(0, 0), clock: || Err(crate::ENOSYS) };

    pub const fn with_entropy(entropy: EntropySource) -> Self {
        Self::EMPTY.entropy_source(entropy)
    }

    pub(super) const fn entropy_source(mut self, entropy: EntropySource) -> Self {
        self.entropy = Some(entropy);
        self
    }

    pub const fn with_pm_settings(mut self) -> Self {
        self.desktop = Some(super::pm_desktop::Desktop::new());
        self
    }

    pub const fn with_sysmem(mut self, allocate: fn(usize) -> Result<crate::SharedRam, u32>) -> Self {
        self.video_buffers = Some(VideoBuffers::new(allocate));
        self
    }

    pub(super) fn sysmem(&mut self) -> Result<&mut VideoBuffers, u32> {
        self.video_buffers.as_mut().ok_or(ENOENT)
    }

    pub const fn with_typed_ram(
        mut self, bytes: usize, allocate: fn(usize) -> Result<crate::SharedRam, u32>,
    ) -> Self {
        assert!(bytes != 0 && bytes % dcpu32_os_abi::vm::PAGE_SIZE as usize == 0);
        self.typed_ram = Some(TypedRam { bytes, allocate, backing: None });
        self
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
        let sysmem = self.video_buffers.as_ref().map(|_| [DeviceNode::SysmemControl, DeviceNode::SysmemBuffers]);
        DeviceNode::CHILDREN[..count].iter().copied().chain(ptys.into_iter().flatten()).chain(sysmem.into_iter().flatten())
            .chain(core::iter::once(DeviceNode::Sysname))
            .chain(self.desktop.as_ref().map(|_| DeviceNode::PmSend))
            .chain(self.typed_ram.as_ref().map(|_| DeviceNode::TypedMemory))
    }
}

fn sysname_io(bytes:&mut [u8;64],write:bool)->Result<(),u32> {
    #[cfg(target_arch="dcpu32")]
    { let reply=crate::transport::invoke(dcpu32_os_abi::ACCESS_REQUEST_SLICE,bytes.as_mut_ptr() as u32,[u32::from(write),64,0,0]);if reply.status==0 {Ok(())}else{Err(reply.words[0])} }
    #[cfg(not(target_arch="dcpu32"))]
    {let _=(bytes,write);Err(EPERM)}
}

pub(super) fn decimal_id(name: &[u8]) -> Option<u32> {
    name.iter().try_fold(0u32, |value, &byte| {
        let digit = byte.checked_sub(b'0').filter(|&digit| digit < 10)?;
        value.checked_mul(10)?.checked_add(u32::from(digit))
    }).filter(|&id| id != 0)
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
        if parent == DeviceNode::TypedMemory {
            return match name {
                b".." => Ok(DeviceNode::Root),
                b"ram" => Ok(DeviceNode::TypedRam),
                _ => Err(ENOENT),
            };
        }
        if parent == DeviceNode::SysmemBuffers {
            if name == b".." { return Ok(DeviceNode::Root); }
            let id = decimal_id(name).ok_or(ENOENT)?;
            self.sysmem()?.size(id)?;
            return Ok(DeviceNode::SysmemBuffer(id));
        }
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
            DeviceNode::SysmemBuffer(id) => {
                let mut stat = node.stat();
                stat.st_size = self.video_buffers.as_ref().and_then(|store| store.size(id).ok()).unwrap_or(0) as i64;
                stat
            }
            DeviceNode::TypedRam => {
                let mut stat = node.stat();
                stat.st_size = self.typed_ram.as_ref().map_or(0, |pool| pool.bytes as i64);
                stat
            }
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
            (DeviceNode::PmSend, DeviceNode::PmCall(slot)) => {
                let mut stat = node.stat();
                stat.st_size = self.desktop.as_ref().ok_or(ENOENT)?.pending(slot);
                Ok(stat)
            }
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
        match node {
            DeviceNode::PmSend if flags == O_RDWR => {
                if process == 0 { return Err(EPERM); }
                return self.desktop.as_mut().ok_or(ENOENT)?.open().map(DeviceNode::PmCall);
            }
            DeviceNode::SysmemControl if flags == O_RDWR => {
                return self.sysmem()?.open_control(process, 0).map(DeviceNode::SysmemLease);
            }
            DeviceNode::SysmemBuffer(id) if matches!(flags, O_RDONLY | O_RDWR) => {
                self.sysmem()?.open_buffer(id, process, flags == O_RDWR)?;
                return Ok(node);
            }
            _ => (),
        }
        if let DeviceNode::Pty(node) = node {
            return self.ptys.as_mut().unwrap().open_io(node, flags, process).map(DeviceNode::Pty);
        }
        self.open(node, flags)?;
        Ok(node)
    }

    fn close(&mut self, node: DeviceNode) {
        match node {
            DeviceNode::Pty(node) => self.ptys.as_mut().unwrap().close(node),
            DeviceNode::PmCall(slot) => self.desktop.as_mut().unwrap().close(slot),
            DeviceNode::SysmemLease(id) => self.video_buffers.as_mut().unwrap().close(id, true),
            DeviceNode::SysmemBuffer(id) => self.video_buffers.as_mut().unwrap().close(id, false),
            _ => (),
        }
    }

    fn shared_extent(&mut self, node: DeviceNode, _: bool, writable: bool) -> Result<crate::SharedExtent, u32> {
        match node {
            DeviceNode::TypedRam => self.typed_ram.as_mut().ok_or(ENOENT)?.extent(),
            DeviceNode::SysmemBuffer(id) => self.sysmem()?.extent_for(id, writable),
            _ => Err(crate::ENOTSUP),
        }
    }

    fn sync(&mut self, node: DeviceNode, _: bool) -> Result<(), u32> {
        match node {
            DeviceNode::TypedRam => Ok(()),
            DeviceNode::SysmemBuffer(id) => self.sysmem()?.size(id).map(|_| ()),
            _ => Err(crate::ENOSYS),
        }
    }

    fn write_extent(&mut self, node: DeviceNode, _: core::ops::Range<u32>) -> Result<(), u32> {
        self.sync(node, true)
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
            DeviceNode::PmCall(slot) => self.desktop.as_mut().ok_or(ENOENT)?.read(slot, offset, output),
            DeviceNode::PmSend => Err(EACCES),
            DeviceNode::Pty(node) => self.ptys.as_mut().unwrap().read(node, offset, output),
            DeviceNode::SysmemBuffer(id) => self.sysmem()?.read(id, offset, output),
            DeviceNode::SysmemLease(id) => self.sysmem()?.info(id, offset, output),
            DeviceNode::SysmemControl => Err(EACCES),
            DeviceNode::SysmemBuffers => Err(EISDIR),
            DeviceNode::TypedRam => Err(crate::ENOTSUP),
            DeviceNode::TypedMemory => Err(EISDIR),
            DeviceNode::Sysname => {
                let mut bytes=[0;64]; sysname_io(&mut bytes,false)?;
                let len=bytes.iter().position(|&b|b==0).unwrap_or(64);
                let from=usize::try_from(offset).unwrap_or(usize::MAX).min(len);
                let n=output.len().min(len-from);output[..n].copy_from_slice(&bytes[from..from+n]);Ok(n)
            }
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
            DeviceNode::PmCall(slot) => self.desktop.as_mut().ok_or(ENOENT)?.write(slot, offset, input),
            DeviceNode::PmSend => Err(EACCES),
            DeviceNode::Pty(node) => self.ptys.as_mut().unwrap().write(node, offset, input),
            DeviceNode::SysmemBuffer(id) => self.sysmem()?.write(id, offset, input),
            DeviceNode::SysmemLease(id) => {
                use crate::sysmem;
                let store = self.sysmem()?;
                if let Some((&sysmem::CREATE, request)) = input.split_first() {
                    if offset != 0 { return Err(EINVAL); }
                    store.create(id, request, None, None)?;
                } else {
                    store.group_command(id, offset, input)?;
                }
                Ok(input.len())
            }
            DeviceNode::SysmemControl => Err(EACCES),
            DeviceNode::SysmemBuffers => Err(EISDIR),
            DeviceNode::TypedRam => Err(crate::ENOTSUP),
            DeviceNode::TypedMemory => Err(EISDIR),
            DeviceNode::Sysname => {
                if offset!=0 || input.len()>64 {return Err(EINVAL);}
                let mut bytes=[0;64];bytes[..input.len()].copy_from_slice(input);sysname_io(&mut bytes,true)?; Ok(input.len())
            }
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
        if node == DeviceNode::SysmemBuffers { return Ok(()); }
        if node == DeviceNode::TypedMemory {
            if offset == 0 {
                let ram = DeviceNode::TypedRam;
                visit(DirectoryEntry { qid: ram.qid(), next: 1, kind: DT_REG, name: ram.name() });
            }
            return Ok(());
        }
        if node != DeviceNode::Root {
            return Err(ENOTDIR);
        }
        for (index, node) in self.children().enumerate() {
            if (index as u64) < offset {
                continue;
            }
            let kind = if self.qid(node).kind == 0x80 { DT_DIR } else { DT_CHR };
            if !visit(DirectoryEntry { qid: self.qid(node), next: index as u64 + 1, kind, name: node.name() }) {
                break;
            }
        }
        Ok(())
    }
}

#[cfg(all(test, not(target_arch = "dcpu32")))]
mod tests {
    extern crate std;
    use super::*;
    use crate::{ninep::{Client, Session, Walk}, sysmem};
    use core::cell::Cell;

    #[test]
    fn headless_sysmem_uses_authenticated_opens_and_local_page_grants() {
        let mut server = Session::new(StandardDevices::EMPTY.with_sysmem(crate::SharedRam::allocate), 512)
            .with_local_page_grants();
        let process = Cell::new(0);
        let mut packet = [0; 512];
        let mut client = Client::new(&mut packet, |buffer: &mut [u8], size| {
            let mut input = [0; 512];
            input[..size].copy_from_slice(&buffer[..size]);
            server.handle_for_process(&input[..size], buffer, process.get()).map_err(|_| EINVAL)
        });
        client.negotiate().unwrap();
        let (root, _) = client.attach(0, b"root", b"").unwrap();
        assert_eq!(client.walk(root, &[b"sysmem-gpu"]), Err(ENOENT));
        let Walk::Complete { fid, .. } = client.walk(root, &[b"sysmem"]).unwrap() else { panic!() };
        assert_eq!(client.open(fid, O_RDWR), Err(EACCES));
        process.set(7);
        let control = client.open(fid, O_RDWR).unwrap();
        let mut create = [0; sysmem::CREATE_BYTES];
        create[0] = sysmem::CREATE;
        sysmem::encode(&mut create[1..], &[0, 4, 4, 4, 4, 1, 1, sysmem::XRGB8888, 1]);
        client.write(control, 0, &create).unwrap();
        let mut info = [0; sysmem::INFO_BYTES];
        client.read(control, create.len() as u64, &mut info).unwrap();
        let [id, _, _, _, _, _, _, _, size] = sysmem::words(&info).unwrap();
        let name = std::format!("{id}");
        let Walk::Complete { fid, .. } = client.walk(root, &[b"sysmem-buffers", name.as_bytes()]).unwrap() else { panic!() };
        process.set(8);
        assert_eq!(client.open(fid, O_RDWR), Err(EACCES));
        process.set(7);
        let buffer = client.open(fid, O_RDWR).unwrap();
        let pages = client.shared_extent(buffer, Some(buffer)).unwrap();
        assert_eq!(pages.bytes, size);
        client.write(buffer, 0, &[0x21]).unwrap();
        let mut data = [0];
        client.read(buffer, 0, &mut data).unwrap();
        assert_eq!(data, [0x21]);
        client.clunk(buffer.fid).unwrap();
        client.clunk(control.fid).unwrap();
    }

    #[test]
    fn typed_ram_exports_one_pool_through_authenticated_page_grants() {
        const BYTES: usize = 2 * dcpu32_os_abi::vm::PAGE_SIZE as usize;
        let mut server = Session::new(
            StandardDevices::EMPTY.with_typed_ram(BYTES, crate::SharedRam::allocate), 512,
        ).with_local_page_grants();
        let mut packet = [0; 512];
        {
            let mut client = Client::new(&mut packet, |buffer: &mut [u8], size| {
                let mut input = [0; 512];
                input[..size].copy_from_slice(&buffer[..size]);
                server.handle_for_process(&input[..size], buffer, 7).map_err(|_| EINVAL)
            });
            client.negotiate().unwrap();
            let (root, _) = client.attach(0, b"root", b"").unwrap();
            let lookup = |client: &mut Client<'_, _>| {
                let Walk::Complete { fid, .. } = client.walk(root, &[b"typed-memory", b"ram"]).unwrap()
                else { panic!("typed RAM pool missing") };
                fid
            };
            let fid = lookup(&mut client);
            let (_, stat) = client.getattr(fid, 1).unwrap();
            assert_eq!(stat.st_size, BYTES as i64);
            assert_eq!(stat.st_mode, S_IFREG | 0o600);
            assert_eq!(client.open(fid, O_RDWR | crate::O_TRUNC), Err(EACCES));
            let reader = client.open(fid, O_RDONLY).unwrap();
            assert_eq!(client.shared_extent(reader, Some(reader)), Err(EACCES));
            let first = client.shared_extent(reader, None).unwrap();
            assert_eq!(first.bytes, BYTES as u32);
            client.clunk(reader.fid).unwrap();

            let fid = lookup(&mut client);
            let writer = client.open(fid, O_RDWR).unwrap();
            assert_eq!(client.shared_extent(writer, Some(writer)).unwrap(), first);
            assert_eq!(client.read(writer, 0, &mut [0]), Err(crate::ENOTSUP));
            client.clunk(writer.fid).unwrap();
        }
        server.tree_mut().typed_ram.as_mut().unwrap().backing.as_mut().unwrap().release().unwrap();
    }
}
