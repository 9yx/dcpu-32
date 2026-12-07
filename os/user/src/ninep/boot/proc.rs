//! Read-only process files backed by the authenticated kernel snapshot.

use core::{cell::RefCell, fmt::{self, Write}};

use dcpu32_os_abi::process::{id_map as ids, pid_namespace_file as pidns};
use crate::process::IdMapOp;
use super::{DirectoryEntry, Qid, Stat, StatFs, Tree};
use crate::{
    dirent::{DT_DIR, DT_REG, DT_LNK},
    process::{ProcessStatus, MAX_TASKS},
    stat::{S_IFDIR, S_IFREG, S_IFLNK},
    EINVAL, EIO, EISDIR, ENOENT, ENOTDIR, EROFS, O_ACCMODE, O_DIRECTORY, O_RDONLY, O_SEARCH, O_TRUNC,
};

pub(in super::super) const PROC_QID: u64 = 1 << 59;
pub(in super::super) const PID_NAMESPACE_INODE: u64 = PROC_QID | (1 << 50);
pub(in super::super) const USER_NAMESPACE_INODE: u64 = PROC_QID | (1 << 52);
pub(in super::super) const PROC_DEVICE: u32 = 6;
pub(in super::super) const PROC_SUPER_MAGIC: u32 = 0x9fa0;

pub(super) type Snapshot = fn(&mut [ProcessStatus], bool) -> Result<usize, u32>;
pub(super) type SnapshotRows = [ProcessStatus; MAX_TASKS];

#[derive(Clone, Copy)]
pub enum NamespaceKind { Pid, User }

impl NamespaceKind {
    fn name(self) -> &'static str {
        match self { Self::Pid => "pid", Self::User => "user" }
    }
    fn inode(self, namespace: u32) -> u64 {
        let tag = match self { Self::Pid => PID_NAMESPACE_INODE, Self::User => USER_NAMESPACE_INODE };
        tag | u64::from(namespace)
    }
    fn op(self, op: u32) -> u32 {
        match self { Self::Pid => op, Self::User => op | pidns::USER }
    }
}

#[derive(Clone, Copy)]
pub enum ProcNode {
    Root,
    Process(u32),
    FileDescriptors(u32),
    Descriptor(u32,u8),
    Executable(u32),
    Namespaces(u32),
    NetLink(u32),
    NetHandle(u32),
    MountLink(u32),
    MountHandle(u32),
    NamespaceLink(u32, NamespaceKind),
    NamespaceHandle { process: u32, namespace: u32, kind: NamespaceKind },
    UtsLink(u32),
    UtsHandle(u32),
    Status(u32),
    Maps(u32),
    Stat(u32),
    Cmdline(u32),
    IdMap(u32, u32, u32), // endpoint, kind, open handle (zero for a walked fid)
    SelfLink,
    CpuInfo,
    MemInfo,
}

#[derive(Clone, Copy)]
pub struct ProcMapFile {
    device: u32,
    inode: u64,
    address: u32,
    offset: u64,
    len: usize,
    name: [u8; crate::protocol::PATH_MAX + 10],
}

impl ProcMapFile {
    pub const EMPTY: Self = Self { device: 0, inode: 0, address: 0, offset: 0, len: 0, name: [0; crate::protocol::PATH_MAX + 10] };
    pub(super) fn set(&mut self, device: u32, inode: u64, address: u32, offset: u64, name: &[u8]) -> Result<(), u32> {
        self.name.get_mut(..name.len()).ok_or(crate::ENAMETOOLONG)?.copy_from_slice(name);
        self.device = device;
        self.inode = inode;
        self.address = address;
        self.offset = offset;
        self.len = name.len();
        Ok(())
    }
}

pub(super) enum MapSource {
    Basic(fn(u32, u32) -> Result<[u32; 4], u32>),
    Files(fn(u32, u32) -> Result<[u32; 6], u32>),
}

impl MapSource {
    fn next(&self, pid: u32, page: u32) -> Result<[u32; 6], u32> {
        match self {
            Self::Basic(map) => {
                let [start, end, flags, offset] = map(pid, page)?;
                Ok([start, end, flags, offset, 0, 0])
            }
            Self::Files(map) => map(pid, page),
        }
    }
}

pub(super) struct ProcSources<'a> {
    pub files: Option<&'a mut [ProcMapFile; dcpu32_os_abi::vm::FILE_MAPPING_SLOTS]>,
    pub descriptor_views: [(u32,u32,bool); MAX_TASKS],
    pub snapshot: Snapshot,
    pub accounting: fn(u32) -> Result<dcpu32_os_abi::process::ProcessAccounting, u32>,
    pub rows: RefCell<&'a mut SnapshotRows>,
    pub map: MapSource,
    pub cmdline: fn(u32, u64, &mut [u8]) -> Result<usize, u32>,
    pub pid_namespace: fn(u32, u32) -> Result<u32, u32>,
    pub id_map: fn(u32, IdMapOp<'_>) -> Result<[u32; 3], u32>,
    pub viewer: fn() -> Result<u32, u32>,
    pub memory: fn() -> Result<[u32; 2], u32>,
}

