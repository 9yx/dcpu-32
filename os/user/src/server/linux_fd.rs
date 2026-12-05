//! Anonymous Linux file descriptions serviced by the POSIX broker.
use super::*;
use crate::{
    linux_counter::Counter,
    linux_epoll::{Epolls, EPOLL_MAX},
    linux_events::*,
    poll::{POLLIN, POLLOUT, READ_EVENTS},
    EAGAIN, EMFILE, O_NONBLOCK,
};
const OBJECTS: usize = 32;
#[derive(Clone, Copy)]
enum Kind {
    Inotify(usize),
    Counter(Counter),
    Signals(u32),
    Epoll(usize),
    Pid(u32),
}
#[derive(Clone, Copy)]
struct Object {
    file: OpenFile,
    kind: Kind,
    owner: u32,
}
#[derive(Clone, Copy)]
struct Io {
    caller: u32,
    process: u32,
    file: OpenFile,
    id: usize,
    len: usize,
    buffered: bool,
    write: Option<u64>,
}
pub(super) struct LinuxFds {
    objects: [Option<Object>; OBJECTS],
    epolls: Epolls,
    waits: [Option<Io>; MAX_TASKS],
    count: usize,
}
impl LinuxFds {
    pub(super) fn proc_name(&self,id:usize)->&'static [u8]{
        match self.objects[id].map(|o|o.kind) {
            Some(Kind::Pid(_))=>b"anon_inode:[pidfd]",Some(Kind::Signals(_))=>b"anon_inode:[signalfd]",
            Some(Kind::Inotify(_))=>b"anon_inode:inotify",Some(Kind::Epoll(_))=>b"anon_inode:[eventpoll]",
            Some(Kind::Counter(Counter::Timer{..}))=>b"anon_inode:[timerfd]",
            _=>b"anon_inode:[eventfd]"
        }
    }
}
fn now(clock: i32, mono: fn() -> Result<u64, u32>) -> Result<u64, u32> {
    #[cfg(target_arch = "dcpu32")]
    if clock == 0 {
        return crate::time::realtime_micros();
    }
    let _ = clock;
    mono()
}
fn signal_record(caller: u32, mask: u32, consume: bool) -> Result<Option<[u8; 128]>, u32> {
    #[cfg(not(target_arch = "dcpu32"))]
    {
        let _ = (caller, mask, consume);
        Ok(None)
    }
    #[cfg(target_arch = "dcpu32")]
    {
        let r = crate::transport::invoke(
            dcpu32_os_abi::signal::SIGNAL_FD_PENDING,
            caller,
            [mask, consume as u32, 0, 0],
        );
        if r.status != 0 {
            return Err(r.words[0]);
        }
        let [signo, code, pid, uid] = r.words;
        if signo == 0 {
            return Ok(None);
        }
        let mut b = [0; 128];
        for (off, v) in [(0, signo), (8, code), (12, pid), (16, uid)] {
            b[off..off + 4].copy_from_slice(&v.to_le_bytes());
        }
        let detail = r.endpoint.to_le_bytes();
        match code as i32 {
            dcpu32_os_abi::signal::SI_TIMER => {
                b[24..28].copy_from_slice(&pid.to_le_bytes());
                b[12..16].fill(0);
                b[44..48].copy_from_slice(&detail);
                b[48..52].copy_from_slice(&detail);
            }
            dcpu32_os_abi::signal::SI_QUEUE
            | dcpu32_os_abi::signal::SI_MESGQ
            | dcpu32_os_abi::signal::SI_ASYNCIO => {
                b[44..48].copy_from_slice(&detail);
                b[48..52].copy_from_slice(&detail);
            }
            _ => b[40..44].copy_from_slice(&detail),
        }
        Ok(Some(b))
    }
}
impl Kind {
    fn events(
        self,
        caller: u32,
        clock: fn() -> Result<u64, u32>,
        notices: &crate::linux_inotify::Hub,
        ep: impl FnOnce(usize) -> bool,
    ) -> i16 {
        match self {
            Self::Counter(c @ Counter::Event { .. }) => c.poll(0),
            Self::Counter(c) => c.poll(now(c.clock(), clock).unwrap_or(0)),
            Self::Inotify(index) => i16::from(notices.get(index).ready()) * POLLIN,
            Self::Signals(mask) => {
                i16::from(signal_record(caller, mask, false).ok().flatten().is_some()) * POLLIN
            }
            Self::Epoll(index) => i16::from(ep(index)) * POLLIN,
            Self::Pid(pid) => crate::linux_process::pidfd_events(pid),
        }
    }
}
impl LinuxFds {
    pub(super) fn waiting(&self, caller: u32) -> bool {
        task_slot(caller).is_some_and(|s| self.waits[s].is_some_and(|io| io.caller == caller))
    }
    pub(super) fn epolls_active(&self) -> bool {
        self.epolls.active()
    }
    pub(super) const fn new() -> Self {
        Self {
            objects: [None; OBJECTS],
            epolls: Epolls::new(),
            waits: [None; MAX_TASKS],
            count: 0,
        }
    }
    pub(super) fn events(
        &self,
        id: usize,
        caller: u32,
        clock: fn() -> Result<u64, u32>,
        notices: &crate::linux_inotify::Hub,
    ) -> i16 {
        self.objects[id].map_or(0, |obj| {
            obj.kind
                .events(caller, clock, notices, |n| self.epolls.ready(n))
        })
    }
}
impl<D: BlockDevice> Server<'_, D> {
    fn anonymous(&mut self, slot: usize, flags: u32, kind: Kind) -> Result<u32, u32> {
        if flags & !(O_NONBLOCK | O_CLOEXEC) != 0 {
            return Err(EINVAL);
        }
        let id = self
            .linux
            .objects
            .iter()
            .position(Option::is_none)
            .ok_or(EMFILE)?;
        let stat = Stat::device(u32::MAX, id as u64 + 1, S_IFCHR | 0o600);
        let desc = &mut self.processes[slot].descriptors;
        let mode = if matches!(kind, Kind::Inotify(_)) {
            O_RDONLY
        } else {
            O_RDWR
        };
        let fd = desc
            .open(flags | mode, &mut self.files, |_, _| {
                Ok(crate::filesystem::OpenTarget::File(Node::Remote(
                    stat, None,
                )))
            })?
            .fd;
        let file = desc.get(fd)?;
        let OpenFile::Filesystem(index) = file else {
            unreachable!()
        };
        self.files.file(index).linux = Some(id);
        self.linux.objects[id] = Some(Object {
            file,
            kind,
            owner: self.processes[slot].pid,
        });
        self.linux.count += 1;
        Ok(fd)
    }
    pub(super) fn new_pidfd(&mut self, slot: usize, pid: u32, flags: u32) -> Result<u32, u32> {
        self.anonymous(slot, flags | O_CLOEXEC, Kind::Pid(pid))
    }
    pub(super) fn process_handle_pid(&self, file:OpenFile) -> Option<u32> {
        let id=self.files.linux_id(file)?;
        match self.linux.objects[id]?.kind { Kind::Pid(pid)=>Some(pid),_=>None }
    }
    pub(super) fn pidfd_target(&self, slot: usize, fd: u32) -> Result<u32, u32> {
        let file = self.processes[slot].descriptors.get(fd)?;
        if let Some(pid)=self.process_handle_pid(file){return Ok(pid);}
        if let OpenFile::Filesystem(index) = file {
            if let Node::Remote(stat, _) = self.files.file_ref(index).node {
                if let Some(pid) = crate::ninep::proc_directory_pid(stat) {
                    return Ok(pid);
                }
            }
        }
        Err(EBADF)
    }
    fn linux_id(&self, slot: usize, fd: u32) -> Result<usize, u32> {
        self.files
            .linux_id(self.processes[slot].descriptors.get(fd)?)
            .ok_or(EINVAL)
    }
    fn ep_index(&self, slot: usize, fd: u32) -> Result<usize, u32> {
        let id = self.linux_id(slot, fd)?;
        match self.linux.objects[id].unwrap().kind {
            Kind::Epoll(i) => Ok(i),
            _ => Err(EINVAL),
        }
    }
    pub(super) fn linux_request(
        &mut self,
        slot: usize,
        caller: u32,
        r: Message,
    ) -> Result<u32, u32> {
        let [op, arg, b, c] = r;
        match op {
            INOTIFY_INIT => {
                let i = self.fs.notices.next().ok_or(EMFILE)?;
                let fd = self.anonymous(slot, arg, Kind::Inotify(i))?;
                self.fs.notices.open(i);
                Ok(fd)
            }
            INOTIFY_REMOVE | INOTIFY_ADD => {
                let id = self.linux_id(slot, arg)?;
                let Kind::Inotify(i) = self.linux.objects[id].unwrap().kind else {
                    return Err(EINVAL);
                };
                if op == INOTIFY_REMOVE {
                    self.fs.notices.get_mut(i).remove(b as i32)?;
                    return Ok(0);
                }
                let len = c as usize;
                if !(4..=crate::PATH_MAX + 3).contains(&len) {
                    return Err(EINVAL);
                }
                let mut packet = [0; crate::PATH_MAX + 4];
                (self.copy_input)(caller, &mut packet[..len])?;
                let mask = u32::from_le_bytes(packet[..4].try_into().unwrap());
                let path = &packet[4..len];
                if path.is_empty() {
                    return Err(ENOENT);
                }
                let base = self.processes[slot].cwd.relative();
                let subject = self.processes[slot].credentials.effective();
                let follow = if mask & crate::linux_inotify::IN_DONT_FOLLOW != 0 {
                    FinalLink::NoFollow
                } else {
                    FinalLink::Follow
                };
                let (id, dir) = pathname::with_entry(
                    &mut self.fs,
                    &base,
                    subject,
                    path,
                    follow,
                    |fs, entry| {
                        let node = entry.existing()?;
                        fs.require_access(subject, node, crate::credentials::READ)?;
                        let stat = fs.stat(node)?;
                        Ok((
                            crate::linux_inotify::Id(stat.st_dev, stat.st_ino),
                            node.is_directory(),
                        ))
                    },
                )?;
                self.fs
                    .notices
                    .get_mut(i)
                    .add(id, dir, mask)
                    .map(|w| w as u32)
            }
            LINUX_EVENTFD => self.anonymous(
                slot,
                b & !EFD_SEMAPHORE,
                Kind::Counter(Counter::event(arg, b & EFD_SEMAPHORE != 0)),
            ),
            LINUX_TIMERFD => self.anonymous(slot, b, Kind::Counter(Counter::timer(arg as i32)?)),
            LINUX_SIGNALFD => {
                if c & !(O_NONBLOCK | O_CLOEXEC) != 0 {
                    return Err(EINVAL);
                }
                let mask = b & dcpu32_os_abi::signal::BLOCKABLE_SIGNALS;
                if arg == u32::MAX {
                    return self.anonymous(slot, c, Kind::Signals(mask));
                }
                let id = self.linux_id(slot, arg)?;
                let k = &mut self.linux.objects[id].as_mut().unwrap().kind;
                if !matches!(k, Kind::Signals(_)) {
                    return Err(EINVAL);
                }
                *k = Kind::Signals(mask);
                Ok(arg)
            }
            LINUX_EPOLL_CREATE => {
                if arg & !O_CLOEXEC != 0 {
                    return Err(EINVAL);
                }
                let ep = (0..EPOLL_MAX)
                    .find(|&n| {
                        !self
                            .linux
                            .objects
                            .iter()
                            .flatten()
                            .any(|o| matches!(o.kind,Kind::Epoll(e) if e==n))
                    })
                    .ok_or(EMFILE)?;
                let fd = self.anonymous(slot, arg, Kind::Epoll(ep))?;
                self.linux.epolls.open(ep);
                Ok(fd)
            }
            LINUX_EPOLL_CTL => {
                let ep = self.ep_index(slot, arg)?;
                if c != 20 {
                    return Err(EINVAL);
                }
                let mut packet = [0; 20];
                (self.copy_input)(caller, &mut packet)?;
                let command = u32::from_le_bytes(packet[0..4].try_into().unwrap());
                let fd = u32::from_le_bytes(packet[4..8].try_into().unwrap());
                let file = self.processes[slot].descriptors.get(fd)?;
                let obj = |f| {
                    self.files
                        .linux_id(f)
                        .and_then(|id| self.linux.objects[id])
                        .and_then(|o| match o.kind {
                            Kind::Epoll(e) => Some(e),
                            _ => None,
                        })
                };
                if let Some(target) = obj(file) {
                    if ep == target {
                        return Err(EINVAL);
                    }
                    if command == EPOLL_CTL_ADD && self.linux.epolls.would_cycle(ep, target, obj) {
                        return Err(crate::ELOOP);
                    }
                } else if let OpenFile::Filesystem(i) = file {
                    let desc = self.files.file_ref(i);
                    if desc.linux.is_none()
                        && desc.fifo.is_none()
                        && self.fs.stat(desc.node)?.st_mode & S_IFMT != S_IFCHR
                    {
                        return Err(EPERM);
                    }
                }
                let events = u32::from_le_bytes(packet[8..12].try_into().unwrap());
                let data = u64::from_le_bytes(packet[12..].try_into().unwrap());
                self.linux
                    .epolls
                    .control(ep, command, fd, file, events, data)?;
                Ok(0)
            }
            LINUX_EPOLL_FETCH => {
                let ep = self.ep_index(slot, arg)?;
                if c < 12 {
                    return Err(EINVAL);
                }
                let mut buf = [0; 12 * 32];
                let len = (c as usize).min(buf.len());
                self.linux
                    .epolls
                    .deliver(ep, &mut buf[..len], |data| (self.copy_caller)(caller, data))
                    .map(|n| n as u32)
            }
            LINUX_TIMER_SET | LINUX_TIMER_GET => {
                let mut p = [0; 24];
                if arg != 24 {
                    return Err(EINVAL);
                }
                (self.copy_input)(caller, &mut p)?;
                let id = self.linux_id(slot, u32::from_le_bytes(p[..4].try_into().unwrap()))?;
                let flags = u32::from_le_bytes(p[4..8].try_into().unwrap());
                let Kind::Counter(ref mut ctr) = self.linux.objects[id].as_mut().unwrap().kind
                else {
                    return Err(EINVAL);
                };
                let time = now(ctr.clock(), self.poll_clock)?;
                if flags & !TFD_TIMER_ABSTIME != 0 {
                    return Err(EINVAL);
                }
                let (remain, interval) = if op == LINUX_TIMER_SET {
                    let first = u64::from_le_bytes(p[8..16].try_into().unwrap());
                    let period = u64::from_le_bytes(p[16..24].try_into().unwrap());
                    let arm_time = now(ctr.arm_clock(flags != 0), self.poll_clock)?;
                    ctr.set_time(time, arm_time, flags != 0, first, period)?
                } else {
                    ctr.get_time(time)?
                };
                p[..8].copy_from_slice(&remain.to_le_bytes());
                p[8..16].copy_from_slice(&interval.to_le_bytes());
                (self.copy_caller)(caller, &p[..16])?;
                Ok(16)
            }
            _ => Err(EINVAL),
        }
    }
    pub(super) fn refresh_linux(&mut self, put: &mut impl FnMut(u8)) {
        if self.linux.count == 0 {
            return;
        }
        for (id, slot) in self.linux.objects.iter_mut().enumerate() {
            if let Some(obj) = slot.filter(|o| self.files.linux_id(o.file) != Some(id)) {
                if let Kind::Inotify(i) = obj.kind {
                    self.fs.notices.close(i);
                }
                if let Kind::Epoll(ep) = obj.kind {
                    self.linux.epolls.close(ep);
                }
                *slot = None;
                self.linux.count -= 1;
            }
        }
        if !self.linux.epolls.active() {
            return;
        }
        let clock = self.poll_clock;
        let mut owners = [0; EPOLL_MAX];
        for obj in self.linux.objects.iter().flatten() {
            if let Kind::Epoll(ep) = obj.kind {
                owners[ep] = obj.owner;
            }
        }
        let input = if self.epoll_watches_terminal() && self.terminal.readable(put) {
            READ_EVENTS
        } else {
            0
        };
        let output = if self.terminal.output_stopped() {
            0
        } else {
            POLLOUT
        };
        let mut net = [None; 32];
        let mut nested = false;
        for _ in 0..EPOLL_MAX {
            let ready: [bool; EPOLL_MAX] = core::array::from_fn(|i| self.linux.epolls.ready(i));
            self.linux.epolls.observe(|ep, file| {
                if !self.files.is_live(file, || {
                    self.processes.iter().any(|p| p.descriptors.contains(file))
                }) {
                    return None;
                }
                if let Some(events)=self.rings.readiness(file,&mut self.fs){return Some(events as u32)}
                if let Some(id) = self.files.linux_id(file) {
                    let obj = self.linux.objects[id]?;
                    nested |= matches!(obj.kind, Kind::Epoll(_));
                    return Some(
                        obj.kind
                            .events(owners[ep], clock, &self.fs.notices, |n| ready[n])
                            as u32,
                    );
                }
                Some(super::poll::file_events(
                    Ok(file),
                    &mut self.files,
                    &mut self.fs,
                    &mut self.network,
                    false,
                    input,
                    output,
                    &mut net,
                    &mut false,
                ) as u32)
            });
            if !nested || (0..EPOLL_MAX).all(|n| ready[n] == self.linux.epolls.ready(n)) {
                break;
            }
        }
    }
    pub(super) fn linux_io(
        &mut self,
        caller: u32,
        process: u32,
        file: OpenFile,
        id: usize,
        r: Message,
    ) -> Option<Message> {
        let [header, _, lo, hi] = r;
        let op = header & 0xffff;
        let buffered = matches!(
            op,
            READ_BUFFER | WRITE_FILE_BUFFER | READ_VECTOR | WRITE_VECTOR
        );
        let len = if buffered {
            hi as usize
        } else {
            (header >> 16) as usize
        };
        let mut io = Io {
            caller,
            process,
            file,
            id,
            len,
            buffered,
            write: None,
        };
        if matches!(op, WRITE | WRITE_FILE_BUFFER | WRITE_VECTOR) {
            if matches!(self.linux.objects[id].unwrap().kind, Kind::Inotify(_)) {
                return Some([EBADF, 0, 0, 0]);
            }
            if len < 8 || (!buffered && len != 8) {
                return Some([EINVAL, 0, 0, 0]);
            }
            let mut b = [0; 8];
            if buffered {
                if let Err(e) = (self.copy_input)(caller, &mut b) {
                    return Some([e, 0, 0, 0]);
                }
            } else {
                b[..4].copy_from_slice(&lo.to_le_bytes());
                b[4..].copy_from_slice(&hi.to_le_bytes());
            }
            io.write = Some(u64::from_le_bytes(b));
        }
        match self.try_linux_io(io) {
            Err(EAGAIN) if !self.files.is_nonblocking(file) => {
                self.files.retain(file);
                self.linux.waits[task_slot(caller)?] = Some(io);
                None
            }
            Ok(r) => Some(r),
            Err(e) => Some([e, 0, 0, 0]),
        }
    }
    fn try_linux_io(&mut self, io: Io) -> Result<Message, u32> {
        let object = self.linux.objects[io.id].as_mut().ok_or(EBADF)?;
        if let Some(v) = io.write {
            let Kind::Counter(c) = &mut object.kind else {
                return Err(EINVAL);
            };
            c.write(v)?;
            return Ok([0, 8, 0, 0]);
        }
        if let Kind::Inotify(i) = object.kind {
            let queue = self.fs.notices.get_mut(i);
            let records = queue.prefix(io.len)?;
            if !io.buffered {
                return Err(EINVAL);
            }
            (self.copy_caller)(io.caller, records)?;
            let n = records.len();
            queue.consume(n);
            return Ok([0, n as u32, 0, 0]);
        }
        let mut data = [0; 128];
        let mut counter = None;
        let n = match object.kind {
            Kind::Counter(mut c) => {
                if io.len < 8 {
                    return Err(EINVAL);
                }
                let time = if matches!(c, Counter::Timer { .. }) {
                    now(c.clock(), self.poll_clock)?
                } else {
                    0
                };
                data[..8].copy_from_slice(&c.read(time)?.to_le_bytes());
                counter = Some(c);
                8
            }
            Kind::Signals(mask) => {
                if io.len < 128 {
                    return Err(EINVAL);
                }
                data = signal_record(io.caller, mask, false)?.ok_or(EAGAIN)?;
                128
            }
            _ => return Err(EINVAL),
        };
        let reply = if io.buffered {
            (self.copy_caller)(io.caller, &data[..n])?;
            [0, n as u32, 0, 0]
        } else {
            super::read_reply(n as u32, data[..8].try_into().unwrap())
        };
        if let Some(c) = counter {
            object.kind = Kind::Counter(c);
        }
        if matches!(object.kind, Kind::Signals(_)) {
            let signo = u32::from_le_bytes(data[..4].try_into().unwrap());
            let _ = signal_record(io.caller, 1 << (signo - 1), true)?;
        }
        Ok(reply)
    }
    pub(super) fn next_linux_reply(&mut self) -> Option<(u32, Message)> {
        for i in 0..MAX_TASKS {
            let Some(io) = self.linux.waits[i] else {
                continue;
            };
            let reply = match self.try_linux_io(io) {
                Ok(r) => r,
                Err(EAGAIN) => continue,
                Err(e) => [e, 0, 0, 0],
            };
            self.cancel_linux(io.caller);
            return Some((io.caller, reply));
        }
        None
    }
    pub(super) fn cancel_linux(&mut self, caller: u32) -> bool {
        if self.rings.cancel_wait(caller){return true}
        let Some(slot) = task_slot(caller) else {
            return false;
        };
        if let Some(io) = self.linux.waits[slot].filter(|io| io.caller == caller) {
            self.linux.waits[slot] = None;
            self.files.release_io(io.file);
            true
        } else {
            false
        }
    }
    pub(super) fn cancel_linux_process(&mut self, pid: u32) {
        self.reset_ring_process(pid);
        for i in 0..MAX_TASKS {
            if let Some(io) = self.linux.waits[i].filter(|io| io.process == pid) {
                self.cancel_linux(io.caller);
            }
        }
    }
    pub(super) fn epoll_watches_terminal(&self) -> bool {
        self.linux.epolls.active()
            && (0..EPOLL_MAX).any(|ep| {
                self.linux.epolls.any_watch(ep, |file, mask| {
                    mask & READ_EVENTS as u32 != 0
                        && self.files.is_live(file, || {
                            self.processes.iter().any(|p| p.descriptors.contains(file))
                        })
                        && self.files.terminal_access(file).is_some_and(|(r, _)| r)
                })
            })
    }
    pub(super) fn linux_deadline(&self, realtime: bool) -> Option<u64> {
        if self.linux.count == 0 {
            return None;
        }
        let mut wanted = [false; OBJECTS];
        for file in self.rings.poll_files(){if let Some(id)=self.files.linux_id(file){wanted[id]=true;}}
        for io in self.linux.waits.iter().flatten() {
            wanted[io.id] = true;
        }
        let mut waiters = self.poll_waiters;
        while waiters != 0 {
            let slot = waiters.trailing_zeros() as usize;
            waiters &= waiters - 1;
            let poll = &self.polls[slot];
            let table = self.fd_groups.storage(poll.caller, poll.process);
            for item in poll.entries() {
                if let Ok(file) = self.processes[table].descriptors.get(item.fd as u32) {
                    if let Some(id) = self.files.linux_id(file) {
                        wanted[id] = true;
                    }
                }
            }
        }
        let mut next = None;
        let mut probe_time = None;
        for _ in 0..EPOLL_MAX {
            let mut changed = false;
            for (id, o) in self.linux.objects.iter().enumerate() {
                if !wanted[id] {
                    continue;
                }
                let Some(obj) = o else { continue };
                let d = match obj.kind {
                    Kind::Epoll(ep) => {
                        for (i, t) in self.linux.objects.iter().enumerate() {
                            if !wanted[i]
                                && t.is_some_and(|t| {
                                    self.linux.epolls.any_watch(ep, |f, _| f == t.file)
                                })
                            {
                                wanted[i] = true;
                                changed = true;
                            }
                        }
                        if self
                            .linux
                            .epolls
                            .any_watch(ep, |f, _| matches!(f, OpenFile::Socket(_)))
                        {
                            if realtime {
                                continue;
                            }
                            *probe_time.get_or_insert_with(|| {
                                (self.poll_clock)().unwrap_or(0).saturating_add(1000)
                            })
                        } else {
                            continue;
                        }
                    }
                    Kind::Signals(_) | Kind::Pid(_) if !realtime => {
                        *probe_time.get_or_insert_with(|| {
                            (self.poll_clock)().unwrap_or(0).saturating_add(1000)
                        })
                    }
                    Kind::Counter(Counter::Timer {
                        armed_clock,
                        deadline: Some(d),
                        ..
                    }) if realtime == (armed_clock == 0) => d,
                    _ => continue,
                };
                next = Some(next.map_or(d, |n: u64| n.min(d)));
            }
            if !changed {
                break;
            }
        }
        next
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::linux_inotify::IN_CLOSE_WRITE;
    #[test]
    fn closing_last_duplicate_reports_the_writable_tmp_inode_and_name() {
        let mut ram = [0; 0x10000];
        let mut scratch = [0; 16];
        let mut s =
            Server::with_process_ops(NoDisk, |_, _| panic!(), |_, _, _| panic!(), &mut scratch)
                .with_tmpfs(&mut ram)
                .with_input_copy(|_, packet| {
                    packet[..4].copy_from_slice(&IN_CLOSE_WRITE.to_le_bytes());
                    packet[4..].copy_from_slice(b"/tmp");
                    Ok(())
                });
        let call = |s: &mut Server<'_, NoDisk>, r| s.dispatch(1, r, |_| {}, |_| Ok(None));
        let [0, watch, 0, 0] = call(&mut s, [INOTIFY_INIT, O_NONBLOCK, 0, 0]) else {
            panic!()
        };
        assert_eq!(call(&mut s, [INOTIFY_ADD, watch, 0, 8]), [0, 1, 0, 0]);
        assert_eq!(
            call(&mut s, [OPEN_BEGIN | 8 << 16, O_CREAT | O_RDWR, 0o600, 0]),
            [0; 4]
        );
        let [0, file, 0, 0] = call(
            &mut s,
            [
                OPEN_CHUNK | 8 << 16,
                0,
                u32::from_le_bytes(*b"/tmp"),
                u32::from_le_bytes(*b"/new"),
            ],
        ) else {
            panic!()
        };
        let [0, other, 0, 0] = call(&mut s, [DUP, file, 0, 0]) else {
            panic!()
        };
        assert_eq!(call(&mut s, [CLOSE, file, 0, 0]), [0; 4]);
        assert!(!s.fs.notices.get(0).ready());
        assert_eq!(call(&mut s, [CLOSE, other, 0, 0]), [0; 4]);
        let data = s.fs.notices.get(0).prefix(32).unwrap();
        assert_eq!(&data[4..8], &IN_CLOSE_WRITE.to_le_bytes());
        assert_eq!(&data[16..20], b"new\0");
    }
}
