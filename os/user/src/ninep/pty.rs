//! A 9P export for the PTY clone device and its slave directory.
use super::{devices::device_statistics, DirectoryEntry, Qid, SetAttributes, StatFs, Tree};
use crate::{
    dirent::{DT_CHR, DT_DIR},
    filesystem::DEV_MOUNT_ID,
    pty::{End, PtyControl, PtyId, Ptys, MASTER_DEVICE},
    stat::{Stat, Timespec, S_IFCHR, S_IFDIR},
    EINVAL, EISDIR, ENOENT, ENOTDIR, EPERM, O_ACCMODE, O_DIRECTORY, O_RDONLY, O_RDWR,
};

const QID_BASE: u64 = 0x5054_5900_0000_0000;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PtyNode {
    Root,
    Multiplexer,
    Slaves,
    Master(PtyId),
    Slave(PtyId),
}

/// Device nodes for composition under /dev by the authenticated POSIX adapter.
/// Control requests act on the pair bound to an open master fid.
pub struct PtyExport {
    pairs: Ptys,
    clock: fn() -> Result<Timespec, u32>,
}

impl PtyExport {
    pub const fn new() -> Self {
        Self { pairs: Ptys::new(), clock: || Err(crate::ENOSYS) }
    }

    pub const fn with_clock(mut self, clock: fn() -> Result<Timespec, u32>) -> Self {
        self.clock = clock;
        self
    }

    pub fn grant(&mut self, master: PtyId, uid: u32, gid: u32) -> Result<(), u32> {
        self.pairs.master_mut(master)?.grant(uid, gid);
        Ok(())
    }

    pub fn unlock(&mut self, master: PtyId) -> Result<(), u32> {
        self.pairs.master_mut(master)?.unlock();
        Ok(())
    }
}

impl Tree for PtyExport {
    type Node = PtyNode;

    fn attach(&mut self, user: &[u8], uid: u32, export: &[u8]) -> Result<PtyNode, u32> {
        if uid != 0 || user != b"root" {
            return Err(EPERM);
        }
        if !export.is_empty() {
            return Err(ENOENT);
        }
        Ok(PtyNode::Root)
    }

    fn walk(&mut self, parent: PtyNode, name: &[u8]) -> Result<PtyNode, u32> {
        match (parent, name) {
            (PtyNode::Root | PtyNode::Slaves, b"..") => Ok(PtyNode::Root),
            (PtyNode::Root, b"ptmx") => Ok(PtyNode::Multiplexer),
            (PtyNode::Root, b"pts") => Ok(PtyNode::Slaves),
            (PtyNode::Root, _) => Err(ENOENT),
            (PtyNode::Slaves, name) => {
                if !matches!(name.first(), Some(b'1'..=b'9')) || !name.iter().all(u8::is_ascii_digit) {
                    return Err(ENOENT);
                }
                let number = core::str::from_utf8(name).map_err(|_| ENOENT)?.parse().map_err(|_| ENOENT)?;
                let id = PtyId::from_number(number).ok_or(ENOENT)?;
                self.pairs.master_mut(id)?;
                Ok(PtyNode::Slave(id))
            }
            _ => Err(ENOTDIR),
        }
    }

    fn qid(&self, node: PtyNode) -> Qid {
        let (kind, path) = match node {
            PtyNode::Root => (DT_DIR, 0),
            PtyNode::Slaves => (DT_DIR, 1),
            PtyNode::Multiplexer => (DT_CHR, 2),
            PtyNode::Master(id) => (DT_CHR, 0x100 + u64::from(id.number()) * 2),
            PtyNode::Slave(id) => (DT_CHR, 0x101 + u64::from(id.number()) * 2),
        };
        Qid::from_dirent(kind, QID_BASE | path)
    }

