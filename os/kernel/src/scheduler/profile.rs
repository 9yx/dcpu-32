//! Streams of timer and scheduler observations. Sessions belong to an exact process
//! generation. Every member loses access on exit, exec or authority transitions.
use super::{capability::Sets, BufferOperation, Context, Kernel, Task, A, B, C, EAGAIN, EINVAL, EPERM, ESRCH, EX, MAX_TASKS, SERVER, SP};
use dcpu32_os_abi::process::TaskMask;
use dcpu32_os_abi::{profile::{self, Module, Sample, MODULES, STACK_WORDS}, task_slot, vm::PAGE_SIZE};

const RECORDS: usize = 64;
pub(super) const SESSIONS: usize = 4;
const MODULE_ENTRIES: usize = 128;
const EBUSY: u32 = 16;
const ENOSPC: u32 = 28;
const LINK: usize = 14;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Authority {
    uid: [u32; 3],
    gid: [u32; 3],
    namespace: u8,
    caps: Sets,
}
impl From<&Task> for Authority {
    fn from(task: &Task) -> Self {
        let uid = task.user_ids;
        Self { uid: [uid.real, uid.effective, uid.saved], gid: task.group_ids,
            namespace: task.user_namespace, caps: task.sets() }
    }
}

struct Session {
    owner: u32,
    visible_target: u32,
    owner_authority: Option<Authority>,
    target_authority: Option<Authority>,
    flags: u32,
    stack_words: usize,
    /// Process leader slots; exit clears the bit before reuse.
    members: TaskMask,
    armed: bool,
    head: usize,
    len: usize,
    lost: u32,
    random: u32,
    last_modules: [u32; MODULE_ENTRIES],
    records: [Sample; RECORDS],
}
impl Session {
    const EMPTY: Self = Self {
        owner: 0, visible_target: 0, owner_authority: None, target_authority: None, flags: 0, stack_words: profile::DEFAULT_STACK_WORDS,
        members: 0, armed: false, head: 0, len: 0, lost: 0, random: 1, last_modules: [0; MODULE_ENTRIES],
        records: [Sample::EMPTY; RECORDS],
    };

    fn reserve_record(&mut self) -> Option<usize> {
        if self.len < RECORDS {
            let at = (self.head + self.len) % RECORDS;
            self.len += 1;
            return Some(at);
        }
        self.lost = self.lost.saturating_add(1);
        if self.flags & profile::STREAM != 0 { return None; }
        // V1 reads only after exit. Preserve its deterministic sample across
        // the whole run even when an old guest binary profiles long commands.
        let mut x = self.random;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.random = x;
        let seen = self.lost.saturating_add(RECORDS as u32);
        let index = ((u64::from(x) * u64::from(seen)) >> 32) as usize;
        (index < RECORDS).then_some(index)
    }

}

#[derive(Clone, Copy)]
struct Mappings { keys: [u32; MODULES], lost: u32 }
impl Mappings { const EMPTY: Self = Self { keys: [0; MODULES], lost: 0 }; }

pub(super) struct Profiles {
    sessions: [Session; SESSIONS],
    next_image: u32,
    images: [u32; MAX_TASKS],
    maps: [Mappings; MAX_TASKS],
    dictionary: [(u32, Module); MODULE_ENTRIES],
    next_module: u32,
}
impl Profiles {
    pub(super) const EMPTY: Self = Self {
        sessions: [const { Session::EMPTY }; SESSIONS], next_image: MAX_TASKS as u32 + 1,
        images: [0; MAX_TASKS], maps: [Mappings::EMPTY; MAX_TASKS],
        dictionary: [(0, Module::EMPTY); MODULE_ENTRIES], next_module: 1,
    };

    pub(super) fn fork(&mut self, parent: usize, child: usize) {
        self.images[child] = self.image_id(parent);
        self.maps[child] = self.maps[parent];
        for s in &mut self.sessions {
            if s.owner != 0 && !s.armed && s.flags & profile::FOLLOW != 0 && s.members & (1 << parent) != 0 {
                s.members |= 1 << child;
            }
        }
    }

    pub(super) fn exit(&mut self, pid: u32) {
        let slot = task_slot(pid).unwrap();
        self.maps[slot] = Mappings::EMPTY;
        self.images[slot] = 0;
        for s in &mut self.sessions {
            if s.owner == pid { s.owner = 0; }
            s.members &= !(1 << slot);
        }
    }

