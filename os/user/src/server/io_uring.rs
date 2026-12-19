//! The POSIX service consumes SQEs and publishes CQEs. A 9P fid pins sysmem
//! pages. Local pages are accessed directly and remote-owner pages through 9P.
use super::*;
use crate::{allocator::Buffer, descriptors::OPEN_MAX};
use crate::{io_uring::*, EBUSY, ECANCELED, EMFILE};
use core::sync::atomic::{fence, Ordering};

#[derive(Clone, Copy)]
struct Pending {
    data: u64,
    file: Option<OpenFile>,
    events: i16,
    caller: u32,
    worker: Option<u32>,
    worker_handshake: bool,
    canceled: bool,
}
#[derive(Clone, Copy)]
struct Backing {
    node: Node,
    #[cfg(target_arch = "dcpu32")]
    local: Option<u32>,
}
struct Ring {
    file: OpenFile,
    node: Backing,
    layout: RingLayout,
    head: u32,
    tail: u32,
    pending: Buffer<Option<Pending>>,
    fixed: Buffer<Option<OpenFile>>,
}
pub(super) struct Rings {
    slots: [Option<Ring>; OPEN_MAX],
    waits: [Option<(u32, u32, usize, u32)>; MAX_TASKS],
    count: usize,
    canceled_waiters: [Option<u32>; MAX_TASKS],
    last_sweep: u32,
}
impl Rings {
    pub(super) const fn new() -> Self {
        Self {
            slots: [const { None }; OPEN_MAX],
            waits: [None; MAX_TASKS],
            count: 0,
            canceled_waiters: [None; MAX_TASKS],
            last_sweep: 0,
        }
    }
    fn index(&self, file: OpenFile) -> Option<usize> {
        self.slots
            .iter()
            .position(|r| r.as_ref().is_some_and(|r| r.file == file))
    }
    pub(super) fn layout(&self, file: OpenFile) -> Option<RingLayout> {
        self.slots[self.index(file)?].as_ref().map(|r| r.layout)
    }
    pub(super) fn contains(&self, file: OpenFile) -> bool {
        self.count != 0 && self.index(file).is_some()
    }
    pub(super) fn poll_files(&self) -> impl Iterator<Item = (OpenFile, i16)> + '_ {
        self.slots
            .iter()
            .flatten()
            .flat_map(|r| r.pending.iter().flatten().filter_map(|p| p.file.map(|file| (file, p.events))))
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
            // The retained sysmem fid pins the full negotiated ring extent.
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
        let (node, tail, capacity) = (r.node, r.tail, r.layout.cq);
        let head = self.ring_word(node, CQ_HEAD)?;
        let count = tail.wrapping_sub(head);
        if count > capacity {
            Err(EINVAL)
        } else {
            Ok(count)
        }
    }
    fn ring_complete(&mut self, i: usize, data: u64, result: i32) -> Result<(), u32> {
        let r = self.rings.slots[i].as_ref().ok_or(EBADF)?;
        let (node, tail, mask) = (r.node, r.tail, r.layout.cq - 1);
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
                .any(|(f, _)| self.files.terminal_access(f).is_some_and(|(r, _)| r))
    }
    pub(super) fn ring_network_deadline(&self) -> Option<u64> {
        if self.rings.count == 0 {
            return None;
        }
        let files = &self.files;
        let watching = self
            .rings
            .poll_files()
            .any(|(f, _)| matches!(f,OpenFile::Socket(i) if files.internet_handle(i).is_some()));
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
        if let Some(worker) = self
            .rings
            .canceled_waiters
            .iter_mut()
            .find_map(Option::take)
        {
            return Some((worker, [ECANCELED, 0, 0, 0]));
        }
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
            for j in 0..self.rings.slots[i].as_ref().unwrap().pending.len() {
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
            for j in 0..self.rings.slots[i].as_ref().unwrap().pending.len() {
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
            let layout = RingLayout::new(b, c, if c == 0 { 0 } else { SETUP_CQSIZE })?;
            if b != layout.sq || (c != 0 && c != layout.cq) || self.rings.contains(file) {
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
                || self.fs.stat(desc.node)?.st_size != i64::from(layout.bytes())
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
                    .filter(|(owner, e)| {
                        *owner == dcpu32_os_abi::SERVER_PID && e.bytes >= layout.bytes()
                    })
                    .map(|(_, e)| e.address),
            };
            self.files.retain(file);
            self.rings.slots[i] = Some(Ring {
                file,
                node: backing,
                layout,
                head: 0,
                tail: 0,
                pending: Buffer::new(),
                fixed: Buffer::new(),
            });
            self.rings.count += 1;
            return Ok(Some(0));
        }
        let i = self.rings.index(file).ok_or(EINVAL)?;
        let command = (op >> 16) & 255;
        match command {
            0 | 7 => {
                let extended = command == 7;
                let max = (op >> 24).max(1);
                let mut count = 0;
                let mut token = 0;
                while count < max {
                    match self.fetch_ring(i, slot, caller, extended) {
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
                Ok(Some((count << if extended { 24 } else { 8 }) | token))
            }
            1 => {
                let j = b as usize;
                if j >= self.rings.slots[i].as_ref().unwrap().pending.len() {
                    return Err(EINVAL);
                }
                let p = self.rings.slots[i].as_ref().unwrap().pending[j].ok_or(EINVAL)?;
                if p.file.is_some()
                    || p.caller != self.processes[slot].pid
                    || p.worker.is_some_and(|id| id != caller)
                {
                    return Err(EPERM);
                }
                self.finish_ring_job(i, j, c as i32)?;
                Ok(Some(0))
            }
            6 => {
                let pending = self.rings.slots[i]
                    .as_mut()
                    .unwrap()
                    .pending
                    .get_mut(b as usize)
                    .and_then(Option::as_mut)
                    .ok_or(EINVAL)?;
                if !pending.worker_handshake
                    || pending.file.is_some()
                    || pending.caller != self.processes[slot].pid
                    || pending.worker.is_some()
                {
                    return Err(EPERM);
                }
                pending.worker = Some(caller);
                if pending.canceled {
                    Err(ECANCELED)
                } else {
                    Ok(Some(0))
                }
            }
            2 => {
                if b > self.rings.slots[i].as_ref().unwrap().layout.cq {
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
                if len / 4 > self.processes[slot].descriptors.open_limit().rlim_cur as usize {
                    return Err(EMFILE);
                }
                if len == 0 || len % 4 != 0 {
                    return Err(EINVAL);
                }
                if !self.rings.slots[i].as_ref().unwrap().fixed.is_empty() {
                    return Err(EBUSY);
                }
                let mut bytes = [0; OPEN_MAX * 4];
                (self.copy_input)(caller, &mut bytes[..len])?;
                let mut files = Buffer::new();
                files.resize(len / 4, None)?;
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
                Ok(Some(0))
            }
            5 => {
                let r = self.rings.slots[i].as_mut().unwrap();
                if r.fixed.is_empty() {
                    return Err(crate::ENXIO);
                }
                for f in r.fixed.iter_mut() {
                    if let Some(f) = f.take() {
                        self.files.release_io(f)
                    }
                }
                r.fixed = Buffer::new();
                Ok(Some(0))
            }
            _ => Err(EINVAL),
        }
    }
    fn fetch_ring(
        &mut self,
        i: usize,
        slot: usize,
        caller: u32,
        extended: bool,
    ) -> Result<u32, u32> {
        let r = self.rings.slots[i].as_ref().unwrap();
        let (head, layout, node, pending) = (
            r.head,
            r.layout,
            r.node,
            r.pending.iter().flatten().count() as u32,
        );
        let tail = self.ring_word(node, 4)?;
        fence(Ordering::Acquire);
        let available = tail.wrapping_sub(head);
        if available == 0 {
            return Ok(0);
        }
        if available > layout.sq {
            return Err(EINVAL);
        }
        if self.cq_count(i)? + pending >= layout.cq {
            return Err(EBUSY);
        }
        let index = self.ring_word(
            node,
            layout.sq_array() + (head & (layout.sq - 1)) as usize * 4,
        )?;
        let next = head.wrapping_add(1);
        if index >= layout.sq {
            let dropped = self.ring_word(node, 20)?.wrapping_add(1);
            self.ring_write(node, 20, &dropped.to_le_bytes())?;
            self.ring_write(node, 0, &next.to_le_bytes())?;
            self.rings.slots[i].as_mut().unwrap().head = next;
            return Ok(1);
        }
        let mut s = [0; 64];
        self.ring_read(node, layout.rings_bytes() + index as usize * 64, &mut s)?;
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
                        .position(|p| {
                            p.is_some_and(|p| {
                                p.data == long(16) && (s[0] == ASYNC_CANCEL || p.file.is_some())
                            })
                        });
                    match pos {
                        None => Err(ENOENT),
                        Some(j) => {
                            let p = self.rings.slots[i].as_ref().unwrap().pending[j].unwrap();
                            if p.file.is_some() {
                                self.finish_ring_job(i, j, -(ECANCELED as i32))?;
                                Ok(0)
                            } else if p.canceled || !p.worker_handshake {
                                Err(crate::EALREADY)
                            } else if let Some(worker) = p.worker {
                                // Once a worker has started, only a broker-owned
                                // blocked request can still be interrupted.
                                if self.cancel_io(worker) {
                                    self.rings.canceled_waiters[task_slot(worker).unwrap()] =
                                        Some(worker);
                                    self.rings.slots[i].as_mut().unwrap().pending[j]
                                        .as_mut()
                                        .unwrap()
                                        .canceled = true;
                                    Ok(0)
                                } else {
                                    Err(crate::EALREADY)
                                }
                            } else {
                                self.rings.slots[i].as_mut().unwrap().pending[j]
                                    .as_mut()
                                    .unwrap()
                                    .canceled = true;
                                Ok(0)
                            }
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
                            worker: None,
                            worker_handshake: extended,
                            canceled: false,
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
                        } else {
                            let pending = &mut self.rings.slots[i].as_mut().unwrap().pending;
                            let j = match pending.iter().position(Option::is_none) {
                                Some(index) => index,
                                None => {
                                    let index = pending.len();
                                    pending.extend(&[None])?;
                                    index
                                }
                            };
                            if !poll && !extended && j > u8::MAX as usize - 2 {
                                return Err(crate::EAGAIN);
                            }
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
            layout: RingLayout::new(2, 0, 0).unwrap(),
            head: u32::MAX,
            tail: u32::MAX,
            pending: Buffer::new(),
            fixed: Buffer::new(),
        });
        server
            .ring_write(backing, CQ_HEAD, &u32::MAX.to_le_bytes())
            .unwrap();
        for tail in [1u32, 3] {
            server.ring_write(backing, 4, &tail.to_le_bytes()).unwrap();
            assert_eq!(
                server.uring_request(0, 1, [URING_OP | (2 << 24), fd, 0, 64]),
                Ok(Some((2 << 8) | 1))
            );
        }
        assert_eq!(server.cq_count(0), Ok(4));
        server.ring_write(backing, 4, &4u32.to_le_bytes()).unwrap();
        assert_eq!(server.fetch_ring(0, 0, 1, true), Err(EBUSY));
        assert_eq!(server.ring_word(backing, 0), Ok(3));
        server
            .ring_write(backing, CQ_HEAD, &0u32.to_le_bytes())
            .unwrap();
        assert_eq!(server.fetch_ring(0, 0, 1, true), Ok(1));
        assert_eq!(server.cq_count(0), Ok(4));
        server.ring_write(backing, 4, &5u32.to_le_bytes()).unwrap();
        server
            .ring_write(backing, CQ_HEAD, &1u32.to_le_bytes())
            .unwrap();
        server
            .ring_write(backing, SQ_ARRAY, &999u32.to_le_bytes())
            .unwrap();
        assert_eq!(server.fetch_ring(0, 0, 1, true), Ok(1));
        assert_eq!(server.ring_word(backing, 20), Ok(1));
        assert_eq!(server.cq_count(0), Ok(3));
    }
}
