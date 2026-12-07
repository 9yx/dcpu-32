//! Read-only host filesystem reached through a second, independent 9P session.
use super::super::{Client, DirectoryEntry, Fid, Opened, Qid, StatFs, Tree, Walk};
use crate::{
    dirent::DT_DIR,
    stat::{Stat, S_IFDIR},
    EBADF, EINVAL, EIO, EISDIR, EMFILE, ENOENT, ENOTDIR, EOVERFLOW, EROFS, O_ACCMODE, O_DIRECTORY,
    O_RDONLY, O_SEARCH, O_TRUNC,
};
use core::cell::RefCell;

pub(in crate::ninep) const HOST_QID: u64 = 1 << 58;
pub(in crate::ninep) const HOST_DEVICE: u32 = 7;
pub(in crate::ninep) const HOST_SUPER_MAGIC: u32 = 0x0102_1997;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum HostNode {
    Parent,
    Entry(u8),
}

impl HostNode {
    pub(super) const ROOT: Self = Self::Entry(0);
}

#[derive(Clone, Copy)]
struct Held {
    fid: Fid,
    qid: Qid,
    refs: usize,
    opened: Option<Opened>,
    opens: usize,
}

/// One entry per live archive fid, plus the mount root and in-progress walks.
pub struct HostNodes([Option<Held>; 99]);
impl HostNodes {
    pub const fn new() -> Self {
        Self([None; 99])
    }
}

type Exchange = fn(&mut [u8], usize) -> Result<usize, u32>;
pub struct HostShare<'a> {
    client: RefCell<Client<'a, Exchange>>,
    nodes: &'a mut HostNodes,
    pending: Option<usize>,
}

fn mounted(mut qid: Qid) -> Result<Qid, u32> {
    if qid.path >= HOST_QID - 1 {
        return Err(EOVERFLOW);
    }
    qid.path |= HOST_QID;
    Ok(qid)
}

impl<'a> HostShare<'a> {
    pub fn connect(
        frame: &'a mut [u8],
        exchange: Exchange,
        nodes: &'a mut HostNodes,
    ) -> Result<Self, u32> {
        let mut client = Client::new(frame, exchange);
        client.negotiate()?;
        let (fid, root) = client.attach(0, b"root", b"")?;
        if root.kind & 0x80 == 0 {
            return Err(ENOTDIR);
        }
        nodes.0[0] = Some(Held {
            fid,
            qid: mounted(root)?,
            refs: 1,
            opened: None,
            opens: 0,
        });
        Ok(Self {
            nodes,
            client: RefCell::new(client),
            pending: None,
        })
    }

    pub(super) fn host_watch(
        &mut self,
        node: HostNode,
        watch: crate::linux_inotify::HostWatch,
        output: &mut [u8],
    ) -> Result<usize, u32> {
        let fid = self.held(node)?.fid;
        self.client.get_mut().host_watch(fid, watch, output)
    }

    fn held(&self, node: HostNode) -> Result<Held, u32> {
        match node {
            HostNode::Parent => Err(EISDIR),
            HostNode::Entry(id) => self.nodes.0[id as usize].ok_or(EBADF),
        }
    }

    fn discard(&mut self, slot: usize) {
        if let Some(old) = self.nodes.0[slot].take() {
            let _ = self.client.get_mut().clunk(old.fid);
        }
    }

    fn clear_pending(&mut self) {
        if let Some(slot) = self.pending.take() {
            self.discard(slot);
        }
    }
}

