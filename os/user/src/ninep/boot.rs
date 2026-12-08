//! Dispatch between the boot filesystem exports in one authenticated session.
use core::cell::RefCell;

use super::{
    tmpfs::ExportNode, ArchiveExport, Create, DirectoryEntry, Qid,
    SetAttributes, StatFs, TmpExport, Tree,
};
use crate::{archive::BlockDevice, dirent::DT_DIR, stat::Stat, EBUSY, ENOENT, EXDEV};

mod host;
pub use host::{HostNodes, HostShare};
pub(super) use host::{HOST_DEVICE, HOST_QID, HOST_SUPER_MAGIC};
use host::HostNode;

mod cgroup;
use cgroup::{CgroupExport,CgroupNode};
pub(super) use cgroup::{CGROUP_DEVICE,CGROUP_MAGIC};
pub(super) fn proc_map_inode(path: u64) -> bool { path >> 48 == (PROC_QID | (1 << 48)) >> 48 }
pub(super) const fn cgroup_inode(path:u64)->bool{path>>40==cgroup::CGROUP_QID>>40}
mod proc;
pub use proc::ProcMapFile;
pub(super) use proc::{PID_NAMESPACE_INODE, USER_NAMESPACE_INODE, PROC_DEVICE, PROC_QID, PROC_SUPER_MAGIC};
use proc::{ProcExport, ProcNode, Snapshot, SnapshotRows};

const SYS_COOKIE:u64=(1<<62)+1;
const MOUNT_COOKIE: u64 = (1 << 62) + 2;
const PROC_ROOT_COOKIE: u64 = 1 << 62;

#[derive(Clone, Copy)]
pub enum BootNode<N> {
    Root(N),
    Tmp(ExportNode),
    Proc(ProcNode),
    Cgroup(CgroupNode),
    Host(HostNode),
}

/// The POSIX service is the sole caller of the boot endpoint. It applies
/// the individual process credentials before accessing these exports.
pub struct BootTrees<'a, A: Tree> {
    root: A,
    root_node: Option<A::Node>,
    host: Option<HostShare<'a>>,
    mount_parent: Option<Qid>,
    tmp: TmpExport<'a>,
    proc: ProcExport<'a>,
    cgroup:CgroupExport,
    case_insensitive: bool,
}

pub type BootExports<'a, D> = BootTrees<'a, ArchiveExport<'a, D>>;

impl<'a, D: BlockDevice> BootExports<'a, D> {
    pub const fn new(disk: D, ram: &'a mut [u8]) -> Self {
        Self::with_root(ArchiveExport::new(disk, 0, 0, &[]), ram)
    }
}

impl<'a, A: Tree> BootTrees<'a, A> {
    // Shared by the boot exports, including fids for temporary walks.
    pub const FID_CAPACITY: usize = super::server::MAX_FIDS;

    pub const fn with_root(root: A, ram: &'a mut [u8]) -> Self {
        Self {
            root,
            root_node: None,
            host: None,
            mount_parent: None,
            tmp: TmpExport::new(ram, 0, 0, &[]),
            proc: ProcExport(None),
            cgroup:CgroupExport::new(),
            case_insensitive: false,
        }
    }

    pub fn with_cgroups(mut self, control: fn(u32,u32,u32,u32)->Result<[u32;4],u32>)->Self{self.cgroup.install(control);self}

    pub fn with_host(mut self, host: Option<HostShare<'a>>) -> Self {
        self.host = host;
        self
    }

    fn is_root(&self, node: A::Node) -> bool {
        self.root_node.is_some_and(|root| self.root.qid(root).path == self.root.qid(node).path)
    }

    fn is_mount_parent(&self, node: A::Node) -> bool {
        self.mount_parent.is_some_and(|qid| self.root.qid(node).path == qid.path)
    }

    fn mount_parent(&mut self) -> Result<BootNode<A::Node>, u32> {
        if self.mount_parent.is_some() {
            self.root.walk(self.root_node.ok_or(ENOENT)?, b"mnt").map(BootNode::Root)
        } else {
            Ok(BootNode::Host(HostNode::Parent))
        }
    }

