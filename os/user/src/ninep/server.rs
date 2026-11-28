//! Synchronous read-only 9P session and its export port.

use super::{
    attributes,
    wire::{
        self, DirectoryEntry, Frame, Qid, Writer, EPROTO, HEADER, MAX_WALK, MIN_MSIZE, NOFID,
        NOTAG, VERSION,
    },
};
use crate::stat::Stat;
use crate::{EBADF, EINVAL, EIO, EMFILE, EOVERFLOW};

const MAX_FIDS: usize = 16;
const ENOSYS: u32 = 38;

/// Storage operations used by the 9P server. An export is bound to its
/// authenticated context before handling any wire requests.
pub trait Tree {
    type Node: Copy;

    fn attach(&mut self, user: &[u8], uid: u32, export: &[u8]) -> Result<Self::Node, u32>;
    fn walk(&mut self, parent: Self::Node, name: &[u8]) -> Result<Self::Node, u32>;
    fn qid(&self, node: Self::Node) -> Qid;
    fn stat(&self, node: Self::Node) -> Stat;
    fn read_link(&mut self, node: Self::Node, output: &mut [u8]) -> Result<usize, u32>;
    fn open(&mut self, node: Self::Node, flags: u32) -> Result<(), u32>;
    fn read(&mut self, node: Self::Node, offset: u64, output: &mut [u8]) -> Result<usize, u32>;
    fn visit_directory(
        &mut self,
        node: Self::Node,
        offset: u64,
        visit: impl FnMut(DirectoryEntry<'_>) -> bool,
    ) -> Result<(), u32>;
}

#[derive(Clone, Copy)]
struct Fid<N> {
    number: u32,
    node: N,
    opened: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum HandleError {
    InvalidFrame,
    ReplyBufferTooSmall,
}

/// One connection. The caller supplies a reply buffer at least as large as
/// the connection's transport limit. The server has no requests in flight
/// between calls, so flush acknowledges an already completed or absent tag.
pub struct Session<T: Tree> {
    tree: T,
    transport_limit: u32,
    msize: Option<usize>,
    fids: [Option<Fid<T::Node>>; MAX_FIDS],
}

impl<T: Tree> Session<T> {
    pub const fn new(tree: T, transport_limit: u32) -> Self {
        Self {
            tree,
            transport_limit,
            msize: None,
            fids: [None; MAX_FIDS],
        }
    }

    pub fn handle(&mut self, input: &[u8], output: &mut [u8]) -> Result<usize, HandleError> {
        let frame = Frame::decode(input).ok_or(HandleError::InvalidFrame)?;
        let transport_limit = self.transport_limit as usize;
        let limit = if frame.kind == wire::TVERSION {
            transport_limit
        } else {
            self.msize.unwrap_or(transport_limit)
        };
        if input.len() > limit {
            return Err(HandleError::InvalidFrame);
        }
        let output = output
            .get_mut(..limit)
            .filter(|out| out.len() >= MIN_MSIZE)
            .ok_or(HandleError::ReplyBufferTooSmall)?;
        let tag = frame.tag;
        Ok(match self.dispatch(frame, output) {
            Ok(len) => len,
            Err(errno) => {
                output[HEADER..HEADER + 4].copy_from_slice(&errno.to_le_bytes());
                wire::header(output, wire::RLERROR, tag, 4)
            }
        })
    }

