//! Process groups, sessions and group-aware waits. Task identities outlive
//! image replacement and are stored independently of the syscall registers.
use super::{task_slot, BufferOperation, Kernel, State, Task, ARCHIVE_SLOT, ECHILD, EINVAL, SERVER};
use dcpu32_os_abi::process::TaskMask;
use dcpu32_os_abi::process::{
    ImageBounds, ProcessDetail, ProcessStatus, WaitChannel, ARGUMENT_BYTES, FLAG_ADOPTED, FLAG_EXECUTED, FLAG_STOPPED,
    PROCFS_RECORD_BYTES, SNAPSHOT_PROCFS, SNAPSHOT_PROCFS_LOCAL, LEGACY_RECORD_BYTES, LONG_RECORD_BYTES, MEMORY_RECORD_BYTES, RECORD_BYTES, SNAPSHOT_LONG,
    SNAPSHOT_WITH_GROUPS, SNAPSHOT_WITH_MEMORY, SNAPSHOT_WITH_START_TIME, START_TIME_RECORD_BYTES,
};
use super::signal::SignalOrigin;
use dcpu32_os_abi::signal::{
    CLD_CONTINUED, CLD_EXITED, CLD_KILLED, CLD_STOPPED, RESTART_DEFERRED,
    SIGCONT, SIGHUP, SIGINT, SIGQUIT, SIGTSTP, SIGTTIN, SIGTTOU, SIGWINCH,
};
use dcpu32_os_abi::{
    GETPGID, GETPPID, GETSID, MAX_TASKS, NICE_ADJUST, NZERO, PRIO_ADJUST, PRIO_GET, PRIO_PGRP,
    PRIO_PROCESS, PRIO_USER, P_ALL, P_PGID, P_PID, SETPGID, SETSID,
    WCONTINUED, WEXITED, WNOHANG, WNOWAIT, WUNTRACED,
};

const EPERM: u32 = 1;
const ESRCH: u32 = 3;
const EACCES: u32 = 13;
const ENOTTY: u32 = 25;
const EIO: u32 = 5;
const EOVERFLOW: u32 = 75;
const CONSOLE_SESSION: u32 = 1;
// Private bit distinguishing the two reply formats in a blocked wait.
const WAIT_INFO: u32 = 1 << 31;

#[derive(Clone, Copy)]
pub(super) struct TerminalSession {
    terminal: u32,
    session: u32,
    foreground: u32,
}

#[derive(Clone, Copy)]
pub(super) struct Membership {
    pub(super) group: u32,
    session: u32,
}

impl Membership {
    pub(super) const fn new(leader: u32) -> Self {
        Self { group: leader, session: leader }
    }

    pub(super) fn contains(self, id: u32) -> bool { self.group == id || self.session == id }

