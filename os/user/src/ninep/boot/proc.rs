//! Read-only process files backed by the authenticated kernel snapshot.

use core::{cell::RefCell, fmt::{self, Write}};

use super::{DirectoryEntry, Qid, Stat, StatFs, Tree};
use crate::{
    dirent::{DT_DIR, DT_REG},
    process::{ProcessStatus, MAX_TASKS},
    stat::{S_IFDIR, S_IFREG},
    EINVAL, EIO, EISDIR, ENOENT, ENOTDIR, EROFS, O_ACCMODE, O_DIRECTORY, O_RDONLY, O_SEARCH, O_TRUNC,
};

pub(in super::super) const PROC_QID: u64 = 1 << 59;
pub(in super::super) const PROC_DEVICE: u32 = 6;
pub(in super::super) const PROC_SUPER_MAGIC: u32 = 0x9fa0;

pub(super) type Snapshot = fn(&mut [ProcessStatus]) -> Result<usize, u32>;
pub(super) type SnapshotRows = [ProcessStatus; MAX_TASKS];

#[derive(Clone, Copy)]
pub enum ProcNode {
    Root,
    Process(u32),
    Status(u32),
}

pub(super) struct ProcExport<'a>(
    pub(super) Option<(Snapshot, RefCell<&'a mut SnapshotRows>)>,
);

impl ProcExport<'_> {
    fn with_snapshot<T>(&self, visit: impl FnOnce(&mut [ProcessStatus]) -> Result<T, u32>) -> Result<T, u32> {
        let (snapshot, rows) = self.0.as_ref().ok_or(ENOENT)?;
        let mut rows = rows.borrow_mut();
        let count = snapshot(rows.as_mut_slice())?;
        visit(rows.get_mut(..count).ok_or(EIO)?)
    }

    fn status(&self, pid: u32) -> Result<ProcessStatus, u32> {
        self.with_snapshot(|rows| rows.iter().copied().find(|row| row.pid == pid).ok_or(ENOENT))
    }

    fn check(&self, node: ProcNode) -> Result<(), u32> {
        match node {
            ProcNode::Root => Ok(()),
            ProcNode::Process(pid) | ProcNode::Status(pid) => self.status(pid).map(|_| ()),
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
                if !matches!(name.first(), Some(b'1'..=b'9')) || !name.iter().all(u8::is_ascii_digit) {
                    return Err(ENOENT);
                }
                let pid = core::str::from_utf8(name).map_err(|_| ENOENT)?.parse().map_err(|_| ENOENT)?;
                self.status(pid)?;
                Ok(ProcNode::Process(pid))
            }
            ProcNode::Process(pid) => {
                self.status(pid)?;
                match name {
                    b".." => Ok(ProcNode::Root),
                    b"status" => Ok(ProcNode::Status(pid)),
                    _ => Err(ENOENT),
                }
            }
            ProcNode::Status(pid) => {
                self.status(pid)?;
                Err(ENOTDIR)
            }
        }
    }

    fn qid(&self, node: ProcNode) -> Qid {
        let (kind, path) = match node {
            ProcNode::Root => (DT_DIR, 0),
            ProcNode::Process(pid) => (DT_DIR, u64::from(pid) << 1),
            ProcNode::Status(pid) => (DT_REG, (u64::from(pid) << 1) | 1),
        };
        Qid::from_dirent(kind, PROC_QID | path)
    }

    fn stat(&self, node: ProcNode) -> Stat {
        let mode = if matches!(node, ProcNode::Status(_)) { S_IFREG | 0o444 } else { S_IFDIR | 0o555 };
        Stat::device(PROC_DEVICE, self.qid(node).path, mode)
    }

    fn getattr(&self, node: ProcNode) -> Result<Stat, u32> {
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

    fn read_link(&mut self, node: ProcNode, _output: &mut [u8]) -> Result<usize, u32> {
        self.check(node)?;
        Err(EINVAL)
    }

    fn open(&mut self, node: ProcNode, flags: u32) -> Result<(), u32> {
        self.check(node)?;
        let directory = !matches!(node, ProcNode::Status(_));
        if !directory && flags & (O_DIRECTORY | O_SEARCH) != 0 {
            return Err(ENOTDIR);
        }
        if flags & O_TRUNC != 0 || !matches!(flags & O_ACCMODE, O_RDONLY | O_SEARCH) {
            return Err(EROFS);
        }
        Ok(())
    }

    fn read(&mut self, node: ProcNode, offset: u64, output: &mut [u8]) -> Result<usize, u32> {
        let ProcNode::Status(pid) = node else {
            self.check(node)?;
            return Err(EISDIR);
        };
        let mut bytes = [0; 256];
        let length = {
            let capacity = bytes.len();
            let mut writer = Bytes(&mut bytes);
            render_status(&mut writer, self.status(pid)?).map_err(|_| EIO)?;
            capacity - writer.0.len()
        };
        let start = offset.min(length as u64) as usize;
        let count = output.len().min(length - start);
        output[..count].copy_from_slice(&bytes[start..start + count]);
        Ok(count)
    }

    fn visit_directory(&mut self, node: ProcNode, offset: u64, mut emit: impl FnMut(DirectoryEntry<'_>) -> bool) -> Result<(), u32> {
        match node {
            ProcNode::Root => self.with_snapshot(|rows| {
                rows.sort_unstable_by_key(|row| row.pid);
                for row in rows.iter().filter(|row| u64::from(row.pid) > offset) {
                    let mut name = [0; 10];
                    let mut writer = Bytes(&mut name);
                    write!(writer, "{}", row.pid).map_err(|_| EIO)?;
                    let length = 10 - writer.0.len();
                    if !emit(DirectoryEntry {
                        qid: self.qid(ProcNode::Process(row.pid)), next: u64::from(row.pid),
                        kind: DT_DIR, name: &name[..length],
                    }) {
                        break;
                    }
                }
                Ok(())
            })?,
            ProcNode::Process(pid) => {
                self.status(pid)?;
                if offset == 0 {
                    emit(DirectoryEntry { qid: self.qid(ProcNode::Status(pid)), next: 1, kind: DT_REG, name: b"status" });
                }
            }
            ProcNode::Status(pid) => {
                self.status(pid)?;
                return Err(ENOTDIR);
            }
        }
        Ok(())
    }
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