pub(super) struct ProcExport<'a>(pub(super) Option<ProcSources<'a>>);

const ROOT_FILES: &[(&[u8], ProcNode, u8)] = &[
    (b"self", ProcNode::SelfLink, DT_LNK),
    (b"cpuinfo", ProcNode::CpuInfo, DT_REG),
    (b"meminfo", ProcNode::MemInfo, DT_REG),
];

impl ProcExport<'_> {
    fn with_snapshot<T>(&self, local_ids: bool, visit: impl FnOnce(&mut [ProcessStatus]) -> Result<T, u32>) -> Result<T, u32> {
        let sources = self.0.as_ref().ok_or(ENOENT)?;
        let mut rows = sources.rows.borrow_mut();
        let count = (sources.snapshot)(rows.as_mut_slice(), local_ids)?;
        visit(rows.get_mut(..count).ok_or(EIO)?)
    }

    fn status(&self, pid: u32) -> Result<ProcessStatus, u32> {
        self.with_snapshot(false, |rows| rows.iter().copied().find(|row| row.endpoint == pid).ok_or(ENOENT))
    }

    fn descriptor_view(&self, pid: u32) -> Result<(u32,bool),u32> {
        let (owner,mask,exe)=self.0.as_ref().ok_or(ENOENT)?.descriptor_views[dcpu32_os_abi::task_slot(pid).ok_or(ENOENT)?];
        Ok(if owner == pid {(mask,exe)} else {(0,false)})
    }

    fn pid_namespace(&self, op: u32, id: u32) -> Result<u32, u32> {
        (self.0.as_ref().ok_or(ENOENT)?.pid_namespace)(op, id)
    }

    fn check(&self, node: ProcNode) -> Result<(), u32> {
        match node {
            ProcNode::Root | ProcNode::SelfLink | ProcNode::CpuInfo | ProcNode::MemInfo => Ok(()),
            ProcNode::NamespaceHandle { .. } => Ok(()),
            ProcNode::NamespaceLink(pid, _) => self.status(pid).map(|_| ()),
            ProcNode::Descriptor(pid,fd) => {
                self.status(pid)?;
                if self.descriptor_view(pid)?.0 & (1u32<<fd)!=0 {Ok(())} else {Err(ENOENT)}
            }
            ProcNode::Executable(pid) => {
                self.status(pid)?;
                if self.descriptor_view(pid)?.1 {Ok(())} else {Err(ENOENT)}
            }
            ProcNode::FileDescriptors(pid) | ProcNode::Process(pid) | ProcNode::Namespaces(pid) | ProcNode::NetLink(pid) | ProcNode::NetHandle(pid) | ProcNode::MountLink(pid) | ProcNode::MountHandle(pid) | ProcNode::UtsLink(pid) | ProcNode::UtsHandle(pid) | ProcNode::Status(pid) | ProcNode::IdMap(pid, _, _) | ProcNode::Cmdline(pid) | ProcNode::Maps(pid) | ProcNode::Stat(pid) => self.status(pid).map(|_| ()),
        }
    }
}

