//! Read-only 9P2000.L host share over one VirtIO request queue.
use crate::virtio::Device;
use dcpu32_domain::ports::{BusError, Width};
use std::io;
use std::path::Path;

#[cfg(target_os = "linux")]
mod export;

const MAX_MSIZE: usize = 1 << 20;
const HEADER: usize = 7;

pub struct HostShare {
    #[cfg(target_os = "linux")]
    tree: export::Export,
    msize: usize,
}

impl HostShare {
    pub fn open(root: &Path) -> io::Result<Self> {
        #[cfg(target_os = "linux")]
        {
            Ok(Self {
                tree: export::Export::open(root)?,
                msize: 0,
            })
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = root;
            Err(io::Error::other("host directory export requires Linux"))
        }
    }

    fn reply(
        &mut self,
        kind: u8,
        tag: u16,
        request: &[u8],
        capacity: usize,
    ) -> Result<Vec<u8>, u32> {
        let mut input = Input::new(request);
        if kind == 100 {
            let msize = (input.u32()? as usize).min(MAX_MSIZE);
            let version = input.string()?;
            input.end()?;
            if msize < 64 || tag != u16::MAX {
                return Err(22);
            }
            let valid = version == b"9P2000.L";
            self.reset();
            if valid {
                self.msize = msize;
            }
            let mut out = (msize as u32).to_le_bytes().to_vec();
            string(&mut out, if valid { b"9P2000.L" } else { b"unknown" });
            return Ok(out);
        }
        if self.msize < HEADER || request.len() > self.msize - HEADER {
            return Err(71);
        }
        #[cfg(target_os = "linux")]
        {
            self.tree
                .reply(kind, input, capacity.min(self.msize) - HEADER)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = capacity;
            Err(95)
        }
    }
}

fn string(out: &mut Vec<u8>, value: &[u8]) {
    out.extend_from_slice(&(value.len() as u16).to_le_bytes());
    out.extend_from_slice(value);
}
struct Input<'a> {
    bytes: &'a [u8],
}

impl<'a> Input<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes }
    }

    fn take(&mut self, len: usize) -> Result<&'a [u8], u32> {
        if self.bytes.len() < len {
            return Err(71);
        }
        let (head, tail) = self.bytes.split_at(len);
        self.bytes = tail;
        Ok(head)
    }

    fn u16(&mut self) -> Result<u16, u32> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }

    fn u32(&mut self) -> Result<u32, u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn u64(&mut self) -> Result<u64, u32> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }

    fn string(&mut self) -> Result<&'a [u8], u32> {
        let len = self.u16()? as usize;
        self.take(len)
    }

    fn end(&self) -> Result<(), u32> {
        if self.bytes.is_empty() {
            Ok(())
        } else {
            Err(71)
        }
    }
}