    pub const fn with_clock(mut self, clock: fn() -> Result<crate::stat::Timespec, u32>) -> Self {
        self.tmp.set_clock(clock);
        self
    }

    pub fn with_shared_tmpfs(mut self, ram: crate::SharedTmpRam) -> Result<Self, u32> {
        self.tmp.install_shared_ram(ram)?;
        Ok(self)
    }

    pub fn with_process_snapshot(
        mut self, snapshot: Snapshot, rows: &'a mut SnapshotRows, case_insensitive: bool,
        accounting: fn(u32) -> Result<dcpu32_os_abi::process::ProcessAccounting, u32>,
        map: fn(u32, u32) -> Result<[u32; 4], u32>, cmdline: fn(u32, u64, &mut [u8]) -> Result<usize, u32>,
        id_map: fn(u32, crate::process::IdMapOp<'_>) -> Result<[u32; 3], u32>,
        pid_namespace: fn(u32, u32) -> Result<u32, u32>, viewer: fn() -> Result<u32, u32>, memory: fn() -> Result<[u32; 2], u32>,
    ) -> Self {
        self.proc = ProcExport(Some(proc::ProcSources { files: None, descriptor_views: [(0,0,false);crate::process::MAX_TASKS], snapshot, accounting, rows: RefCell::new(rows), map: proc::MapSource::Basic(map), cmdline, id_map, pid_namespace, viewer, memory }));
        self.case_insensitive = case_insensitive;
        self
    }

    pub fn with_file_maps(mut self, files: &'a mut [ProcMapFile; dcpu32_os_abi::vm::FILE_MAPPING_SLOTS],
                         map: fn(u32, u32) -> Result<[u32; 6], u32>) -> Self {
        if let Some(proc) = self.proc.0.as_mut() {
            proc.map = proc::MapSource::Files(map);
            proc.files = Some(files);
        }
        self
    }

    fn has_proc_child(&self, node: A::Node) -> bool {
        self.proc.0.is_some() && self.is_root(node)
    }

    fn protect_mounts(&self, node: BootNode<A::Node>, name: &[u8]) -> Result<(), u32> {
        if self.cgroup.mounted() && matches!(node,BootNode::Root(id) if self.is_root(id)) && mount_name(name,b"sys",self.case_insensitive){return Err(EBUSY)}
        if self.host.is_some() && matches!(node, BootNode::Root(id) if
            (self.is_root(id) && mount_name(name, b"mnt", self.case_insensitive)) ||
            (self.is_mount_parent(id) && mount_name(name, b"host", self.case_insensitive))) {
            return Err(EBUSY);
        }
        if proc_name(name, self.case_insensitive) && matches!(node, BootNode::Root(id) if self.has_proc_child(id)) {
            return Err(EBUSY);
        }
        Ok(())
    }
}

fn mount_name(name: &[u8], expected: &[u8], insensitive: bool) -> bool {
    name == expected || (insensitive && name.eq_ignore_ascii_case(expected))
}

fn proc_name(name: &[u8], case_insensitive: bool) -> bool {
    name == b"proc" || (case_insensitive && name.eq_ignore_ascii_case(b"proc"))
}

macro_rules! visit {
    (ref $self:ident, $node:ident, $method:ident $(, $arg:expr)*) => {
        visit!(as_ref; $self, $node, $method $(, $arg)*)
    };
    ($self:ident, $node:ident, $method:ident $(, $arg:expr)*) => {
        visit!(as_mut; $self, $node, $method $(, $arg)*)
    };
    ($borrow:ident; $self:ident, $node:ident, $method:ident $(, $arg:expr)*) => {
        match $node {
            BootNode::Root(id) => $self.root.$method(id $(, $arg)*),
            BootNode::Tmp(id) => $self.tmp.$method(id $(, $arg)*),
            BootNode::Proc(id) => $self.proc.$method(id $(, $arg)*),
            BootNode::Cgroup(id) => $self.cgroup.$method(id $(, $arg)*),
            BootNode::Host(id) => $self.host.$borrow().expect("mounted host").$method(id $(, $arg)*),
        }
    };
}

macro_rules! remap {
    ($self:ident, $node:ident, $method:ident $(, $arg:expr)*) => {
        match $node {
            BootNode::Root(id) => $self.root.$method(id $(, $arg)*).map(BootNode::Root),
            BootNode::Tmp(id) => $self.tmp.$method(id $(, $arg)*).map(BootNode::Tmp),
            BootNode::Proc(id) => $self.proc.$method(id $(, $arg)*).map(BootNode::Proc),
            BootNode::Cgroup(id) => $self.cgroup.$method(id $(, $arg)*).map(BootNode::Cgroup),
            BootNode::Host(id) => $self.host.as_mut().expect("mounted host").$method(id $(, $arg)*).map(BootNode::Host),
        }
    };
}

impl<A: Tree> Tree for BootTrees<'_, A> {
    type Node = BootNode<A::Node>;