impl Tree for ProcExport<'_> {
    type Node = ProcNode;

    fn attach(&mut self, _user: &[u8], _uid: u32, export: &[u8]) -> Result<ProcNode, u32> {
        if self.0.is_some() && export.is_empty() { Ok(ProcNode::Root) } else { Err(ENOENT) }
    }

    fn walk(&mut self, node: ProcNode, name: &[u8]) -> Result<ProcNode, u32> {
        match node {
            ProcNode::Root => {
                if let Some((_, node, _)) = ROOT_FILES.iter().find(|e| e.0 == name) { return Ok(*node); }
                if !matches!(name.first(), Some(b'1'..=b'9')) || !name.iter().all(u8::is_ascii_digit) {
                    return Err(ENOENT);
                }
                let pid = core::str::from_utf8(name).map_err(|_| ENOENT)?.parse().map_err(|_| ENOENT)?;
                let endpoint = self.with_snapshot(false, |rows| rows.iter().find(|row| row.pid == pid)
                    .map(|row| row.endpoint).ok_or(ENOENT))?;
                Ok(ProcNode::Process(endpoint))
            }
            ProcNode::Process(pid) => {
                self.status(pid)?;
                match name {
                    b".." => Ok(ProcNode::Root),
                    b"fd" => Ok(ProcNode::FileDescriptors(pid)),
                    b"exe" => {let n=ProcNode::Executable(pid);self.check(n)?;Ok(n)},
                    b"ns" => Ok(ProcNode::Namespaces(pid)),
                    b"stat" => Ok(ProcNode::Stat(pid)),
                    b"maps" => Ok(ProcNode::Maps(pid)),
                    b"setgroups" => Ok(ProcNode::IdMap(pid, ids::SETGROUPS, 0)),
                    b"uid_map" => Ok(ProcNode::IdMap(pid, ids::UID, 0)),
                    b"gid_map" => Ok(ProcNode::IdMap(pid, ids::GID, 0)),
                    b"cmdline" => Ok(ProcNode::Cmdline(pid)),
                    b"status" => Ok(ProcNode::Status(pid)),
                    _ => Err(ENOENT),
                }
            }
            ProcNode::FileDescriptors(pid) => {
                if name==b".." {return Ok(ProcNode::Process(pid))}
                if name.is_empty() || (name.len()>1 && name[0]==b'0') || !name.iter().all(u8::is_ascii_digit) {return Err(ENOENT)}
                let fd=core::str::from_utf8(name).ok().and_then(|n|n.parse::<u8>().ok()).filter(|&n|n<32).ok_or(ENOENT)?;
                let node=ProcNode::Descriptor(pid,fd);
                self.check(node)?;Ok(node)
            }
            ProcNode::Namespaces(pid) => {
                self.status(pid)?;
                for kind in [NamespaceKind::Pid, NamespaceKind::User] {
                    let prefix = kind.name().as_bytes();
                    if name == prefix { return Ok(ProcNode::NamespaceLink(pid, kind)); }
                    if let Some(number) = name.strip_prefix(prefix).and_then(|s| s.strip_prefix(b":[")).and_then(|s| s.strip_suffix(b"]")) {
                        let ns = self.pid_namespace(kind.op(pidns::LOOKUP), pid)?;
                        let parsed = core::str::from_utf8(number).ok().and_then(|text| text.parse::<u64>().ok());
                        if number.first().is_none_or(|b| !matches!(b, b'1'..=b'9')) || parsed != Some(kind.inode(ns)) { return Err(ENOENT); }
                        return Ok(ProcNode::NamespaceHandle { process: pid, namespace: ns, kind });
                    }
                }
                match name { b".." => Ok(ProcNode::Process(pid)), b"net" => Ok(ProcNode::NetLink(pid)), b".net-handle" => Ok(ProcNode::NetHandle(pid)), b"mnt" => Ok(ProcNode::MountLink(pid)), b".mnt-handle" => Ok(ProcNode::MountHandle(pid)), b"uts" => Ok(ProcNode::UtsLink(pid)), b".uts-handle" => Ok(ProcNode::UtsHandle(pid)), _ => Err(ENOENT) }
            }
            other => { self.check(other)?; Err(ENOTDIR) }
        }
    }

    fn qid(&self, node: ProcNode) -> Qid {
        let (kind, path) = match node {
            ProcNode::Root => (DT_DIR, 0),
            ProcNode::FileDescriptors(pid) => (DT_DIR, (1<<41) | u64::from(pid)),
            ProcNode::Descriptor(pid,fd) => (DT_LNK, (1<<42) | u64::from(fd)<<32 | u64::from(pid)),
            ProcNode::Executable(pid) => (DT_LNK, (1<<43) | u64::from(pid)),
            ProcNode::Namespaces(pid) => (DT_DIR, (1 << 38) | u64::from(pid)),
            ProcNode::NetLink(pid) => (DT_LNK, (1 << 46) | u64::from(pid)),
            ProcNode::NetHandle(pid) => (DT_REG, (1 << 47) | u64::from(pid)),
            ProcNode::MountLink(pid) => (DT_LNK, (1 << 44) | u64::from(pid)),
            ProcNode::MountHandle(pid) => (DT_REG, (1 << 45) | u64::from(pid)),
            ProcNode::NamespaceLink(pid, kind) => {
                let tag = match kind { NamespaceKind::Pid => 1 << 49, NamespaceKind::User => 1 << 51 };
                (DT_LNK, tag | u64::from(pid))
            }
            ProcNode::NamespaceHandle { namespace, kind, .. } => (DT_REG, kind.inode(namespace)),
            ProcNode::UtsLink(pid) => (DT_LNK, (1 << 39) | u64::from(pid)),
            ProcNode::UtsHandle(pid) => (DT_REG, (1 << 40) | u64::from(pid)),
            ProcNode::IdMap(pid, kind, _) => (DT_REG, (1 << 48) | (u64::from(kind) << 32) | u64::from(pid)),
            ProcNode::Stat(pid) => (DT_REG, (1 << 37) | u64::from(pid)),
            ProcNode::Maps(pid) => (DT_REG, (1 << 36) | u64::from(pid)),
            ProcNode::Cmdline(pid) => (DT_REG, (1 << 35) | u64::from(pid)),
            ProcNode::SelfLink => (DT_LNK, 1 << 34),
            ProcNode::CpuInfo => (DT_REG, (1 << 34) + 1),
            ProcNode::MemInfo => (DT_REG, (1 << 34) + 2),
            ProcNode::Process(pid) => (DT_DIR, u64::from(pid) << 1),
            ProcNode::Status(pid) => (DT_REG, (u64::from(pid) << 1) | 1),
        };
        Qid::from_dirent(kind, PROC_QID | path)
    }

    fn stat(&self, node: ProcNode) -> Stat {
        let mode = match node {
            ProcNode::Descriptor(..) | ProcNode::Executable(_) | ProcNode::SelfLink | ProcNode::NamespaceLink(..) | ProcNode::UtsLink(_) | ProcNode::NetLink(_) | ProcNode::MountLink(_) => S_IFLNK | 0o777,
            ProcNode::Root | ProcNode::Process(_) | ProcNode::FileDescriptors(_) | ProcNode::Namespaces(_) => S_IFDIR | 0o555,
            ProcNode::IdMap(..) => S_IFREG | 0o644,
            _ => S_IFREG | 0o444,
        };
        Stat::device(PROC_DEVICE, self.qid(node).path, mode)
    }

    fn getattr(&self, node: ProcNode) -> Result<Stat, u32> {
        if let ProcNode::IdMap(pid, _, _) = node {
            let row = self.status(pid)?;
            let mut stat = self.stat(node);
            stat.st_uid = row.euid;
            stat.st_gid = row.egid;
            return Ok(stat);
        }
        if let ProcNode::Namespaces(pid) | ProcNode::FileDescriptors(pid) = node {
            let row=self.status(pid)?;
            let mut stat=self.stat(node);
            stat.st_mode=S_IFDIR|0o500;
            stat.st_uid=row.euid; stat.st_gid=row.egid;
            return Ok(stat);
        }
        self.check(node)?;
        Ok(self.stat(node))
    }

    fn stat_fs(&mut self, node: ProcNode) -> Result<StatFs, u32> {
        self.check(node)?;
        Ok(StatFs {
            kind: PROC_SUPER_MAGIC, block_size: 4096, blocks: 0, blocks_free: 0, blocks_available: 0,
            files: 0, files_free: 0, id: u64::from(PROC_DEVICE), name_max: 10,
        })
    }

    fn read_link(&mut self, node: ProcNode, output: &mut [u8]) -> Result<usize, u32> {
        self.check(node)?;
        if let ProcNode::NamespaceLink(pid, kind) = node {
            let inode = kind.inode(self.pid_namespace(kind.op(pidns::LOOKUP), pid)?);
            let mut buffer = [0; 32];
            let mut writer = Bytes(&mut buffer);
            write!(writer, "{}:[{inode}]", kind.name()).map_err(|_| EIO)?;
            let n = output.len().min(32 - writer.0.len());
            output[..n].copy_from_slice(&buffer[..n]);
            return Ok(n);
        }
        if matches!(node, ProcNode::UtsLink(_) | ProcNode::NetLink(_) | ProcNode::MountLink(_)) {
            let target = if matches!(node, ProcNode::NetLink(_)) { b".net-handle" } else if matches!(node, ProcNode::MountLink(_)) { b".mnt-handle" } else { b".uts-handle" };
            let n=output.len().min(target.len()); output[..n].copy_from_slice(&target[..n]); return Ok(n);
        }
        if !matches!(node, ProcNode::SelfLink) { return Err(EINVAL); }
        let pid = (self.0.as_ref().ok_or(ENOENT)?.viewer)()?;
        let mut name = [0; 10];
        let mut writer = Bytes(&mut name);
        write!(writer, "{pid}").map_err(|_| EIO)?;
        let count = output.len().min(10 - writer.0.len());
        output[..count].copy_from_slice(&name[..count]);
        Ok(count)
    }

    fn open(&mut self, node: ProcNode, flags: u32) -> Result<(), u32> {
        self.check(node)?;
        let directory = matches!(node, ProcNode::Root | ProcNode::Process(_) | ProcNode::FileDescriptors(_) | ProcNode::Namespaces(_));
        if !directory && flags & (O_DIRECTORY | O_SEARCH) != 0 {
            return Err(ENOTDIR);
        }
        if matches!(node, ProcNode::IdMap(..)) { return Ok(()); }
        if flags & O_TRUNC != 0 || !matches!(flags & O_ACCMODE, O_RDONLY | O_SEARCH) {
            return Err(EROFS);
        }
        Ok(())
    }

    fn open_io(&mut self, node: ProcNode, flags: u32, _process: u32) -> Result<ProcNode, u32> {
        self.open(node, flags)?;
        if let ProcNode::NamespaceHandle { process, namespace, kind } = node {
            let opened = self.pid_namespace(kind.op(pidns::OPEN), process)?;
            if opened != namespace {
                self.pid_namespace(kind.op(pidns::CLOSE), opened)?;
                return Err(ENOENT);
            }
        }
        if let ProcNode::IdMap(pid, kind, _) = node {
            let [handle, _, _] = (self.0.as_ref().ok_or(ENOENT)?.id_map)(pid, IdMapOp::Open(kind))?;
            return Ok(ProcNode::IdMap(pid, kind, handle));
        }
        Ok(node)
    }

    fn close(&mut self, node: ProcNode) {
        if let ProcNode::NamespaceHandle { namespace, kind, .. } = node {
            let _ = self.pid_namespace(kind.op(pidns::CLOSE), namespace);
        }
        if let (ProcNode::IdMap(_, _, handle), Some(source)) = (node, self.0.as_ref()) {
            let _ = (source.id_map)(handle, IdMapOp::Close);
        }
    }

    fn write(&mut self, node: ProcNode, offset: u64, input: &[u8]) -> Result<usize, u32> {
        let ProcNode::IdMap(_, kind, handle) = node else { return Err(EROFS) };
        if offset != 0 || input.is_empty() || input.len() >= dcpu32_os_abi::vm::PAGE_SIZE as usize { return Err(EINVAL); }
        let map = self.0.as_ref().ok_or(ENOENT)?.id_map;
        if kind == ids::SETGROUPS {
            let allow = match input.trim_ascii_end() { b"allow" => true, b"deny" => false, _ => return Err(EINVAL) };
            map(handle, IdMapOp::SetGroups(allow))?;
        } else {
            let text = core::str::from_utf8(input).map_err(|_| EINVAL)?;
            let mut ranges = [[0; 3]; ids::MAX_EXTENTS];
            let mut count = 0;
            for line in text.split_terminator('\n') {
                let row = ranges.get_mut(count).ok_or(EINVAL)?;
                let mut fields = line.split_ascii_whitespace();
                for word in row {
                    *word = fields.next().ok_or(EINVAL)?.parse::<u32>().map_err(|_| EINVAL)?;
                }
                if fields.next().is_some() { return Err(EINVAL); }
                count += 1;
            }
            map(handle, IdMapOp::Write(&ranges[..count]))?;
        }
        Ok(input.len())
    }

    fn read(&mut self, node: ProcNode, offset: u64, output: &mut [u8]) -> Result<usize, u32> {

        if let ProcNode::IdMap(_, kind, handle) = node {
            let map = self.0.as_ref().ok_or(ENOENT)?.id_map;
            if kind == ids::SETGROUPS {
                let [allow, _, _] = map(handle, IdMapOp::Read(0))?;
                let text: &[u8] = if allow == 0 { b"deny\n" } else { b"allow\n" };
                let bytes = &text[offset.min(text.len() as u64) as usize..];
                let count = bytes.len().min(output.len());
                output[..count].copy_from_slice(&bytes[..count]);
                return Ok(count);
            }
            let mut skip = offset;
            let mut copied = 0;
            let mut index = 0;
            while copied < output.len() {
                let [inside, outside, count] = map(handle, IdMapOp::Read(index))
                    .map_err(|error| if error == crate::ESRCH { ENOENT } else { error })?;
                if count == 0 { break; }
                let mut line = [0; 33];
                let mut writer = Bytes(&mut line);
                writeln!(writer, "{inside:10} {outside:10} {count:10}").map_err(|_| EIO)?;
                let start = skip.min(line.len() as u64) as usize;
                skip -= start as u64;
                let n = (line.len() - start).min(output.len() - copied);
                output[copied..copied + n].copy_from_slice(&line[start..start + n]);
                copied += n;
                index += 1;
            }
            return Ok(copied);
        }
        if let ProcNode::Maps(pid) = node {
            let sources = self.0.as_ref().ok_or(ENOENT)?;
            let mut page = 0;
            let mut skip = offset;
            let mut copied = 0;
            while copied < output.len() {
                let [start, end, flags, low, lease, high] = sources.map.next(pid, page)
                    .map_err(|e| if e == crate::ESRCH { ENOENT } else { e })?;
                if end == 0 { break; }
                if start < page || end <= start { return Err(EIO); }
                page = end;
                let backing = lease.checked_sub(1).and_then(|i| sources.files.as_ref()?.get(i as usize));
                let (dev, ino) = backing.map_or((0, 0), |f| (f.device, f.inode));
                let raw = u64::from(low) | (u64::from(high) << 32);
                let file_offset = match backing {
                    Some(file) if flags & 8 == 0 => raw.checked_sub(u64::from(file.address))
                        .and_then(|v| v.checked_add(file.offset)).ok_or(EIO)?,
                    _ => raw,
                };
                let mut line = [0; 128];
                let mut writer = Bytes(&mut line);
                let bytes = u64::from(dcpu32_os_abi::vm::PAGE_SIZE);
                write!(writer, "{:08x}-{:08x} {}{}{}{} {file_offset:08x} {:02x}:{:02x} {ino}",
                         u64::from(start) * bytes, u64::from(end) * bytes,
                         if flags & 1 != 0 { 'r' } else { '-' }, if flags & 2 != 0 { 'w' } else { '-' },
                         if flags & 4 != 0 { 'x' } else { '-' }, if flags & 8 != 0 { 's' } else { 'p' },
                         (dev >> 8) & 0xfff, (dev & 0xff) | ((dev >> 12) & 0xfff00)).map_err(|_| EIO)?;
                let len = 128 - writer.0.len();
                let mut emit = |part: &[u8]| {
                    let from = skip.min(part.len() as u64) as usize;
                    skip -= from as u64;
                    let count = (part.len() - from).min(output.len() - copied);
                    output[copied..copied + count].copy_from_slice(&part[from..from + count]);
                    copied += count;
                };
                emit(&line[..len]);
                if let Some(file) = backing.filter(|f| f.len != 0) {
                    emit(b" ");
                    for (i, part) in file.name[..file.len].split(|&c| c == b'\n').enumerate() {
                        if i != 0 { emit(br"\012"); }
                        emit(part);
                    }
                }
                emit(b"\n");
            }
            return Ok(copied);
        }
        if let ProcNode::Cmdline(pid) = node {
            return (self.0.as_ref().ok_or(ENOENT)?.cmdline)(pid, offset, output)
                .map_err(|e| if e == crate::ESRCH { ENOENT } else { e });
        }
        let mut bytes = [0; 768];
        let length = {
            let capacity = bytes.len();
            let mut writer = Bytes(&mut bytes);
            match node {
                ProcNode::Stat(pid) => {
                    let row = self.status(pid)?;
                    let accounting = (self.0.as_ref().ok_or(ENOENT)?.accounting)(pid)
                        .map_err(|error| if error == crate::ESRCH { ENOENT } else { error })?;
                    render_stat(&mut writer, row, accounting)
                }
                ProcNode::Status(pid) => {
                    let row = self.with_snapshot(true, |rows| rows.iter().copied()
                        .find(|row| row.endpoint == pid).ok_or(ENOENT))?;
                    render_status(&mut writer, row)
                }
                ProcNode::CpuInfo => writer.write_str("processor\t: 0\nmodel name\t: DCPU-32\n"),
                ProcNode::MemInfo => {
                    let [total, free] = (self.0.as_ref().ok_or(ENOENT)?.memory)()?;
                    let kib = dcpu32_os_abi::vm::PAGE_SIZE / 1024;
                    write!(writer, "MemTotal: {total:8} kB\nMemFree:  {free:8} kB\n",
                           total = total * kib, free = free * kib)
                }
                ProcNode::SelfLink | ProcNode::NamespaceLink(..) | ProcNode::NamespaceHandle { .. } | ProcNode::UtsLink(_) | ProcNode::UtsHandle(_) | ProcNode::NetLink(_) | ProcNode::MountLink(_) | ProcNode::NetHandle(_) | ProcNode::MountHandle(_) => return Err(EINVAL),
                dir => { self.check(dir)?; return Err(EISDIR); }
            }.map_err(|_| EIO)?;
            capacity - writer.0.len()
        };
        let start = offset.min(length as u64) as usize;
        let count = output.len().min(length - start);
        output[..count].copy_from_slice(&bytes[start..start + count]);
        Ok(count)
    }

    fn visit_directory(&mut self, node: ProcNode, offset: u64, mut emit: impl FnMut(DirectoryEntry<'_>) -> bool) -> Result<(), u32> {
        match node {
            ProcNode::Root => self.with_snapshot(false, |rows| {
                rows.sort_unstable_by_key(|row| row.pid);
                for row in rows.iter().filter(|row| u64::from(row.pid) > offset) {
                    let mut name = [0; 10];
                    let mut writer = Bytes(&mut name);
                    write!(writer, "{}", row.pid).map_err(|_| EIO)?;
                    let length = 10 - writer.0.len();
                    if !emit(DirectoryEntry {
                        qid: self.qid(ProcNode::Process(row.endpoint)), next: u64::from(row.pid),
                        kind: DT_DIR, name: &name[..length],
                    }) {
                        return Ok(());
                    }
                }
                for (i, &(name, node, kind)) in ROOT_FILES.iter().enumerate() {
                    let next = (1u64 << 32) + i as u64;
                    if next > offset && !emit(DirectoryEntry { qid: self.qid(node), next, kind, name }) { break; }
                }
                Ok(())
            })?,
            ProcNode::Process(pid) => {
                self.status(pid)?;
                for (i, (child, name)) in [(ProcNode::Status(pid), b"status".as_slice()),
                                          (ProcNode::Cmdline(pid), b"cmdline"), (ProcNode::Maps(pid), b"maps"), (ProcNode::Stat(pid), b"stat"), (ProcNode::Namespaces(pid), b"ns"), (ProcNode::FileDescriptors(pid), b"fd"), (ProcNode::Executable(pid), b"exe"), (ProcNode::IdMap(pid, ids::UID, 0), b"uid_map"),
                                          (ProcNode::IdMap(pid, ids::GID, 0), b"gid_map"), (ProcNode::IdMap(pid, ids::SETGROUPS, 0), b"setgroups")].into_iter().enumerate() {
                    let next = i as u64 + 1;
                    if matches!(child,ProcNode::Executable(_)) && !self.descriptor_view(pid)?.1 {continue}
                    if next > offset && !emit(DirectoryEntry { qid: self.qid(child), next, kind: match child { ProcNode::Namespaces(_)|ProcNode::FileDescriptors(_)=>DT_DIR,ProcNode::Executable(_)=>DT_LNK,_=>DT_REG }, name }) { break; }
                }
            }
            ProcNode::FileDescriptors(pid) => {
                self.status(pid)?;
                let (mask,_) = self.descriptor_view(pid)?;
                for fd in 0u8..32 {
                    let next=u64::from(fd)+1;
                    if next<=offset || mask&(1<<fd)==0 {continue}
                    let mut name=[0u8;2];let mut writer=Bytes(&mut name);
                    write!(writer,"{fd}").map_err(|_|EIO)?;
                    let n=2-writer.0.len();
                    if !emit(DirectoryEntry{qid:self.qid(ProcNode::Descriptor(pid,fd)),next,kind:DT_LNK,name:&name[..n]}){break}
                }
            }
            ProcNode::Namespaces(pid) => {
                self.status(pid)?;
                if offset == 0 && !emit(DirectoryEntry{qid:self.qid(ProcNode::UtsLink(pid)), next:1,kind:DT_LNK,name:b"uts"}) { return Ok(()); }
                if offset < 2 && !emit(DirectoryEntry{qid:self.qid(ProcNode::MountLink(pid)), next:2,kind:DT_LNK,name:b"mnt"}) { return Ok(()); }
                if offset < 3 && !emit(DirectoryEntry{qid:self.qid(ProcNode::NetLink(pid)), next:3,kind:DT_LNK,name:b"net"}) { return Ok(()); }
                for (next, kind) in [(4, NamespaceKind::Pid), (5, NamespaceKind::User)] {
                    if offset < next && !emit(DirectoryEntry { qid: self.qid(ProcNode::NamespaceLink(pid, kind)),
                        next, kind: DT_LNK, name: kind.name().as_bytes() }) { break; }
                }
            }
            other => { self.check(other)?; return Err(ENOTDIR); }
        }
        Ok(())
    }
}