impl Device for HostShare {
    const ID: u32 = 9;
    const QUEUES: usize = 1;
    fn features(&self) -> u64 {
        1
    } // VIRTIO_9P_MOUNT_TAG
    fn reset(&mut self) {
        self.msize = 0;
        #[cfg(target_os = "linux")]
        self.tree.reset();
    }
    fn read_config(&self, offset: u32, width: Width) -> Result<u32, BusError> {
        let config = b"\x04\x00host\0\0";
        let size = width.bytes();
        let data = config
            .get(offset as usize..offset as usize + size)
            .ok_or(BusError)?;
        let mut word = [0; 4];
        word[..size].copy_from_slice(data);
        Ok(u32::from_le_bytes(word))
    }
    fn command(
        &mut self,
        q: usize,
        request: &[u8],
        capacity: usize,
        _: &[u8],
        _: usize,
        _: u64,
    ) -> Result<Option<Vec<u8>>, ()> {
        if q != 0
            || request.len() < HEADER
            || request.len() > MAX_MSIZE
            || capacity < 11
            || u32::from_le_bytes(request[..4].try_into().unwrap()) as usize != request.len()
        {
            return Err(());
        }
        let kind = request[4];
        let tag = u16::from_le_bytes(request[5..7].try_into().unwrap());
        let (reply, body) = match self.reply(kind, tag, &request[HEADER..], capacity) {
            Ok(data) if kind != 100 && HEADER + data.len() > self.msize => {
                (7, 75u32.to_le_bytes().to_vec())
            }
            Ok(data) => (kind + 1, data),
            Err(errno) => (7, errno.to_le_bytes().to_vec()),
        };
        let len = HEADER + body.len();
        if len > capacity {
            return Err(());
        }
        let mut packet = Vec::with_capacity(len);
        packet.extend_from_slice(&(len as u32).to_le_bytes());
        packet.push(reply);
        packet.extend_from_slice(&tag.to_le_bytes());
        packet.extend_from_slice(&body);
        Ok(Some(packet))
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

    fn packet(dev: &mut HostShare, kind: u8, body: &[u8]) -> (u8, Vec<u8>) {
        let mut req = ((body.len() + 7) as u32).to_le_bytes().to_vec();
        req.push(kind);
        req.extend_from_slice(&(if kind == 100 { u16::MAX } else { 42u16 }).to_le_bytes());
        req.extend_from_slice(body);
        let reply = dev.command(0, &req, 8192, &[], 0, 1).unwrap().unwrap();
        assert_eq!(
            u32::from_le_bytes(reply[..4].try_into().unwrap()) as usize,
            reply.len()
        );
        assert_eq!(reply[5..7], req[5..7]);
        (reply[4], reply[7..].to_vec())
    }

    fn walk(dev: &mut HostShare, fid: u32, newfid: u32, names: &[&[u8]]) -> (u8, Vec<u8>) {
        let mut body = fid.to_le_bytes().to_vec();
        body.extend_from_slice(&newfid.to_le_bytes());
        body.extend_from_slice(&(names.len() as u16).to_le_bytes());
        for name in names {
            string(&mut body, name);
        }
        packet(dev, 110, &body)
    }

    #[test]
    fn retained_fids_survive_clunk_and_rename_and_reject_links() {
        let tmp = std::env::temp_dir().join(format!("dcpu-share-{}", std::process::id()));
        fs::create_dir(&tmp).unwrap();
        let dir = tmp.join("sub");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("file"), b"original").unwrap();
        fs::hard_link(dir.join("file"), tmp.join("alias")).unwrap();
        symlink("/etc/passwd", tmp.join("link")).unwrap();
        let mut dev = HostShare::open(&tmp).unwrap();
        let mut version = 8192u32.to_le_bytes().to_vec();
        string(&mut version, b"9P2000.L");
        assert_eq!(packet(&mut dev, 100, &version), (101, version));
        let mut attach = 1u32.to_le_bytes().to_vec();
        attach.extend_from_slice(&u32::MAX.to_le_bytes());
        string(&mut attach, b"root");
        string(&mut attach, b"");
        attach.extend_from_slice(&0u32.to_le_bytes());
        assert_eq!(packet(&mut dev, 104, &attach).0, 105);
        assert_eq!(walk(&mut dev, 1, 2, &[b"link"]).0, 7);
        let walked = walk(&mut dev, 1, 2, &[b"..", b"sub", b"file"]).1;
        assert_eq!(walked[0], 3);
        let alias = walk(&mut dev, 1, 3, &[b"alias"]).1;
        assert_eq!(&walked[2 + 2 * 13..], &alias[2..]);
        assert_eq!(packet(&mut dev, 120, &1u32.to_le_bytes()).0, 121);
        fs::rename(dir.join("file"), dir.join("old")).unwrap();
        fs::write(dir.join("file"), b"new").unwrap();
        assert_eq!(packet(&mut dev, 12, &[2, 0, 0, 0, 0, 0, 0, 0]).0, 13);
        assert_eq!(
            &packet(
                &mut dev,
                116,
                &[2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 8, 0, 0, 0]
            )
            .1[4..],
            b"original"
        );
        assert_eq!(
            packet(&mut dev, 24, &[2, 0, 0, 0, 255, 7, 0, 0, 0, 0, 0, 0])
                .1
                .len(),
            153
        );
        // A watch installed after the path was replaced still sees writes to
        // the pinned original. The replacement and the rejected symlink cannot
        // redirect the native watch outside the export.
        let control = |op, wd, mask| [2u32, op, 0, wd, mask, 512]
            .into_iter().flat_map(u32::to_le_bytes).collect::<Vec<_>>();
        assert_eq!(packet(&mut dev, 244, &control(0, 37, 2)).0, 245);
        fs::write(dir.join("file"), b"replacement changed").unwrap();
        assert_eq!(packet(&mut dev, 244, &control(2, 0, 0)).1, [0; 4]);
        fs::write(dir.join("old"), b"old changed").unwrap();
        let reply = packet(&mut dev, 244, &control(2, 0, 0)).1;
        assert_eq!(u32::from_le_bytes(reply[..4].try_into().unwrap()), 16);
        assert_eq!(u32::from_le_bytes(reply[4..8].try_into().unwrap()), 37);
        assert_eq!(u32::from_le_bytes(reply[8..12].try_into().unwrap()), 2);
        let update = packet(&mut dev, 244, &control(0, 38, 0x8000_0002));
        assert_eq!(update.1[4..], 37i32.to_le_bytes());
        fs::write(dir.join("old"), b"one shot").unwrap();
        let renewed = packet(&mut dev, 244, &control(0, 38, 0x1000_0002));
        assert_eq!(renewed.1[4..], 38i32.to_le_bytes());
        fs::write(dir.join("old"), b"new watch").unwrap();
        let pending = packet(&mut dev, 244, &control(2, 0, 0)).1;
        let watches = pending[4..].chunks_exact(16).map(|event| (
            i32::from_le_bytes(event[..4].try_into().unwrap()),
            u32::from_le_bytes(event[4..8].try_into().unwrap()),
        )).collect::<Vec<_>>();
        assert_eq!(watches, [(37, 2), (37, 0x8000), (38, 2)]);
        dev.reset();
        assert_eq!(
            packet(&mut dev, 24, &[2, 0, 0, 0, 255, 7, 0, 0, 0, 0, 0, 0]).0,
            7
        );
        fs::remove_dir_all(tmp).unwrap();
    }
}