    fn stat(&self, node: PtyNode) -> Stat {
        let inode = self.qid(node).path;
        match node {
            PtyNode::Root | PtyNode::Slaves => Stat::device(DEV_MOUNT_ID, inode, S_IFDIR | 0o755),
            PtyNode::Multiplexer => {
                let mut stat = Stat::device(DEV_MOUNT_ID, inode, S_IFCHR | 0o666);
                stat.st_rdev = MASTER_DEVICE;
                stat
            }
            PtyNode::Master(id) => {
                let mut stat = self.stat(PtyNode::Multiplexer);
                stat.st_rdev = id.device(End::Master);
                stat
            }
            PtyNode::Slave(id) => {
                let pair = self.pairs.get(id).ok();
                let owner = pair.and_then(|pair| pair.owner);
                let mut stat = Stat::device(DEV_MOUNT_ID, inode, S_IFCHR | pair.map_or(0, |pair| pair.mode));
                if let Some((uid, gid)) = owner {
                    stat.st_uid = uid;
                    stat.st_gid = gid;
                }
                if let Some(pair) = pair {
                    stat.st_atim = pair.input_atime;
                    stat.st_ctim = pair.mode_ctime;
                }
                stat.st_rdev = id.device(End::Slave);
                stat
            }
        }
    }

    fn getattr(&self, node: PtyNode) -> Result<Stat, u32> {
        if let PtyNode::Slave(id) = node {
            if !self.pairs.get(id)?.master {
                return Err(ENOENT);
            }
        }
        Ok(self.stat(node))
    }

    fn stat_open(&self, _: PtyNode, io: PtyNode) -> Result<Stat, u32> {
        Ok(self.stat(io))
    }

    fn setattr(&mut self, node: PtyNode, request: SetAttributes, _: Option<bool>) -> Result<(), u32> {
        let PtyNode::Slave(id) = node else { return Err(crate::EROFS); };
        let mode = request.device_mode()?;
        let pair = self.pairs.get_mut(id)?;
        if pair.owner.is_none() {
            return Err(crate::EACCES);
        }
        pair.mode = mode;
        if let Ok(now) = (self.clock)() {
            pair.mode_ctime = now;
        }
        Ok(())
    }

    fn stat_fs(&mut self, _: PtyNode) -> Result<StatFs, u32> {
        let mut count = 2;
        let mut cookie = 0;
        while let Some(id) = self.pairs.visible_after(cookie) {
            count += 1;
            cookie = u64::from(id.number());
        }
        Ok(device_statistics(count))
    }

    fn read_link(&mut self, _: PtyNode, _: &mut [u8]) -> Result<usize, u32> {
        Err(EINVAL)
    }

    fn open(&mut self, node: PtyNode, flags: u32) -> Result<(), u32> {
        if matches!(node, PtyNode::Root | PtyNode::Slaves) {
            return if flags & O_ACCMODE == O_RDONLY { Ok(()) } else { Err(EISDIR) };
        }
        if flags & O_DIRECTORY != 0 {
            return Err(ENOTDIR);
        }
        if node == PtyNode::Multiplexer && flags & O_ACCMODE != O_RDWR {
            return Err(EINVAL);
        }
        Ok(())
    }

    fn open_io(&mut self, node: PtyNode, flags: u32, _: u32) -> Result<PtyNode, u32> {
        self.open(node, flags)?;
        match node {
            PtyNode::Multiplexer => self.pairs.allocate().map(PtyNode::Master),
            PtyNode::Slave(id) => {
                self.pairs.get_mut(id)?.open_slave()?;
                Ok(node)
            }
            _ => Ok(node),
        }
    }

    fn read(&mut self, node: PtyNode, _: u64, output: &mut [u8]) -> Result<usize, u32> {
        let (id, end) = stream(node)?;
        self.pairs.get_mut(id)?.read(end, output)
    }

    fn write(&mut self, node: PtyNode, _: u64, input: &[u8]) -> Result<usize, u32> {
        let (id, end) = stream(node)?;
        let pair = self.pairs.get_mut(id)?;
        let written = pair.write(end, input)?;
        if matches!(end, End::Master) && written != 0 {
            if let Ok(now) = (self.clock)() {
                pair.input_atime = now;
            }
        }
        Ok(written)
    }

    fn append(&mut self, node: PtyNode, input: &[u8]) -> Result<usize, u32> {
        self.write(node, 0, input)
    }

    fn close(&mut self, node: PtyNode) {
        if let Ok((id, end)) = stream(node) {
            self.pairs.close(id, end);
        }
    }