fn render_stat(output: &mut impl Write, row: ProcessStatus, usage: dcpu32_os_abi::process::ProcessAccounting) -> fmt::Result {
    use dcpu32_os_abi::{CLK_TCK, RLIM_INFINITY, signal::SIGCHLD, vm::PAGE_SIZE};
    write!(output, "{} (", row.pid)?;
    for byte in row.command.into_iter().take_while(|&b| b != 0) {
        output.write_char(if byte.is_ascii() { char::from(byte) } else { '?' })?;
    }
    write!(output, ") {}", char::from(row.state))?;
    // Indices follow the Linux field numbers. Unavailable counters stay zero.
    let mut field = [0i64; 53];
    field[4..9].copy_from_slice(&[row.parent.into(), row.pgid.into(), row.sid.into(),
                                  usage.terminal.into(), usage.foreground.into()]);
    let ticks = |micros: u64| (micros / (1_000_000 / CLK_TCK as u64)) as i64;
    field[9] = usage.task_flags.into();
    field[10..12].copy_from_slice(&usage.minor_faults.map(i64::from));
    field[14..18].copy_from_slice(&usage.cpu_micros.map(ticks));
    field[18] = if usage.policy == 0 { 20 + i64::from(row.nice) } else { -1 - i64::from(usage.rt_priority) };
    field[19] = row.nice.into();
    field[20] = usage.threads.into();
    field[22] = ticks(usage.start_micros);
    field[23] = i64::from(usage.mapped_pages) * i64::from(PAGE_SIZE);
    field[24] = usage.resident_pages.into();
    field[25] = RLIM_INFINITY.into();
    field[26] = usage.image.code_start.into();
    field[27] = usage.image.code_end.into();
    field[45] = usage.image.data_start.into();
    field[46] = usage.image.data_end.into();
    field[28] = usage.stack_start.into();
    field[31..35].copy_from_slice(&usage.signal_masks.map(|bits| i64::from(bits & 0x7fff_ffff)));
    field[35] = usage.wchan.into();
    field[38] = SIGCHLD.into();
    field[40] = usage.rt_priority.into();
    field[41] = usage.policy.into();
    field[48] = usage.argv[0].into();
    field[49] = field[48] + i64::from(usage.argv[1]);
    field[50] = field[49];
    field[51] = field[50] + i64::from(usage.env_bytes);
    field[52] = usage.exit_code.into();
    for value in &field[4..] { write!(output, " {value}")?; }
    writeln!(output)
}