    pub(super) fn exec(&mut self, pid: u32, published: bool) {
        let slot = task_slot(pid).unwrap();
        self.maps[slot] = Mappings::EMPTY;
        self.images[slot] = self.next_image;
        self.next_image = self.next_image.saturating_add(1);
        for s in &mut self.sessions {
            if s.owner == pid { s.owner = 0; }
            if s.members & (1 << slot) == 0 { continue; }
            if !published || (!s.armed && s.flags & profile::FOLLOW == 0) { s.members &= !(1 << slot); }
            s.armed = false;
        }
    }

    fn image_id(&self, slot: usize) -> u32 {
        if self.images[slot] == 0 { slot as u32 + 1 } else { self.images[slot] }
    }

    fn session(&self, owner: u32, target: u32) -> Option<usize> {
        self.sessions.iter().position(|s| s.owner == owner && s.visible_target == target)
    }

    fn retains_module(&self, key: u32) -> bool {
        self.maps.iter().any(|m| m.keys.contains(&key)) || self.sessions.iter().any(|s| {
            s.owner != 0 && (s.last_modules.contains(&key)
                || (0..s.len).any(|i| s.records[(s.head + i) % RECORDS].modules.contains(&key)))
        })
    }
}

impl Kernel {
    fn start_profile(&mut self, caller: usize, owner: usize, target: usize, armed: bool) {
        let flags = self.tasks[caller].frame.regs[B];
        let stack_words = match self.tasks[caller].frame.regs[C] as usize {
            0 => profile::DEFAULT_STACK_WORDS,
            n @ 1..=STACK_WORDS => n,
            _ => return self.tasks[caller].error(EINVAL),
        };
        if flags & !(profile::FOLLOW | profile::TIMING | profile::STREAM) != 0 { return self.tasks[caller].error(EINVAL); }
        let visible = self.visible_process_id(owner, self.tasks[target].process_id);
        let owner_id = self.tasks[owner].process_id;
        if self.profile.session(owner_id, visible).is_some() { return self.tasks[caller].error(EBUSY); }
        let Some(index) = self.profile.sessions.iter().position(|s| s.owner == 0) else { return self.tasks[caller].error(ENOSPC) };
        self.timings.open(index, !armed && flags & profile::TIMING != 0);
        let s = &mut self.profile.sessions[index];
        let target_authority = Authority::from(&self.tasks[target]);
        s.owner = owner_id;
        s.visible_target = visible;
        s.owner_authority = Some(Authority::from(&self.tasks[owner]));
        s.target_authority = Some(target_authority);
        let legacy = armed && flags == 0 && self.tasks[caller].frame.regs[C] == 0;
        s.flags = if legacy { 0 } else { flags | profile::STREAM };
        s.stack_words = stack_words;
        s.members = 1 << target;
        if !armed && flags & profile::FOLLOW != 0 {
            // Include descendants that already exist, independent of slot order.
            loop {
                let old = s.members;
                for (i, task) in self.tasks[..self.slot_end].iter().enumerate() {
                    if !task.alive() || task.pid != task.process_id || task.pid == owner_id || task.adopted
                        || i == SERVER || super::backend_enabled(self.services, i)
                        || Authority::from(task) != target_authority { continue; }
                    if task_slot(task.parent).is_some_and(|p| self.tasks[p].pid == task.parent && old & (1 << p) != 0) {
                        s.members |= 1 << i;
                    }
                }
                if old == s.members { break; }
            }
        }
        s.armed = armed;
        s.head = 0;
        s.len = 0;
        s.lost = 0;
        s.random = 1;
        s.last_modules.fill(0);
        self.tasks[caller].frame.complete(0, 0, [0; 4]);
    }

    pub(super) fn arm_profile(&mut self, caller: usize) {
        let task = &self.tasks[caller];
        let Some(parent) = self.process_slot(task.parent) else { return self.tasks[caller].error(EPERM) };
        if task.pid != task.process_id || task.adopted || self.is_service(caller)
            || !self.tasks[parent].alive() || Authority::from(task) != Authority::from(&self.tasks[parent]) {
            return self.tasks[caller].error(EPERM);
        }
        self.start_profile(caller, parent, caller, true);
    }