    fn pty_read_state(&self, node: PtyNode) -> Result<Option<crate::pty::PtyReadState>, u32> {
        let (id, end) = stream(node).map_err(|_| crate::ENOTTY)?;
        Ok(self.pairs.get(id)?.read_state(end))
    }

    fn pty_attrs(
        &mut self, node: PtyNode, change: Option<(u32, crate::termios::Termios)>,
    ) -> Result<crate::termios::Termios, u32> {
        let (id, _) = stream(node).map_err(|_| crate::ENOTTY)?;
        let pair = self.pairs.get_mut(id)?;
        if let Some((action, attrs)) = change {
            pair.set_attrs(action, attrs)?;
        }
        Ok(pair.attrs())
    }

    fn pty_peek(&mut self, node: PtyNode, output: &mut [u8]) -> Result<usize, u32> {
        let (id, end) = stream(node).map_err(|_| crate::ENOTTY)?;
        self.pairs.get(id)?.peek(end, output)
    }

    fn pty_control(&mut self, node: PtyNode, control: PtyControl) -> Result<u32, u32> {
        let (id, end) = stream(node).map_err(|_| crate::ENOTTY)?;
        match (control, end) {
            (PtyControl::Events, _) => self.pairs.get(id).map(|pair| pair.poll_events(end) as u32),
            (PtyControl::Consume { count }, _) => self.pairs.get_mut(id)?.consume(end, count as usize).map(|()| 0),
            (PtyControl::Name, End::Master) => self.pairs.master_mut(id).map(|_| id.number()),
            (PtyControl::Grant { uid, gid }, End::Master) => self.grant(id, uid, gid).map(|()| 0),
            (PtyControl::Unlock, End::Master) => self.unlock(id).map(|()| 0),
            (control, _) => self.pairs.get_mut(id)?.terminal_control(end, control),
        }
    }