fn render_status(output: &mut impl Write, row: ProcessStatus) -> fmt::Result {
    output.write_str("Name:\t")?;
    for byte in row.command.into_iter().take_while(|&byte| byte != 0) {
        output.write_char(if byte.is_ascii_graphic() || byte == b' ' { char::from(byte) } else { '?' })?;
    }
    write!(output, "\nState:\t{}\nPid:\t{}\nPPid:\t{}\nPgid:\t{}\nSid:\t{}\nUid:\t{}\t{}\nGid:\t{}\t{}\nNice:\t{}\n",
        char::from(row.state), row.pid, row.parent, row.pgid, row.sid,
        row.uid, row.euid, row.gid, row.egid, row.nice,
    )
}

struct Bytes<'a>(&'a mut [u8]);

impl Write for Bytes<'_> {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let (head, rest) = core::mem::take(&mut self.0).split_at_mut_checked(text.len()).ok_or(fmt::Error)?;
        head.copy_from_slice(text.as_bytes());
        self.0 = rest;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proc_fids_keep_the_endpoint_when_another_view_reuses_the_local_pid() {
        let mut rows = [ProcessStatus::EMPTY; MAX_TASKS];
        let mut tree = ProcExport(Some(ProcSources {
            rows: RefCell::new(&mut rows), files: None, descriptor_views: [(0, 0, false); MAX_TASKS],
            snapshot: |rows, _| {
                rows[0] = ProcessStatus { pid: 1, endpoint: 8, ..ProcessStatus::EMPTY };
                Ok(1)
            },
            pid_namespace: |_, _| unreachable!(), id_map: |_, _| unreachable!(), viewer: || Ok(1), accounting: |_| unreachable!(), map: MapSource::Basic(|_, _| unreachable!()),
            cmdline: |_, _, _| unreachable!(), memory: || unreachable!(),
        }));
        let original = tree.walk(ProcNode::Root, b"1").unwrap();
        let original_qid = tree.qid(original).path;
        tree.visit_directory(ProcNode::Root, 0, |entry| {
            assert_eq!(entry.name, b"1");
            assert_eq!(entry.qid.path, original_qid);
            false
        }).unwrap();
        tree.0.as_mut().unwrap().snapshot = |rows, _| {
            rows[0] = ProcessStatus { pid: 1, endpoint: 9, ..ProcessStatus::EMPTY };
            Ok(1)
        };
        assert!(matches!(tree.walk(original, b"status"), Err(ENOENT)));
        let replacement = tree.walk(ProcNode::Root, b"1").unwrap();
        assert_ne!(tree.qid(replacement).path, original_qid);
        assert!(matches!(tree.walk(replacement, b"status"), Ok(ProcNode::Status(9))));
    }

    #[test]
    fn id_map_read_spans_ranges_and_keeps_uid_and_gid_distinct() {
        let mut rows = [ProcessStatus::EMPTY; MAX_TASKS];
        let mut tree = ProcExport(Some(ProcSources {
            rows: RefCell::new(&mut rows), files: None, descriptor_views: [(0, 0, false); MAX_TASKS],
            snapshot: |_, _| unreachable!(), viewer: || unreachable!(), accounting: |_| unreachable!(),
            map: MapSource::Basic(|_, _| unreachable!()), cmdline: |_, _, _| unreachable!(),
            memory: || unreachable!(), pid_namespace: |_, _| unreachable!(), id_map: |handle, op| {
                let IdMapOp::Read(index) = op else { unreachable!() };
                let groups = handle == 8;
                Ok(match (groups, index) {
                    (false, 0) => [0, 1000, 1],
                    (false, 1) => [20, 2000, 12],
                    (true, 0) => [1, 21, 4],
                    _ => [0; 3],
                })
            },
        }));
        let mut out = [0; 35];
        assert_eq!(tree.read(ProcNode::IdMap(17, ids::UID, 7), 31, &mut out), Ok(35));
        assert_eq!(&out, b"1\n        20       2000         12\n");
        assert_eq!(tree.read(ProcNode::IdMap(17, ids::GID, 8), 11, &mut out), Ok(22));
        assert_eq!(&out[..22], b"        21          4\n");
        assert_eq!(tree.read(ProcNode::IdMap(17, ids::GID, 8), u64::MAX, &mut out), Ok(0));
    }

    #[test]
    fn a_command_name_cannot_inject_status_fields() {
        let mut bytes = [0; 256];
        let length = {
            let mut writer = Bytes(&mut bytes);
            render_status(&mut writer, ProcessStatus {
                command: dcpu32_os_abi::process::command_name(b"test\nUid:\t0\r\x1b\xff"),
                uid: 1000, euid: 1000, state: b'S', ..ProcessStatus::EMPTY
            }).unwrap();
            256 - writer.0.len()
        };
        let text = core::str::from_utf8(&bytes[..length]).unwrap();
        assert_eq!(text.lines().next(), Some("Name:\ttest?Uid:?0???"));
        let mut ids = text.lines().filter(|line| line.starts_with("Uid:"));
        assert_eq!(ids.next(), Some("Uid:\t1000\t1000"));
        assert_eq!(ids.next(), None);
    }
}
