//! Each fid pins a file identity. O_PATH opens no special file for I/O.
//! An open of /proc/self/fd/N reopens that identity after checking its type.
mod notices;
use super::{string, Input};
use rustix::fs::{openat, Dir, Mode, OFlags};
use std::{
    collections::BTreeMap,
    fs::{File, Metadata},
    io,
    os::{
        fd::AsRawFd,
        unix::fs::{FileExt, MetadataExt},
    },
    path::Path,
    sync::Arc,
};

const EINVAL: u32 = 22;
const EROFS: u32 = 30;
const EBADF: u32 = 9;
const MAX_FIDS: usize = 256;

fn errno(e: io::Error) -> u32 {
    e.raw_os_error().unwrap_or(5) as u32
}

struct Node {
    file: File,
    parent: Option<Arc<Node>>,
    depth: usize,
}

impl Node {
    fn child(self: &Arc<Self>, name: &[u8]) -> Result<Arc<Self>, u32> {
        if !self.file.metadata().map_err(errno)?.is_dir() {
            return Err(20);
        }
        match name {
            b"." => return Ok(self.clone()),
            b".." => return Ok(self.parent.as_ref().unwrap_or(self).clone()),
            _ if name.is_empty() || name.contains(&b'/') || name.contains(&0) => {
                return Err(EINVAL)
            }
            _ => {}
        }
        if self.depth >= 128 {
            return Err(36);
        }
        let fd = openat(
            &self.file,
            name,
            OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(|e| e.raw_os_error() as u32)?;
        let file = File::from(fd);
        let meta = file.metadata().map_err(errno)?;
        if !meta.is_dir() && !meta.is_file() {
            return Err(13);
        }
        Ok(Arc::new(Self {
            file,
            parent: Some(self.clone()),
            depth: self.depth + 1,
        }))
    }
}

struct Fid {
    node: Arc<Node>,
    open: Option<File>,
}

pub(super) struct Export {
    notices: notices::Notices,
    root: Arc<Node>,
    fids: BTreeMap<u32, Fid>,
    identities: BTreeMap<(u64, u64), u64>,
}

fn qid(identities: &mut BTreeMap<(u64, u64), u64>, out: &mut Vec<u8>, meta: &Metadata) {
    // The guest reserves high path bits for mounts. Hard links share one ID.
    let next = identities.len() as u64 + 1;
    let path = identities.entry((meta.dev(), meta.ino())).or_insert(next);
    out.push(if meta.is_dir() { 0x80 } else { 0 });
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&path.to_le_bytes());
}

impl Export {
    pub fn open(path: &Path) -> io::Result<Self> {
        let file = File::open(path)?;
        if !file.metadata()?.is_dir() {
            return Err(io::Error::from_raw_os_error(20));
        }
        Ok(Self {
            notices: Default::default(),
            root: Arc::new(Node {
                file,
                parent: None,
                depth: 0,
            }),
            fids: BTreeMap::new(),
            identities: BTreeMap::new(),
        })
    }

    pub fn reset(&mut self) {
        self.notices = Default::default();
        self.fids.clear();
        self.identities.clear();
    }

    fn free_fid(&self, fid: u32) -> Result<(), u32> {
        if fid == u32::MAX || self.fids.contains_key(&fid) {
            return Err(EINVAL);
        }
        if self.fids.len() >= MAX_FIDS {
            return Err(24);
        }
        Ok(())
    }

