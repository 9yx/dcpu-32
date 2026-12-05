//! POSIX-owned targets behind the generation-tagged links exported by procfs.
use super::*;
use crate::descriptors::OPEN_MAX;
use dcpu32_os_abi::MAX_TASKS;

#[derive(Clone, Copy)]
pub(crate) enum Target {
    Missing,
    Tmp(TmpNode),
    Remote(RemoteHandle),
    Console,
    Pipe(usize),
    Socket(usize),
    Anonymous(&'static [u8]),
}
impl Target {
    pub(crate) fn file(node: Node) -> Self {
        if let Some(h) = node.remote_handle() {
            return Self::Remote(h);
        }
        if let Node::Tmp(t, _) = node {
            return Self::Tmp(t);
        }
        Self::Missing
    }
}
#[derive(Clone, Copy)]
pub(crate) struct Row {
    pub tid: u32,
    pub allowed: bool,
    pub mask: u32,
    pub fds: [Target; OPEN_MAX],
    pub exe: Target,
}
impl Row {
    pub(crate) const EMPTY: Self = Self {
        tid: 0,
        allowed: false,
        mask: 0,
        fds: [Target::Missing; OPEN_MAX],
        exe: Target::Missing,
    };
}
pub(crate) struct ProcLinks {
    pub current: bool,
    pub rows: [Row; MAX_TASKS],
    pub pipe_owner: [(u32, u32); crate::pipe::PIPES],
    published: [(u32, u32, bool); MAX_TASKS],
    names: [Option<Name>; NAMES],
    mapped: [Option<(Target, MapFileIdentity)>; dcpu32_os_abi::vm::FILE_MAPPING_SLOTS],
    dirty_maps: u64,
}
impl ProcLinks {
    pub const fn new() -> Self {
        Self {
            pipe_owner: [(0, 0); crate::pipe::PIPES],
            names: [None; NAMES],
            mapped: [None; dcpu32_os_abi::vm::FILE_MAPPING_SLOTS],
            dirty_maps: 0,
            current: false,
            rows: [Row::EMPTY; MAX_TASKS],
            published: [(0, 0, false); MAX_TASKS],
        }
    }
    pub(super) fn has_names(&self) -> bool {
        self.names.iter().any(Option::is_some)
    }
    fn row(&self, pid: u32) -> Result<&Row, u32> {
        if !self.current {
            return Err(EACCES);
        }
        let row = &self.rows[dcpu32_os_abi::task_slot(pid).ok_or(ENOENT)?];
        if row.tid != pid {
            return Err(ENOENT);
        }
        if !row.allowed {
            return Err(EACCES);
        }
        Ok(row)
    }
}
impl<D: BlockDevice> FileSystem<'_, D> {
    pub(crate) fn record_mapping(&mut self, lease: u32, node: Node, identity: MapFileIdentity) {
        let slot = (lease - 1) as usize;
        self.proc_links.mapped[slot] = Some((Target::file(node), identity));
        self.proc_links.dirty_maps |= 1 << slot;
        let _ = self.publish_map_names();
    }

    pub(crate) fn forget_mapping(&mut self, lease: u32) {
        let slot = (lease - 1) as usize;
        self.proc_links.mapped[slot] = None;
        self.proc_links.dirty_maps &= !(1 << slot);
    }

    pub(super) fn publish_map_names(&mut self) -> Result<(), u32> {
        while self.proc_links.dirty_maps != 0 {
            let slot = self.proc_links.dirty_maps.trailing_zeros() as usize;
            if let Some((target, file)) = self.proc_links.mapped[slot] {
                let mut name = [0; crate::protocol::PATH_MAX + 10];
                let count = self.proc_readlink(target, &mut name).unwrap_or(0);
                if let Some(port) = self.remote.as_deref_mut() {
                    port.proc_mapping(slot as u32 + 1, file, &name[..count])?;
                }
            }
            self.proc_links.dirty_maps &= !(1 << slot);
        }
        Ok(())
    }

    fn changed_map_names(&mut self, changed: &[bool; NAMES]) {
        if !changed.contains(&true) { return; }
        for (slot, map) in self.proc_links.mapped.iter().enumerate() {
            if map.and_then(|(target, _)| target.slot()).is_some_and(|id| changed[id]) {
                self.proc_links.dirty_maps |= 1 << slot;
            }
        }
        let _ = self.publish_map_names();
    }