    fn dispatch(&mut self, frame: Frame<'_>, out: &mut [u8]) -> Result<usize, u32> {
        let Frame {
            kind,
            tag,
            mut body,
        } = frame;
        if kind == wire::TVERSION {
            let proposed = body.u32().ok_or(EINVAL)?;
            let version = body.string().ok_or(EINVAL)?;
            if tag != NOTAG || !body.done() || (proposed as usize) < MIN_MSIZE {
                return Err(EINVAL);
            }
            let msize = proposed.min(self.transport_limit);
            self.fids.fill(None);
            self.msize = (version == VERSION).then_some(msize as usize);
            let version = if self.msize.is_some() {
                VERSION
            } else {
                b"unknown"
            };
            out[HEADER..HEADER + 4].copy_from_slice(&msize.to_le_bytes());
            out[HEADER + 4..HEADER + 6].copy_from_slice(&(version.len() as u16).to_le_bytes());
            out[HEADER + 6..HEADER + 6 + version.len()].copy_from_slice(version);
            return Ok(wire::header(out, kind + 1, tag, 6 + version.len()));
        }
        if self.msize.is_none() || tag == NOTAG {
            return Err(EPROTO);
        }
        let payload = &mut out[HEADER..];
        let len = match kind {
            wire::TATTACH => {
                let fid = body.u32().ok_or(EINVAL)?;
                let afid = body.u32().ok_or(EINVAL)?;
                let user = body.string().ok_or(EINVAL)?;
                let export = body.string().ok_or(EINVAL)?;
                let uid = body.u32().ok_or(EINVAL)?;
                if afid != NOFID || !body.done() {
                    return Err(EINVAL);
                }
                let slot = self.free_fid(fid)?;
                let node = self.tree.attach(user, uid, export)?;
                self.tree.qid(node).encode(payload);
                self.fids[slot] = Some(Fid {
                    number: fid,
                    node,
                    opened: false,
                });
                Qid::SIZE
            }
            wire::TWALK => {
                let src = body.u32().ok_or(EINVAL)?;
                let dst = body.u32().ok_or(EINVAL)?;
                let count = usize::from(body.u16().ok_or(EINVAL)?);
                let mut names: [&[u8]; MAX_WALK] = [&[]; MAX_WALK];
                for name in names.get_mut(..count).ok_or(EINVAL)? {
                    *name = body.string().ok_or(EINVAL)?;
                    if name.is_empty() || *name == b"." || name.contains(&b'/') || name.contains(&0)
                    {
                        return Err(EINVAL);
                    }
                }
                if !body.done() {
                    return Err(EINVAL);
                }
                self.walk(src, dst, &names[..count], payload)?
            }
            wire::TLOPEN => {
                let fid = body.u32().ok_or(EINVAL)?;
                let flags = body.u32().ok_or(EINVAL)?;
                let slot = self.find_fid(fid).ok_or(EBADF)?;
                let entry = self.fids[slot].as_mut().ok_or(EBADF)?;
                if entry.opened || !body.done() {
                    return Err(EINVAL);
                }
                self.tree.open(entry.node, flags)?;
                entry.opened = true;
                self.tree.qid(entry.node).encode(payload);
                payload[Qid::SIZE..Qid::SIZE + 4].fill(0);
                Qid::SIZE + 4
            }
            wire::TGETATTR => {
                let fid = body.u32().ok_or(EINVAL)?;
                let mask = body.u64().ok_or(EINVAL)?;
                if !body.done() {
                    return Err(EINVAL);
                }
                let node = self.entry(fid)?.node;
                attributes::encode(payload, mask, self.tree.qid(node), self.tree.stat(node))
                    .ok_or(EOVERFLOW)?
            }
            wire::TREADLINK => {
                let fid = body.u32().ok_or(EINVAL)?;
                if !body.done() {
                    return Err(EINVAL);
                }
                let node = self.entry(fid)?.node;
                let limit = (payload.len() - 2).min(u16::MAX as usize);
                let size = self.tree.read_link(node, &mut payload[2..2 + limit])?;
                if size > limit {
                    return Err(EIO);
                }
                payload[..2].copy_from_slice(&(size as u16).to_le_bytes());
                2 + size
            }
            wire::TREAD | wire::TREADDIR => {
                let fid = body.u32().ok_or(EINVAL)?;
                let offset = body.u64().ok_or(EINVAL)?;
                let count = body.u32().ok_or(EINVAL)? as usize;
                if !body.done() {
                    return Err(EINVAL);
                }
                let entry = self.entry(fid)?;
                if !entry.opened {
                    return Err(EBADF);
                }
                let count = count.min(payload.len() - 4);
                let data = &mut payload[4..4 + count];
                let read = if kind == wire::TREADDIR {
                    let mut writer = Writer::new(data);
                    let mut full = false;
                    self.tree.visit_directory(entry.node, offset, |item| {
                        full = item.write(&mut writer).is_none();
                        !full
                    })?;
                    if full && writer.len() == 0 && count != 0 {
                        return Err(EOVERFLOW);
                    }
                    writer.len()
                } else {
                    self.tree.read(entry.node, offset, data)?
                };
                if read > count {
                    return Err(EIO);
                }
                payload[..4].copy_from_slice(&(read as u32).to_le_bytes());
                4 + read
            }
            wire::TCLUNK => {
                let fid = body.u32().ok_or(EINVAL)?;
                if !body.done() {
                    return Err(EINVAL);
                }
                let slot = self.find_fid(fid).ok_or(EBADF)?;
                self.fids[slot] = None;
                0
            }
            wire::TFLUSH => {
                body.u16().ok_or(EINVAL)?;
                if !body.done() {
                    return Err(EINVAL);
                }
                0
            }
            _ => return Err(ENOSYS),
        };
        Ok(wire::header(out, kind + 1, tag, len))
    }

    fn walk(
        &mut self,
        src: u32,
        dst: u32,
        names: &[&[u8]],
        payload: &mut [u8],
    ) -> Result<usize, u32> {
        let old = self.find_fid(src).ok_or(EBADF)?;
        let entry = self.fids[old].ok_or(EBADF)?;
        if entry.opened {
            return Err(EINVAL);
        }
        let new = if src == dst { old } else { self.free_fid(dst)? };
        let maximum = 2 + names.len() * Qid::SIZE;
        if maximum > payload.len() {
            return Err(EOVERFLOW);
        }
        let mut node = entry.node;
        let mut count = 0;
        for &name in names {
            node = match self.tree.walk(node, name) {
                Ok(found) => found,
                Err(errno) if count == 0 => return Err(errno),
                Err(_) => break,
            };
            self.tree
                .qid(node)
                .encode(&mut payload[2 + count * Qid::SIZE..]);
            count += 1;
        }
        if count == names.len() {
            self.fids[new] = Some(Fid {
                number: dst,
                node,
                opened: false,
            });
        }
        payload[..2].copy_from_slice(&(count as u16).to_le_bytes());
        Ok(2 + count * Qid::SIZE)
    }

    fn find_fid(&self, number: u32) -> Option<usize> {
        self.fids
            .iter()
            .position(|entry| entry.is_some_and(|entry| entry.number == number))
    }

    fn free_fid(&self, number: u32) -> Result<usize, u32> {
        if number == NOFID || self.find_fid(number).is_some() {
            return Err(EINVAL);
        }
        self.fids.iter().position(Option::is_none).ok_or(EMFILE)
    }

    fn entry(&self, number: u32) -> Result<Fid<T::Node>, u32> {
        self.find_fid(number)
            .and_then(|slot| self.fids[slot])
            .ok_or(EBADF)
    }
}
