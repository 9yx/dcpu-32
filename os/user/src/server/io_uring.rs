//! The POSIX service consumes SQEs and publishes CQEs. A 9P fid pins sysmem
//! pages. Local pages are accessed directly and remote-owner pages through 9P.
use super::*;
use crate::{io_uring::*, EAGAIN, EBUSY, ECANCELED, EMFILE};
use core::sync::atomic::{fence, Ordering};

#[derive(Clone, Copy)]
struct Pending {
    data: u64,
    file: Option<OpenFile>,
    events: i16,
    caller: u32,
}
#[derive(Clone, Copy)]
struct Backing {
    node: Node,
    #[cfg(target_arch = "dcpu32")]
    local: Option<u32>,
}
#[derive(Clone, Copy)]
struct Ring {
    file: OpenFile,
    node: Backing,
    entries: u32,
    head: u32,
    tail: u32,
    pending: [Option<Pending>; MAX as usize],
    fixed: [Option<OpenFile>; 16],
    fixed_count: usize,
}
pub(super) struct Rings {
    slots: [Option<Ring>; 4],
    waits: [Option<(u32, u32, usize, u32)>; MAX_TASKS],
    count: usize,
    last_sweep: u32,
}
impl Rings {
    pub(super) const fn new() -> Self {
        Self {
            slots: [None; 4],
            waits: [None; MAX_TASKS],
            count: 0,
            last_sweep: 0,
        }
    }
    fn index(&self, file: OpenFile) -> Option<usize> {
        self.slots
            .iter()
            .position(|r| r.as_ref().is_some_and(|r| r.file == file))
    }
    pub(super) fn contains(&self, file: OpenFile) -> bool {
        self.count != 0 && self.index(file).is_some()
    }
    pub(super) fn poll_files(&self) -> impl Iterator<Item = OpenFile> + '_ {
        self.slots
            .iter()
            .flatten()
            .flat_map(|r| r.pending.iter().flatten().filter_map(|p| p.file))
    }
    pub(super) fn readiness<D: BlockDevice>(
        &self,
        file: OpenFile,
        fs: &mut FileSystem<'_, D>,
    ) -> Option<i16> {
        if self.count == 0 {
            return None;
        }
        let r = self.slots[self.index(file)?].as_ref()?;
        let mut bytes = [0; 4];
        #[cfg(target_arch = "dcpu32")]
        if let Some(base) = r.node.local {
            unsafe { crate::shared_ram::read_mapped(base as usize + CQ_HEAD, &mut bytes) };
            return Some(if u32::from_le_bytes(bytes) != r.tail {
                crate::poll::POLLIN
            } else {
                0
            });
        }
        let count = fs.read(r.node.node, CQ_HEAD as u64, &mut bytes);
        Some(if count != Ok(4) {
            crate::poll::POLLERR
        } else if u32::from_le_bytes(bytes) != r.tail {
            crate::poll::POLLIN
        } else {
            0
        })
    }
    pub(super) fn waiting(&self, caller: u32) -> bool {
        task_slot(caller).is_some_and(|s| self.waits[s].is_some_and(|w| w.0 == caller))
    }
    pub(super) fn cancel_wait(&mut self, caller: u32) -> bool {
        if self.waiting(caller) {
            self.waits[task_slot(caller).unwrap()] = None;
            true
        } else {
            false
        }
    }
}
impl<D: BlockDevice> Server<'_, D> {
    fn ring_read(&mut self, node: Backing, off: usize, b: &mut [u8]) -> Result<(), u32> {
        #[cfg(target_arch = "dcpu32")]
        if let Some(base) = node.local {
            // The retained sysmem fid pins the two pages for this ring.
            unsafe { crate::shared_ram::read_mapped(base as usize + off, b) };
            return Ok(());
        }
        if self.fs.read(node.node, off as u64, b)? == b.len() {
            Ok(())
        } else {
            Err(EIO)
        }
    }
    fn ring_write(&mut self, node: Backing, off: usize, b: &[u8]) -> Result<(), u32> {
        #[cfg(target_arch = "dcpu32")]
        if let Some(base) = node.local {
            unsafe { crate::shared_ram::write_mapped(base as usize + off, b) };
            return Ok(());
        }
        if self
            .fs
            .write(
                node.node,
                off as u64,
                O_RDWR,
                b,
                &mut FileSizeLimit::new(u32::MAX),
            )?
            .0
            == b.len()
        {
            Ok(())
        } else {
            Err(EIO)
        }
    }
    fn ring_word(&mut self, node: Backing, off: usize) -> Result<u32, u32> {
        let mut b = [0; 4];
        self.ring_read(node, off, &mut b)?;
        Ok(u32::from_le_bytes(b))
    }
    fn cq_count(&mut self, i: usize) -> Result<u32, u32> {
        let r = self.rings.slots[i].as_ref().ok_or(EBADF)?;
        let (node, tail, n) = (r.node, r.tail, r.entries);
        let head = self.ring_word(node, CQ_HEAD)?;
        let count = tail.wrapping_sub(head);
        if count > 2 * n {
            Err(EINVAL)
        } else {
            Ok(count)
        }
    }
    fn ring_complete(&mut self, i: usize, data: u64, result: i32) -> Result<(), u32> {
        let r = self.rings.slots[i].as_ref().ok_or(EBADF)?;
        let (node, tail, mask) = (r.node, r.tail, r.entries * 2 - 1);
        let mut cqe = [0; 16];
        cqe[..8].copy_from_slice(&data.to_le_bytes());
        cqe[8..12].copy_from_slice(&result.to_le_bytes());
        self.ring_write(node, CQES + (tail & mask) as usize * 16, &cqe)?;
        fence(Ordering::Release);
        let next = tail.wrapping_add(1);
        self.ring_write(node, CQ_TAIL, &next.to_le_bytes())?;
        self.rings.slots[i].as_mut().unwrap().tail = next;
        Ok(())
    }
    fn poll_ring_file(&mut self, p: Pending, terminal: i16) -> i16 {
        let file = p.file.unwrap();
        let readiness = if let Some(events) = self.rings.readiness(file, &mut self.fs) {
            events
        } else if let Some(id) = self.files.linux_id(file) {
            self.linux
                .events(id, p.caller, self.poll_clock, &self.fs.notices)
        } else {
            super::poll::file_events(
                Ok(file),
                &mut self.files,
                &mut self.fs,
                &mut self.network,
                false,
                terminal,
                if self.terminal.output_stopped() {
                    0
                } else {
                    crate::poll::POLLOUT
                },
                &mut [None; 32],
                &mut false,
            )
        };
        readiness & (p.events | crate::poll::POLLERR | crate::poll::POLLHUP)
    }
    fn finish_ring_job(&mut self, i: usize, j: usize, res: i32) -> Result<(), u32> {
        let p = self.rings.slots[i].as_ref().unwrap().pending[j].ok_or(EINVAL)?;
        self.ring_complete(i, p.data, res)?;
        self.rings.slots[i].as_mut().unwrap().pending[j] = None;
        if let Some(f) = p.file {
            self.files.release_io(f);
        }
        Ok(())
    }
    pub(super) fn ring_watches_terminal(&self) -> bool {
        self.rings.count != 0
            && self
                .rings
                .poll_files()
                .any(|f| self.files.terminal_access(f).is_some_and(|(r, _)| r))
    }
    pub(super) fn ring_network_deadline(&self) -> Option<u64> {
        if self.rings.count == 0 {
            return None;
        }
        let files = &self.files;
        let watching = self
            .rings
            .poll_files()
            .any(|f| matches!(f,OpenFile::Socket(i) if files.internet_handle(i).is_some()));
        if watching {
            (self.poll_clock)()
                .ok()
                .map(|t| t.saturating_add(super::INTERNET_POLL_US))
        } else {
            None
        }
    }
    pub(super) fn sweep_rings(&mut self) {
        if self.rings.count == 0 || self.rings.last_sweep == self.files.release_epoch {
            return;
        }
        self.rings.last_sweep = self.files.release_epoch;
        for i in 0..self.rings.slots.len() {
            let Some(r) = self.rings.slots[i].as_ref() else {
                continue;
            };
            if self
                .processes
                .iter()
                .any(|p| p.descriptors.contains(r.file))
                || self.files.queued_right(r.file)
            {
                continue;
            }
            for p in r.pending.iter().flatten() {
                if let Some(f) = p.file {
                    self.files.release_io(f)
                }
            }
            for f in r.fixed.iter().flatten() {
                self.files.release_io(*f)
            }
            self.files.release_io(r.file);
            self.rings.slots[i] = None;
            self.rings.count -= 1;
            for w in self.rings.waits.iter_mut().flatten() {
                if w.2 == i {
                    w.2 = usize::MAX;
                }
            }
        }
    }
    pub(super) fn next_ring_reply(&mut self, put: &mut impl FnMut(u8)) -> Option<(u32, Message)> {
        if self.rings.count == 0 && self.rings.waits.iter().all(Option::is_none) {
            return None;
        }
        let terminal = if self.ring_watches_terminal() && self.terminal.readable(put) {
            crate::poll::READ_EVENTS
        } else {
            0
        };
        for i in 0..self.rings.slots.len() {
            if self.rings.slots[i].is_none() {
                continue;
            }
            for j in 0..MAX as usize {
                let Some(p) = self.rings.slots[i].as_ref().unwrap().pending[j] else {
                    continue;
                };
                if p.file.is_some() {
                    let events = self.poll_ring_file(p, terminal);
                    if events != 0 {
                        let _ = self.finish_ring_job(i, j, events as i32);
                    }
                }
            }
        }
        for j in 0..MAX_TASKS {
            let Some((caller, _, i, min)) = self.rings.waits[j] else {
                continue;
            };
            match if i == usize::MAX {
                Err(EBADF)
            } else {
                self.cq_count(i)
            } {
                Ok(n) if n < min => continue,
                result => {
                    self.rings.waits[j] = None;
                    return Some((caller, [result.err().unwrap_or(0), 0, 0, 0]));
                }
            }
        }
        None
    }
    pub(super) fn reset_ring_process(&mut self, pid: u32) {
        if self.rings.count == 0 {
            return;
        }
        for w in &mut self.rings.waits {
            if w.is_some_and(|(_, p, _, _)| p == pid) {
                *w = None;
            }
        }
        for i in 0..self.rings.slots.len() {
            if self.rings.slots[i].is_none() {
                continue;
            }
            for j in 0..MAX as usize {
                let p = self.rings.slots[i].as_ref().unwrap().pending[j];
                if p.is_some_and(|p| p.file.is_none() && p.caller == pid) {
                    let _ = self.finish_ring_job(i, j, -(ECANCELED as i32));
                }
            }
        }
    }
    pub(super) fn uring_request(
        &mut self,
        slot: usize,
        caller: u32,
        r: Message,
    ) -> Result<Option<u32>, u32> {
        let [op, fd, b, c] = r;
        let file = self.processes[slot].descriptors.get(fd)?;
        if op == URING_BIND {
            if b == 0 || b > MAX || !b.is_power_of_two() || self.rings.contains(file) {
                return Err(EINVAL);
            }
            let OpenFile::Filesystem(idx) = file else {
                return Err(EINVAL);
            };
            let desc = *self.files.file_ref(idx);
            let Node::Remote(stat, Some(_)) = desc.node else {
                return Err(EINVAL);
            };
            if !desc.node.is_device_mount()
                || stat.st_ino >> 32 != 4
                || !desc.can_write()
                || self.fs.stat(desc.node)?.st_size != 8192
            {
                return Err(EINVAL);
            }
            let i = self
                .rings
                .slots
                .iter()
                .position(Option::is_none)
                .ok_or(EMFILE)?;
            let backing = Backing {
                node: desc.node,
                #[cfg(target_arch = "dcpu32")]
                local: self
                    .fs
                    .shared_remote_extent(desc.node, desc.node.remote_handle())?
                    .filter(|(owner, e)| *owner == dcpu32_os_abi::SERVER_PID && e.bytes >= 8192)
                    .map(|(_, e)| e.address),
            };
            self.files.retain(file);
            self.rings.slots[i] = Some(Ring {
                file,
                node: backing,
                entries: b,
                head: 0,
                tail: 0,
                pending: [None; MAX as usize],
                fixed: [None; 16],
                fixed_count: 0,
            });
            self.rings.count += 1;
            return Ok(Some(0));
        }
        let i = self.rings.index(file).ok_or(EINVAL)?;
        match (op >> 16) & 255 {
            0 => {
                let max = (op >> 24).max(1).min(MAX);
                let mut count = 0;
                let mut token = 0;
                while count < max {
                    match self.fetch_ring(i, slot, caller) {
                        Ok(0) => break,
                        Ok(t) => {
                            count += 1;
                            token = t;
                            if t >= 2 {
                                break;
                            }
                        }
                        Err(_) if count != 0 => break,
                        Err(e) => return Err(e),
                    }
                }
                Ok(Some((count << 8) | token))
            }
            1 => {
                let j = b as usize;
                if j >= MAX as usize {
                    return Err(EINVAL);
                }
                let p = self.rings.slots[i].as_ref().unwrap().pending[j].ok_or(EINVAL)?;
                if p.file.is_some() || p.caller != self.processes[slot].pid {
                    return Err(EPERM);
                }
                self.finish_ring_job(i, j, c as i32)?;
                Ok(Some(0))
            }
            2 => {
                if b > self.rings.slots[i].as_ref().unwrap().entries * 2 {
                    return Err(EINVAL);
                }
                if self.cq_count(i)? >= b {
                    return Ok(Some(0));
                }
                self.rings.waits[task_slot(caller).ok_or(EINVAL)?] =
                    Some((caller, self.processes[slot].pid, i, b));
                Ok(None)
            }
            3 => Ok(Some(0)),
            4 => {
                let len = c as usize;
                if len == 0 || len > 64 || len % 4 != 0 {
                    return Err(EINVAL);
                }
                if self.rings.slots[i].as_ref().unwrap().fixed_count != 0 {
                    return Err(EBUSY);
                }
                let mut bytes = [0; 64];
                (self.copy_input)(caller, &mut bytes[..len])?;
                let mut files = [None; 16];
                for (j, id) in bytes[..len].chunks_exact(4).enumerate() {
                    let fd = i32::from_le_bytes(id.try_into().unwrap());
                    if fd == -1 {
                        continue;
                    }
                    let f = self.processes[slot].descriptors.get(fd as u32)?;
                    if self.rings.contains(f) {
                        return Err(EBADF);
                    }
                    files[j] = Some(f);
                }
                for f in files.iter().flatten() {
                    self.files.retain(*f)
                }
                let r = self.rings.slots[i].as_mut().unwrap();
                r.fixed = files;
                r.fixed_count = len / 4;
                Ok(Some(0))
            }
            5 => {
                let r = self.rings.slots[i].as_mut().unwrap();
                if r.fixed_count == 0 {
                    return Err(crate::ENXIO);
                }
                for f in &mut r.fixed {
                    if let Some(f) = f.take() {
                        self.files.release_io(f)
                    }
                }
                r.fixed_count = 0;
                Ok(Some(0))
            }
            _ => Err(EINVAL),
        }
    }
    fn fetch_ring(&mut self, i: usize, slot: usize, caller: u32) -> Result<u32, u32> {
        let r = self.rings.slots[i].as_ref().unwrap();
        let (head, n, node, pending) = (
            r.head,
            r.entries,
            r.node,
            r.pending.iter().flatten().count() as u32,
        );
        let tail = self.ring_word(node, 4)?;
        fence(Ordering::Acquire);
        let available = tail.wrapping_sub(head);
        if available == 0 {
            return Ok(0);
        }
        if available > n {
            return Err(EINVAL);
        }
        if self.cq_count(i)? + pending >= 2 * n {
            return Err(EBUSY);
        }
        let index = self.ring_word(node, SQ_ARRAY + (head & (n - 1)) as usize * 4)?;
        let next = head.wrapping_add(1);
        if index >= n {
            let dropped = self.ring_word(node, 20)?.wrapping_add(1);
            self.ring_write(node, 20, &dropped.to_le_bytes())?;
            self.ring_write(node, 0, &next.to_le_bytes())?;
            self.rings.slots[i].as_mut().unwrap().head = next;
            return Ok(1);
        }
        let mut s = [0; 64];
        self.ring_read(node, 4096 + index as usize * 64, &mut s)?;
        let word = |a: usize| u32::from_le_bytes(s[a..a + 4].try_into().unwrap());
        let long = |a: usize| u64::from_le_bytes(s[a..a + 8].try_into().unwrap());
        let fd = word(4);
        let data = long(32);
        let result = if s[1] & !1 != 0 || s[2..4] != [0; 2] || s[42..44] != [0; 2] {
            Err(EINVAL)
        } else {
            match s[0] {
                NOP => Ok(0),
                ASYNC_CANCEL | POLL_REMOVE if word(28) == 0 => {
                    let pos = self.rings.slots[i]
                        .as_ref()
                        .unwrap()
                        .pending
                        .iter()
                        .position(|p| p.is_some_and(|p| p.data == long(16)));
                    match pos {
                        None => Err(ENOENT),
                        Some(j)
                            if self.rings.slots[i].as_ref().unwrap().pending[j]
                                .unwrap()
                                .file
                                .is_none() =>
                        {
                            Err(crate::EALREADY)
                        }
                        Some(j) => {
                            self.finish_ring_job(i, j, -(ECANCELED as i32))?;
                            Ok(0)
                        }
                    }
                }
                POLL_ADD | crate::io_uring::READ | crate::io_uring::WRITE => {
                    let file = if s[1] & 1 == 0 {
                        self.processes[slot].descriptors.get(fd)
                    } else {
                        self.rings.slots[i]
                            .as_ref()
                            .unwrap()
                            .fixed
                            .get(fd as usize)
                            .copied()
                            .flatten()
                            .ok_or(EBADF)
                    };
                    if let Ok(file) = file {
                        let poll = s[0] == POLL_ADD;
                        let p = Pending {
                            data,
                            file: poll.then_some(file),
                            events: word(28) as i16,
                            caller: if poll {
                                caller
                            } else {
                                self.processes[slot].pid
                            },
                        };
                        if !poll && word(28) != 0 || poll && word(24) != 0 {
                            Err(EINVAL)
                        } else if let Some(events) =
                            poll.then(|| self.poll_ring_file(p, 0)).filter(|&e| e != 0)
                        {
                            Ok(events as i32)
                        } else if let Some(j) = self.rings.slots[i]
                            .as_ref()
                            .unwrap()
                            .pending
                            .iter()
                            .position(Option::is_none)
                        {
                            if !poll {
                                let table = &mut self.processes[slot].descriptors;
                                let pinned = table.dup_from(
                                    file,
                                    0,
                                    (crate::FD_CLOEXEC | crate::FD_CLOFORK) as u8,
                                    &mut self.files,
                                )?;
                                let ring_file = self.rings.slots[i].as_ref().unwrap().file;
                                let ring_pin = match table.dup_from(
                                    ring_file,
                                    0,
                                    (crate::FD_CLOEXEC | crate::FD_CLOFORK) as u8,
                                    &mut self.files,
                                ) {
                                    Ok(f) => f,
                                    Err(e) => {
                                        let _ = table.close(pinned, &mut self.files);
                                        return Err(e);
                                    }
                                };
                                s[4..8].copy_from_slice(&pinned.to_le_bytes());
                                s[56..60].copy_from_slice(&ring_pin.to_le_bytes());
                                if let Err(e) = (self.copy_caller)(caller, &s) {
                                    let _ = table.close(pinned, &mut self.files);
                                    let _ = table.close(ring_pin, &mut self.files);
                                    return Err(e);
                                }
                            }
                            self.ring_write(node, 0, &next.to_le_bytes())?;
                            if poll {
                                self.files.retain(file);
                            }
                            let r = self.rings.slots[i].as_mut().unwrap();
                            r.head = next;
                            r.pending[j] = Some(p);
                            return Ok(if poll { 1 } else { 2 + j as u32 });
                        } else {
                            Err(EAGAIN)
                        }
                    } else {
                        Err(EBADF)
                    }
                }
                _ => Err(EINVAL),
            }
        };
        self.ring_complete(i, data, result.unwrap_or_else(|e| -(e as i32)))?;
        self.ring_write(node, 0, &next.to_le_bytes())?;
        self.rings.slots[i].as_mut().unwrap().head = next;
        Ok(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn full_cq_preserves_sq_head_and_wraps_after_consumption() {
        let mut ram = [0; 65536];
        let mut scratch = [];
        let mut server = Server::with_process_ops(
            NoDisk,
            |_, _| unreachable!(),
            |_, _, _| unreachable!(),
            &mut scratch,
        )
        .with_tmpfs(&mut ram);
        let mut call = |r| server.dispatch(1, r, |_| {}, |_| Ok(None));
        assert_eq!(
            call([OPEN_BEGIN | (8 << 16), O_CREAT | O_RDWR, 0o600, 0]),
            [0; 4]
        );
        let fd = call([
            OPEN_CHUNK | (8 << 16),
            0,
            u32::from_le_bytes(*b"/tmp"),
            u32::from_le_bytes(*b"/rng"),
        ])[1];
        let file = server.processes[0].descriptors.get(fd).unwrap();
        let OpenFile::Filesystem(index) = file else {
            panic!()
        };
        let node = server.files.file_ref(index).node;
        server
            .fs
            .resize(node, 8192, &mut FileSizeLimit::new(u32::MAX))
            .unwrap();
        let backing = Backing { node };
        server.files.retain(file);
        server.rings.count = 1;
        server.rings.slots[0] = Some(Ring {
            file,
            node: backing,
            entries: 2,
            head: u32::MAX,
            tail: u32::MAX,
            pending: [None; MAX as usize],
            fixed: [None; 16],
            fixed_count: 0,
        });
        server
            .ring_write(backing, CQ_HEAD, &u32::MAX.to_le_bytes())
            .unwrap();
        for tail in [1u32, 3] {
            server.ring_write(backing, 4, &tail.to_le_bytes()).unwrap();
            assert_eq!(
                server.uring_request(0, 1, [URING_OP | (2 << 24), fd, 0, 64]),
                Ok(Some(513))
            );
        }
        assert_eq!(server.cq_count(0), Ok(4));
        server.ring_write(backing, 4, &4u32.to_le_bytes()).unwrap();
        assert_eq!(server.fetch_ring(0, 0, 1), Err(EBUSY));
        assert_eq!(server.ring_word(backing, 0), Ok(3));
        server
            .ring_write(backing, CQ_HEAD, &0u32.to_le_bytes())
            .unwrap();
        assert_eq!(server.fetch_ring(0, 0, 1), Ok(1));
        assert_eq!(server.cq_count(0), Ok(4));
        server.ring_write(backing, 4, &5u32.to_le_bytes()).unwrap();
        server
            .ring_write(backing, CQ_HEAD, &1u32.to_le_bytes())
            .unwrap();
        server
            .ring_write(backing, SQ_ARRAY, &999u32.to_le_bytes())
            .unwrap();
        assert_eq!(server.fetch_ring(0, 0, 1), Ok(1));
        assert_eq!(server.ring_word(backing, 20), Ok(1));
        assert_eq!(server.cq_count(0), Ok(3));
    }
}
