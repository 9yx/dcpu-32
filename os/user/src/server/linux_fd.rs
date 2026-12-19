//! Anonymous Linux file descriptions serviced by the POSIX broker.
use super::*;
use crate::{
    linux_counter::Counter,
    linux_epoll::{Epolls, EPOLL_MAX},
    linux_events::*,
    poll::{POLLIN, POLLOUT, READ_EVENTS},
    EAGAIN, EMFILE, O_NONBLOCK,
};
use crate::descriptors::LINUX_OBJECTS as OBJECTS;
use crate::ebpf_objects as bpf;
mod seccomp;
#[derive(Clone, Copy)]
enum Kind {
    Inotify(usize),
    Counter(Counter),
    Signals(u32),
    Epoll(usize),
    Pid(u32),
    Listener(u32),
    Bpf { program: bool },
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
    notify_waits: [Option<seccomp::Wait>; MAX_TASKS],
    count: usize,
    next_bpf_id: u32,
}
impl LinuxFds {
    pub(super) fn proc_name(&self,id:usize)->&'static [u8]{
        match self.objects[id].map(|o|o.kind) {
            Some(Kind::Listener(_))=>b"anon_inode:seccomp notify",
            Some(Kind::Pid(_))=>b"anon_inode:[pidfd]",Some(Kind::Signals(_))=>b"anon_inode:[signalfd]",
            Some(Kind::Inotify(_))=>b"anon_inode:inotify",Some(Kind::Epoll(_))=>b"anon_inode:[eventpoll]",
            Some(Kind::Counter(Counter::Timer{..}))=>b"anon_inode:[timerfd]",
            Some(Kind::Bpf { program: true }) => b"anon_inode:[bpf-prog]",
            Some(Kind::Bpf { program: false }) => b"anon_inode:[bpf-map]",
            _=>b"anon_inode:[eventfd]"
        }
    }
}
fn clock_sample(clock: i32, mono: fn() -> Result<u64, u32>) -> Result<(u64, u64), u32> {
    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
    if clock == 0 {
        return crate::time::realtime_sample();
    }
    let _ = clock;
    mono().map(|time| (time, 0))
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
            Self::Counter(c @ Counter::Event { .. }) => c.poll(0, 0),
            Self::Counter(c) => clock_sample(c.clock(), clock)
                .map_or(0, |(time, generation)| c.poll(time, generation)),
            Self::Inotify(index) => i16::from(notices.get(index).ready()) * POLLIN,
            Self::Signals(mask) => {
                i16::from(signal_record(caller, mask, false).ok().flatten().is_some()) * POLLIN
            }
            Self::Epoll(index) => i16::from(ep(index)) * POLLIN,
            Self::Listener(handle) => seccomp::ready(handle),
            Self::Pid(pid) => crate::linux_process::pidfd_events(pid),
            Self::Bpf { .. } => 0,
        }
    }
}
impl LinuxFds {
    pub(super) fn waiting(&self, caller: u32) -> bool {
        task_slot(caller).is_some_and(|s| self.waits[s].is_some_and(|io| io.caller == caller) || self.notify_waits[s].is_some_and(|io| io.caller == caller))
    }
    pub(super) fn epolls_active(&self) -> bool {
        self.epolls.active()
    }
    pub(super) const fn new() -> Self {
        Self {
            objects: [None; OBJECTS],
            next_bpf_id: 1,
            epolls: Epolls::new(),
            notify_waits: [None; MAX_TASKS],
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
    fn new_bpf(&mut self, slot: usize, mut object: bpf::Object) -> Result<u32, u32> {
        let object_id = self.linux.next_bpf_id;
        if object_id == 0 {
            return Err(crate::ENOSPC);
        }
        match &mut object {
            bpf::Object::Map(map) => map.id = object_id,
            bpf::Object::Program(program) => program.id = object_id,
        }
        let fd = self.anonymous(
            slot,
            O_CLOEXEC,
            Kind::Bpf {
                program: matches!(object, bpf::Object::Program(_)),
            },
        )?;
        let id = self.linux_id(slot, fd)?;
        if let bpf::Object::Program(program) = &object {
            for &file in program.maps.iter() {
                self.files.retain(file);
            }
        }
        self.linux.next_bpf_id = object_id.wrapping_add(1);
        self.files.bpf[id] = Some(object);
        Ok(fd)
    }
    #[cfg(target_arch = "dcpu32")]
    fn bpf_read_ring(
        &mut self,
        slot: usize,
        caller: u32,
        program: usize,
        target: u32,
        fd: u32,
        sequence: u32,
    ) -> Result<u32, u32> {
        use dcpu32_os_abi::profile::{Sample, READ_BATCH, RING};
        if !matches!(&self.files.bpf[program], Some(bpf::Object::Program(p)) if p.kind == bpf::PROFILE_EVENT) {
            return Err(EINVAL);
        }
        let OpenFile::Filesystem(index) = self.processes[slot].descriptors.get(fd)? else {
            return Err(EINVAL);
        };
        let desc = *self.files.file_ref(index);
        let Node::Remote(stat, Some(handle)) = desc.node else { return Err(EINVAL); };
        if !desc.node.is_device_mount() || stat.st_ino >> 32 != 4 || !desc.can_write()
            || self.fs.stat(desc.node)?.st_size < RING.bytes() as i64
        {
            return Err(EINVAL);
        }
        let local = self.fs.shared_remote_extent(desc.node, Some(handle))?
            .filter(|(owner, extent)| {
                *owner == dcpu32_os_abi::SERVER_PID && extent.bytes as usize >= RING.bytes()
            })
            .map(|(_, extent)| extent.address as usize);
        // The VM only sees records copied to private broker RAM by the kernel.
        // A caller can also map its Sysmem file and may modify its contents.
        let mut batch = crate::allocator::Buffer::new();
        batch.resize(RING.slots() as usize, Sample::EMPTY)?;
        let reply = crate::transport::invoke(READ_BATCH, target, [
            batch.as_mut_ptr() as u32, caller, RING.slots(), 0,
        ]);
        if reply.status != 0 { return Err(reply.words[0]); }
        let [count, lost, _, _] = reply.words;
        for (i, sample) in batch.get(..count as usize).ok_or(crate::EIO)?.iter().enumerate() {
            if !self.files.run_profile_event(program, sample) { return Err(crate::EIO); }
            let offset = RING.offset(sequence.wrapping_add(i as u32));
            let bytes = sample.as_bytes();
            if let Some(base) = local {
                unsafe { crate::shared_ram::write_mapped(base + offset, bytes) };
            } else if self.fs.write(desc.node, offset as u64, crate::O_RDWR, bytes,
                &mut crate::resource::FileSizeLimit::new(u32::MAX))?.0 != bytes.len()
            {
                return Err(crate::EIO);
            }
        }
        core::sync::atomic::fence(core::sync::atomic::Ordering::Release);
        let info = [count, lost].map(u32::to_le_bytes);
        (self.copy_caller)(caller, info.as_flattened())?;
        Ok(8)
    }

    fn bpf_request(&mut self, slot: usize, caller: u32, r: Message) -> Result<u32, u32> {
        use bpf::{Map, Object};
        let size = r[1] as usize;
        if !(12..=dcpu32_os_abi::IO_BUFFER_MAX).contains(&size) {
            return Err(EINVAL);
        }
        let mut input = crate::allocator::Buffer::new();
        input.resize(size, 0)?;
        (self.copy_input)(caller, &mut input)?;
        let word = |at| u32::from_le_bytes(input[at..at + 4].try_into().unwrap());
        let (cmd, fd, flags) = (word(0), word(4), word(8));
        let data = &input[12..];
        // Word 2 carries update flags for MAP_UPDATE_ELEM or the packet mark for TEST_RUN.
        if !matches!(cmd, 2 | 10 | bpf::TEST_RUN_GSO | bpf::TEST_RUN_METADATA) && flags != 0 {
            return Err(EINVAL);
        }
        if cmd == 0 && matches!(data.len(), 16 | 32) {
            let mut map = Map::new(
                word(12),
                word(16) as usize,
                word(20) as usize,
                word(24) as usize,
            )?;
            if let Some(field) = data.get(16..32) {
                map.set_name(field.try_into().map_err(|_| EINVAL)?)?;
            }
            return self.new_bpf(slot, Object::Map(map));
        }
        if cmd == 5 {
            if !matches!(fd, bpf::SOCKET_FILTER | bpf::TRACEPOINT | bpf::CPU_SAMPLE | bpf::PROFILE_EVENT) || data.len() % 8 != 0 {
                return Err(EINVAL);
            }
            let mut code = crate::allocator::Buffer::new();
            code.extend(data)?;
            let mut pins = crate::allocator::Buffer::new();
            for insn in code.chunks_exact_mut(8) {
                if insn[0] != 0x18 || insn[1] >> 4 != 1 {
                    continue;
                }
                let map_fd = u32::from_le_bytes(insn[4..8].try_into().unwrap());
                let id = self.linux_id(slot, map_fd)?;
                if !matches!(self.files.bpf[id], Some(Object::Map(_))) {
                    return Err(EINVAL);
                }
                let file = self.processes[slot].descriptors.get(map_fd)?;
                if !pins.contains(&file) {
                    pins.extend(&[file])?;
                }
                insn[4..8].copy_from_slice(&(id as u32).to_le_bytes());
            }
            let verified = if fd == bpf::PROFILE_EVENT {
                crate::ebpf_vm::validate_profile_with_maps(&code, &self.files.bpf)
            } else if matches!(fd, bpf::TRACEPOINT | bpf::CPU_SAMPLE) {
                crate::ebpf_vm::validate_trace_with_maps(&code, &self.files.bpf)
            } else {
                crate::ebpf_vm::validate_with_maps(&code, &self.files.bpf)
            };
            if !verified {
                return Err(EINVAL);
            }
            return self.new_bpf(
                slot,
                Object::Program(bpf::Program {
                    kind: fd,
                    id: 0,
                    code,
                    maps: pins,
                }),
            );
        }
        if (11..=14).contains(&cmd) && data.is_empty() {
            let credentials = &self.processes[slot].credentials;
            if credentials.private_user_namespace
                || !(self.capability_check)(
                    caller,
                    dcpu32_os_abi::capability::SYS_ADMIN,
                    credentials.user.effective,
                )
            {
                return Err(crate::EPERM);
            }
            let program = cmd == 11 || cmd == 13;
            let enumerate = cmd <= 12;
            let (identity, index) = self
                .files
                .bpf
                .iter()
                .enumerate()
                .filter_map(|(index, object)| {
                    let identity = match object.as_ref()? {
                        Object::Map(map) if !program => map.id,
                        Object::Program(prog) if program => prog.id,
                        _ => return None,
                    };
                    (if enumerate {
                        identity > fd
                    } else {
                        identity == fd
                    })
                    .then_some((identity, index))
                })
                .min()
                .ok_or(crate::ENOENT)?;
            if enumerate {
                return Ok(identity);
            }
            let file = self.linux.objects[index].ok_or(crate::ENOENT)?.file;
            let table = &mut self.processes[slot].descriptors;
            let target = table.free_slot_from(0)? as u32;
            return table.replace(file, target, crate::FD_CLOEXEC as u8, &mut self.files);
        }
        let id = self.linux_id(slot, fd)?;
        #[cfg(target_arch = "dcpu32")]
        if cmd == bpf::CPU_READ_RING && data.len() == 12 {
            return self.bpf_read_ring(slot, caller, id, word(12), word(16), word(20));
        }
        #[cfg(target_arch = "dcpu32")]
        if matches!(cmd, bpf::CPU_READ | bpf::CPU_READ_V1) && data.len() == 4 {
            use dcpu32_os_abi::profile::{Sample, READ, READ_V1};
            let Some(Object::Program(program)) = &self.files.bpf[id] else { return Err(EINVAL); };
            let kind = program.kind;
            if kind != bpf::CPU_SAMPLE && !(cmd == bpf::CPU_READ && kind == bpf::PROFILE_EVENT) {
                return Err(EINVAL);
            }
            let program_id = program.id;
            let child = word(12);
            let mut output = crate::cpu_profile::ReadReply::EMPTY;
            let sample = &mut output.sample;
            let legacy = cmd == bpf::CPU_READ_V1;
            let trap = if legacy { READ_V1 } else { READ };
            let reply = crate::transport::invoke(trap, child, [
                sample as *mut Sample as u32, caller, 0, 0,
            ]);
            if reply.status != 0 { return Err(reply.words[0]); }
            output.lost = reply.words[1];
            let mut length = 4;
            if reply.words[0] != 0 {
                let executed = if kind == bpf::PROFILE_EVENT {
                    self.files.run_profile_event(id, sample)
                } else {
                    sample.event != 0 || self.files.run_event(id, program_id, bpf::CPU_SAMPLE,
                        if legacy { child } else { sample.pid }, sample.tid, sample.pc)
                };
                if !executed { return Err(crate::EIO); }
                length = if legacy { 4 + dcpu32_os_abi::profile::V1_BYTES } else { output.pack()? };
            }
            (self.copy_caller)(caller, &output.bytes()[..length])?;
            return Ok(length as u32);
        }
        if cmd == bpf::TRACE_ATTACH_SELF && data.is_empty() {
            let Some(Object::Program(program)) = &self.files.bpf[id] else { return Err(EINVAL); };
            if program.kind != bpf::TRACEPOINT { return Err(EINVAL); }
            let process = &mut self.processes[slot];
            process.trace = Some(ProcessTrace {
                slot: id, program_id: program.id, uid: process.credentials.user.effective,
                gid: process.credentials.group.effective,
            });
            return Ok(0);
        }
        if cmd == 15 && data.is_empty() {
            let object = self.files.bpf[id].as_ref().ok_or(EINVAL)?;
            let mut info = [0; 40];
            let length = object.info(&mut info);
            (self.copy_caller)(caller, &info[..length])?;
            return Ok(length as u32);
        }
        if matches!(cmd, 10 | bpf::TEST_RUN_GSO | bpf::TEST_RUN_METADATA) {
            let payload = data.get(bpf::TEST_ETHERNET_HEADER..).ok_or(EINVAL)?;
            let field = u16::from_be_bytes([data[12], data[13]]);
            let protocol = if field >= 0x0600 {
                field
            } else if payload.starts_with(&[0xff, 0xff]) {
                0x0001 // ETH_P_802_3
            } else {
                0x0004 // ETH_P_802_2
            };
            let mut metadata = crate::ebpf_vm::PacketMetadata {
                mark: flags, ifindex: 1, protocol_be: protocol.to_be(), ..Default::default()
            };
            if cmd != 10 {
                metadata.gso_segs = u16::from_le_bytes([data[0], data[1]]);
                metadata.gso_size = u16::from_le_bytes([data[2], data[3]]);
            }
            if cmd == bpf::TEST_RUN_METADATA {
                metadata.priority = word(16);
                metadata.ingress_ifindex = word(20);
            }
            return self.files.run_bpf(id, payload, metadata).ok_or(EINVAL);
        }
        let Some(Object::Map(map)) = self.files.bpf[id].as_mut() else {
            return Err(EINVAL);
        };
        match cmd {
            2 | 3 | 21 | 22 if map.frozen => Err(crate::EPERM),
            22 if data.is_empty() => {
                map.frozen = true;
                Ok(0)
            }
            21 if data.len() == map.key => {
                let value = map.lookup_and_delete(data)?;
                (self.copy_caller)(caller, &value)?;
                Ok(value.len() as u32)
            }
            0xffff if data.is_empty() => Ok(map.key as u32 | ((map.value as u32) << 16)),
            1 if data.len() == map.key => {
                let v = map.lookup(data)?;
                (self.copy_caller)(caller, v)?;
                Ok(v.len() as u32)
            }
            2 if data.len() == map.key + map.value => {
                let (k, v) = data.split_at(map.key);
                map.update(k, v, flags).map(|()| 0)
            }
            3 if data.len() == map.key => map.delete(data).map(|()| 0),
            4 if data.is_empty() || data.len() == map.key => {
                let mut key = crate::allocator::Buffer::new();
                key.resize(map.key, 0)?;
                map.next_key(data, &mut key)?;
                (self.copy_caller)(caller, &key)?;
                Ok(key.len() as u32)
            }
            _ => Err(EINVAL),
        }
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
    pub(super) fn ep_index(&self, slot: usize, fd: u32) -> Result<usize, u32> {
        let id = self.linux_id(slot, fd)?;
        match self.linux.objects[id].unwrap().kind {
            Kind::Epoll(i) => Ok(i),
            _ => Err(EINVAL),
        }
    }
    pub(super) fn deliver_epoll(&mut self, ep: usize, caller: u32, capacity: usize) -> Result<u32, u32> {
        let mut buf = [0; 12 * crate::linux_events::EPOLL_BATCH];
        let len = capacity.min(buf.len());
        self.linux.epolls.deliver(ep, &mut buf[..len], |data| (self.copy_caller)(caller, data))
            .map(|n| n as u32)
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
                self.fs.notices.open(i)?;
                let fd = self.anonymous(slot, arg, Kind::Inotify(i));
                if fd.is_err() {
                    self.fs.notices.close(i);
                }
                fd
            }
            INOTIFY_REMOVE | INOTIFY_ADD => {
                let id = self.linux_id(slot, arg)?;
                let Kind::Inotify(i) = self.linux.objects[id].unwrap().kind else {
                    return Err(EINVAL);
                };
                if op == INOTIFY_REMOVE {
                    self.fs.remove_notice(i, b as i32)?;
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
                self.fs.collect_notices(i)?;
                pathname::with_entry(
                    &mut self.fs,
                    &base,
                    subject,
                    path,
                    follow,
                    |fs, entry| {
                        let node = entry.existing()?;
                        fs.require_access(subject, node, crate::credentials::READ)?;
                        let stat = fs.stat(node)?;
                        fs.add_notice(i, node, entry.remote_object(), stat, mask).map(|wd| wd as u32)
                    },
                )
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
                let ep = self.linux.epolls.vacant().ok_or(EMFILE)?;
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
                let events = u32::from_le_bytes(packet[8..12].try_into().unwrap());
                if let Some(target) = obj(file) {
                    if ep == target || (command != EPOLL_CTL_DEL && events & EPOLLEXCLUSIVE != 0) {
                        return Err(EINVAL);
                    }
                    if command == EPOLL_CTL_ADD && self.linux.epolls.invalid_nesting(ep, target, obj) {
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
                self.deliver_epoll(ep, caller, c as usize)
            }
            LINUX_BPF => self.bpf_request(slot, caller, r),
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
                let (time, _) = clock_sample(ctr.clock(), self.poll_clock)?;
                if flags & !(TFD_TIMER_ABSTIME | TFD_TIMER_CANCEL_ON_SET) != 0 {
                    return Err(EINVAL);
                }
                let (remain, interval) = if op == LINUX_TIMER_SET {
                    let first = u64::from_le_bytes(p[8..16].try_into().unwrap());
                    let period = u64::from_le_bytes(p[16..24].try_into().unwrap());
                    let arm_time = clock_sample(ctr.arm_clock(flags & TFD_TIMER_ABSTIME != 0), self.poll_clock)?;
                    ctr.set_time(time, arm_time, flags, first, period)?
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
                if let Kind::Listener(handle) = obj.kind { seccomp::closed(handle); }
                if let Kind::Inotify(i) = obj.kind {
                    self.fs.close_notice_instance(i);
                }
                if let Kind::Epoll(ep) = obj.kind {
                    self.linux.epolls.close(ep);
                }
                *slot = None;
                self.linux.count -= 1;
            }
        }
        for obj in self.linux.objects.iter().flatten() {
            if let Kind::Inotify(i) = obj.kind { let _ = self.fs.collect_notices(i); }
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
        let mut waiting = [false; EPOLL_MAX];
        let mut waiters = self.poll_waiters;
        while waiters != 0 {
            let slot = waiters.trailing_zeros() as usize;
            waiters &= waiters - 1;
            let poll = &self.polls[slot];
            if let Some((ep, _, _)) = poll.epoll {
                waiting[ep] = true;
                continue;
            }
            let table = self.fd_groups.storage(poll.caller, poll.process);
            for item in poll.entries() {
                if item.events & READ_EVENTS != 0 {
                    if let Ok(ep) = self.ep_index(table, item.fd as u32) {
                        waiting[ep] = true;
                    }
                }
            }
        }
        let mut net = [None; 32];
        let mut nested = false;
        for _ in 0..EPOLL_MAX {
            let ready: [bool; EPOLL_MAX] = core::array::from_fn(|i| self.linux.epolls.ready(i));
            self.linux.epolls.observe(&waiting, |ep, file| {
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
                let events = super::poll::file_events(
                    Ok(file),
                    &mut self.files,
                    &mut self.fs,
                    &mut self.network,
                    false,
                    input,
                    output,
                    &mut net,
                    &mut false,
                ) as u32;
                Some(if events & EPOLLOUT != 0 { events | EPOLLWRNORM } else { events })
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
            self.fs.collect_notices(i)?;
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
                let (time, generation) = if matches!(c, Counter::Timer { .. }) {
                    clock_sample(c.clock(), self.poll_clock)?
                } else {
                    (0, 0)
                };
                let ticks = match c.read(time, generation) {
                    Err(crate::ECANCELED) => {
                        object.kind = Kind::Counter(c);
                        return Err(crate::ECANCELED);
                    }
                    result => result?,
                };
                data[..8].copy_from_slice(&ticks.to_le_bytes());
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
        if let Some(reply) = self.next_notify_reply() {return Some(reply);}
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
        if let Some(io) = self.linux.notify_waits[slot].filter(|io| io.caller == caller) {
            self.linux.notify_waits[slot] = None;
            self.files.release_io(io.file);
            return true;
        }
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
            if let Some(io) = self.linux.notify_waits[i].filter(|io| io.process == pid) {self.cancel_linux(io.caller);}
        }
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
        let interested = |file, events| {
            let id = self.files.linux_id(file)?;
            let kind = self.linux.objects[id]?.kind;
            if events & POLLIN == 0 && matches!(kind, Kind::Counter(Counter::Timer { .. }) | Kind::Epoll(_)) {
                return None;
            }
            Some(id)
        };
        for (file, events) in self.rings.poll_files() {
            if let Some(id) = interested(file, events) {
                wanted[id] = true;
            }
        }
        for io in self.linux.waits.iter().flatten() {
            wanted[io.id] = true;
        }
        let mut waiters = self.poll_waiters;
        while waiters != 0 {
            let slot = waiters.trailing_zeros() as usize;
            waiters &= waiters - 1;
            let poll = &self.polls[slot];
            if let Some((_, file, _)) = poll.epoll {
                if let Some(id) = self.files.linux_id(file) {
                    wanted[id] = true;
                }
                continue;
            }
            let table = self.fd_groups.storage(poll.caller, poll.process);
            for item in poll.entries() {
                if let Ok(file) = self.processes[table].descriptors.get(item.fd as u32) {
                    if let Some(id) = interested(file, item.events) {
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
                        let mut socket = false;
                        for (file, events) in self.linux.epolls.wake_interests(ep) {
                            socket |= matches!(file, OpenFile::Socket(_));
                            if let Some(i) = interested(file, events) {
                                changed |= !wanted[i];
                                wanted[i] = true;
                            }
                        }
                        if socket && !realtime {
                            *probe_time.get_or_insert_with(|| {
                                (self.poll_clock)().unwrap_or(0).saturating_add(1000)
                            })
                        } else {
                            continue;
                        }
                    }
                    Kind::Inotify(i) if !realtime && self.fs.notices.get(i).has_host =>
                        (self.poll_clock)().unwrap_or(0).saturating_add(10_000),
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
    fn unread_timer_only_wakes_interested_waiters_on_a_new_edge() {
        use core::sync::atomic::{AtomicU32, Ordering::Relaxed};
        static NOW: AtomicU32 = AtomicU32::new(1);
        let mut s = Server::<NoDisk>::new()
            .with_poll_clock(|| Ok(NOW.load(Relaxed).into()))
            .with_buffer_copy(|_, _| Ok(()))
            .with_input_copy(|_, packet| {
                let timeout = u64::from(NOW.load(Relaxed)) + 99;
                packet[..8].copy_from_slice(&timeout.to_le_bytes());
                if packet.len() == 12 {
                    packet[8..].copy_from_slice(&4u32.to_le_bytes());
                } else {
                    packet[8..12].copy_from_slice(&3u32.to_le_bytes());
                    packet[12..14].copy_from_slice(&POLLOUT.to_le_bytes());
                }
                Ok(())
            });
        let mut call = |r| s.request(1, r, |_| {}, |_| Ok(None));
        assert_eq!(call([LINUX_TIMERFD, 1, 0, 0]), Some([0, 3, 0, 0]));
        assert_eq!(call([LINUX_EPOLL_CREATE, 0, 0, 0]), Some([0, 4, 0, 0]));
        let timer = s.linux_id(0, 3).unwrap();
        let ep = s.ep_index(0, 4).unwrap();
        let obj = s.linux.objects[timer].as_mut().unwrap();
        let Kind::Counter(counter) = &mut obj.kind else { panic!() };
        counter.set_time(1, (1, 0), TFD_TIMER_ABSTIME, 10, 10).unwrap();
        s.linux.epolls.control(ep, EPOLL_CTL_ADD, 3, obj.file, EPOLLIN | EPOLLET, 42).unwrap();
        assert_eq!(s.request(1, [POLL, 16, 0, 16], |_| {}, |_| Ok(None)), None);
        assert_eq!(s.io_deadline(), Some(100), "timerfd never signals POLLOUT");
        assert!(s.cancel_io(1));
        let wait = [POLL | POLL_EPOLL, 12, 0, 12];
        assert_eq!(s.request(1, wait, |_| {}, |_| Ok(None)), None);
        // Expiry after the readiness sample must still wake the broker.
        NOW.store(10, Relaxed);
        assert_eq!(s.io_deadline(), Some(10));
        assert_eq!(s.next_poll_reply(|_| {}), Some((1, [0, 1, 0, 0])));
        assert_eq!(s.request(1, wait, |_| {}, |_| Ok(None)), None);
        assert_eq!(s.io_deadline(), Some(109));
        NOW.store(109, Relaxed);
        assert_eq!(s.next_poll_reply(|_| {}), Some((1, [0; 4])));
        // One edge, ten expirations. Consuming them enables the next edge.
        let read = [READ | 8 << 16, 3, 0, 0];
        assert_eq!(s.request(1, read, |_| {}, |_| Ok(None)), Some([0, 8, 10, 0]));
        assert_eq!(s.request(1, wait, |_| {}, |_| Ok(None)), None);
        assert_eq!(s.io_deadline(), Some(110));
        NOW.store(110, Relaxed);
        assert_eq!(s.next_poll_reply(|_| {}), Some((1, [0, 1, 0, 0])));
        assert_eq!(s.request(1, read, |_| {}, |_| Ok(None)), Some([0, 8, 1, 0]));
    }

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