    fn attach(&mut self, user: &[u8], uid: u32, export: &[u8]) -> Result<Self::Node, u32> {
        if crate::tmpfs::TmpNode::for_export(export).is_some() {
            self.tmp.attach(user, uid, export).map(BootNode::Tmp)
        } else {
            let root = self.root.attach(user, uid, export)?;
            self.root_node = Some(root);
            if self.host.is_some() {
                self.mount_parent = match self.root.walk(root, b"mnt") {
                    Ok(node) => Some(self.root.qid(node)).filter(|qid| qid.kind & 0x80 != 0),
                    Err(ENOENT) => None,
                    Err(error) => return Err(error),
                };
            }
            Ok(BootNode::Root(root))
        }
    }

    fn walk(&mut self, parent: Self::Node, name: &[u8]) -> Result<Self::Node, u32> {
        match parent {
            BootNode::Root(id) if self.cgroup.mounted() && self.is_root(id) && mount_name(name,b"sys",self.case_insensitive)=>Ok(BootNode::Cgroup(CgroupNode::Sys)),
            BootNode::Cgroup(CgroupNode::Sys) if name==b".."=>self.root_node.map(BootNode::Root).ok_or(ENOENT),
            BootNode::Cgroup(id)=>self.cgroup.walk(id,name).map(BootNode::Cgroup),
            BootNode::Root(id) if self.host.is_some() && self.is_root(id) && mount_name(name, b"mnt", self.case_insensitive) => self.mount_parent(),
            BootNode::Root(id) if self.is_mount_parent(id) && mount_name(name, b"host", self.case_insensitive) => Ok(BootNode::Host(HostNode::ROOT)),
            BootNode::Host(HostNode::Parent) if name == b".." => self.root_node.map(BootNode::Root).ok_or(ENOENT),
            BootNode::Host(HostNode::ROOT) if name == b".." => self.mount_parent(),
            BootNode::Host(id) => self.host.as_mut().expect("mounted host").walk(id, name).map(BootNode::Host),
            BootNode::Root(id) if proc_name(name, self.case_insensitive) && self.has_proc_child(id) => {
                Ok(BootNode::Proc(ProcNode::Root))
            }
            BootNode::Root(id) => self.root.walk(id, name).map(BootNode::Root),
            BootNode::Tmp(id) => self.tmp.walk(id, name).map(BootNode::Tmp),
            BootNode::Proc(ProcNode::Root) if name == b".." => self.root_node.map(BootNode::Root).ok_or(ENOENT),
            BootNode::Proc(id) => self.proc.walk(id, name).map(BootNode::Proc),
        }
    }

    fn qid(&self, node: Self::Node) -> Qid {
        let mut qid = visit!(ref self, node, qid);
        // Qid.path identifies objects across the exports in the session.
        if matches!(node, BootNode::Tmp(_)) {
            qid.path |= 1 << 63;
        }
        qid
    }

    fn birth_time(&self, node: Self::Node) -> Option<crate::stat::Timespec> {
        visit!(ref self, node, birth_time)
    }

    fn stat(&self, node: Self::Node) -> Stat {
        visit!(ref self, node, stat)
    }

    fn link_count(&mut self, node: Self::Node) -> Result<Option<u32>, u32> {
        visit!(self, node, link_count)
    }

