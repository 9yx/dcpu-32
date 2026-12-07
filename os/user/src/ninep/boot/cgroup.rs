//! Unified cgroup directories are named by the archive service. The kernel
//! authenticates the calling process and owns membership and resource limits.
use crate::allocator::Buffer;
use super::{Create, DirectoryEntry, Qid, StatFs, Tree};
use crate::{
    dirent::{DT_DIR, DT_REG},
    stat::{Stat, S_IFDIR, S_IFREG},
    EACCES, EBUSY, EEXIST, EINVAL, EISDIR, ENOENT, ENOTDIR, EROFS, O_ACCMODE, O_DIRECTORY,
    O_RDONLY,
};
use core::fmt::{self, Write};
use dcpu32_os_abi::cgroup::*;
pub(in crate::ninep) const CGROUP_QID: u64 = 1 << 57;
pub(in crate::ninep) const CGROUP_DEVICE: u32 = 8;
pub(in crate::ninep) const CGROUP_MAGIC: u32 = 0x63677270;
pub(super) type Control = fn(u32, u32, u32, u32) -> Result<[u32; 4], u32>;
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CgroupNode {
    Sys,
    Fs,
    Group(u32),
    File(u32, u8),
}
use CgroupNode::*;
#[derive(Clone, Copy)]
struct Entry {
    id: u32,
    parent: u32,
    len: u8,
    name: [u8; 63],
    enabled: u8,
}
impl Entry {
    const ROOT: Self = Self {
        id: 0,
        parent: 0,
        len: 0,
        name: [0; 63],
        enabled: 0,
    };
}
pub(super) struct CgroupExport {
    control: Option<Control>,
    root: Entry,
    entries: Buffer<Option<Entry>>,
}
const NAMES: [&[u8]; 7] = [
    b"cgroup.procs",
    b"cgroup.controllers",
    b"cgroup.subtree_control",
    b"cpu.max",
    b"cpu.stat",
    b"memory.max",
    b"memory.current",
];
struct Text {
    b: [u8; 384],
    len: usize,
}
impl Write for Text {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let end = self.len + s.len();
        self.b
            .get_mut(self.len..end)
            .ok_or(fmt::Error)?
            .copy_from_slice(s.as_bytes());
        self.len = end;
        Ok(())
    }
}
fn number(s: &[u8]) -> Result<u64, u32> {
    if s.is_empty() || !s.iter().all(u8::is_ascii_digit) {
        return Err(EINVAL);
    }
    s.iter().try_fold(0u64, |n, b| {
        n.checked_mul(10)
            .and_then(|n| n.checked_add((b - b'0') as u64))
            .ok_or(EINVAL)
    })
}
fn limit(t: &mut Text, n: u32, m: u64) {
    if n == MAX {
        let _ = t.write_str("max");
    } else {
        let _ = write!(t, "{}", n as u64 * m);
    }
}
impl CgroupExport {
    pub(super) const fn new() -> Self {
        Self {
            control: None,
            root: Entry::ROOT,
            entries: Buffer::new(),
        }
    }
    pub(super) fn install(&mut self, c: Control) {
        self.control = Some(c);
    }
    pub(super) fn mounted(&self) -> bool {
        self.control.is_some()
    }
    fn call(&self, op: u32, id: u32, a: u32, b: u32) -> Result<[u32; 4], u32> {
        self.control.ok_or(ENOENT)?(op, id, a, b)
    }
    fn entry(&self, id: u32) -> Result<&Entry, u32> {
        if id == 0 { return Ok(&self.root); }
        self.entries.iter().flatten().find(|e| e.id == id).ok_or(ENOENT)
    }
    fn available(&self, g: &Entry) -> Result<u8, u32> {
        if g.id == 0 {
            Ok(3)
        } else {
            Ok(self.entry(g.parent)?.enabled)
        }
    }
    fn visible(&self, id: u32, k: u8) -> Result<bool, u32> {
        let g = self.entry(id)?;
        let available = self.available(g)?;
        Ok(match k {
            0..=2 | 4 => true,
            3 => id != 0 && available & 1 != 0,
            5 | 6 => id != 0 && available & 2 != 0,
            _ => false,
        })
    }
    fn child(&self, id: u32, name: &[u8]) -> Option<u32> {
        self.entries
            .iter()
            .flatten()
            .find(|e| e.id != 0 && e.parent == id && &e.name[..e.len as usize] == name)
            .map(|e| e.id)
    }
    fn pid_iter(&self, id: u32, mut f: impl FnMut(u32)) -> Result<(), u32> {
        for i in (0..dcpu32_os_abi::MAX_TASKS).step_by(4) {
            for p in self.call(MEMBER, id, i as u32, 0)? {
                if p != 0 {
                    f(p)
                }
            }
        }
        Ok(())
    }
    fn text(&self, id: u32, k: u8) -> Result<Text, u32> {
        let g = self.entry(id)?;
        if !self.visible(id, k)? {
            return Err(ENOENT);
        }
        let mut t = Text {
            b: [0; 384],
            len: 0,
        };
        match k {
            0 => self.pid_iter(id, |p| {
                let _ = writeln!(t, "{p}");
            })?,
            1 | 2 => {
                let set = if k == 1 {
                    self.available(g)?
                } else {
                    g.enabled
                };
                let _ = t.write_str(match set {
                    0 => "\n",
                    1 => "cpu\n",
                    2 => "memory\n",
                    _ => "cpu memory\n",
                });
            }
            3 => {
                let [q, p, _, _] = self.call(CPU_GET, id, 0, 0)?;
                limit(&mut t, q, 1);
                let _ = writeln!(t, " {p}");
            }
            4 => {
                let [lo, hi, count, _] = self.call(CPU_STAT, id, 0, 0)?;
                let usage = (hi as u64) << 32 | lo as u64;
                let _ = writeln!(t, "usage_usec {usage}\nnr_throttled {count}");
            }
            5 | 6 => {
                let [max, current, _, _] = self.call(MEMORY_GET, id, 0, 0)?;
                limit(&mut t, if k == 5 { max } else { current }, 4096);
                let _ = t.write_str("\n");
            }
            _ => return Err(ENOENT),
        }
        Ok(t)
    }
    fn subtree(&mut self, id: u32, input: &[u8]) -> Result<(), u32> {
        let g = self.entry(id)?;
        let mut set = g.enabled;
        let available = self.available(g)?;
        for part in input
            .split(u8::is_ascii_whitespace)
            .filter(|s| !s.is_empty())
        {
            let bit = match part.get(1..) {
                Some(b"cpu") => 1,
                Some(b"memory") => 2,
                _ => return Err(EINVAL),
            };
            match part[0] {
                b'+' => set |= bit,
                b'-' => set &= !bit,
                _ => return Err(EINVAL),
            }
        }
        if set & !available != 0 {
            return Err(ENOENT);
        }
        if id != 0 && set != 0 {
            let mut member = false;
            self.pid_iter(id, |_| member = true)?;
            if member {
                return Err(EBUSY);
            }
        }
        if self
            .entries
            .iter()
            .flatten()
            .any(|e| e.id != id && e.parent == id && e.enabled & !set != 0)
        {
            return Err(EBUSY);
        }
        let disabled = g.enabled & !set;
        if disabled != 0 {
            for e in self
                .entries
                .iter()
                .flatten()
                .filter(|e| e.id != id && e.parent == id)
            {
                if disabled & 1 != 0 {
                    self.call(CPU_SET, e.id, MAX, 100_000)?;
                }
                if disabled & 2 != 0 {
                    self.call(MEMORY_SET, e.id, MAX, 0)?;
                }
            }
        }
        let group = if id == 0 {
            &mut self.root
        } else {
            self.entries.iter_mut().flatten().find(|e| e.id == id).ok_or(ENOENT)?
        };
        group.enabled = set;
        Ok(())
    }
}
impl Tree for CgroupExport {
    type Node = CgroupNode;
    fn attach(&mut self, _: &[u8], _: u32, _: &[u8]) -> Result<CgroupNode, u32> {
        if self.mounted() {
            Ok(Sys)
        } else {
            Err(ENOENT)
        }
    }
    fn walk(&mut self, n: CgroupNode, name: &[u8]) -> Result<CgroupNode, u32> {
        if name == b"." || name.is_empty() {
            return Ok(n);
        }
        match n {
            Sys if name == b"fs" => Ok(Fs),
            Fs if name == b".." => Ok(Sys),
            Fs if name == b"cgroup" => Ok(Group(0)),
            Group(0) if name == b".." => Ok(Fs),
            Group(id) => {
                let g = self.entry(id)?;
                if name == b".." {
                    return Ok(Group(g.parent));
                }
                if let Some(k) = NAMES.iter().position(|&n| n == name) {
                    return if self.visible(id, k as u8)? {
                        Ok(File(id, k as u8))
                    } else {
                        Err(ENOENT)
                    };
                }
                self.child(id, name).map(Group).ok_or(ENOENT)
            }
            File(..) => Err(ENOTDIR),
            _ => Err(ENOENT),
        }
    }
    fn qid(&self, n: CgroupNode) -> Qid {
        let x = match n {
            Sys => 0,
            Fs => 1,
            Group(id) => 16 + ((id as u64) << 4),
            File(id, k) => 17 + ((id as u64) << 4) + k as u64,
        };
        Qid::from_dirent(
            if matches!(n, File(..)) {
                DT_REG
            } else {
                DT_DIR
            },
            CGROUP_QID | x,
        )
    }
    fn stat(&self, n: CgroupNode) -> Stat {
        let mode = match n {
            File(_, 0 | 2 | 3 | 5) => S_IFREG | 0o644,
            File(..) => S_IFREG | 0o444,
            Group(_) => S_IFDIR | 0o755,
            _ => S_IFDIR | 0o555,
        };
        Stat::device(CGROUP_DEVICE, self.qid(n).path, mode)
    }
    fn stat_fs(&mut self, node: CgroupNode) -> Result<StatFs, u32> {
        Ok(StatFs {
            kind: if matches!(node, Sys | Fs) {super::super::placed::NAMESPACE_SUPER_MAGIC} else {CGROUP_MAGIC},
            block_size: 4096,
            blocks: 0,
            blocks_free: 0,
            blocks_available: 0,
            files: GROUPS as u64,
            files_free: (GROUPS - 1 - self.entries.iter().flatten().count()) as u64,
            id: CGROUP_DEVICE as u64,
            name_max: 63,
        })
    }
    fn read_link(&mut self, _: CgroupNode, _: &mut [u8]) -> Result<usize, u32> {
        Err(EINVAL)
    }
    fn open(&mut self, n: CgroupNode, flags: u32) -> Result<(), u32> {
        match n {
            File(id, k) => {
                if !self.visible(id, k)? {
                    return Err(ENOENT);
                }
                if flags & O_DIRECTORY != 0 {
                    return Err(ENOTDIR);
                }
                if flags & O_ACCMODE != O_RDONLY && !matches!(k, 0 | 2 | 3 | 5) {
                    return Err(EACCES);
                }
            }
            Group(id) => {
                self.entry(id)?;
                if flags & O_ACCMODE != O_RDONLY {
                    return Err(EISDIR);
                }
            }
            _ => {
                if flags & O_ACCMODE != O_RDONLY {
                    return Err(EISDIR);
                }
            }
        }
        Ok(())
    }
    fn read(&mut self, n: CgroupNode, off: u64, out: &mut [u8]) -> Result<usize, u32> {
        let File(g, k) = n else { return Err(EISDIR) };
        let t = self.text(g, k)?;
        let src = &t.b[off.min(t.len as u64) as usize..t.len];
        let used = out.len().min(src.len());
        out[..used].copy_from_slice(&src[..used]);
        Ok(used)
    }
    fn write(&mut self, n: CgroupNode, off: u64, input: &[u8]) -> Result<usize, u32> {
        let File(g, k) = n else { return Err(EISDIR) };
        if !self.visible(g, k)? {
            return Err(ENOENT);
        }
        if off != 0 || input.len() > 128 {
            return Err(EINVAL);
        }
        let s = input.trim_ascii();
        if s.is_empty() {
            return Err(EINVAL);
        }
        match k {
            0 => {
                if g != 0 && self.entry(g)?.enabled != 0 {
                    return Err(EBUSY);
                }
                let p = u32::try_from(number(s)?).map_err(|_| EINVAL)?;
                self.call(MOVE, g, p, 0)?;
            }
            2 => self.subtree(g, s)?,
            3 => {
                let mut parts = s.split(u8::is_ascii_whitespace).filter(|p| !p.is_empty());
                let q = parts.next().ok_or(EINVAL)?;
                let quota = if q == b"max" {
                    MAX
                } else {
                    u32::try_from(number(q)?).map_err(|_| EINVAL)?
                };
                let period = if let Some(p) = parts.next() {
                    u32::try_from(number(p)?).map_err(|_| EINVAL)?
                } else {
                    self.call(CPU_GET, g, 0, 0)?[1]
                };
                if parts.next().is_some() {
                    return Err(EINVAL);
                }
                self.call(CPU_SET, g, quota, period)?;
            }
            5 => {
                let pages = if s == b"max" {
                    MAX
                } else {
                    u32::try_from(number(s)?.div_ceil(4096)).map_err(|_| EINVAL)?
                };
                self.call(MEMORY_SET, g, pages, 0)?;
            }
            _ => return Err(EACCES),
        }
        Ok(input.len())
    }
    fn create(&mut self, n: CgroupNode, r: Create<'_>) -> Result<CgroupNode, u32> {
        let Group(id) = n else { return Err(EROFS) };
        self.entry(id)?;
        if r.flags.is_some() {
            return Err(EACCES);
        }
        if r.name.is_empty()
            || r.name.len() > 63
            || r.name.contains(&b'/')
            || r.name == b"."
            || r.name == b".."
        {
            return Err(EINVAL);
        }
        if NAMES.contains(&r.name) || self.child(id, r.name).is_some() {
            return Err(EEXIST);
        }
        let slot = if let Some(slot) = self.entries.iter().position(Option::is_none) {
            slot
        } else {
            if self.entries.len() >= GROUPS - 1 { return Err(crate::ENOSPC); }
            let slot = self.entries.len();
            self.entries.extend(&[None])?;
            slot
        };
        let new = self.call(CREATE, id, 0, 0)?[0];
        let mut e = Entry {
            id: new,
            parent: id,
            len: r.name.len() as u8,
            ..Entry::ROOT
        };
        e.name[..r.name.len()].copy_from_slice(r.name);
        self.entries[slot] = Some(e);
        Ok(Group(new))
    }
    fn unlink(&mut self, n: CgroupNode, name: &[u8], dir: bool) -> Result<(), u32> {
        let Group(id) = n else { return Err(EROFS) };
        self.entry(id)?;
        let child = self.child(id, name).ok_or(ENOENT)?;
        if !dir {
            return Err(EISDIR);
        }
        self.call(REMOVE, child, 0, 0)?;
        let entry = self.entries.iter_mut().find(|e| e.is_some_and(|e| e.id == child)).ok_or(ENOENT)?;
        *entry = None;
        Ok(())
    }
    fn visit_directory(
        &mut self,
        n: CgroupNode,
        offset: u64,
        mut emit: impl FnMut(DirectoryEntry<'_>) -> bool,
    ) -> Result<(), u32> {
        let mut show = |idx: u64, name: &[u8], node: CgroupNode| {
            idx < offset
                || emit(DirectoryEntry {
                    qid: self.qid(node),
                    next: idx + 1,
                    kind: if matches!(node, File(..)) {
                        DT_REG
                    } else {
                        DT_DIR
                    },
                    name,
                })
        };
        match n {
            Sys => {
                show(0, b"fs", Fs);
            }
            Fs => {
                show(0, b"cgroup", Group(0));
            }
            Group(id) => {
                self.entry(id)?;
                for (k, name) in NAMES.iter().enumerate() {
                    if self.visible(id, k as u8)? && !show(k as u64, name, File(id, k as u8)) {
                        return Ok(());
                    }
                }
                for (i, g) in self
                    .entries
                    .iter()
                    .enumerate()
                    .filter_map(|(i, e)| e.map(|g| (i, g)))
                {
                    if g.id != 0
                        && g.parent == id
                        && !show(
                            (NAMES.len() + i) as u64,
                            &g.name[..g.len as usize],
                            Group(g.id),
                        )
                    {
                        break;
                    }
                }
            }
            File(..) => return Err(ENOTDIR),
        }
        Ok(())
    }
}