    pub(crate) fn proc_target(&mut self, node: Node) -> Result<Option<Target>, u32> {
        let Node::Remote(stat, _) = node else {
            return Ok(None);
        };
        let Some((pid, fd)) = crate::ninep::proc_magic(stat) else {
            return Ok(None);
        };
        let row = self.proc_links.row(pid)?;
        let target = fd.map_or(row.exe, |n| row.fds[n]);
        if matches!(target, Target::Missing) {
            return Err(ENOENT);
        }
        Ok(Some(target))
    }
    pub(crate) fn proc_node(&mut self, target: Target) -> Result<Node, u32> {
        match target {
            Target::Tmp(t) => Ok(Node::temporary(t)),
            Target::Remote(h) => self
                .mount_at(h.mount())?
                .stat_open(h)?
                .map(|s| Node::Remote(s, Some(h)))
                .ok_or(ENOENT),
            Target::Console => self.console_node()?.ok_or(crate::ENODEV),
            Target::Pipe(i) => {
                let mut s = Stat::device(3, i as u64 + 1, S_IFIFO | 0o600);
                (s.st_uid, s.st_gid) = self.proc_links.pipe_owner[i];
                Ok(Node::Remote(s, None))
            }
            Target::Socket(i) => Ok(Node::Remote(
                Stat::device(5, i as u64 + 1, S_IFSOCK | 0o600),
                None,
            )),
            _ => Err(ENXIO),
        }
    }
    pub(crate) fn publish_proc(&mut self, pid: u32, check_access: bool) -> Result<(), u32> {
        if !self.proc_links.current {
            return Err(EACCES);
        }
        let slot = dcpu32_os_abi::task_slot(pid).ok_or(ENOENT)?;
        let row = &self.proc_links.rows[slot];
        if check_access && row.tid == pid && !row.allowed {
            return Err(EACCES);
        }
        let record = (
            pid,
            if row.tid == pid { row.mask } else { 0 },
            row.tid == pid && !matches!(row.exe, Target::Missing),
        );
        if self.proc_links.published[slot] != record {
            if let Some(port) = self.remote.as_deref_mut() {
                port.proc_fds(record.0, record.1, record.2)?;
            }
            self.proc_links.published[slot] = record;
        }
        Ok(())
    }
    pub(super) fn proc_path(&mut self, path: &[u8]) -> Result<(), u32> {
        let Some(tail) = path.strip_prefix(b"proc/") else {
            return Ok(());
        };
        let mut parts = tail.split(|&b| b == b'/');
        let Some(pid) = parts
            .next()
            .and_then(|v| core::str::from_utf8(v).ok()?.parse().ok())
        else {
            return Ok(());
        };
        let next = parts.next();
        if next == Some(b"maps") { self.publish_map_names()?; }
        if let Some(b"fd" | b"exe") = next {
            self.publish_proc(pid, true)?;
        }
        Ok(())
    }
    pub(super) fn proc_child(&mut self, node: Node, name: &[u8]) -> Result<(), u32> {
        if let Node::Remote(s, _) = node {
            if let Some(pid) = crate::ninep::proc_fd_dir(s) {
                return self.publish_proc(pid, true);
            }
            if matches!(name, b"fd" | b"exe") {
                if let Some(pid) = crate::ninep::proc_directory_pid(s) {
                    return self.publish_proc(pid, true);
                }
            }
        }
        Ok(())
    }
}