    pub(super) fn attach_profile(&mut self, caller: usize) {
        let Some(target) = self.visible_process_slot(caller, self.tasks[caller].frame.regs[A])
            .filter(|&t| self.tasks[t].alive()) else { return self.tasks[caller].error(ESRCH) };
        if target == self.tasks[caller].leader_slot() || self.is_service(target)
            || !self.may_read_namespace(caller, target, self.tasks[target].group_ids[2], false) {
            return self.tasks[caller].error(EPERM);
        }
        self.start_profile(caller, caller, target, false);
    }

    pub(super) fn stop_profile(&mut self, caller: usize) {
        let Some(i) = self.profile.session(self.tasks[caller].process_id, self.tasks[caller].frame.regs[A])
            else { return self.tasks[caller].error(ESRCH) };
        self.timing_stop(i);
        self.profile.sessions[i].members = 0;
        self.tasks[caller].frame.complete(0, 0, [0; 4]);
    }

    pub(super) fn check_profile_credentials(&mut self) {
        for s in &mut self.profile.sessions {
            if s.owner == 0 { continue; }
            for task in self.tasks[..self.slot_end].iter().filter(|t| t.alive()) {
                if task.process_id == s.owner && Some(Authority::from(task)) != s.owner_authority {
                    s.owner = 0;
                    break;
                }
                if Some(Authority::from(task)) != s.target_authority {
                    // CLONE_VM processes may share the same stack pages despite
                    // having separate group leaders and principal IDs.
                    let mut members = s.members;
                    while members != 0 {
                        let slot = members.trailing_zeros() as usize;
                        members &= members - 1;
                        if self.tasks[slot].frame.root == task.frame.root {
                            s.members &= !(1 << slot);
                        }
                    }
                }
            }
        }
    }

    pub(super) fn profile_image_id(&self, slot: usize) -> u32 {
        task_slot(self.tasks[slot].process_id).map_or(0, |leader| self.profile.image_id(leader))
    }
    pub(super) fn profile_observed(&self, slot: usize) -> bool {
        self.profile.sessions.iter().any(|s| s.owner != 0 && !s.armed && s.members & (1 << self.tasks[slot].leader_slot()) != 0)
    }
    pub(super) fn profile_timing_active(&self) -> bool {
        self.profile.sessions.iter().any(|s| s.owner != 0 && !s.armed && s.members != 0 && s.flags & profile::TIMING != 0)
    }
    pub(super) fn profile_timing_observed(&self, slot: usize) -> bool {
        (0..SESSIONS).any(|i| self.profile_timing_subject(i, slot))
    }

    pub(super) fn profile_timing_subject(&self, i: usize, slot: usize) -> bool {
        let s = &self.profile.sessions[i];
        let task = &self.tasks[slot];
        s.owner != 0 && !s.armed && s.flags & profile::TIMING != 0 && task.thread_alive()
            && s.members & (1 << task.leader_slot()) != 0 && Some(Authority::from(task)) == s.target_authority
    }