    fn host_watch(
        &mut self,
        node: Self::Node,
        watch: crate::linux_inotify::HostWatch,
        output: &mut [u8],
    ) -> Result<usize, u32> {
        let target = match node {
            BootNode::Host(n) => n,
            _ if watch.op != crate::linux_inotify::HostWatch::ADD => HostNode::ROOT,
            _ => return Err(crate::EXDEV),
        };
        self.host
            .as_mut()
            .ok_or(crate::ENODEV)?
            .host_watch(target, watch, output)
    }

    fn seek_region(&self, node: Self::Node, offset: u64, whence: u32) -> Result<u64, u32> {
        visit!(ref self, node, seek_region, offset, whence)
    }

    fn getattr(&self, node: Self::Node) -> Result<Stat, u32> {
        visit!(ref self, node, getattr)
    }

    fn stat_fs(&mut self, node: Self::Node) -> Result<StatFs, u32> {
        visit!(self, node, stat_fs)
    }

    fn boot_mount(&self, node: Self::Node) -> Result<(&[u8], bool), u32> {
        let BootNode::Root(node) = node else { return Err(crate::EINVAL); };
        let (member, _) = self.root.boot_mount(node)?;
        Ok((member, self.has_proc_child(node)))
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

    fn supports_allocation(&self, node: Self::Node) -> bool {
        visit!(ref self, node, supports_allocation)
    }

    fn read_link(&mut self, node: Self::Node, output: &mut [u8]) -> Result<usize, u32> {
        visit!(self, node, read_link, output)
    }

    fn open(&mut self, node: Self::Node, flags: u32) -> Result<(), u32> {
        visit!(self, node, open, flags)
    }

    fn open_io(&mut self, node: Self::Node, flags: u32, process: u32) -> Result<Self::Node, u32> {
        if let BootNode::Proc(node) = node {
            return self.proc.open_io(node, flags, process).map(BootNode::Proc);
        }
        self.open(node, flags)?;
        Ok(node)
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
        self.protect_mounts(node, request.name)?;
        remap!(self, node, create, request)
    }

    fn proc_mapping(&mut self, lease: u32, file: crate::filesystem::MapFileIdentity, name: &[u8]) -> Result<(), u32> {
        let slot = lease.checked_sub(1).ok_or(crate::EINVAL)? as usize;
        let sources = self.proc.0.as_mut().ok_or(ENOENT)?;
        sources.files.as_deref_mut().ok_or(crate::EOPNOTSUPP)?.get_mut(slot).ok_or(crate::EINVAL)?.set(file.device, file.inode, file.address, file.offset, name)
    }
    fn proc_fds(&mut self, pid:u32, mask:u32, exe:bool) -> Result<(),u32> {
        let slot=dcpu32_os_abi::task_slot(pid).ok_or(crate::EINVAL)?;
        let sources=self.proc.0.as_mut().ok_or(ENOENT)?;
        sources.descriptor_views[slot]=(pid,mask,exe);
        Ok(())
    }

    fn file_seals(&mut self, node: Self::Node, op: u32, arg: u32) -> Result<u32, u32> {
        visit!(self, node, file_seals, op, arg)
    }

    fn create_unnamed(&mut self, node: Self::Node, mode: u32, uid: u32, gid: u32) -> Result<Self::Node, u32> {
        match node {
            BootNode::Tmp(node) => self.tmp.create_unnamed(node, mode, uid, gid).map(BootNode::Tmp),
            _ => Err(crate::EOPNOTSUPP),
        }
    }

    fn unlink(&mut self, node: Self::Node, name: &[u8], directory: bool) -> Result<(), u32> {
        self.protect_mounts(node, name)?;
        visit!(self, node, unlink, name, directory)
    }

    fn mknod_socket(
        &mut self, node: Self::Node, name: &[u8], mode: u32, gid: u32,
    ) -> Result<Self::Node, u32> {
        self.protect_mounts(node, name)?;
        remap!(self, node, mknod_socket, name, mode, gid)
    }

    fn mknod_device(
        &mut self, node: Self::Node, name: &[u8], mode: u32, gid: u32, device: u32,
    ) -> Result<Self::Node, u32> {
        self.protect_mounts(node, name)?;
        remap!(self, node, mknod_device, name, mode, gid, device)
    }

    fn mknod_fifo(
        &mut self, node: Self::Node, name: &[u8], mode: u32, gid: u32,
    ) -> Result<Self::Node, u32> {
        self.protect_mounts(node, name)?;
        remap!(self, node, mknod_fifo, name, mode, gid)
    }

    fn symlink(&mut self, node: Self::Node, name: &[u8], target: &[u8], gid: u32) -> Result<Self::Node, u32> {
        self.protect_mounts(node, name)?;
        remap!(self, node, symlink, name, target, gid)
    }

    fn link(&mut self, directory: Self::Node, target: Self::Node, name: &[u8]) -> Result<(), u32> {
        self.protect_mounts(directory, name)?;
        match (directory, target) {
            (BootNode::Tmp(directory), BootNode::Tmp(target)) => self.tmp.link(directory, target, name),
            (BootNode::Root(directory), BootNode::Root(target)) => self.root.link(directory, target, name),
            (BootNode::Proc(directory), BootNode::Proc(target)) => self.proc.link(directory, target, name),
            _ => Err(EXDEV),
        }
    }

    fn rename(&mut self, old: (Self::Node, &[u8]), new: (Self::Node, &[u8])) -> Result<(), u32> {
        self.protect_mounts(old.0, old.1)?;
        self.protect_mounts(new.0, new.1)?;
        match (old, new) {
            ((BootNode::Tmp(old), from), (BootNode::Tmp(new), to)) => self.tmp.rename((old, from), (new, to)),
            ((BootNode::Root(old), from), (BootNode::Root(new), to)) => self.root.rename((old, from), (new, to)),
            ((BootNode::Proc(old), from), (BootNode::Proc(new), to)) => self.proc.rename((old, from), (new, to)),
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
            BootNode::Cgroup(id)=>self.cgroup.visit_directory(id,offset,emit),
            BootNode::Host(id) => self.host.as_mut().expect("mounted host").visit_directory(id, offset, emit),
            BootNode::Root(id) if (self.is_root(id)&&self.cgroup.mounted()) || self.has_proc_child(id) || (self.host.is_some() && (self.is_root(id) || self.is_mount_parent(id))) => {
                if offset == MOUNT_COOKIE { return Ok(()); }
                let sys=self.is_root(id)&&self.cgroup.mounted();
                let proc = self.has_proc_child(id);
                let is_parent = self.is_mount_parent(id);
                let mount = self.host.as_ref().and_then(|host| {
                    if is_parent {
                        Some((b"host".as_slice(), host.qid(HostNode::ROOT)))
                    } else if self.is_root(id) && self.mount_parent.is_none() {
                        Some((b"mnt".as_slice(), host.qid(HostNode::Parent)))
                    } else { None }
                });
                if offset < PROC_ROOT_COOKIE {
                    let mut stopped = false;
                    let insensitive = self.case_insensitive;
                    self.root.visit_directory(id, offset, |entry| {
                        if (sys && mount_name(entry.name,b"sys",insensitive)) || (proc && proc_name(entry.name, insensitive)) ||
                            mount.is_some_and(|(name, _)| mount_name(entry.name, name, insensitive)) { return true; }
                        stopped = !emit(entry);
                        !stopped
                    })?;
                    if stopped { return Ok(()); }
                    if proc && !emit(DirectoryEntry {
                        qid: self.proc.qid(ProcNode::Root), next: PROC_ROOT_COOKIE, kind: DT_DIR, name: b"proc",
                    }) { return Ok(()); }
                }
                if sys && offset < SYS_COOKIE && !emit(DirectoryEntry{qid:self.cgroup.qid(CgroupNode::Sys),next:SYS_COOKIE,kind:DT_DIR,name:b"sys"}){return Ok(())}
                if let Some((name, qid)) = mount {
                    emit(DirectoryEntry { qid, next: MOUNT_COOKIE, kind: DT_DIR, name });
                }
                Ok(())
            }
            BootNode::Root(id) => self.root.visit_directory(id, offset, emit),
            BootNode::Tmp(id) => self.tmp.visit_directory(id, offset, |mut entry| {
                entry.qid.path |= 1 << 63;
                emit(entry)
            }),
            BootNode::Proc(id) => self.proc.visit_directory(id, offset, emit),
        }
    }
}