const NAMES: usize = super::REMOTE_MOUNTS * 32 + crate::tmpfs::NODES + 4;
#[derive(Clone, Copy)]
struct Name {
    text: crate::pathname::AbsolutePath,
    deleted: bool,
}
impl Target {
    fn slot(self) -> Option<usize> {
        match self {
            Self::Tmp(t) => Some(super::REMOTE_MOUNTS * 32 + t.0),
            Self::Remote(h) => Some(h.mount() * 32 + h.index()),
            _ => None,
        }
    }
}
impl<D: BlockDevice> FileSystem<'_, D> {
    fn proc_member(&mut self, entry: &ResolvedEntry<'_>) -> Option<crate::pathname::AbsolutePath> {
        if let ResolvedEntry::Path(p) = entry {
            return Some(p.path);
        }
        let (_, parent, _, name) = entry.parts();
        let mut bytes = [0; crate::protocol::ABSOLUTE_MEMBER_MAX];
        let path = self.directory_path(parent, &mut bytes).ok()?;
        let mut full = crate::pathname::AbsolutePath::from_member(path);
        full.push(name.basename().ok()?).ok()?;
        Some(full)
    }
    pub(crate) fn proc_opened(&mut self, entry: &ResolvedEntry<'_>, node: Node) {
        let Some(slot) = Target::file(node).slot() else {
            return;
        };
        self.proc_links.names[slot] = match entry {
            ResolvedEntry::Path(p) if p.magic.is_some() => p
                .magic
                .and_then(Target::slot)
                .and_then(|i| self.proc_links.names[i]),
            _ => self.proc_member(entry).map(|path| Name {
                text: path,
                deleted: false,
            }),
        };
    }
    pub(crate) fn proc_memfd(&mut self, node: Node, label: &[u8]) {
        let Some(slot) = Target::file(node).slot() else {
            return;
        };
        let mut path = [0; crate::memfd::NAME_MAX + 6];
        path[..6].copy_from_slice(b"memfd:");
        path[6..6 + label.len()].copy_from_slice(label);
        self.proc_links.names[slot] = Some(Name {
            text: crate::pathname::AbsolutePath::from_member(&path[..6 + label.len()]),
            deleted: true,
        });
    }
    pub(super) fn proc_remove_name(&mut self, entry: &ResolvedEntry<'_>) {
        let Some(path) = self.proc_member(entry) else {
            return;
        };
        let mut changed = [false; NAMES];
        for (index, entry) in self.proc_links.names.iter_mut().enumerate() {
            let Some(n) = entry else { continue };
            if !n.deleted && n.text.member() == path.member() {
                changed[index] = true;
                n.deleted = true;
            }
        }
        self.changed_map_names(&changed);
    }
    pub(super) fn proc_move_name(&mut self, source: &ResolvedEntry<'_>, dest: &ResolvedEntry<'_>) {
        let (Some(a), Some(b)) = (self.proc_member(source), self.proc_member(dest)) else {
            return;
        };
        let mut bytes = [0; crate::protocol::ABSOLUTE_MEMBER_MAX];
        if a.member() == b.member() {
            return;
        }
        let mut changed = [false; NAMES];
        for (index, entry) in self.proc_links.names.iter_mut().enumerate() {
            let Some(n) = entry else { continue };
            if n.deleted {
                continue;
            }
            if n.text.member() == b.member() {
                changed[index] = true;
                n.deleted = true;
                continue;
            }
            if let Some(rest) = n
                .text
                .member()
                .strip_prefix(a.member())
                .filter(|rest| rest.is_empty() || rest.starts_with(b"/"))
            {
                let len = b.member().len() + rest.len();
                if len > bytes.len() {
                    continue;
                }
                bytes[..b.member().len()].copy_from_slice(b.member());
                bytes[b.member().len()..len].copy_from_slice(rest);
                changed[index] = true;
                n.text = crate::pathname::AbsolutePath::from_member(&bytes[..len]);
            }
        }
        self.changed_map_names(&changed);
    }
    pub(crate) fn proc_readlink(
        &mut self,
        target: Target,
        output: &mut [u8],
    ) -> Result<usize, u32> {
        let mut count = 0;
        let mut copy = |s: &[u8]| {
            let n = s.len().min(output.len() - count);
            output[count..count + n].copy_from_slice(&s[..n]);
            count += n;
        };
        match target {
            Target::Pipe(i) | Target::Socket(i) => {
                copy(if matches!(target, Target::Pipe(_)) {
                    b"pipe:["
                } else {
                    b"socket:["
                });
                let mut n = i + 1;
                let mut digits = [0; 10];
                let mut k = digits.len();
                loop {
                    k -= 1;
                    digits[k] = b'0' + (n % 10) as u8;
                    n /= 10;
                    if n == 0 {
                        break;
                    }
                }
                copy(&digits[k..]);
                copy(b"]");
            }
            Target::Console => copy(b"/dev/console"),
            Target::Anonymous(name) => copy(name),
            other => {
                let name = self.proc_links.names[other.slot().ok_or(ENOENT)?]
                    .as_ref()
                    .ok_or(ENOENT)?;
                copy(b"/");
                copy(name.text.member());
                if name.deleted {
                    copy(b" (deleted)");
                }
            }
        }
        Ok(count)
    }
}