    fn visit_directory(
        &mut self, node: PtyNode, offset: u64, mut visit: impl FnMut(DirectoryEntry<'_>) -> bool,
    ) -> Result<(), u32> {
        match node {
            PtyNode::Root => {
                for (index, (node, kind, name)) in [
                    (PtyNode::Multiplexer, DT_CHR, b"ptmx".as_slice()),
                    (PtyNode::Slaves, DT_DIR, b"pts".as_slice()),
                ].into_iter().enumerate() {
                    let next = index as u64 + 1;
                    if next > offset && !visit(DirectoryEntry { qid: self.qid(node), next, kind, name }) {
                        break;
                    }
                }
            }
            PtyNode::Slaves => {
                let mut cookie = offset;
                while let Some(id) = self.pairs.visible_after(cookie) {
                    cookie = u64::from(id.number());
                    let mut digits = [0; 10];
                    if !visit(DirectoryEntry {
                        qid: self.qid(PtyNode::Slave(id)), next: cookie,
                        kind: DT_CHR, name: id.name(&mut digits),
                    }) {
                        break;
                    }
                }
            }
            _ => return Err(ENOTDIR),
        }
        Ok(())
    }
}

fn stream(node: PtyNode) -> Result<(PtyId, End), u32> {
    match node {
        PtyNode::Master(id) => Ok((id, End::Master)),
        PtyNode::Slave(id) => Ok((id, End::Slave)),
        PtyNode::Multiplexer => Err(EINVAL),
        _ => Err(EISDIR),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ninep::{Client, Fid, Session, Walk}, EACCES, EAGAIN, EIO, ENOSPC};
    use crate::poll::{POLLHUP, POLLOUT, READ_EVENTS};
    use core::cell::RefCell;

    fn walked(
        client: &mut Client<'_, impl FnMut(&mut [u8], usize) -> Result<usize, u32>>,
        root: Fid, names: &[&[u8]],
    ) -> Fid {
        let Walk::Complete { fid, .. } = client.walk(root, names).unwrap() else {
            panic!("expected a complete walk");
        };
        fid
    }

    #[test]
    fn clone_streams_preserve_open_fids_and_retire_slave_paths() {
        let session = RefCell::new(Session::new(PtyExport::new(), 512));
        let mut reply = [0; 512];
        let mut exchange = |bytes: &mut [u8], size| {
            let len = session.borrow_mut().handle(&bytes[..size], &mut reply).unwrap();
            bytes[..len].copy_from_slice(&reply[..len]);
            Ok(len)
        };
        let mut frame = [0; 512];
        let mut client = Client::new(&mut frame, &mut exchange);
        client.negotiate().unwrap();
        let (root, _) = client.attach(0, b"root", b"").unwrap();
        let clone = walked(&mut client, root, &[b"ptmx"]);
        let master = client.open(clone, O_RDWR).unwrap();
        let (_, master_stat) = client.getattr(clone, DEV_MOUNT_ID).unwrap();
        let id = PtyId::from_master_device(master_stat.st_rdev).unwrap();
        let mut name = [0; 10];
        let name = id.name(&mut name);
        let directory = walked(&mut client, root, &[b"pts"]);
        let directory = client.open(directory, O_RDONLY | O_DIRECTORY).unwrap();
        let mut entries = client.read_directory(directory, 0, 256).unwrap();
        let listed = entries.next_entry().unwrap().unwrap();
        assert_eq!((listed.name, listed.next), (name, u64::from(id.number())));
        assert!(entries.next_entry().unwrap().is_none());
        let slave_fid = walked(&mut client, root, &[b"pts", name]);
        let stale_fid = walked(&mut client, root, &[b"pts", name]);
        assert_eq!(client.open(slave_fid, O_RDWR), Err(EACCES));
        assert_eq!(client.pty_control(master, PtyControl::Events), Ok(POLLOUT as u32));
        let mut unopened = master;
        unopened.fid = stale_fid;
        assert_eq!(client.pty_control(unopened, PtyControl::Events), Err(crate::EBADF));
        assert_eq!(client.pty_control(directory, PtyControl::Events), Err(crate::ENOTTY));
        assert_eq!(client.pty_control(master, PtyControl::Name), Ok(id.number()));
        assert_eq!(client.pty_control(master, PtyControl::Grant { uid: 17, gid: 23 }), Ok(0));
        assert_eq!(client.open(slave_fid, O_RDWR), Err(EACCES));
        assert_eq!(client.pty_control(master, PtyControl::Unlock), Ok(0));
        let slave = client.open(slave_fid, O_RDWR).unwrap();
        assert_eq!(client.pty_control(master, PtyControl::OutputGeneration), Err(crate::ENOTTY));
        assert_eq!(client.pty_control(unopened, PtyControl::OutputGeneration), Err(crate::EBADF));
        assert_eq!(client.pty_control(slave, PtyControl::OutputGeneration), Ok(0));
        let window = crate::termios::WinSize { ws_row: 42, ws_col: 120 };
        assert_eq!(client.pty_control(master, PtyControl::SetWindowSize(window)), Ok(0));
        assert_eq!(client.pty_control(slave, PtyControl::WindowSize), Ok(window.encode()));
        let events = client.pty_control(slave, PtyControl::TakeEvents).unwrap();
        assert_eq!(PtyId::decode_events(events), Some((id, dcpu32_os_abi::terminal::WINDOW_CHANGE)));
        assert_eq!(client.pty_control(master, PtyControl::TakeEvents), Ok(0));
        assert_eq!(client.pty_control(directory, PtyControl::Flush { queue: crate::termios::TCIOFLUSH }), Err(crate::ENOTTY));
        assert_eq!(client.pty_control(unopened, PtyControl::Flow { action: crate::termios::TCOON }), Err(crate::EBADF));
        let (_, stat) = client.getattr(slave_fid, DEV_MOUNT_ID).unwrap();
        assert_eq!((stat.st_uid, stat.st_gid, stat.st_mode), (17, 23, S_IFCHR | 0o600));
        let mut bytes = [0; 8];
        assert_eq!(client.read(master, 0, &mut bytes), Err(EAGAIN));
        assert_eq!(client.write(master, 99, b"input"), Ok(5));
        assert_eq!(client.read(slave, 0, &mut bytes), Ok(5));
        assert_eq!(&bytes[..5], b"input");
        assert_eq!(client.pty_control(slave, PtyControl::OutputGeneration), Ok(1));
        assert_eq!(client.write(slave, 0, b"output"), Ok(6));
        assert_eq!(client.read(master, 12, &mut bytes), Ok(6));
        assert_eq!(&bytes[..6], b"output");
        assert_eq!(client.pty_control(slave, PtyControl::OutputGeneration), Ok(7));

        use crate::termios::{ECHO, ICANON, TCSADRAIN, TCOOFF, TCOON};
        let raw = client.pty_attrs(slave, None).unwrap();
        let cooked = crate::termios::Termios { c_lflag: ICANON | ECHO, ..raw };
        client.pty_attrs(slave, Some((crate::termios::TCSANOW, cooked))).unwrap();
        assert_eq!(client.pty_control(slave, PtyControl::Flow { action: TCOOFF }), Ok(0));
        assert_eq!(client.write(master, 0, b"x\n"), Ok(2));
        assert_eq!(client.pty_control(slave, PtyControl::OutputGeneration), Ok(7));
        assert_eq!(client.pty_control(master, PtyControl::Drain), Ok(0));
        assert_eq!(client.pty_control(slave, PtyControl::Drain), Err(EAGAIN));
        for file in [master, slave] {
            assert_eq!(client.pty_control(file, PtyControl::AttributesDrainReady), Err(EAGAIN));
            assert_eq!(client.pty_attrs(file, Some((TCSADRAIN, raw))), Err(EAGAIN));
        }
        assert_eq!(client.pty_attrs(slave, None), Ok(cooked));
        assert_eq!(client.pty_control(slave, PtyControl::Flow { action: TCOON }), Ok(0));
        assert_eq!(client.pty_control(slave, PtyControl::OutputGeneration), Ok(9));
        assert_eq!(client.pty_control(master, PtyControl::AttributesDrainReady), Ok(0));
        assert_eq!(client.pty_control(slave, PtyControl::AttributesDrainReady), Ok(0));
        assert_eq!(client.read(master, 0, &mut bytes), Ok(2));
        assert_eq!(&bytes[..2], b"x\n");
        assert_eq!(client.read(slave, 0, &mut bytes), Ok(2));
        assert_eq!(&bytes[..2], b"x\n");
        assert_eq!(client.pty_attrs(master, Some((TCSADRAIN, raw))), Ok(raw));

        let block = [0x5a; 256];
        let blocks = crate::pipe::CAPACITY / block.len();
        for _ in 0..blocks {
            assert_eq!(client.write(master, 0, &block), Ok(block.len()));
        }
        assert_eq!(client.write(master, 0, b"full"), Err(EAGAIN));
        assert_eq!(client.pty_control(master, PtyControl::Events), Ok(0));
        assert_eq!(client.pty_control(slave, PtyControl::Events), Ok((READ_EVENTS | POLLOUT) as u32));
        let mut read_block = [0; 256];
        for _ in 0..blocks {
            assert_eq!(client.read(slave, 0, &mut read_block), Ok(read_block.len()));
            assert_eq!(read_block, block);
        }

        use crate::termios::{ISIG, TCSANOW, VINTR};
        let mut attrs = client.pty_attrs(slave, None).unwrap();
        attrs.c_lflag = ISIG;
        client.pty_attrs(slave, Some((TCSANOW, attrs))).unwrap();
        for _ in 0..blocks {
            assert_eq!(client.write_pty_input(master, &block), Ok((Ok(block.len()), 0)));
        }
        assert_eq!(client.write_pty_input(master, b"full"), Ok((Err(EAGAIN), 0)));
        assert_eq!(client.pty_control(master, PtyControl::Events), Ok(0));
        assert_eq!(client.pty_control(master, PtyControl::WriteReady { first: b'f' }), Err(EAGAIN));
        let interrupt = attrs.c_cc[VINTR];
        assert_eq!(client.pty_control(master, PtyControl::WriteReady { first: interrupt }), Ok(0));
        assert_eq!(client.pty_control(master, PtyControl::TakeEvents), Ok(0));
        let (written, events) = client.write_pty_input(master, &[interrupt]).unwrap();
        assert_eq!(written, Ok(1));
        assert_eq!(PtyId::decode_events(events), Some((id, dcpu32_os_abi::terminal::INTERRUPT)));
        assert_eq!(client.read(slave, 0, &mut bytes), Err(EAGAIN));

        use crate::termios::{ONLCR, OPOST, TCIOFF};
        attrs.c_oflag = ONLCR | OPOST;
        client.pty_attrs(slave, Some((TCSANOW, attrs))).unwrap();
        for _ in 0..blocks {
            assert_eq!(client.write(slave, 0, &block), Ok(block.len()));
        }
        assert_eq!(client.pty_control(slave, PtyControl::FlowReady { action: TCIOFF }), Err(EAGAIN));
        assert_eq!(client.read(master, 0, &mut bytes[..1]), Ok(1));
        assert_eq!(client.pty_control(slave, PtyControl::FlowReady { action: TCIOFF }), Ok(0));
        assert_eq!(client.pty_control(slave, PtyControl::WriteReady { first: b'\n' }), Err(EAGAIN));
        assert_eq!(client.pty_control(slave, PtyControl::WriteReady { first: b'!' }), Ok(0));
        assert_eq!(client.pty_control(slave, PtyControl::WriteReady { first: b'!' }), Ok(0));
        assert_eq!(client.read(master, 0, &mut bytes), Ok(bytes.len()));
        for _ in 1..blocks {
            assert_eq!(client.read(master, 0, &mut read_block), Ok(read_block.len()));
            assert_eq!(read_block, block);
        }
        assert_eq!(client.read(master, 0, &mut read_block), Ok(block.len() - bytes.len() - 1));
        assert_eq!(client.read(master, 0, &mut bytes), Err(EAGAIN));
        let read_only = walked(&mut client, root, &[b"pts", name]);
        let read_only = client.open(read_only, O_RDONLY).unwrap();
        assert_eq!(client.pty_control(read_only, PtyControl::WriteReady { first: b'!' }), Err(crate::EBADF));
        client.clunk(slave_fid).unwrap();
        assert_eq!(client.pty_control(read_only, PtyControl::WindowSize), Ok(window.encode()));
        client.clunk(read_only.fid).unwrap();
        let slave_fid = walked(&mut client, root, &[b"pts", name]);
        let slave = client.open(slave_fid, O_RDWR).unwrap();
        assert_eq!(client.pty_control(slave, PtyControl::WindowSize), Ok(crate::termios::WinSize::INITIAL.encode()));

        for _ in 1..8 {
            let other = walked(&mut client, root, &[b"ptmx"]);
            client.open(other, O_RDWR).unwrap();
        }
        let replacement = walked(&mut client, root, &[b"ptmx"]);
        assert_eq!(client.open(replacement, O_RDWR), Err(ENOSPC));

        assert_eq!(client.write(master, 0, b"end"), Ok(3));
        client.clunk(clone).unwrap();
        assert_eq!(client.open(stale_fid, O_RDWR), Err(ENOENT));
        assert_eq!(client.open(replacement, O_RDWR), Err(ENOSPC));
        let listed = client.read_directory(directory, 0, 256).unwrap().next_entry().unwrap().unwrap();
        assert!(listed.next > u64::from(id.number()));
        assert_eq!(client.read(slave, 0, &mut bytes), Ok(3));
        assert_eq!(&bytes[..3], b"end");
        assert_eq!(client.read(slave, 0, &mut bytes), Ok(0));
        assert_eq!(client.pty_control(slave, PtyControl::Events), Ok((READ_EVENTS | POLLHUP) as u32));
        assert_eq!(client.pty_control(master, PtyControl::Events), Err(crate::EBADF));
        assert_eq!(client.write(slave, 0, b"lost"), Err(EIO));
        client.clunk(slave_fid).unwrap();

        client.open(replacement, O_RDWR).unwrap();
        let (_, new_master) = client.getattr(replacement, DEV_MOUNT_ID).unwrap();
        assert_ne!(master_stat.st_rdev, new_master.st_rdev);
        assert!(matches!(client.walk(root, &[b"pts", name]), Ok(Walk::Partial { count: 1 })));
        assert_eq!(client.open(stale_fid, O_RDWR), Err(ENOENT));
    }
}