impl Tree for HostShare<'_> {
    type Node = HostNode;

    fn attach(&mut self, _: &[u8], _: u32, _: &[u8]) -> Result<HostNode, u32> {
        Ok(HostNode::ROOT)
    }

    fn walk(&mut self, node: HostNode, name: &[u8]) -> Result<HostNode, u32> {
        if node == HostNode::Parent {
            return if name == b"host" {
                Ok(HostNode::ROOT)
            } else {
                Err(ENOENT)
            };
        }
        let src = self.held(node)?.fid;
        let result = self.client.get_mut().walk(src, &[name]);
        // The local session retains the last component of a successful walk.
        // Intermediate components may be dropped once the next walk has finished.
        self.clear_pending();
        let Walk::Complete {
            fid,
            qid: Some(qid),
        } = result?
        else {
            return Err(ENOENT);
        };
        let acquired = (|| {
            let qid = mounted(qid)?;
            if qid.path == self.qid(HostNode::ROOT).path {
                return Ok(HostNode::ROOT);
            }
            let slot = self
                .nodes
                .0
                .iter()
                .position(Option::is_none)
                .ok_or(EMFILE)?;
            self.nodes.0[slot] = Some(Held {
                fid,
                qid,
                refs: 0,
                opened: None,
                opens: 0,
            });
            self.pending = Some(slot);
            Ok(HostNode::Entry(slot as u8))
        })();
        if !matches!(acquired, Ok(HostNode::Entry(id)) if id != 0) {
            let _ = self.client.get_mut().clunk(fid);
        }
        acquired
    }

    fn qid(&self, node: HostNode) -> Qid {
        match node {
            HostNode::Parent => Qid::from_dirent(DT_DIR, HOST_QID * 2 - 1),
            HostNode::Entry(id) => self.nodes.0[id as usize].expect("live host node").qid,
        }
    }

    fn stat(&self, node: HostNode) -> Stat {
        let qid = self.qid(node);
        let mode = if qid.kind & 0x80 != 0 {
            S_IFDIR | 0o555
        } else {
            crate::stat::S_IFREG | 0o444
        };
        Stat::device(HOST_DEVICE, qid.path, mode)
    }

    fn getattr(&self, node: HostNode) -> Result<Stat, u32> {
        if node == HostNode::Parent {
            return Ok(self.stat(node));
        }
        let held = self.held(node)?;
        let (qid, mut stat) = self.client.borrow_mut().getattr(held.fid, HOST_DEVICE)?;
        if mounted(qid)?.path != held.qid.path {
            return Err(EIO);
        }
        stat.st_ino = held.qid.path;
        stat.st_mode &= !0o6222;
        Ok(stat)
    }

    fn stat_fs(&mut self, node: HostNode) -> Result<StatFs, u32> {
        if node != HostNode::Parent {
            self.held(node)?;
        }
        Ok(StatFs {
            kind: HOST_SUPER_MAGIC,
            block_size: 4096,
            blocks: 0,
            blocks_free: 0,
            blocks_available: 0,
            files: 0,
            files_free: 0,
            id: HOST_DEVICE.into(),
            name_max: crate::dirent::NAME_MAX as u32,
        })
    }

    fn read_link(&mut self, node: HostNode, output: &mut [u8]) -> Result<usize, u32> {
        if node == HostNode::Parent {
            return Err(EINVAL);
        }
        let fid = self.held(node)?.fid;
        self.client.get_mut().read_link(fid, output)
    }

    fn open(&mut self, node: HostNode, flags: u32) -> Result<(), u32> {
        if flags & O_TRUNC != 0 || !matches!(flags & O_ACCMODE, O_RDONLY | O_SEARCH) {
            return Err(EROFS);
        }
        if flags & (O_SEARCH | O_DIRECTORY) != 0 && self.qid(node).kind & 0x80 == 0 {
            return Err(ENOTDIR);
        }
        let HostNode::Entry(id) = node else {
            return Ok(());
        };
        let held = self.nodes.0[id as usize].as_mut().ok_or(EBADF)?;
        if held.opened.is_none() {
            let client = self.client.get_mut();
            let Walk::Complete { fid, .. } = client.walk(held.fid, &[])? else {
                return Err(EIO);
            };
            match client.open(fid, O_RDONLY) {
                Ok(opened) => held.opened = Some(opened),
                Err(error) => {
                    let _ = client.clunk(fid);
                    return Err(error);
                }
            }
        }
        held.opens += 1;
        Ok(())
    }

    fn read(&mut self, node: HostNode, offset: u64, output: &mut [u8]) -> Result<usize, u32> {
        let opened = self.held(node)?.opened.ok_or(EBADF)?;
        self.client.get_mut().read(opened, offset, output)
    }

    fn visit_directory(
        &mut self,
        node: HostNode,
        mut offset: u64,
        mut emit: impl FnMut(DirectoryEntry<'_>) -> bool,
    ) -> Result<(), u32> {
        if node == HostNode::Parent {
            if offset == 0 {
                emit(DirectoryEntry {
                    qid: self.qid(HostNode::ROOT),
                    next: 1,
                    kind: DT_DIR,
                    name: b"host",
                });
            }
            return Ok(());
        }
        let opened = self.held(node)?.opened.ok_or(EBADF)?;
        let mut progress = super::super::client::DirectoryProgress::new(offset);
        loop {
            let mut page = self
                .client
                .get_mut()
                .read_directory(opened, offset, usize::MAX)?;
            let mut any = false;
            while let Some(mut item) = page.next_entry()? {
                if item.next == 0 || item.next == offset {
                    return Err(EIO);
                }
                offset = item.next;
                any = true;
                item.qid = mounted(item.qid)?;
                if !emit(item) {
                    return Ok(());
                }
            }
            if !any {
                return Ok(());
            }
            progress.advance(offset)?;
        }
    }

    fn retain(&mut self, node: HostNode) {
        if let HostNode::Entry(id) = node {
            if self.pending == Some(id as usize) {
                self.pending = None;
            }
            self.nodes.0[id as usize]
                .as_mut()
                .expect("live host fid")
                .refs += 1;
        }
    }

    fn release(&mut self, node: HostNode) {
        if let HostNode::Entry(id) = node {
            let held = self.nodes.0[id as usize].as_mut().expect("live host fid");
            held.refs -= 1;
            if held.refs == 0 {
                self.discard(id as usize);
            }
        }
    }

    fn close(&mut self, node: HostNode) {
        if let HostNode::Entry(id) = node {
            let held = self.nodes.0[id as usize].as_mut().expect("live host fid");
            held.opens -= 1;
            if held.opens == 0 {
                if let Some(opened) = held.opened.take() {
                    let _ = self.client.get_mut().clunk(opened.fid);
                }
            }
        }
    }
}