    pub(super) fn profile_snapshot(&self, slot: usize, frame: &Context,
                                   transfer: &mut impl FnMut(BufferOperation<'_>) -> Result<(), u32>) -> Sample {
        let leader = self.tasks[slot].leader_slot();
        let maps = &self.profile.maps[leader];
        let mut sample = Sample { pc: frame.pc, link: frame.regs[LINK], sp: frame.regs[SP], fp: frame.regs[10],
            image_id: self.profile_image_id(slot), image_hash: self.arguments[leader].launch.image_hash,
            command: self.tasks[leader].command, modules: maps.keys, modules_lost: maps.lost, ..Sample::EMPTY };
        let limit = self.profile.sessions.iter().filter(|s| s.owner != 0 && !s.armed && s.members & (1 << leader) != 0)
            .map(|s| s.stack_words).max().unwrap_or(0);
        let mut words = 0;
        while sample.sp % 4 == 0 && words < limit {
            let Some(address) = sample.sp.checked_add(words as u32 * 4) else { break };
            let count = (limit - words).min(((PAGE_SIZE - address % PAGE_SIZE) / 4) as usize);
            let start = core::mem::offset_of!(Sample, stack) + words * 4;
            if transfer(BufferOperation::ReadUser { root: frame.root, address,
                output: &mut sample.as_bytes_mut()[start..start + count * 4] }).is_err() { break; }
            words += count;
        }
        sample.stack_len = words as u32;
        sample
    }

    pub(super) fn profile_publish(&mut self, slot: usize, sample: Sample) {
        for i in 0..SESSIONS { self.profile_publish_to(i, slot, &sample); }
    }

    pub(super) fn profile_publish_to(&mut self, i: usize, slot: usize, sample: &Sample) {
        let task = &self.tasks[slot];
        let s = &self.profile.sessions[i];
        if s.owner == 0 || s.armed || s.members & (1 << task.leader_slot()) == 0
            || (sample.event != 0 && s.flags & profile::TIMING == 0)
            || Some(Authority::from(task)) != s.target_authority { return; }
        let owner = task_slot(s.owner).unwrap();
        let pid = self.visible_process_id(owner, task.process_id);
        let tid = self.visible_tid(owner, slot);
        let s = &mut self.profile.sessions[i];
        let Some(at) = s.reserve_record() else { return };
        let saved = &mut s.records[at];
        *saved = *sample;
        saved.pid = pid;
        saved.tid = tid;
        if saved.stack_len as usize > s.stack_words {
            saved.stack[s.stack_words..saved.stack_len as usize].fill(0);
            saved.stack_len = s.stack_words as u32;
        }
    }

    pub fn profile_interrupt(&mut self, frame: &Context, entered: u32,
                             mut transfer: impl FnMut(BufferOperation<'_>) -> Result<(), u32>) {
        if !self.profile_observed(self.current) { return; }
        let mut sample = self.profile_snapshot(self.current, frame, &mut transfer);
        sample.user_us = entered.wrapping_sub(self.dispatched_at);
        self.profile_publish(self.current, sample);
    }

    pub(super) fn read_profile(&mut self, caller: usize,
                               transfer: &mut impl FnMut(BufferOperation<'_>) -> Result<(), u32>) {
        let frame = self.tasks[caller].frame;
        let reader = if frame.regs[C] == 0 { caller } else {
            let Some(owner) = self.reply_owner[SERVER].filter(|&owner| {
                caller == SERVER && self.tasks[owner].pid == frame.regs[C]
            }) else { return self.tasks[caller].error(EPERM) };
            owner
        };
        let Some(i) = self.profile.session(self.tasks[reader].process_id, frame.regs[A])
            else { return self.tasks[caller].error(ESRCH) };
        let s = &mut self.profile.sessions[i];
        if Some(Authority::from(&self.tasks[reader])) != s.owner_authority { return self.tasks[caller].error(ESRCH); }
        let legacy = frame.regs[EX] == profile::READ_V1;
        if !legacy { s.flags |= profile::STREAM; }
        if (s.len == 0 || legacy) && s.members != 0 { return self.tasks[caller].error(EAGAIN); }
        let available = s.len != 0;
        if available {
            let sample = &s.records[s.head];
            let mut prefix = [0; profile::V1_BYTES];
            let bytes = if legacy {
                prefix.copy_from_slice(&sample.as_bytes()[..profile::V1_BYTES]);
                let len = sample.stack_len.min(profile::DEFAULT_STACK_WORDS as u32);
                prefix[16..20].copy_from_slice(&len.to_le_bytes());
                &prefix[..]
            } else {
                sample.as_bytes()
            };
            if let Err(e) = transfer(BufferOperation::WriteUser { root: frame.root, address: frame.regs[B], bytes }) {
                return self.tasks[caller].error(e);
            }
            s.last_modules.fill(0);
            s.last_modules[..MODULES].copy_from_slice(&sample.modules);
            s.head = (s.head + 1) % RECORDS;
            s.len -= 1;
        } else {
            s.owner = 0;
        }
        self.tasks[caller].frame.complete(0, 0, [u32::from(available), s.lost, 0, 0]);
    }

    pub(super) fn read_profile_batch(
        &mut self,
        transfer: &mut impl FnMut(BufferOperation<'_>) -> Result<(), u32>,
    ) {
        let frame = self.tasks[SERVER].frame;
        let Some(reader) = self.reply_owner[SERVER].filter(|&owner| self.tasks[owner].pid == frame.regs[C])
            else { return self.tasks[SERVER].error(EPERM); };
        let Some(index) = self.profile.session(self.tasks[reader].process_id, frame.regs[A])
            else { return self.tasks[SERVER].error(ESRCH); };
        let session = &mut self.profile.sessions[index];
        if Some(Authority::from(&self.tasks[reader])) != session.owner_authority {
            return self.tasks[SERVER].error(ESRCH);
        }
        let limit = frame.payload()[2] as usize;
        if limit == 0 || limit > profile::RING.slots() as usize || session.flags & profile::STREAM == 0 {
            return self.tasks[SERVER].error(EINVAL);
        }
        let count = session.len.min(limit);
        if count == 0 && session.members != 0 { return self.tasks[SERVER].error(EAGAIN); }
        let mut modules = [0; MODULE_ENTRIES];
        let mut used = 0;
        for i in 0..count {
            let sample = &session.records[(session.head + i) % RECORDS];
            let bytes = sample.as_bytes();
            let Some(address) = frame.regs[B].checked_add((i * bytes.len()) as u32)
                else { return self.tasks[SERVER].error(EINVAL); };
            if let Err(error) = transfer(BufferOperation::WriteUser { root: frame.root, address, bytes }) {
                return self.tasks[SERVER].error(error);
            }
            for &key in &sample.modules {
                if key != 0 && !modules[..used].contains(&key) {
                    // A queued record pins its keys in the bounded dictionary.
                    modules[used] = key;
                    used += 1;
                }
            }
        }
        session.last_modules = modules;
        session.head = (session.head + count) % RECORDS;
        session.len -= count;
        if count == 0 { session.owner = 0; }
        self.tasks[SERVER].frame.complete(0, 0, [count as u32, session.lost, 0, 0]);
    }

    pub(super) fn profile_module(&mut self, caller: usize, op: u32,
                                 transfer: &mut impl FnMut(BufferOperation<'_>) -> Result<(), u32>) {
        let frame = self.tasks[caller].frame;
        let result = if op == profile::MODULE_INFO {
            self.profile.session(self.tasks[caller].process_id, frame.regs[A])
                .filter(|&s| frame.regs[B] != 0 && self.profile.sessions[s].last_modules.contains(&frame.regs[B]))
                .and_then(|_| self.profile.dictionary.iter().find(|(k,_)| *k == frame.regs[B]))
                .ok_or(ESRCH).and_then(|(_, data)| transfer(BufferOperation::WriteUser {
                    root: frame.root, address: frame.regs[C], bytes: data.as_bytes() }))
        } else if op == profile::MODULE_UNLOAD {
            self.remove_profile_mapping(caller, frame.regs[A]);
            Ok(())
        } else {
            let mut module = Module::EMPTY;
            transfer(BufferOperation::ReadUser { root: frame.root, address: frame.regs[A], output: module.as_bytes_mut() })
                .and_then(|()| self.add_profile_mapping(caller, module))
        };
        match result {
            Ok(()) => self.tasks[caller].frame.complete(0, 0, [0; 4]),
            Err(e) => self.tasks[caller].error(e),
        }
    }

    fn remove_profile_mapping(&mut self, caller: usize, start: u32) {
        let root = self.tasks[caller].frame.root;
        for task in self.tasks[..self.slot_end].iter().filter(|t| t.alive() && t.pid == t.process_id && t.frame.root == root) {
            let maps = &mut self.profile.maps[task.leader_slot()];
            for key in &mut maps.keys {
                if *key != 0 && self.profile.dictionary.iter().any(|(k, m)| k == key && m.start == start) { *key = 0; }
            }
        }
    }

    fn add_profile_mapping(&mut self, caller: usize, module: Module) -> Result<(), u32> {
        if module.start >= module.end || !module.path.contains(&0) { return Err(EINVAL); }
        let root = self.tasks[caller].frame.root;
        let leader = self.tasks[caller].leader_slot();
        self.remove_profile_mapping(caller, module.start);
        let free = self.profile.dictionary.iter().position(|(key,_)| *key == 0).or_else(||
            self.profile.dictionary.iter().position(|(key,_)|
                !self.profile.retains_module(*key) && !self.timing_uses_module(*key)));
        if self.profile.next_module == 0 || free.is_none() || !self.profile.maps[leader].keys.contains(&0) {
            self.profile.maps[leader].lost = self.profile.maps[leader].lost.saturating_add(1);
            return Err(ENOSPC);
        }
        let key = self.profile.next_module;
        self.profile.next_module = key.checked_add(1).unwrap_or(0);
        self.profile.dictionary[free.unwrap()] = (key, module);
        for task in self.tasks[..self.slot_end].iter().filter(|t| t.alive() && t.pid == t.process_id && t.frame.root == root) {
            if let Some(entry) = self.profile.maps[task.leader_slot()].keys.iter_mut().find(|k| **k == 0) { *entry = key; }
        }
        Ok(())
    }
}