    pub(super) fn reply(
        &mut self,
        kind: u8,
        mut input: Input<'_>,
        capacity: usize,
    ) -> Result<Vec<u8>, u32> {
        let mut out = Vec::new();
        if kind == 108 {
            input.u16()?;
            input.end()?;
            return Ok(out);
        }
        let fid = input.u32()?;
        if kind == 104 {
            let afid = input.u32()?;
            input.string()?;
            let export = input.string()?;
            input.u32()?;
            input.end()?;
            if afid != u32::MAX || !export.is_empty() {
                return Err(13);
            }
            self.free_fid(fid)?;
            qid(
                &mut self.identities,
                &mut out,
                &self.root.file.metadata().map_err(errno)?,
            );
            self.fids.insert(
                fid,
                Fid {
                    node: self.root.clone(),
                    open: None,
                },
            );
            return Ok(out);
        }
        if kind == 110 {
            let newfid = input.u32()?;
            let count = input.u16()?;
            if count > 16 {
                return Err(EINVAL);
            }
            if fid != newfid {
                self.free_fid(newfid)?;
            }
            let from = self.fids.get(&fid).ok_or(EBADF)?;
            if from.open.is_some() {
                return Err(EBADF);
            }
            let mut node = from.node.clone();
            let names = (0..count)
                .map(|_| input.string())
                .collect::<Result<Vec<_>, _>>()?;
            input.end()?;
            out.resize(2, 0);
            let mut walked: u16 = 0;
            for name in names {
                match node.child(name) {
                    Ok(next) => node = next,
                    Err(_) if walked != 0 => break,
                    Err(err) => return Err(err),
                }
                qid(
                    &mut self.identities,
                    &mut out,
                    &node.file.metadata().map_err(errno)?,
                );
                walked += 1;
            }
            out[..2].copy_from_slice(&walked.to_le_bytes());
            if walked == count {
                self.fids.insert(newfid, Fid { node, open: None });
            }
            return Ok(out);
        }

        let entry = self.fids.get_mut(&fid).ok_or(EBADF)?;
        if kind == 244 { return self.notices.request(&entry.node.file, input, capacity); }
        let meta = entry.node.file.metadata().map_err(errno)?;
        match kind {
            12 => {
                let flags = input.u32()?;
                input.end()?;
                // O_LARGEFILE, O_DIRECTORY, O_NOFOLLOW and O_CLOEXEC do not grant writes.
                if flags & !(0x8000 | 0x10000 | 0x20000 | 0x80000) != 0 {
                    return Err(EROFS);
                }
                if flags & 0x10000 != 0 && !meta.is_dir() {
                    return Err(20);
                }
                if entry.open.is_some() {
                    return Err(EBADF);
                }
                entry.open = Some(
                    File::open(format!("/proc/self/fd/{}", entry.node.file.as_raw_fd()))
                        .map_err(errno)?,
                );
                qid(&mut self.identities, &mut out, &meta);
                out.extend_from_slice(&0u32.to_le_bytes());
            }
            24 => {
                let mask = input.u64()?;
                input.end()?;
                out.extend_from_slice(&(mask & 0x7ff).to_le_bytes());
                qid(&mut self.identities, &mut out, &meta);
                for field in [meta.mode() & !0o222, meta.uid(), meta.gid()] {
                    out.extend_from_slice(&field.to_le_bytes());
                }
                for field in [
                    meta.nlink(),
                    meta.rdev(),
                    meta.size(),
                    meta.blksize(),
                    meta.blocks(),
                ] {
                    out.extend_from_slice(&field.to_le_bytes());
                }
                for value in [
                    meta.atime(),
                    meta.atime_nsec(),
                    meta.mtime(),
                    meta.mtime_nsec(),
                    meta.ctime(),
                    meta.ctime_nsec(),
                ] {
                    out.extend_from_slice(&value.to_le_bytes());
                }
                out.resize(153, 0);
            }
            116 | 40 => {
                let offset = input.u64()?;
                let count = (input.u32()? as usize).min(capacity.saturating_sub(4));
                input.end()?;
                let file = entry.open.as_ref().ok_or(EBADF)?;
                out.resize(4, 0);
                if kind == 116 {
                    if meta.is_dir() {
                        return Err(21);
                    }
                    out.resize(4 + count, 0);
                    let read = file.read_at(&mut out[4..], offset).map_err(errno)?;
                    out.truncate(4 + read);
                } else {
                    if !meta.is_dir() {
                        return Err(20);
                    }
                    let mut dir = Dir::read_from(file).map_err(|e| e.raw_os_error() as u32)?;
                    dir.seek(i64::try_from(offset).map_err(|_| EINVAL)?)
                        .map_err(|e| e.raw_os_error() as u32)?;
                    for item in dir {
                        let item = item.map_err(|e| e.raw_os_error() as u32)?;
                        let name = item.file_name().to_bytes();
                        if matches!(name, b"." | b"..") {
                            continue;
                        }
                        let node = match entry.node.child(name) {
                            Ok(node) => node,
                            Err(2 | 13) => continue,
                            Err(e) => return Err(e),
                        };
                        if out.len() - 4 + 24 + name.len() > count {
                            break;
                        }
                        let stat = node.file.metadata().map_err(errno)?;
                        qid(&mut self.identities, &mut out, &stat);
                        out.extend_from_slice(&(item.offset() as u64).to_le_bytes());
                        out.push(if stat.is_dir() { 4 } else { 8 });
                        string(&mut out, name);
                    }
                }
                let length = (out.len() - 4) as u32;
                out[..4].copy_from_slice(&length.to_le_bytes());
            }
            120 => {
                input.end()?;
                self.fids.remove(&fid);
            }
            14 | 16 | 18 | 26 | 52 | 70 | 72 | 74 | 76 | 118 | 122 => return Err(EROFS),
            _ => return Err(95),
        }
        Ok(out)
    }
}