    pub(super) fn same_session(self, other: Self) -> bool {
        self.session == other.session
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WaitTarget {
    All,
    Process(u32),
    Group(u32),
}

impl WaitTarget {
    pub(super) fn new(pid: i32, caller: &Task) -> Self {
        match pid {
            -1 => Self::All,
            0 => Self::Group(caller.membership.group),
            pid if pid > 0 => Self::Process(pid as u32),
            pid => Self::Group(pid.unsigned_abs()),
        }
    }

    pub(super) fn matches(self, task: &Task) -> bool {
        match self {
            Self::All => true,
            Self::Process(pid) => task.pid == pid,
            Self::Group(group) => task.membership.group == group,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ChildStatus {
    Exited(i32),
    Killed(i32),
    Stopped(i32),
    Continued,
}

impl ChildStatus {
    fn matches(self, options: u32) -> bool {
        let flag = match self {
            Self::Exited(_) | Self::Killed(_) => WEXITED,
            Self::Stopped(_) => WUNTRACED,
            Self::Continued => WCONTINUED,
        };
        options & flag != 0
    }

    fn encoded(self) -> u32 {
        match self {
            Self::Exited(code) => (code as u32 & 255) << 8,
            Self::Killed(signal) => signal as u32,
            Self::Stopped(signal) => (signal as u32) << 8 | 0x7f,
            Self::Continued => 0xffff,
        }
    }

    fn info(self) -> (u32, i32) {
        match self {
            Self::Exited(code) => (CLD_EXITED, code),
            Self::Killed(signal) => (CLD_KILLED, signal),
            Self::Stopped(signal) => (CLD_STOPPED, signal),
            Self::Continued => (CLD_CONTINUED, SIGCONT),
        }
    }

    fn origin(self, child: &Task) -> SignalOrigin {
        let (code, status) = self.info();
        SignalOrigin { code: code as i32, pid: child.pid, uid: child.user_ids.real, status }
    }
}

pub(super) fn listed(task: &Task) -> bool {
    task.pid == task.process_id && !matches!(task.state, State::Dead | State::ForkPending)
}

fn process_detail(task: &Task) -> ProcessDetail {
    let flags = (if task.executed { FLAG_EXECUTED } else { 0 })
        | (if task.adopted { FLAG_ADOPTED } else { 0 })
        | (if task.stopped { FLAG_STOPPED } else { 0 });
    let wait = match task.state {
        State::Zombie(_) | State::Dead | State::ThreadExited(_) | State::ForkPending => WaitChannel::None,
        _ if task.stopped => WaitChannel::Stop,
        State::Ready => WaitChannel::None,
        State::Sending | State::Receiving(_) | State::AwaitingReply | State::SeccompWait { .. } => WaitChannel::Ipc,
        State::DeferredReply { .. } => WaitChannel::Deferred,
        State::WaitingForUart => WaitChannel::Uart,
        State::WaitingChild(..) | State::WaitingJoin(_) => WaitChannel::Child,
        State::Sleeping | State::WaitingTimer(_) => WaitChannel::Timer,
        State::WaitingWord(_) => WaitChannel::Word,
        State::WaitingSignal(_) if task.runnable() => WaitChannel::None,
        State::WaitingSignal(_) => WaitChannel::Signal,
    };
    ProcessDetail { flags, wait }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LaunchArguments {
    bytes: [u8; ARGUMENT_BYTES],
    pub(crate) range: [u32; 2],
    pub(crate) env_bytes: u32,
    pub(crate) stack_start: u32,
    pub(crate) image: ImageBounds,
    pub(crate) image_hash: [u32; 2],
    len: usize,
}

impl LaunchArguments {
    pub const EMPTY: Self = Self { bytes: [0; ARGUMENT_BYTES], range: [0; 2], env_bytes: 0, stack_start: 0, image: ImageBounds::EMPTY, image_hash: [0; 2], len: 0 };

    pub fn capture(bytes: &[u8]) -> Self {
        let mut arguments = Self::EMPTY;
        arguments.len = bytes.len().min(ARGUMENT_BYTES);
        arguments.bytes[..arguments.len].copy_from_slice(&bytes[..arguments.len]);
        arguments
    }

    /// Attach the loader's mapped argument range and image identity. Only
    /// the bounded argv copy is exposed through as_bytes, never envp.
    pub fn from_image(argv: &[u8], text: u32, env_bytes: u32, stack_start: u32,
                      image: ImageBounds, image_hash: [u32; 2]) -> Self {
        Self {
            range: [text, argv.len() as u32], env_bytes, stack_start, image, image_hash,
            ..Self::capture(argv)
        }
    }

    pub fn image_hash(&self) -> [u32; 2] { self.image_hash }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}

#[derive(Clone, Copy)]
pub(super) struct ProcessArguments {
    pub(super) launch: LaunchArguments,
    pub(super) owner: Option<u32>,
}

impl ProcessArguments {
    pub(super) const EMPTY: Self = Self { launch: LaunchArguments::EMPTY, owner: None };
}

pub(super) fn argument_owner(task: &Task) -> Option<u32> {
    let ids = task.user_ids;
    (ids.real == ids.effective && ids.saved == ids.effective && task.group_ids[0] == task.group_ids[1])
        .then_some(ids.effective)
}

impl Task {
    pub(super) fn initial_root(&self) -> bool {
        self.user_namespace == 0 && self.user_ids.effective == 0
    }
}

pub(super) fn visible_to(task: &Task, viewer: &Task) -> bool {
    let euid = viewer.user_ids.effective;
    let ids = task.user_ids;
    viewer.initial_root() || euid == ids.real || euid == ids.effective
}

impl Kernel {
    pub(super) fn read_process_arguments(
        &mut self, caller: usize, pid: u32, address: u32, capacity: usize,
        transfer: &mut impl FnMut(BufferOperation<'_>) -> Result<(), u32>,
    ) {
        let Some(slot) = self.visible_process_slot(caller, pid) else {
            return self.tasks[caller].error(ESRCH);
        };
        let arguments = &self.arguments[slot];
        let reader = self.tasks[caller].user_ids.effective;
        if !self.tasks[caller].initial_root() && caller != slot &&
            (arguments.owner != Some(reader) || argument_owner(&self.tasks[slot]) != Some(reader))
        {
            return self.tasks[caller].error(ESRCH);
        }
        let bytes = arguments.launch.as_bytes();
        let bytes = &bytes[..bytes.len().min(capacity)];
        let task = &mut self.tasks[caller];
        if !bytes.is_empty() {
            if let Err(errno) = transfer(BufferOperation::WriteUser {
                root: task.frame.root, address, bytes,
            }) {
                return task.error(errno);
            }
        }
        task.frame.complete(0, 0, [bytes.len() as u32, 0, 0, 0]);
    }

    pub(super) fn proc_accounting(&mut self, caller: usize, pid: u32, address: u32, capacity: u32,
        transfer: &mut impl FnMut(BufferOperation<'_>) -> Result<(), u32>) {
        use dcpu32_os_abi::process::ProcessAccounting;
        let result = (|| {
            let viewer = self.proc_viewer(caller)?;
            let slot = self.proc_target(viewer, pid)?;
            let task = &self.tasks[slot];
            if !listed(task) || !visible_to(task, &self.tasks[viewer]) { return Err(ESRCH); }
            let mut pages = [0; 2];
            let live_image = !matches!(task.state, State::Zombie(_));
            if live_image {
                transfer(BufferOperation::ProcessPageCounts { root: task.frame.root, output: &mut pages })?;
            }
            let session = task.membership.session;
            let (terminal, foreground) = if let Some(tty) = self.terminal_sessions.iter()
                .flatten().find(|tty| tty.session == session) {
                (tty.terminal, self.visible_job_id(viewer, tty.foreground) as i32)
            } else if session == CONSOLE_SESSION && self.tasks[0].alive() {
                (2, self.visible_job_id(viewer, self.foreground_group) as i32)
            } else { (0, -1) };
            let permitted = self.may_read_namespace(viewer, slot, task.group_ids[2], true);
            let (argv, env_bytes, stack_start, image) = if live_image && permitted {
                let launch = &self.arguments[slot].launch;
                (launch.range, launch.env_bytes, launch.stack_start, launch.image)
            } else {
                // Linux distinguishes inaccessible executable bounds (1) from a task without an mm (0).
                let hidden = u32::from(live_image);
                ([0; 2], 0, 0, ImageBounds { code_start: hidden, code_end: hidden, ..ImageBounds::EMPTY })
            };
            let threads = self.tasks[..self.slot_end].iter().filter(|t| t.process_id == pid && t.alive()).count().max(1) as u32;
            // The authenticated reader is servicing its own read across the 9P IPC chain.
            let wchan = u32::from(permitted && threads == 1 && viewer != slot && !task.runnable());
            let mut task_flags = 0;
            if !task.executed && (task.parent != 0 || task.adopted) { task_flags |= 0x40; } // PF_FORKNOEXEC
            if let State::Zombie(status) = task.state {
                task_flags |= 0x04; // PF_EXITING
                if matches!(status, ChildStatus::Killed(_)) { task_flags |= 0x400; } // PF_SIGNALED
            }
            let record = ProcessAccounting {
                cpu_micros: task.cpu_times.counters(), minor_faults: task.cpu_times.faults(), start_micros: task.started_us,
                mapped_pages: pages[0], resident_pages: pages[1],
                threads, wchan, task_flags,
                terminal, foreground, rt_priority: u32::from(task.scheduling.priority),
                policy: task.scheduling.policy as u32,
                exit_code: match task.state { State::Zombie(status) if permitted => status.encoded(), _ => 0 },
                signal_masks: task.signals.process_masks(), argv, env_bytes, stack_start, image,
            };
            transfer(BufferOperation::WriteUser {
                root: self.tasks[caller].frame.root, address, bytes: record.reply_bytes(capacity),
            })
        })();
        match result {
            Ok(()) => self.tasks[caller].frame.complete(0, 0, [0; 4]),
            Err(error) => self.tasks[caller].error(error),
        }
    }

    pub(super) fn proc_map(&mut self, caller: usize, pid: u32, page: u32, backing: u32,
                          transfer: &mut impl FnMut(BufferOperation<'_>) -> Result<(), u32>) {
        let result = (|| {
            let viewer = self.proc_viewer(caller)?;
            let slot = self.proc_target(viewer, pid)?;
            let target = &self.tasks[slot];
            let reader = self.tasks[viewer].user_ids.effective;
            if !self.tasks[viewer].initial_root() && self.tasks[viewer].process_id != pid && argument_owner(target) != Some(reader) {
                return Err(ESRCH);
            }
            let mut run = [0; 6];
            if !matches!(target.state, State::Zombie(_)) {
                transfer(BufferOperation::NextUserMap { root: target.frame.root, page, output: &mut run })?;
            }
            if backing != 0 {
                let bytes = [run[4].to_le_bytes(), run[5].to_le_bytes()];
                transfer(BufferOperation::WriteUser { root: self.tasks[caller].frame.root, address: backing, bytes: bytes.as_flattened() })?;
            }
            Ok([run[0], run[1], run[2], run[3]])
        })();
        match result {
            Ok(run) => self.tasks[caller].frame.complete(0, 0, run),
            Err(error) => self.tasks[caller].error(error),
        }
    }

    pub(super) fn proc_cmdline(&mut self, caller: usize, pid: u32, address: u32, capacity: u32,
                              offset: u32, transfer: &mut impl FnMut(BufferOperation<'_>) -> Result<(), u32>) {
        let result = (|| {
            let viewer = self.proc_viewer(caller)?;
            let slot = self.proc_target(viewer, pid)?;
            let target = &self.tasks[slot];
            let reader = self.tasks[viewer].user_ids.effective;
            let args = &self.arguments[slot];
            if !self.tasks[viewer].initial_root() && self.tasks[viewer].process_id != pid &&
                (args.owner != Some(reader) || argument_owner(target) != Some(reader)) {
                return Err(ESRCH);
            }
            if matches!(target.state, State::Zombie(_)) { return Ok(0); }
            let [start, length] = args.launch.range;
            let count = length.saturating_sub(offset).min(capacity).min(dcpu32_os_abi::IO_BUFFER_MAX as u32);
            if count != 0 {
                transfer(BufferOperation::Copy(super::BufferCopy {
                    source_root: target.frame.root, source: start.checked_add(offset).ok_or(EINVAL)?,
                    destination_root: self.tasks[caller].frame.root, destination: address, len: count,
                }))?;
            }
            Ok(count)
        })();
        match result {
            Ok(count) => self.tasks[caller].frame.complete(0, 0, [count, 0, 0, 0]),
            Err(error) => self.tasks[caller].error(error),
        }
    }

    pub(super) fn proc_id_map(&mut self, caller: usize, target: u32, kind: u32, index: u32) {
        let result = (|| {
            let viewer = self.proc_viewer(caller)?;
            let slot = self.proc_target(viewer, target)?;
            if !visible_to(&self.tasks[slot], &self.tasks[viewer]) { return Err(ESRCH); }
            self.map_row(viewer, slot, kind, index)
        })();
        match result {
            Ok(words) => self.tasks[caller].frame.complete(0, 0, words),
            Err(error) => self.tasks[caller].error(error),
        }
    }

    pub(super) fn proc_target(&self, viewer: usize, endpoint: u32) -> Result<usize, u32> {
        self.process_slot(endpoint).filter(|_| self.visible_process_id(viewer, endpoint) != 0).ok_or(ESRCH)
    }

    pub(super) fn proc_viewer(&self, caller: usize) -> Result<usize, u32> {
        if !self.is_service(caller) { return Ok(caller); }
        if caller != ARCHIVE_SLOT { return Err(EPERM); }
        self.calls.owner(SERVER).filter(|&viewer| {
            self.calls.owner(caller) == Some(SERVER)
                && self.tasks[SERVER].state == State::AwaitingReply
                && !self.is_service(viewer)
                && self.tasks[viewer].state == State::AwaitingReply
        }).ok_or(EPERM)
    }

    pub(super) fn snapshot_processes(
        &mut self, caller: usize, address: u32, capacity: usize, version: u32,
        transfer: &mut impl FnMut(BufferOperation<'_>) -> Result<(), u32>,
    ) {
        let archive = caller == ARCHIVE_SLOT && self.is_service(caller);
        if (archive && !matches!(version, SNAPSHOT_WITH_GROUPS | SNAPSHOT_PROCFS | SNAPSHOT_PROCFS_LOCAL))
            || (!archive && matches!(version, SNAPSHOT_PROCFS | SNAPSHOT_PROCFS_LOCAL)) {
            return self.tasks[caller].error(EPERM);
        }
        let viewer = match self.proc_viewer(caller) {
            Ok(viewer) => viewer,
            Err(error) => return self.tasks[caller].error(error),
        };
        if capacity > MAX_TASKS {
            return self.tasks[caller].error(EINVAL);
        }
        let stride = match version {
            0 => LEGACY_RECORD_BYTES,
            SNAPSHOT_PROCFS | SNAPSHOT_PROCFS_LOCAL => PROCFS_RECORD_BYTES,
            SNAPSHOT_WITH_GROUPS => RECORD_BYTES,
            SNAPSHOT_WITH_MEMORY => MEMORY_RECORD_BYTES,
            SNAPSHOT_WITH_START_TIME => START_TIME_RECORD_BYTES,
            SNAPSHOT_LONG => LONG_RECORD_BYTES,
            _ => return self.tasks[caller].error(EINVAL),
        };
        let mut records = [0; dcpu32_os_abi::process::SNAPSHOT_OUTPUT_MAX];
        let mut count = 0;
        for (slot, task) in self.tasks[..self.slot_end].iter().enumerate() {
            if self.is_service(slot) || !listed(task) {
                continue;
            }
            let pid = self.visible_process_id(viewer, task.pid);
            if pid == 0 || !visible_to(task, &self.tasks[viewer]) {
                continue;
            }
            let ids = task.user_ids;
            if count == capacity {
                return self.tasks[caller].error(EOVERFLOW);
            }
            let state = if matches!(task.state, State::Zombie(_)) {
                b'Z'
            } else if task.stopped {
                b'T'
            } else if task.runnable() {
                b'R'
            } else {
                b'S'
            };
            let virtual_kib = if matches!(version, SNAPSHOT_WITH_MEMORY | SNAPSHOT_LONG) {
                let mut pages = 0;
                if state != b'Z' {
                    if let Err(errno) = transfer(BufferOperation::CountUserPages {
                        root: task.frame.root, output: &mut pages,
                    }) {
                        return self.tasks[caller].error(errno);
                    }
                }
                Some(pages * (dcpu32_os_abi::vm::PAGE_SIZE / 1024))
            } else {
                None
            };
            let mut record = ProcessStatus {
                endpoint: task.pid, pid, parent: self.visible_process_id(viewer, task.parent),
                pgid: self.visible_job_id(viewer, task.membership.group),
                sid: self.visible_job_id(viewer, task.membership.session), uid: ids.real, euid: ids.effective,
                gid: task.group_ids[0], egid: task.group_ids[1],
                nice: i32::from(task.nice), state,
                console: self.tasks[0].alive() && task.membership.session == CONSOLE_SESSION,
                elapsed_us: self.clock_elapsed.saturating_sub(task.started_us),
                cpu_us: task.cpu_times.total_us(), command: task.command, virtual_kib,
                started_realtime_us: matches!(version, SNAPSHOT_WITH_START_TIME | SNAPSHOT_LONG)
                    .then_some(task.started_realtime_us),
                detail: (version == SNAPSHOT_LONG).then(|| process_detail(task)),
            };
            if version != SNAPSHOT_PROCFS && self.tasks[viewer].user_namespace != 0 {
                let maps = &self.user_namespaces[self.tasks[viewer].user_namespace as usize].maps;
                record.uid = maps[0].local(record.uid).unwrap_or(65534);
                record.euid = maps[0].local(record.euid).unwrap_or(65534);
                record.gid = maps[1].local(record.gid).unwrap_or(65534);
                record.egid = maps[1].local(record.egid).unwrap_or(65534);
            }
            let offset = count * stride;
            let bytes = &mut records[offset..offset + stride];
            match version {
                SNAPSHOT_PROCFS | SNAPSHOT_PROCFS_LOCAL => record.encode_procfs(bytes.try_into().unwrap()),
                SNAPSHOT_WITH_MEMORY => record.encode_memory(bytes.try_into().unwrap()),
                SNAPSHOT_WITH_START_TIME => record.encode_start_time(bytes.try_into().unwrap()),
                SNAPSHOT_LONG => record.encode_long(bytes.try_into().unwrap()),
                SNAPSHOT_WITH_GROUPS => record.encode(bytes.try_into().unwrap()),
                _ => record.encode_legacy(bytes.try_into().unwrap()),
            }
            count += 1;
        }
        let task = &mut self.tasks[caller];
        match transfer(BufferOperation::WriteUser {
            root: task.frame.root, address, bytes: &records[..count * stride],
        }) {
            Ok(()) => task.frame.complete(0, 0, [count as u32, if version == 0 { 0 } else { stride as u32 }, 0, 0]),
            Err(errno) => task.error(errno),
        }
    }

    pub(super) fn priority_call(&mut self, op: u32, which: i32, id: u32, value: i32) -> Result<i32, u32> {
        let caller = self.tasks[self.current].user_ids;
        if op == NICE_ADJUST {
            let delta = id as i32;
            if delta < 0 && !self.tasks[self.current].capable(dcpu32_os_abi::capability::SYS_NICE) {
                return Err(EPERM);
            }
            let nice = &mut self.tasks[self.current].nice;
            *nice = (i32::from(*nice).saturating_add(delta)).clamp(-NZERO, NZERO - 1) as i8;
            return Ok(i32::from(*nice));
        }
        let current = &self.tasks[self.current];
        let relative = op == PRIO_ADJUST;
        let (target, key): (u32, fn(&Task) -> u32) = match which {
            PRIO_PROCESS if id <= i32::MAX as u32 => (current.pid, |task| task.pid),
            PRIO_PGRP if id <= i32::MAX as u32 => (current.membership.group, |task| task.membership.group),
            PRIO_USER if relative && id != u32::MAX => (caller.saved, |task| task.user_ids.saved),
            PRIO_USER if id != u32::MAX => (caller.effective, |task| task.user_ids.effective),
            _ => return Err(EINVAL),
        };
        let id = match which {
            _ if !relative && id == 0 => target,
            PRIO_PROCESS => self.tasks[self.resolve_tid(self.current, id).ok_or(ESRCH)?].pid,
            PRIO_PGRP => self.resolve_group(self.current, id).ok_or(ESRCH)?,
            _ => id,
        };
        let caller_owner = if relative { caller.saved } else { caller.effective };
        let requested = |nice| {
            let value = if relative { i32::from(nice).saturating_add(value) } else { value };
            value.clamp(-NZERO, NZERO - 1) as i8
        };
        let mut matches: TaskMask = 0;
        let mut lowest = NZERO as i8;
        for (slot, task) in self.tasks[..self.slot_end].iter().enumerate() {
            if self.is_service(slot) || !task.alive() || key(task) != id || self.visible_tid(self.current, slot) == 0 {
                continue;
            }
            if op != PRIO_GET && !current.capable(dcpu32_os_abi::capability::SYS_NICE) {
                let owner = if relative { task.user_ids.saved } else { task.user_ids.effective };
                if ![caller.real, caller_owner].contains(&owner) {
                    return Err(EPERM);
                }
                if requested(task.nice) < task.nice {
                    return Err(EACCES);
                }
            }
            matches |= 1 << slot;
            lowest = lowest.min(task.nice);
        }
        if matches == 0 {
            return Err(ESRCH);
        }
        if op == PRIO_GET {
            return Ok(i32::from(lowest));
        }
        // Check all permissions before changing any member of a group.
        while matches != 0 {
            let slot = matches.trailing_zeros() as usize;
            matches &= matches - 1;
            self.tasks[slot].nice = requested(self.tasks[slot].nice);
        }
        Ok(0)
    }

    pub(super) fn process_slot(&self, pid: u32) -> Option<usize> {
        task_slot(pid).filter(|&slot| {
            !self.is_service(slot) && self.tasks[slot].pid == pid && listed(&self.tasks[slot])
        })
    }

    pub(super) fn scheduling_call(
        &mut self, caller: usize, id: u32, [op, policy, priority, address]: [u32; 4],
        transfer: &mut impl FnMut(BufferOperation<'_>) -> Result<(), u32>,
    ) {
        use super::Scheduling;
        use dcpu32_os_abi::process::{
            SCHED_PROCESS_GET, SCHED_PROCESS_PRIORITY, SCHED_PROCESS_SET, SCHED_THREAD_GET,
            SCHED_THREAD_PRIORITY, SCHED_THREAD_SET, SCHED_SPORADIC, SporadicParams,
        };

        let target = match op {
            SCHED_PROCESS_GET | SCHED_PROCESS_SET | SCHED_PROCESS_PRIORITY => {
                if id == 0 { Ok(self.tasks[caller].leader_slot()) } else {
                    self.visible_process_slot(caller, id).filter(|&slot| self.tasks[slot].alive()).ok_or(ESRCH)
                }
            }
            SCHED_THREAD_GET | SCHED_THREAD_SET | SCHED_THREAD_PRIORITY => self.join_target(caller, id)
                .and_then(|slot| self.tasks[slot].thread_alive().then_some(slot).ok_or(ESRCH)),
            _ => Err(EINVAL),
        };
        let slot = match target {
            Ok(slot) => slot,
            Err(error) => return self.tasks[caller].error(error),
        };
        if !visible_to(&self.tasks[slot], &self.tasks[caller]) {
            return self.tasks[caller].error(EPERM);
        }
        let previous = self.tasks[slot].scheduling;
        let root = self.tasks[caller].frame.root;
        if matches!(op, SCHED_PROCESS_GET | SCHED_THREAD_GET) {
            if let Some(params) = previous.sporadic_params().filter(|_| address != 0) {
                if let Err(errno) = transfer(BufferOperation::WriteUser { root, address, bytes: &params.encode() }) {
                    return self.tasks[caller].error(errno);
                }
            }
        } else {
            let priority_only = op == SCHED_THREAD_PRIORITY;
            let policy = if matches!(op, SCHED_PROCESS_PRIORITY | SCHED_THREAD_PRIORITY) {
                previous.policy
            } else {
                policy as i32
            };
            let scheduling = if policy != SCHED_SPORADIC {
                Scheduling::new(policy, priority as i32)
            } else if priority_only {
                previous.with_sporadic_priority(priority as i32)
            } else {
                if address == 0 {
                    return self.tasks[caller].error(EINVAL);
                }
                let mut bytes = [0; SporadicParams::BYTES];
                if let Err(errno) = transfer(BufferOperation::ReadUser { root, address, output: &mut bytes }) {
                    return self.tasks[caller].error(errno);
                }
                Scheduling::sporadic(priority as i32, SporadicParams::decode(&bytes))
            };
            let Some(scheduling) = scheduling else {
                return self.tasks[caller].error(EINVAL);
            };
            if scheduling.priority != 0 && !self.tasks[caller].capable(dcpu32_os_abi::capability::SYS_NICE) {
                return self.tasks[caller].error(EPERM);
            }
            self.set_scheduling(slot, scheduling, priority_only);
        }
        let quantum = previous.interval(self.tasks[slot].nice);
        self.tasks[caller].frame.complete(0, 0, [previous.policy as u32, previous.priority.into(), quantum, 0]);
    }

    fn group_members(&self, group: u32) -> impl Iterator<Item = &Task> {
        self.tasks.iter().filter(move |task| listed(task) && task.membership.group == group)
    }

    fn process_id_slot(&self, pid: u32) -> Result<usize, u32> {
        if pid == 0 {
            Ok(self.tasks[self.current].leader_slot())
        } else {
            self.visible_process_slot(self.current, pid).ok_or(ESRCH)
        }
    }

    fn set_group(&mut self, pid: u32, group: u32) -> Result<u32, u32> {
        if group > i32::MAX as u32 {
            return Err(EINVAL);
        }
        let slot = self.process_id_slot(pid)?;
        let caller = &self.tasks[self.current];
        let target = &self.tasks[slot];
        if target.process_id != caller.process_id {
            if target.parent != caller.process_id {
                return Err(ESRCH);
            }
            if target.executed {
                return Err(EACCES);
            }
        }
        if target.membership.session == target.pid || target.membership.session != caller.membership.session {
            return Err(EPERM);
        }
        let group = if group == 0 || group == self.visible_process_id(self.current, target.pid) {
            target.pid
        } else { self.resolve_group(self.current, group).ok_or(EPERM)? };
        if group != target.pid
            && !self.group_members(group).any(|task| task.membership.session == caller.membership.session)
        {
            return Err(EPERM);
        }
        let parent = target.parent;
        if self.tasks[slot].membership.group != group {
            let process = target.process_id;
            for member in &mut self.tasks[..self.slot_end] {
                if member.process_id == process { member.membership.group = group; }
            }
            self.check_waiting_parent(parent);
            if matches!(self.tasks[slot].state, State::DeferredReply { .. }) {
                self.recheck_terminal();
            }
        }
        Ok(0)
    }

    fn create_session(&mut self) -> Result<u32, u32> {
        let pid = self.tasks[self.current].process_id;
        let parent = self.tasks[self.current].parent;
        if self.group_members(pid).next().is_some() {
            return Err(EPERM);
        }
        for member in &mut self.tasks[..self.slot_end] {
            if member.process_id == pid { member.membership = Membership::new(pid); }
        }
        self.check_waiting_parent(parent);
        Ok(pid)
    }

    fn job_id(&self, viewer: usize, slot: usize, op: u32) -> u32 {
        let job = &self.tasks[slot].membership;
        self.visible_job_id(viewer, if op == GETPGID { job.group } else { job.session })
    }

    /// Valid only until the coordinator resumes mutating the task table.
    /// Filtered calls must pass through dispatch_trap, even for pid zero.
    pub fn worker_job_ids(&self, pid: u32, root: u32) -> Option<[u32; 2]> {
        let viewer = super::task_slot(pid)?;
        if !self.owns_trap(pid, root) || self.is_service(viewer) || self.tasks[viewer].filter.is_some() {
            return None;
        }
        let leader = self.tasks[viewer].leader_slot();
        Some([GETPGID, GETSID].map(|op| self.job_id(viewer, leader, op)))
    }

    pub(super) fn process_call(&mut self, op: u32, pid: u32, group: u32) {
        let result = match op {
            GETPPID => Ok(self.visible_process_id(self.current, self.tasks[self.current].parent)),
            GETPGID | GETSID => self.process_id_slot(pid).map(|slot| self.job_id(self.current, slot, op)),
            SETPGID => self.set_group(pid, group),
            SETSID => self.create_session().map(|id| self.visible_job_id(self.current, id)),
            _ => unreachable!(),
        };
        match result {
            Ok(value) => self.tasks[self.current].frame.complete(0, 0, [value, 0, 0, 0]),
            Err(errno) => self.tasks[self.current].error(errno),
        }
    }

    pub(super) fn terminal_foreground(&mut self, group: u32) {
        let Some(slot) = self.transaction_owner() else { return; };
        let session = self.tasks[slot].membership.session;
        let group = if group == 0 || group > i32::MAX as u32 { group } else {
            let Some(endpoint) = self.resolve_group(slot, group) else { return self.tasks[SERVER].error(EPERM) };
            endpoint
        };
        let result = if session != CONSOLE_SESSION || !self.tasks[0].alive() {
            Err(ENOTTY)
        } else if group == 0 {
            Ok(self.visible_job_id(slot, self.foreground_group))
        } else if group > i32::MAX as u32 {
            Err(EINVAL)
        } else if !self.group_members(group).any(|task| task.membership.session == session) {
            Err(EPERM)
        } else {
            self.check_terminal_access(slot, SIGTTOU).map(|()| {
                self.foreground_group = group;
                0
            })
        };
        match result {
            Ok(value) => {
                let session = if group == 0 { self.visible_job_id(slot, session) } else { 0 };
                self.tasks[self.current].frame.complete(0, 0, [value, session, 0, 0]);
            }
            Err(errno) => self.tasks[self.current].error(errno),
        }
    }

    pub(super) fn terminal_control(&mut self, [operation, terminal, group, reserved]: [u32; 4]) {
        use dcpu32_os_abi::terminal::{
            ACCESS, ATTACH, DELIVER_EVENTS, EVENT_MASK, GET, HANGUP, INTERRUPT, QUIT, SET_FOREGROUND, SUSPEND,
            WINDOW_CHANGE,
        };

        if operation == ACCESS {
            return self.terminal_io_access(terminal, group, reserved);
        }
        if reserved != 0 || (!matches!(operation, SET_FOREGROUND | DELIVER_EVENTS) && group != 0) {
            return self.tasks[SERVER].error(EINVAL);
        }
        if matches!(operation, HANGUP | DELIVER_EVENTS) {
            if terminal == 0 || self.tasks[SERVER].frame.regs[super::A] != 0 {
                return self.tasks[SERVER].error(EINVAL);
            }
            if operation == DELIVER_EVENTS && (group == 0 || group & !EVENT_MASK != 0) {
                return self.tasks[SERVER].error(EINVAL);
            }
            if let Some(slot) = self.terminal_sessions.iter()
                .position(|entry| entry.is_some_and(|entry| entry.terminal == terminal))
            {
                if operation == HANGUP {
                    self.end_terminal_session(slot, true);
                } else if let Some(attached) = self.terminal_sessions[slot] {
                    let foreground = Membership { session: attached.session, group: attached.foreground };
                    for (event, signal) in [(INTERRUPT, SIGINT), (QUIT, SIGQUIT), (SUSPEND, SIGTSTP), (WINDOW_CHANGE, SIGWINCH)] {
                        if group & event != 0 {
                            self.signal_group(foreground, signal);
                        }
                    }
                }
            }
            return self.tasks[SERVER].frame.complete(0, 0, [0; 4]);
        }
        let Some(caller) = self.transaction_owner() else { return; };
        let membership = self.tasks[caller].membership;
        let result = match operation {
            ATTACH => self.attach_terminal(caller, terminal).map(|()| [0; 4]),
            GET | SET_FOREGROUND => (|| {
                let slot = task_slot(membership.session).ok_or(ENOTTY)?;
                let attached = self.terminal_sessions[slot]
                    .filter(|entry| entry.session == membership.session)
                    .filter(|entry| entry.terminal == terminal || (terminal == 0 && operation == GET))
                    .ok_or(ENOTTY)?;
                if operation == GET {
                    return Ok([attached.terminal, self.visible_job_id(caller, attached.session), self.visible_job_id(caller, attached.foreground), 0]);
                }
                if group == 0 || group > i32::MAX as u32 {
                    return Err(EINVAL);
                }
                let group = self.resolve_group(caller, group).ok_or(EPERM)?;
                if !self.group_members(group).any(|task| {
                    task.alive() && task.membership.session == attached.session
                }) {
                    return Err(EPERM);
                }
                if membership.group != attached.foreground {
                    self.background_terminal_access(caller, SIGTTOU)?;
                }
                self.terminal_sessions[slot] = Some(TerminalSession { foreground: group, ..attached });
                Ok([0; 4])
            })(),
            _ => Err(EINVAL),
        };
        match result {
            Ok(words) => self.tasks[SERVER].frame.complete(0, 0, words),
            Err(error) => self.tasks[SERVER].error(error),
        }
    }

    fn attach_terminal(&mut self, caller: usize, terminal: u32) -> Result<(), u32> {
        if terminal == 0 {
            return Err(EINVAL);
        }
        let task = &self.tasks[caller];
        let session = task.membership.session;
        if session != task.process_id || (session == CONSOLE_SESSION && self.tasks[0].alive()) {
            return Err(EPERM);
        }
        let slot = task_slot(session).ok_or(EPERM)?;
        if self.terminal_sessions[slot].is_some()
            || self.terminal_sessions.iter().flatten().any(|entry| entry.terminal == terminal)
        {
            return Err(EPERM);
        }
        self.terminal_sessions[slot] = Some(TerminalSession {
            terminal, session, foreground: task.membership.group,
        });
        Ok(())
    }

    fn terminal_io_access(&mut self, terminal: u32, kind: u32, deferred: u32) {
        use dcpu32_os_abi::terminal::{CHANGE, CONSOLE, READ, WRITE};
        use super::EAGAIN;

        if !matches!(kind, READ | WRITE | CHANGE) || deferred > 1 {
            return self.tasks[SERVER].error(EINVAL);
        }
        let caller = if deferred == 0 {
            let Some(slot) = self.transaction_owner() else { return; };
            slot
        } else {
            let pid = self.tasks[SERVER].frame.regs[super::A];
            let Some(slot) = task_slot(pid).filter(|&slot| {
                let task = &self.tasks[slot];
                task.pid == pid && matches!(task.state, State::DeferredReply { .. })
                    && !task.stopped && self.deferred_interrupts & (1 << slot) == 0
            }) else {
                return self.tasks[SERVER].error(EAGAIN);
            };
            slot
        };
        let member = self.tasks[caller].membership;
        let background = if terminal == CONSOLE {
            self.in_console_background(member)
        } else {
            task_slot(member.session).and_then(|slot| self.terminal_sessions[slot])
                .is_some_and(|entry| entry.session == member.session && entry.terminal == terminal
                    && entry.foreground != member.group)
        };
        let result = if !background {
            Ok(0)
        } else if kind == WRITE {
            Ok(1)
        } else {
            let signal = if kind == READ { SIGTTIN } else { SIGTTOU };
            self.background_terminal_access(caller, signal).map(|()| 0)
        };
        match result {
            Ok(value) => self.tasks[SERVER].frame.complete(0, 0, [value, 0, 0, 0]),
            Err(RESTART_DEFERRED) if deferred != 0 => self.tasks[SERVER].error(EAGAIN),
            Err(error) => self.tasks[SERVER].error(error),
        }
    }

    pub(super) fn end_terminal_session(&mut self, slot: usize, resume_foreground: bool) {
        if let Some(attached) = self.terminal_sessions[slot].take() {
            let foreground = Membership { session: attached.session, group: attached.foreground };
            self.signal_group(foreground, SIGHUP);
            if resume_foreground {
                self.signal_group(foreground, SIGCONT);
            }
        }
    }

    pub(super) fn orphaned_group(&self, membership: Membership) -> bool {
        !self.group_members(membership.group).any(|task| {
            // PID 1 may also be a shell. Its real children still link jobs;
            // system adoption only changes the parent used for getppid/wait.
            task.alive() && !task.adopted && self.process_slot(task.parent).is_some_and(|parent| {
                let parent = &self.tasks[parent];
                parent.alive()
                    && parent.membership.same_session(membership)
                    && parent.membership.group != membership.group
            })
        })
    }

    pub(super) fn linked_stopped_groups(&self) -> [Option<Membership>; MAX_TASKS] {
        core::array::from_fn(|slot| {
            let task = &self.tasks[slot];
            (task.alive() && task.stopped && !self.orphaned_group(task.membership))
                .then_some(task.membership)
        })
    }

    pub(super) fn notify_orphaned_groups(&mut self, linked: [Option<Membership>; MAX_TASKS]) {
        for membership in linked.into_iter().flatten() {
            // A group may have more than one stopped member in the snapshot.
            // Once notified, its members have continued, so it cannot match again.
            if self.group_members(membership.group).any(|task| task.alive() && task.stopped)
                && self.orphaned_group(membership)
            {
                self.signal_group(membership, SIGHUP);
                self.signal_group(membership, SIGCONT);
            }
        }
    }

    fn in_console_background(&self, membership: Membership) -> bool {
        self.tasks[0].alive() && membership.session == CONSOLE_SESSION
            && membership.group != self.foreground_group
    }

    fn signal_group(&mut self, membership: Membership, signal: i32) {
        for slot in 0..self.tasks.len() {
            let task = &self.tasks[slot];
            if !self.is_service(slot) && listed(task) && task.alive()
                && task.membership.same_session(membership) && task.membership.group == membership.group
            {
                self.queue_signal(slot, signal).expect("valid console signal");
            }
        }
    }

    fn check_terminal_access(&mut self, slot: usize, signal: i32) -> Result<(), u32> {
        let task = &self.tasks[slot];
        if signal == SIGTTIN && task.stopped {
            return Err(RESTART_DEFERRED);
        }
        if !self.in_console_background(task.membership) {
            return Ok(());
        }
        self.background_terminal_access(slot, signal)
    }

    fn background_terminal_access(&mut self, slot: usize, signal: i32) -> Result<(), u32> {
        let task = &self.tasks[slot];
        if task.signals.blocks_or_ignores(signal) {
            return if signal == SIGTTIN { Err(EIO) } else { Ok(()) };
        }
        if self.orphaned_group(task.membership) {
            return Err(EIO);
        }
        self.signal_group(task.membership, signal);
        Err(RESTART_DEFERRED)
    }

    pub(super) fn terminal_access(&mut self, signal: i32) {
        let Some(slot) = self.transaction_owner() else { return; };
        let result = match signal {
            SIGTTIN | SIGTTOU => self.check_terminal_access(slot, signal),
            _ => Err(EINVAL),
        };
        match result {
            Ok(()) => self.tasks[SERVER].frame.complete(0, 0, [0; 4]),
            Err(errno) => self.tasks[SERVER].error(errno),
        }
    }

    pub(super) fn terminal_readers(&mut self, bank: u32, waiters: u32) {
        let width = u32::BITS as usize;
        if bank as usize >= self.tasks.len().div_ceil(width) {
            return self.tasks[SERVER].error(EINVAL);
        }
        let first = bank as usize * width;
        let (mut ready, mut denied) = (0, 0);
        for slot in first..(first + width).min(self.tasks.len()) {
            let task = &self.tasks[slot];
            let bit = 1 << (slot - first);
            let pending = matches!(task.state, State::DeferredReply { .. })
                || self.calls.owner(SERVER) == Some(slot) && task.state == State::AwaitingReply;
            if !pending || task.stopped || self.deferred_interrupts & (1 << slot) != 0 {
                continue;
            }
            if !self.in_console_background(task.membership) {
                ready |= bit;
            } else if waiters & bit != 0 && self.check_terminal_access(slot, SIGTTIN) == Err(EIO)
            {
                denied |= bit;
            }
        }
        self.tasks[SERVER].frame.complete(0, 0, [ready, denied, 0, 0]);
    }

    pub(super) fn terminal_interrupt(&mut self, signal: u32) {
        let signal = match signal as i32 {
            0 | SIGINT => SIGINT,
            signal @ (SIGQUIT | SIGTSTP | SIGWINCH) => signal,
            _ => {
                self.tasks[self.current].error(EINVAL);
                return;
            }
        };
        if self.tasks[0].alive() {
            self.signal_group(Membership { session: CONSOLE_SESSION, group: self.foreground_group }, signal);
        }
        self.tasks[self.current].frame.complete(0, 0, [0; 4]);
    }

    pub(super) fn set_stopped(&mut self, slot: usize, signal: Option<i32>) {
        let process = self.tasks[slot].process_id;
        let Some(slot) = self.process_slot(process) else { return; };
        let stopped = signal.is_some();
        if self.tasks[slot].stopped == stopped { return; }
        if stopped && self.tasks[..self.slot_end].iter().any(|task|
            task.process_id == process && task.alive() && task.signals.kill_pending()
        ) { return; }
        let mut recheck = false;
        for task in &mut self.tasks[..self.slot_end] {
            if task.process_id == process && task.alive() {
                task.stopped = stopped;
                recheck |= !stopped && matches!(task.state, State::DeferredReply { .. });
            }
        }
        let change = signal.map_or(ChildStatus::Continued, ChildStatus::Stopped);
        self.tasks[slot].job_change = Some(change);
        if recheck {
            self.recheck_terminal();
        }
        let Some(parent) = self.process_slot(self.tasks[slot].parent)
            .filter(|&parent| self.tasks[parent].alive())
        else {
            return;
        };
        self.notify_child_waiters(parent, slot, change);
    }

    pub(super) fn record_child_exit(&mut self, child: usize, status: ChildStatus) {
        let parent_pid = self.tasks[child].parent;
        let Some(parent) = self.process_slot(parent_pid).filter(|&parent| self.tasks[parent].alive())
        else {
            self.tasks[child].release();
            return;
        };
        if self.tasks[parent].signals.discards_child_exit() {
            self.tasks[child].release();
            self.check_waiting_parent(parent_pid);
            return;
        }
        self.tasks[child].state = State::Zombie(status);
        self.tasks[child].job_change = None;
        self.notify_child_waiters(parent, child, status);
    }

    fn notify_child_waiters(&mut self, parent: usize, child: usize, status: ChildStatus) {
        let pid = self.tasks[parent].process_id;
        let recipient = self.live_recipient(parent);
        let mut origin = status.origin(&self.tasks[child]);
        origin.pid = self.visible_process_id(parent, self.tasks[child].pid);
        let job_change = !matches!(self.tasks[child].state, State::Zombie(_));
        self.tasks[recipient].signals.child_notification(job_change, origin);
        // Observers using WNOWAIT can all inspect an event before one waiter consumes it.
        for observe in [true, false] {
            for waiter in 0..self.slot_end {
                let task = &self.tasks[waiter];
                let State::WaitingChild(want, options) = task.state else { continue; };
                if task.process_id == pid && (options & WNOWAIT != 0) == observe
                    && status.matches(options) && want.matches(&self.tasks[child]) {
                    self.report_wait(waiter, child, status, options);
                    if !observe { break; }
                }
            }
        }
        self.interrupt_for_signal(recipient);
    }

    fn finish_wait(&mut self, parent: usize, payload: [u32; 4]) {
        let parent_pid = self.tasks[parent].process_id;
        if self.tasks[parent].signals.blocked_child_signal()
            && !self.tasks.iter().any(|child| {
                child.parent == parent_pid
                    && (matches!(child.state, State::Zombie(_)) || child.job_change.is_some())
            })
        {
            self.tasks[parent].signals.clear_child_signal();
        }
        self.tasks[parent].frame.complete(0, 0, payload);
        self.tasks[parent].state = State::Ready;
    }

    fn report_wait(&mut self, parent: usize, child: usize, status: ChildStatus, options: u32) {
        let pid = self.visible_process_id(parent, self.tasks[child].pid);
        let payload = if options & WAIT_INFO == 0 {
            [pid, status.encoded(), 0, 0]
        } else {
            let (code, value) = status.info();
            [pid, code, value as u32, self.tasks[child].user_ids.real]
        };
        if options & WNOWAIT == 0 {
            if matches!(self.tasks[child].state, State::Zombie(_)) {
                self.account_reap(parent, child);
                self.tasks[child].release();
            } else {
                self.tasks[child].job_change = None;
            }
        }
        self.finish_wait(parent, payload);
        if options & WNOWAIT == 0 { self.check_waiting_parent(self.tasks[parent].process_id); }
    }

    pub(super) fn waitpid(&mut self, pid: i32, options: u32) {
        let parent = self.current;
        if self.cancel_wait_if_requested() {
            return;
        }
        if options & !(WNOHANG | WUNTRACED | WCONTINUED) != 0 {
            self.tasks[parent].error(EINVAL);
            return;
        }
        let target = if pid < -1 {
            let Some(group) = self.resolve_group(parent, pid.unsigned_abs()) else { return self.tasks[parent].error(ECHILD) };
            WaitTarget::Group(group)
        } else { WaitTarget::new(pid, &self.tasks[parent]) };
        self.wait_for(target, options | WEXITED);
    }

    pub(super) fn waitid(&mut self, kind: u32, id: u32, options: u32) {
        if self.cancel_wait_if_requested() {
            return;
        }
        const EVENTS: u32 = WEXITED | WUNTRACED | WCONTINUED;
        if options & EVENTS == 0 || options & !(EVENTS | WNOHANG | WNOWAIT) != 0 {
            return self.tasks[self.current].error(EINVAL);
        }
        let want = match kind {
            P_ALL => WaitTarget::All,
            P_PID if id != 0 && id <= i32::MAX as u32 => WaitTarget::Process(id),
            P_PGID if id != 0 && id <= i32::MAX as u32 => match self.resolve_group(self.current, id) {
                Some(group) => WaitTarget::Group(group),
                None => return self.tasks[self.current].error(ECHILD),
            },
            _ => return self.tasks[self.current].error(EINVAL),
        };
        self.wait_for(want, options | WAIT_INFO);
    }

    fn cancel_wait_if_requested(&mut self) -> bool {
        let parent = self.current;
        if !self.take_cancellation(parent) {
            return false;
        }
        self.tasks[parent].error(dcpu32_os_abi::process::CANCEL_PENDING);
        true
    }

    fn wait_for(&mut self, want: WaitTarget, options: u32) {
        let parent = self.current;
        let want = if let WaitTarget::Process(id) = want {
            match self.resolve_process_id(parent, id) {
                Some(endpoint) => WaitTarget::Process(endpoint),
                None => return self.tasks[parent].error(ECHILD),
            }
        } else { want };
        let task = &self.tasks[parent];
        let mut children = false;
        for (slot, child) in self.tasks.iter().enumerate() {
            if child.parent != task.process_id || !listed(child) || !want.matches(child) {
                continue;
            }
            let status = if let State::Zombie(status) = child.state { Some(status) } else { child.job_change };
            if let Some(status) = status.filter(|status| status.matches(options)) {
                self.report_wait(parent, slot, status, options);
                return;
            }
            children = true;
        }
        if !children {
            self.tasks[parent].error(ECHILD);
        } else if options & WNOHANG != 0 {
            self.tasks[parent].frame.complete(0, 0, [0; 4]);
        } else {
            self.tasks[parent].state = State::WaitingChild(want, options);
        }
    }

    fn check_waiting_parent(&mut self, pid: u32) {
        for slot in 0..self.slot_end {
            let task = &self.tasks[slot];
            let State::WaitingChild(want, _) = task.state else { continue; };
            if task.process_id == pid && !self.tasks.iter().any(|child|
                child.parent == pid && listed(child) && want.matches(child)
            ) {
                self.tasks[slot].error(ECHILD);
            }
        }
    }
}
