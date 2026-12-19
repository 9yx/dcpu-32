//! Round-robin dispatch and synchronous IPC for boot clients and the POSIX server.
//! A pending call occupies its caller's saved registers until the receiver
//! consumes it; a delivered call blocks the caller until reply or peer death.
use core::ptr;
use dcpu32_os_abi::process::{self as process_abi, CommandName, NAME_BYTES};
use dcpu32_os_abi::utsname::{Utsname, SYSTEM_IDENTITY};
use dcpu32_os_abi::vm;
use dcpu32_os_abi::signal::{
    CANCEL_DEFERRED, EVENT_INTERRUPT, KILL, RESTART_DEFERRED, REPLY_SIGNAL, REPLY_UIDS, SIGACTION, SIGMASK,
    AIO_SIGNAL, SIGALTSTACK, SIGPENDING, SIGQUEUE, THREAD_KILL, SIGRAISE, SIGRETURN, SIGSUSPEND, SIGWAIT, SIGWAIT_INFO,
};
use dcpu32_os_abi::{
    network_slot, task_slot, BootTask, NETWORK_ENDPOINT, ALARM, ARCHIVE_PID, ARCHIVE_SLOT, BOOT_ARCHIVE, BOOT_GRAPHICS,
    SPLIT_EXCHANGE, CALL_EXCHANGE_BUFFER, CALL_READ_BUFFER, CALL_READ_VECTOR, CALL_WRITE_VECTOR,
    CALL_WRITE_BUFFER, COPY_FROM_CALLER, COPY_TO_CALLER, DEFER_CANCELLABLE, DEFER_CANCEL_RETURN, DEFER_INTERRUPTIBLE, DEFER_REPLY, EXEC_CALLER, FORK_CALLER,
    EVENT_DEADLINE, EVENT_FILE_MAPPING_RELEASE, EVENT_FILE_MAPPING_WRITE, EVENT_KEYBOARD, EVENT_TTY_RECHECK, EVENT_UART,
    GETPGID, GETPPID, GETSID, GRAPHICS_PID, GRAPHICS_SLOT, IO_BUFFER_MAX, MASKED_EXCHANGE_BUFFER, MASKED_POSIX_CALL,
    MAX_TASKS, RECEIVE_DEADLINE, RECEIVE_DEADLINE_FIRST, RECEIVE_EVENT, RECEIVE_KEYBOARD, RECEIVE_UART, SERVER_PID,
    SERVER_SLOT as SERVER, SETPGID, SETSID, TTY_ACCESS, TTY_FOREGROUND, TTY_INTERRUPT, TTY_READERS, WAITPID,
};

mod accounting;
mod round;
pub use round::WorkerRun;
pub use crate::smp::CpuAffinity;
mod timing;
mod profile;
mod cgroup;
mod cancellation;
mod capability;
mod seccomp;
mod seccomp_filter;
mod seccomp_notify;
mod clock;
pub use crate::time::DispatchTimer;
mod process;
mod pid_namespace;
mod user_namespace;
mod priority_ceiling;
mod realtime;
mod sporadic;
use realtime::{RealtimeQueue, Scheduling};
mod signal;
mod timers;
mod vectors;
mod word_wait;
mod request_slice;
pub use vectors::{BufferOperation, VectorCopy};
pub use vectors::VectorSpan;
pub use signal::{FaultKind, UserFault};
use accounting::{CpuTimes, SystemCharge};
use vectors::VectorGrant;
use process::{ChildStatus, Membership, ProcessArguments, WaitTarget};
pub use process::LaunchArguments;
use signal::{InterruptedCall, SignalWait, Signals, UserIds};
use dcpu32_os_abi::signal::{JUMP_RESTORE, JUMP_STATE, JUMP_WORDS};
use timers::Timers;

// A prebuilt application reports the release of the kernel it boots with.
const IDENTITY: Utsname = Utsname::new([
    b"DCPU-32",
    dcpu32_os_abi::utsname::DEFAULT_HOSTNAME,
    concat!(env!("CARGO_PKG_VERSION_MAJOR"), ".", env!("CARGO_PKG_VERSION_MINOR")).as_bytes(),
    env!("CARGO_PKG_VERSION").as_bytes(),
    b"dcpu32",
]);

const CLIENT: usize = 0;
const A: usize = 0;
const B: usize = 1;
const C: usize = 2;
const Y: usize = 4;
const EX: usize = 11;
const TP: usize = 13;
const SP: usize = 15;
#[cfg(test)]
const ANY_CHILD: u32 = u32::MAX;
#[cfg(test)]
use dcpu32_os_abi::WNOHANG;
const EPERM: u32 = 1;
const ESRCH: u32 = 3;
const ENODEV: u32 = 19;
const ECHILD: u32 = 10;
const EDEADLK: u32 = 35;
const EAGAIN: u32 = 11;
const EFAULT: u32 = 14;
const EINVAL: u32 = 22;

#[cfg(test)]
fn no_user_write(_: u32, _: u32, _: &[u8]) -> Result<(), u32> {
    unreachable!("test has no extended signal frame");
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Context {
    pub regs: [u32; 16],
    pub pc: u32,
    pub root: u32,
}

// Offsets used by the trap entry and return assembly.
const _: () = assert!(core::mem::offset_of!(Context, pc) == 64);
const _: () = assert!(core::mem::offset_of!(Context, root) == 68);
const _: () = assert!(core::mem::size_of::<Context>() == 72);

impl Context {
    const EMPTY: Self = Self {
        regs: [0; 16],
        pc: 0,
        root: 0,
    };

    fn launch(root: u32, pc: u32, stack_top: u32, start_block: u32) -> Self {
        use dcpu32_os_abi::{ENTRY_ARGUMENT_HOME_BYTES, THREAD_CONTROL_BYTES};

        let mut frame = Self { pc, root, ..Self::EMPTY };
        frame.regs[A] = start_block;
        if let Some(sp) = stack_top.checked_sub(THREAD_CONTROL_BYTES + ENTRY_ARGUMENT_HOME_BYTES) {
            frame.regs[TP] = sp + ENTRY_ARGUMENT_HOME_BYTES;
            frame.regs[SP] = sp;
        }
        frame
    }

    fn complete(&mut self, status: u32, sender: u32, payload: [u32; 4]) {
        self.regs[EX] = status;
        self.regs[A] = sender;
        self.regs[B..B + 4].copy_from_slice(&payload);
    }

    fn payload(&self) -> [u32; 4] {
        [
            self.regs[B],
            self.regs[B + 1],
            self.regs[B + 2],
            self.regs[B + 3],
        ]
    }

    fn call_target(&self) -> u32 {
        if self.regs[EX] == MASKED_POSIX_CALL { SERVER_PID } else { self.regs[A] }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Ready,
    Sending,
    Receiving(Receive),
    AwaitingReply,
    DeferredReply { restart: bool },
    WaitingForUart,
    WaitingChild(WaitTarget, u32),
    Sleeping,
    WaitingWord(u64),
    WaitingTimer(u32),
    WaitingJoin(u32),
    ThreadExited(u32),
    SeccompWait { listener: u32, id: u64, received: bool },
    ForkPending,
    Zombie(ChildStatus),
    Dead,
    WaitingSignal(SignalWait),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Receive {
    Plain,
    Until(u64),
    Events { devices: u32 },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum JoinStatus {
    Joinable,
    Claimed(u32),
    Detached,
}

#[derive(Clone, Copy)]
struct Task {
    last_worker: Option<u8>,
    worker_epoch: u64,
    yielded_locally: bool,
    demand: crate::smp::Demand,
    cgroup: u8,
    join: JoinStatus,
    stack_mapping: Option<(u32, u32)>,
    frame: Context,
    state: State,
    cancellation: cancellation::Cancellation,
    user_namespace: u8,
    pid_path: pid_namespace::PidPath,
    next_namespace_pid: u32,
    pid_namespace_owner: u8, // User namespace owning the PID namespace created for this init.
    children_pid_namespace: pid_namespace::Children,
    pid: u32, // Generation-tagged task ID used for IPC and synchronization.
    process_id: u32,
    sighand_group: u8, // Owned by the process leader.
    parent: u32,
    membership: Membership,
    adopted: bool,
    executed: bool,
    // IPC and child waits continue to own their state during a job stop.
    stopped: bool,
    job_change: Option<ChildStatus>,
    signals: Signals,
    user_ids: UserIds,
    filter: Option<u8>,
    no_new_privs: bool,
    capabilities: Option<capability::Sets>,
    group_ids: [u32; 3],
    cpu_times: CpuTimes,
    thread_cpu_us: u64,
    address_limit: [u32; 2],
    nice: i8,
    scheduling: Scheduling,
    command: CommandName,
    started_us: u64,
    started_realtime_us: u64,
    interrupted: InterruptedCall,
    vector: VectorGrant,
}

impl Task {
    const EMPTY: Self = Self {
        last_worker: None,
        worker_epoch: 0,
        yielded_locally: false,
        demand: crate::smp::Demand::EMPTY,
        cgroup: 0,
        join: JoinStatus::Joinable,
        stack_mapping: None,
        frame: Context::EMPTY,
        state: State::Dead,
        cancellation: cancellation::Cancellation::DEFAULT,
        user_namespace: 0,
        pid_path: pid_namespace::PidPath::ROOT,
        next_namespace_pid: 2,
        pid_namespace_owner: 0,
        children_pid_namespace: pid_namespace::Children::Current,
        pid: 0,
        process_id: 0,
        sighand_group: 0,
        parent: 0,
        membership: Membership::new(0),
        adopted: false,
        executed: false,
        stopped: false,
        job_change: None,
        signals: Signals::EMPTY,
        user_ids: UserIds::ROOT,
        filter: None,
        no_new_privs: false,
        capabilities: None,
        group_ids: [0; 3],
        cpu_times: CpuTimes::ZERO,
        thread_cpu_us: 0,
        address_limit: [dcpu32_os_abi::RLIM_INFINITY; 2],
        nice: 0,
        scheduling: Scheduling::NORMAL,
        command: [0; NAME_BYTES],
        started_us: 0,
        started_realtime_us: 0,
        interrupted: InterruptedCall::None,
        vector: VectorGrant::EMPTY,
    };

    fn fail(&mut self) {
        self.error(0);
    }

    fn error(&mut self, errno: u32) {
        self.frame.complete(u32::MAX, 0, [errno, 0, 0, 0]);
        self.state = State::Ready;
    }

    fn release(&mut self) {
        // Retain the last PID so no later occupant acquires a stale identity.
        *self = Self {
            pid: self.pid,
            ..Self::EMPTY
        };
    }

    fn leader_slot(&self) -> usize {
        task_slot(self.process_id).expect("live task has a process slot")
    }

    fn runnable(&self) -> bool {
        !self.stopped && (self.state == State::Ready
            || matches!(self.state, State::WaitingSignal(wait) if wait.ready(&self.signals)))
    }

    fn alive(&self) -> bool {
        self.thread_alive() || (self.pid == self.process_id && matches!(self.state, State::ThreadExited(_)))
    }

    fn thread_alive(&self) -> bool {
        !matches!(
            self.state,
            State::Dead | State::Zombie(_) | State::ThreadExited(_) | State::ForkPending
        )
    }
}

/// Image bytes and argument vectors are located in the server's address space.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExecRequest {
    pub server_root: u32,
    pub image: u32,
    pub image_len: u32,
    pub args: u32,
    pub args_len: u32,
    pub address_limit: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExecImage {
    pub root: u32,
    pub pc: u32,
    pub sp: u32,
    pub start_block: u32,
    pub command: CommandName,
    pub arguments: LaunchArguments,
}

pub use crate::memory::{BufferCopy, MappingBacking, VmRequest};

enum Prepared {
    Fork(usize),
    Exec(ExecImage),
}

pub struct Kernel {
    profile: profile::Profiles,
    timings: timing::Intervals,
    groups: cgroup::Groups,
    filters: seccomp::Programs,
    notif_sequence: u64,
    notif_wakeup: bool,
    continue_trap: Option<usize>,
    seccomp_audit: seccomp::AuditQueue,
    tasks: [Task; MAX_TASKS],
    user_namespaces: [user_namespace::UserNamespace; MAX_TASKS],
    map_files: [user_namespace::MapFile; MAX_TASKS],
    pid_namespace_files: [pid_namespace::NamespaceFile; MAX_TASKS],
    retired_jobs: [(u32, pid_namespace::PidPath); 2 * MAX_TASKS],
    arguments: [ProcessArguments; MAX_TASKS],
    slot_end: usize,
    current: usize,
    reserved: process_abi::TaskMask,
    calls: crate::ipc::Calls<MAX_TASKS>,
    exited: [u32; MAX_TASKS],
    thread_exit_process: [u32; MAX_TASKS],
    mappings: crate::memory::MappingEvents,
    deferred_interrupts: process_abi::TaskMask,
    foreground_group: u32,
    terminal_sessions: [Option<process::TerminalSession>; MAX_TASKS],
    sleeping: process_abi::TaskMask,
    // Elapsed-time countdowns, or Unix deadlines for slots in realtime_sleeping.
    sleep_time: [u64; MAX_TASKS],
    realtime_sleeping: process_abi::TaskMask,
    alarming: process_abi::TaskMask,
    alarm_time: [u64; MAX_TASKS],
    timers: Timers,
    realtime_queue: RealtimeQueue,
    priority_ceiling: priority_ceiling::PriorityCeilings,
    word_wait_order: word_wait::WaitOrder,
    // Zero is an untimed receive. Only active while the POSIX service waits for events.
    event_deadline: Option<u64>,
    event_realtime_deadline: Option<u64>,
    event_deadline_first: bool,
    realtime: u64,
    realtime_generation: u64,
    realtime_step_pending: bool,
    last_realtime_change: Option<(u64, u64)>,
    clock_raw: u64,
    clock_elapsed: u64,
    dispatched_at: u32,
    system_charge: Option<SystemCharge>,
    tty_recheck: bool,
    services: u32,
    request_slice: Option<request_slice::Slice>,
    prepared: Option<Prepared>,
    retired: [u32; MAX_TASKS + 1],
    retired_count: usize,
}

impl Kernel {
    pub const fn new() -> Self {
        Self {
            profile: profile::Profiles::EMPTY,
            timings: timing::Intervals::EMPTY,
            groups:cgroup::Groups::new(),
            filters: seccomp::Programs::EMPTY,
            notif_sequence: 0,
            notif_wakeup: false,
            continue_trap: None,
            seccomp_audit: seccomp::AuditQueue::EMPTY,
            tasks: [Task::EMPTY; MAX_TASKS],
            user_namespaces: [user_namespace::UserNamespace::ROOT; MAX_TASKS],
            map_files: [user_namespace::MapFile::EMPTY; MAX_TASKS],
            pid_namespace_files: [pid_namespace::NamespaceFile::EMPTY; MAX_TASKS],
            retired_jobs: [(0, pid_namespace::PidPath::ROOT); 2 * MAX_TASKS],
            arguments: [ProcessArguments::EMPTY; MAX_TASKS],
            slot_end: 0,
            current: 0,
            reserved: 0,
            calls: crate::ipc::Calls::EMPTY,
            exited: [0; MAX_TASKS],
            thread_exit_process: [0; MAX_TASKS],
            mappings: crate::memory::MappingEvents::EMPTY,
            deferred_interrupts: 0,
            foreground_group: 1,
            terminal_sessions: [None; MAX_TASKS],
            sleeping: 0,
            sleep_time: [0; MAX_TASKS],
            realtime_sleeping: 0,
            alarming: 0,
            alarm_time: [0; MAX_TASKS],
            timers: Timers::EMPTY,
            realtime_queue: RealtimeQueue::EMPTY,
            priority_ceiling: priority_ceiling::PriorityCeilings::EMPTY,
            word_wait_order: word_wait::WaitOrder::EMPTY,
            event_deadline: None,
            event_realtime_deadline: None,
            event_deadline_first: false,
            realtime: 0,
            realtime_generation: 0,
            realtime_step_pending: false,
            last_realtime_change: None,
            clock_raw: 0,
            clock_elapsed: 0,
            dispatched_at: 0,
            system_charge: None,
            tty_recheck: false,
            services: 0,
            request_slice: None,
            prepared: None,
            retired: [0; MAX_TASKS + 1],
            retired_count: 0,
        }
    }

    pub fn start(&mut self, entries: &[BootTask], services: u32) {
        // Cold boot already has the initial state in the kernel image.
        if self.slot_end != 0 {
            *self = Self::new();
        }
        self.services = services;
        self.slot_end = entries.len();
        for (slot, (task, &[root, pc, stack_top])) in self.tasks.iter_mut().zip(entries).enumerate() {
            task.frame = Context::launch(root, pc, stack_top, 0);
            self.arguments[slot].launch.stack_start = stack_top;
            task.state = State::Ready;
            task.pid = slot as u32 + 1;
            task.process_id = task.pid;
            task.sighand_group = slot as u8;
            task.membership = Membership::new(if slot == SERVER || backend_enabled(services, slot) {
                slot as u32 + 1
            } else {
                1
            });
        }
    }

    pub fn set_boot_client_start(&mut self, start: u32, argv: [u32; 2], env_bytes: u32) {
        self.arguments[CLIENT].launch.env_bytes = env_bytes;
        self.arguments[CLIENT].launch.range = argv;
        self.arguments[CLIENT].owner = process::argument_owner(&self.tasks[CLIENT]);
        self.tasks[CLIENT].frame.regs[A] = start;
    }

    pub fn in_application_group(&self) -> bool {
        let group = self.tasks[self.current].membership.group;
        group != self.tasks[CLIENT].membership.group && group != self.tasks[SERVER].membership.group
    }

    pub fn selected(&mut self, write: impl FnMut(u32, u32, &[u8]) -> Result<(), u32>) -> *mut Context {
        self.select_for_dispatch(false, &[], write)
    }

    /// A returned peer has already left userspace. Its adapter must consume
    /// that trap before the next user entry can deliver signals or cancellation.
    /// Match both PID generation and root, even after a queue rotation.
    pub fn select_for_dispatch(&mut self, after_idle: bool, returned: &[(u32, u32)],
        mut write: impl FnMut(u32, u32, &[u8]) -> Result<(), u32>,
    ) -> *mut Context {
        if after_idle { self.rotate(); }
        if self.tasks[self.current].runnable() && !self.eligible(self.current) {self.rotate();}
        while self.eligible(self.current) {
            if returned.contains(&(self.selected_pid(), self.tasks[self.current].frame.root))
                || (self.deliver_user_signal(&mut write) && self.prepare_async_cancellation()) {
                return &mut self.tasks[self.current].frame;
            }
            self.rotate();
        }
        ptr::null_mut()
    }

    pub fn set_boot_images(&mut self, images: &[dcpu32_os_abi::process::ImageBounds], hashes: &[[u32; 2]]) {
        for ((args, image), hash) in self.arguments.iter_mut().zip(images).zip(hashes) {
            args.launch.image = *image;
            args.launch.image_hash = *hash;
        }
    }

    /// Record a trusted loader's initial launch before the first exec.
    pub fn record_launch(&mut self, argv: &[u8]) {
        let task = &mut self.tasks[self.current];
        let name = argv.split(|&b| b == 0).next().unwrap_or_default();
        let n = name.len().min(NAME_BYTES - 1);
        task.command.fill(0);
        task.command[..n].copy_from_slice(&name[..n]);
        self.arguments[self.current] = ProcessArguments {
            launch: LaunchArguments::capture(argv),
            owner: process::argument_owner(task),
        };
    }

    pub fn set_boot_names(&mut self, names: &[CommandName]) {
        for (task, name) in self.tasks[..self.slot_end].iter_mut().zip(names) {
            task.command = *name;
        }
    }

    pub fn syscall_trap(
        &mut self,
        frame: Context,
        copy: impl FnMut(u32, usize) -> Result<u32, u32>,
        exec: impl FnMut(ExecRequest) -> Result<ExecImage, u32>,
        transfer: impl FnMut(BufferOperation<'_>) -> Result<(), u32>,
        virtual_memory: impl FnMut(VmRequest) -> Result<u32, u32>,
    ) {
        let slot = self.current;
        if frame.regs[EX] != process_abi::SCHED_YIELD { self.tasks[slot].yielded_locally = false; }
        self.tasks[slot].frame = frame;
        self.syscall(copy, exec, transfer, virtual_memory);
        // A signal can arrive while a completed peer trap is queued. It
        // saw a runnable task then, but this syscall may have just blocked.
        let caller = &self.tasks[slot];
        if caller.thread_alive() && !caller.runnable() && caller.signals.deliverable() != 0 {
            self.interrupt_for_signal(slot);
        }
        self.check_profile_credentials();
        if !self.has_sporadic_syscall_charge() {
            self.rotate();
        }
    }

    pub fn interrupt_trap(&mut self, frame: Context) {
        self.tasks[self.current].yielded_locally = false;
        self.tasks[self.current].frame = frame;
        self.rotate();
    }

    #[cfg(test)]
    fn trap(
        &mut self, frame: Context,
        copy: impl FnMut(u32, usize) -> Result<u32, u32>,
        exec: impl FnMut(ExecRequest) -> Result<ExecImage, u32>,
        transfer: impl FnMut(BufferOperation<'_>) -> Result<(), u32>,
    ) {
        self.syscall_trap(frame, copy, exec, transfer, |_| unreachable!("VM port not exercised"));
    }

    fn rotate(&mut self) {
        if let Some(slot) = self.realtime_next().or_else(|| self.next_ordinary()) {
            self.current = slot;
        }
    }

    fn next_ordinary(&self) -> Option<usize> {
        (self.current + 1..self.slot_end).chain(0..=self.current).find(|&slot| self.eligible(slot))
    }

    pub fn can_wait(&self) -> bool {
        self.has_deadlines() || self.waiting_for_uart() || self.waiting_for_keyboard()
            || self.tasks.iter().any(|task| matches!(task.state, State::WaitingSignal(_) | State::WaitingWord(_)))
    }

    pub fn waiting_for_uart(&self) -> bool {
        self.tasks[SERVER].state == State::WaitingForUart
            || self.waiting_for_device(RECEIVE_UART)
    }

    pub fn uart_ready(&mut self) {
        let event = match self.tasks[SERVER].state {
            State::WaitingForUart => [0; 4],
            State::Receiving(Receive::Events { devices }) if devices & RECEIVE_UART != 0 => [0, EVENT_UART, 0, 0],
            _ => return,
        };
        self.wake_device_receiver(event);
    }

    pub fn waiting_for_keyboard(&self) -> bool {
        self.waiting_for_device(RECEIVE_KEYBOARD)
    }

    fn waiting_for_device(&self, device: u32) -> bool {
        matches!(self.tasks[SERVER].state, State::Receiving(Receive::Events { devices }) if devices & device != 0)
    }

    pub fn keyboard_ready(&mut self) {
        if self.waiting_for_keyboard() {
            self.wake_device_receiver([0, EVENT_KEYBOARD, 0, 0]);
        }
    }

    fn wake_device_receiver(&mut self, event: [u32; 4]) {
        self.tasks[SERVER].frame.complete(0, 0, event);
        self.tasks[SERVER].state = State::Ready;
        if !self.tasks[self.current].runnable() {
            self.rotate();
        }
    }

    fn is_service(&self, slot: usize) -> bool {
        slot == SERVER || backend_enabled(self.services, slot)
    }

    fn clients_alive(&self, endpoint: usize) -> bool {
        if endpoint == SERVER {
            self.tasks.iter().enumerate()
                .any(|(slot, task)| !self.is_service(slot) && task.alive())
        } else {
            self.tasks[SERVER].alive()
        }
    }

    fn retire_address_space(&mut self, root: u32) {
        // A nonzero root remains owned even by a stopped or unpublished task.
        // Check the contexts only on retirement, never on a context switch.
        if root != 0 && !self.tasks[..self.slot_end].iter().any(|task| task.frame.root == root) {
            self.retired[self.retired_count] = root;
            self.retired_count += 1;
        }
    }

    fn retire_task(&mut self, slot: usize) {
        self.arguments[slot] = ProcessArguments::EMPTY;
        let root = core::mem::take(&mut self.tasks[slot].frame.root);
        self.retire_address_space(root);
    }

    /// The trap adapter drains unowned address spaces after selection.
    /// A discarded prepared image can add one root to those retired by tasks.
    pub fn release_retired(&mut self, mut release: impl FnMut(u32)) {
        let count = core::mem::take(&mut self.retired_count);
        for &root in &self.retired[..count] {
            release(root);
        }
    }

    fn terminate(&mut self, status: ChildStatus) {
        let process = self.tasks[self.current].process_id;
        let dead = task_slot(process).expect("live task has a process slot");
        debug_assert_eq!(self.tasks[dead].pid, process);
        if self.tasks[dead].pid_path.is_private_init(process) {
            // Retire each inner namespace before its reaper. Its last zombies
            // are then reaped through the same exit path as ordinary children.
            loop {
                let member = (0..self.slot_end).filter(|&slot| {
                    let task = &self.tasks[slot];
                    slot != dead && task.pid == task.process_id && task.alive()
                        && self.visible_process_id(dead, task.pid) != 0
                }).max_by_key(|&slot| {
                    let task = &self.tasks[slot];
                    (task.pid_path.depth(), !task.pid_path.is_private_init(task.pid))
                });
                let Some(slot) = member else { break };
                self.terminate_process(slot, ChildStatus::Killed(dcpu32_os_abi::signal::SIGKILL));
            }
        }
        self.terminate_process(dead, status);
    }

    fn terminate_process(&mut self, dead: usize, status: ChildStatus) {
        self.timing_end_image(self.tasks[dead].process_id);
        self.profile.exit(self.tasks[dead].process_id);
        if dead == ARCHIVE_SLOT && self.is_service(dead) {
            for ns in &mut self.user_namespaces { ns.open_files = 0; }
            self.map_files.fill(user_namespace::MapFile::EMPTY);
            self.pid_namespace_files.fill(pid_namespace::NamespaceFile::EMPTY);
        }
        let process = self.tasks[dead].process_id;
        let linked_jobs = self.linked_stopped_groups();
        self.retire_sibling_tasks(dead, false);
        let init = self.tasks[dead].pid_path.init();
        let adopter = if let Some(init) = init.filter(|&pid| pid != process
            && self.process_slot(pid).is_some_and(|slot| self.tasks[slot].alive())) {
            init
        } else if dead != 0 && self.tasks[0].alive() {
            1
        } else {
            0
        };
        for task in &mut self.tasks {
            if task.parent == process {
                if matches!(task.state, State::Zombie(_)) {
                    task.release();
                } else {
                    task.parent = adopter;
                    task.adopted = true;
                }
            }
        }
        self.drop_task_execution(dead);
        self.retain_job_id(dead);
        self.record_child_exit(dead, status);
        self.end_terminal_session(dead, false);

        if dead == SERVER {
            self.deferred_interrupts = 0;
            for task in &mut self.tasks {
                if matches!(task.state, State::DeferredReply { .. }) {
                    task.fail();
                }
            }
        } else if !self.is_service(dead) {
            self.exited[dead] = process;
        }

        self.notify_orphaned_groups(linked_jobs);
        if !self.is_service(dead) {
            self.wake_posix_receiver();
        }
        if self.tasks[SERVER].state == State::Receiving(Receive::Plain) && !self.clients_alive(SERVER) {
            self.tasks[SERVER].fail();
        }
        if dead == SERVER {
            for backend in backend_slots(self.services) {
                if matches!(self.tasks[backend].state, State::Receiving(_)) {
                    self.tasks[backend].fail();
                }
            }
        }
    }

    fn exit_caller_thread(&mut self, value: u32, virtual_memory: &mut impl FnMut(VmRequest) -> Result<u32, u32>) {
        let Some(slot) = self.transaction_owner() else { return; };
        let id = self.tasks[slot].pid;
        let Some(sibling) = self.sibling_thread(slot) else {
            return self.reply(id, [0, process_abi::EXIT_LAST_THREAD, 0, 0], None);
        };
        if let Err(errno) = self.release_thread_stack(slot, virtual_memory) {
            return self.tasks[SERVER].error(errno);
        }
        self.retire_thread(slot, sibling, value);
        self.tasks[SERVER].frame.complete(0, 0, [0; 4]);
    }

    fn sibling_thread(&self, slot: usize) -> Option<usize> {
        let task = &self.tasks[slot];
        self.tasks[..self.slot_end].iter().position(|other| other.process_id == task.process_id
            && other.pid != task.pid && other.thread_alive())
    }

    fn release_thread_stack(&mut self, slot: usize, virtual_memory: &mut impl FnMut(VmRequest) -> Result<u32, u32>) -> Result<(), u32> {
        if let Some((address, length)) = self.tasks[slot].stack_mapping {
            let request = VmRequest {
                root: self.tasks[slot].frame.root, operation: vm::UNMAP, address, length,
                protection: 0, flags: 0, destination: 0, address_limit: self.address_limit(slot)[0], backing: None,
            };
            virtual_memory(request)?;
            self.tasks[slot].stack_mapping = None;
        }
        Ok(())
    }

    fn retire_thread(&mut self, slot: usize, sibling: usize, value: u32) {
        let id = self.tasks[slot].pid;
        let process = self.tasks[slot].process_id;
        self.stop_thread_timers(slot);
        self.release_join_claims(id);
        if id == process {
            // The PID still owns the address space, arguments, clocks and timers.
            self.wake_robust_waiters(id);
            self.priority_ceiling.clear(slot);
            self.clear_delay(slot);
            self.deferred_interrupts &= !(1 << slot);
            self.close_calls(slot, id);
        } else {
            self.drop_task_execution(slot);
        }
        self.tasks[slot].state = State::ThreadExited(value);
        if self.move_process_signals(slot, sibling) {
            self.interrupt_for_signal(sibling);
        }
        match self.tasks[slot].join {
            JoinStatus::Detached => self.release_thread_result(slot),
            JoinStatus::Claimed(owner) => {
                if let Some(waiter) = task_slot(owner).filter(|&w| {
                    self.tasks[w].pid == owner && self.tasks[w].state == State::WaitingJoin(id)
                }) {
                    self.collect_thread(waiter, slot, value);
                }
            }
            JoinStatus::Joinable => {}
        }
    }

    fn release_thread_result(&mut self, slot: usize) {
        if self.tasks[slot].pid == self.tasks[slot].process_id {
            self.tasks[slot].join = JoinStatus::Detached;
        } else {
            self.tasks[slot].release();
        }
    }

    fn collect_thread(&mut self, caller: usize, target: usize, value: u32) {
        self.release_thread_result(target);
        self.tasks[caller].frame.complete(0, 0, [value, 0, 0, 0]);
        self.tasks[caller].state = State::Ready;
    }

    fn join_target(&self, caller: usize, id: u32) -> Result<usize, u32> {
        let process = self.tasks[caller].process_id;
        task_slot(id).filter(|&slot| {
            let task = &self.tasks[slot];
            task.pid == id && task.process_id == process
                && (task.thread_alive() || matches!(task.state, State::ThreadExited(_)))
        }).ok_or(ESRCH)
    }

    fn detach_thread(&mut self, caller: usize, id: u32) {
        let slot = match self.join_target(caller, id) {
            Ok(slot) => slot,
            Err(error) => return self.tasks[caller].error(error),
        };
        if self.tasks[slot].join != JoinStatus::Joinable { return self.tasks[caller].error(EINVAL); }
        if matches!(self.tasks[slot].state, State::ThreadExited(_)) {
            self.release_thread_result(slot);
        } else {
            self.tasks[slot].join = JoinStatus::Detached;
        }
        self.tasks[caller].frame.complete(0, 0, [0; 4]);
    }

    fn join_thread(&mut self, caller: usize, id: u32) {
        if self.take_cancellation(caller) {
            return self.tasks[caller].error(process_abi::CANCEL_PENDING);
        }
        let owner = self.tasks[caller].pid;
        if id == owner { return self.tasks[caller].error(EDEADLK); }
        let slot = match self.join_target(caller, id) {
            Ok(slot) => slot,
            Err(error) => return self.tasks[caller].error(error),
        };
        match self.tasks[slot].join {
            JoinStatus::Joinable => self.tasks[slot].join = JoinStatus::Claimed(owner),
            JoinStatus::Claimed(waiter) if waiter == owner => {}
            _ => return self.tasks[caller].error(EINVAL),
        }
        if let State::ThreadExited(value) = self.tasks[slot].state {
            self.collect_thread(caller, slot, value);
        } else {
            self.tasks[caller].state = State::WaitingJoin(id);
            self.interrupt_for_signal(caller);
        }
    }

    fn retire_sibling_tasks(&mut self, leader: usize, preserve_process_notifications: bool) {
        let process = self.tasks[leader].process_id;
        for sibling in 0..self.slot_end {
            if sibling != leader && self.tasks[sibling].process_id == process {
                self.drop_task_execution(sibling);
                if preserve_process_notifications {
                    self.move_process_signals(sibling, leader);
                }
                self.tasks[sibling].release();
            }
        }
    }

    fn drop_task_execution(&mut self, slot: usize) {
        self.priority_ceiling.clear(slot);
        self.wake_robust_waiters(self.tasks[slot].pid);
        self.delete_task_timers(slot);
        self.clear_delay(slot);
        self.alarming &= !(1 << slot);
        self.deferred_interrupts &= !(1 << slot);
        self.retire_task(slot);
        if slot == SERVER || self.calls.owner(SERVER) == Some(slot) {
            match self.prepared.take() {
                Some(Prepared::Fork(child)) => {
                    self.retire_task(child);
                    self.tasks[child].release();
                }
                Some(Prepared::Exec(image)) => self.retire_address_space(image.root),
                None => {}
            }
        }
        self.close_calls(slot, self.tasks[slot].pid);
    }

    fn close_calls(&mut self, dead: usize, pid: u32) {
        if let Some(caller) = self.calls.disconnect(dead) {
            self.restore_exchange_mask(caller);
            self.tasks[caller].error(if dead == SERVER { 0 } else { ESRCH });
        }
        for index in (0..self.calls.pending().len()).rev() {
            let caller = self.calls.pending()[index];
            if caller == dead || self.tasks[caller].frame.call_target() == pid {
                self.calls.remove(index);
                if caller != dead {
                    self.restore_exchange_mask(caller);
                    self.tasks[caller].error(if dead == SERVER { 0 } else { ESRCH });
                }
            }
        }
    }

    fn transaction_owner(&mut self) -> Option<usize> {
        let server = self.current;
        let owner = self.calls.owner(server).filter(|&slot| {
            self.tasks[slot].state == State::AwaitingReply
                && self.tasks[slot].pid == self.tasks[server].frame.regs[A]
        });
        if owner.is_none() {
            self.tasks[server].error(EINVAL);
        } else if server == SERVER && self.prepared.is_some() {
            self.tasks[server].error(EAGAIN);
            return None;
        }
        owner
    }

    fn prepare_exec_survivor(&mut self, caller: usize) -> usize {
        let leader = self.tasks[caller].leader_slot();
        self.delete_task_timers(leader);
        if caller != leader {
            // Keep the process identity and scheduling in the leader slot.
            // Any IPC issued by the old leader must end with the old image.
            let pid = self.tasks[leader].pid;
            self.clear_delay(leader);
            self.deferred_interrupts &= !(1 << leader);
            self.finish_deferred_cpu_client(pid);
            self.close_calls(leader, pid);
            self.wake_robust_waiters(pid);

            let [leader, caller] = self.tasks.get_disjoint_mut([leader, caller]).expect("different task slots");
            leader.signals.inherit_exec_thread(&caller.signals);
            leader.no_new_privs = caller.no_new_privs;
            leader.filter = caller.filter;
            leader.capabilities = caller.capabilities;
            leader.user_namespace = caller.user_namespace;
            leader.user_ids = caller.user_ids;
            leader.group_ids = caller.group_ids;
        }
        self.retire_sibling_tasks(leader, true);
        let task = &mut self.tasks[leader];
        task.join = JoinStatus::Joinable;
        task.stack_mapping = None;
        task.interrupted = InterruptedCall::None;
        task.vector = VectorGrant::EMPTY;
        leader
    }

    fn exec_caller(&mut self, mut load: impl FnMut(ExecRequest) -> Result<ExecImage, u32>) {
        let Some(caller) = self.transaction_owner() else {
            return;
        };
        let server = &self.tasks[SERVER].frame;
        let [image, image_len, args, args_len] = server.payload();
        let request = ExecRequest {
            server_root: server.root,
            image,
            image_len,
            args,
            args_len,
            address_limit: self.address_limit(caller)[0],
        };
        match load(request) {
            Ok(image) => {
                self.prepared = Some(Prepared::Exec(image));
                self.tasks[SERVER].frame.complete(0, 0, [0; 4]);
            }
            Err(errno) => self.tasks[SERVER].error(errno),
        }
    }

    fn address_limit(&self, slot: usize) -> [u32; 2] {
        self.tasks[self.tasks[slot].leader_slot()].address_limit
    }

    fn free_task(&self) -> Option<(usize, u32)> {
        // Init and boot services retain their reserved slots.
        let (slot, old) = self.tasks.iter().enumerate().skip(2).find(|(slot, task)| {
            !self.is_service(*slot) && task.state == State::Dead && self.thread_exit_process[*slot] == 0
                && task.pid <= i32::MAX as u32 - dcpu32_os_abi::CLOCK_THREAD_CPUTIME_ID as u32 - MAX_TASKS as u32
        })?;
        let id = if old.pid == 0 { slot as u32 + 1 } else { old.pid + MAX_TASKS as u32 };
        Some((slot, id))
    }

    fn start_caller_thread(&mut self, transfer: &mut impl FnMut(BufferOperation<'_>) -> Result<(), u32>) {
        use dcpu32_os_abi::{ENTRY_ARGUMENT_HOME_BYTES, THREAD_CONTROL_BYTES};

        let Some(caller) = self.transaction_owner() else { return; };
        if self.tasks[caller].children_pid_namespace != pid_namespace::Children::Current {
            return self.tasks[SERVER].error(EINVAL);
        }
        let [entry, top, argument, flags] = self.tasks[SERVER].frame.payload();
        const START_BYTES: u32 = ENTRY_ARGUMENT_HOME_BYTES + THREAD_CONTROL_BYTES;
        if entry == 0 || entry & 3 != 0 || top < START_BYTES || top & 15 != 0 || flags & !(process_abi::START_DETACHED | process_abi::START_LOCAL_TID | process_abi::START_SCHEDULING_MASK | process_abi::START_STACK_PAGES_MASK) != 0 {
            return self.tasks[SERVER].error(EINVAL);
        }
        let code = (flags & process_abi::START_SCHEDULING_MASK) >> process_abi::START_SCHEDULING_SHIFT;
        let scheduling = match code {
            0 => self.tasks[caller].scheduling.inherited(),
            1 => Scheduling::NORMAL,
            2..=33 => Scheduling::new(process_abi::SCHED_FIFO, code as i32 - 1).unwrap(),
            34..=65 => Scheduling::new(process_abi::SCHED_RR, code as i32 - 33).unwrap(),
            process_abi::START_SCHEDULING_SPORADIC => {
                let mut bytes = [0; process_abi::SporadicThreadStart::BYTES];
                if let Err(errno) = transfer(BufferOperation::ReadUser {
                    root: self.tasks[caller].frame.root,
                    address: top - START_BYTES,
                    output: &mut bytes,
                }) {
                    return self.tasks[SERVER].error(errno);
                }
                let request = process_abi::SporadicThreadStart::decode(&bytes);
                let Some(scheduling) = Scheduling::sporadic(request.priority, request.params) else {
                    return self.tasks[SERVER].error(EINVAL);
                };
                scheduling
            }
            _ => return self.tasks[SERVER].error(EINVAL),
        };
        if code != 0 && scheduling.priority != 0 && !self.tasks[caller].capable(dcpu32_os_abi::capability::SYS_NICE) {
            return self.tasks[SERVER].error(EPERM);
        }
        let length = ((flags & process_abi::START_STACK_PAGES_MASK) >> process_abi::START_STACK_PAGES_SHIFT) * vm::PAGE_SIZE;
        let stack_mapping = if length == 0 { None } else {
            let Some(end) = top.checked_next_multiple_of(vm::PAGE_SIZE).filter(|&end| end <= vm::END)
                else { return self.tasks[SERVER].error(EINVAL); };
            let Some(base) = end.checked_sub(length).filter(|&base| base >= vm::START && top - START_BYTES >= base)
                else { return self.tasks[SERVER].error(EINVAL); };
            Some((base, length))
        };
        let Some((slot, pid)) = self.free_task() else { return self.tasks[SERVER].error(EAGAIN); };
        let leader = self.tasks[caller].leader_slot();
        let path = match self.child_pid_path(leader, pid, false) {
            Ok(path) => path,
            Err(error) => return self.tasks[SERVER].error(error),
        };
        let frame = Context::launch(self.tasks[caller].frame.root, entry, top, argument);
        if let Err(errno) = transfer(BufferOperation::WriteUser {
            root: frame.root, address: frame.regs[SP], bytes: &[0; START_BYTES as usize],
        }) {
            return self.tasks[SERVER].error(errno);
        }
        self.consume_namespace_pids(leader);
        let source = &self.tasks[caller];
        let owner = source.pid;
        self.tasks[slot] = Task {
            pid_path: path,
            user_namespace: source.user_namespace,
            frame, pid, process_id: source.process_id, parent: source.parent, state: State::Ready,
            stack_mapping,
            join: if flags & process_abi::START_DETACHED != 0 { JoinStatus::Detached } else { JoinStatus::Joinable },
            membership: source.membership, signals: source.signals.new_thread(),
            filter: source.filter,
            no_new_privs: source.no_new_privs,
            capabilities: source.capabilities,
            user_ids: source.user_ids, group_ids: source.group_ids,
            command: source.command, nice: source.nice, executed: source.executed,
            scheduling,
            started_us: self.clock_elapsed, started_realtime_us: self.realtime,
            ..Task::EMPTY
        };
        self.track_inherited_scheduling(slot);
        self.arguments[slot] = self.arguments[caller];
        self.slot_end = self.slot_end.max(slot + 1);
        let client_id = if flags & process_abi::START_LOCAL_TID != 0 { self.visible_tid(caller, slot) } else { pid };
        self.reply(owner, [0, client_id, 0, 0], None);
        // The POSIX service maps this endpoint to its parent's descriptor table.
        self.tasks[SERVER].frame.complete(0, 0, [pid, 0, 0, 0]);
    }

    fn private_sighand_group(&self, slot: usize) -> u8 {
        let used = self.tasks[..self.slot_end].iter().enumerate()
            .filter(|(index, task)| *index != slot && task.state != State::Dead && task.pid == task.process_id)
            .fold(0 as process_abi::TaskMask, |used, (_, task)| used | (1 << task.sighand_group));
        used.trailing_ones() as u8
    }

    fn fork_caller(&mut self, mut copy: impl FnMut(u32, usize) -> Result<u32, u32>, transfer: &mut impl FnMut(BufferOperation<'_>) -> Result<(), u32>) {
        let Some(parent) = self.transaction_owner() else {
            return;
        };
        let uid = self.tasks[parent].user_ids.real;
        let processes = self.tasks.iter().enumerate().filter(|(slot, task)| {
            !self.is_service(*slot) && task.pid == task.process_id
                && task.state != State::Dead && task.user_ids.real == uid
        }).count();
        if processes >= dcpu32_os_abi::CHILD_MAX {
            self.tasks[SERVER].error(EAGAIN);
            return;
        }
        let Some((slot, pid)) = self.free_task() else {
            return self.tasks[SERVER].error(EAGAIN);
        };
        let [flags, entry, top, argument] = self.tasks[SERVER].frame.payload();
        let share_vm = flags & process_abi::FORK_SHARE_VM != 0;
        const START_BYTES: u32 = dcpu32_os_abi::ENTRY_ARGUMENT_HOME_BYTES + dcpu32_os_abi::THREAD_CONTROL_BYTES;
        let share_sighand = flags & process_abi::FORK_SHARE_SIGHAND != 0;
        if share_sighand && !share_vm || share_vm && (entry == 0 || entry & 3 != 0 || top < START_BYTES || top & 15 != 0)
            || !share_vm && [entry, top, argument] != [0; 3]
            || flags & !(process_abi::FORK_SHARE_SIGHAND | process_abi::FORK_SHARE_VM | process_abi::FORK_NEW_PID_NAMESPACE | process_abi::FORK_NEW_USER_NAMESPACE) != 0 {
            return self.tasks[SERVER].error(EINVAL);
        }
        let new_user = flags & process_abi::FORK_NEW_USER_NAMESPACE != 0;
        let new_pid = flags & process_abi::FORK_NEW_PID_NAMESPACE != 0;
        let user_namespace = if new_user {
            match self.free_user_namespace(parent) {
                Ok(slot) => slot,
                Err(errno) => return self.tasks[SERVER].error(errno),
            }
        } else { self.tasks[parent].user_namespace };
        if new_pid && !new_user && !self.tasks[parent].may_create_pid_namespace() {
            return self.tasks[SERVER].error(EPERM);
        }
        let leader = self.tasks[parent].leader_slot();
        let process_schedule = self.tasks[leader].scheduling;
        let scheduling = if !share_vm && matches!(process_schedule.policy, process_abi::SCHED_FIFO | process_abi::SCHED_RR) {
            process_schedule
        } else {
            self.tasks[parent].scheduling
        };
        let (namespace_parent, create_namespace) = match self.fork_namespace_parent(parent, new_pid) {
            Ok(selection) => selection,
            Err(errno) => return self.tasks[SERVER].error(errno),
        };
        let path = match self.child_pid_path(namespace_parent, pid, create_namespace) {
            Ok(path) => path,
            Err(errno) => return self.tasks[SERVER].error(errno),
        };
        let parent_frame = self.tasks[parent].frame;
        let frame = if share_vm {
            let frame = Context::launch(parent_frame.root, entry, top, argument);
            if let Err(errno) = transfer(BufferOperation::WriteUser {
                root: frame.root, address: frame.regs[SP], bytes: &[0; START_BYTES as usize],
            }) {
                return self.tasks[SERVER].error(errno);
            }
            frame
        } else {
            let mut frame = parent_frame;
            frame.root = match copy(frame.root, slot) {
                Ok(root) => root,
                Err(errno) => return self.tasks[SERVER].error(errno),
            };
            frame.complete(0, SERVER_PID, [0; 4]);
            frame
        };
        self.consume_namespace_pids(namespace_parent);
        if new_user {
            self.create_user_namespace(parent, user_namespace);
        }
        self.tasks[slot] = Task {
            last_worker: None,
            worker_epoch: 0,
            yielded_locally: false,
            demand: crate::smp::Demand::EMPTY,
            user_namespace,
            pid_path: path,
            next_namespace_pid: 2,
            pid_namespace_owner: match self.tasks[parent].children_pid_namespace {
                pid_namespace::Children::AwaitingInit { owner } => owner,
                _ => user_namespace,
            },
            children_pid_namespace: pid_namespace::Children::Current,
            pid,
            process_id: pid,
            sighand_group: if share_sighand { self.tasks[leader].sighand_group } else { self.private_sighand_group(slot) },
            cgroup:self.cgroup_slot(parent),
            parent: self.tasks[parent].process_id,
            frame,
            state: State::ForkPending,
            cancellation: self.tasks[parent].cancellation.forked(),
            join: JoinStatus::Joinable,
            stack_mapping: None,
            membership: self.tasks[parent].membership,
            adopted: false,
            executed: false,
            stopped: false,
            job_change: None,
            signals: if share_vm { self.tasks[parent].signals.new_thread() } else { self.tasks[parent].signals.forked(frame.root) },
            filter: self.tasks[parent].filter,
            no_new_privs: self.tasks[parent].no_new_privs,
            capabilities: if new_user { Some(capability::Sets::NEW_NAMESPACE) } else { self.tasks[parent].capabilities },
            user_ids: self.tasks[parent].user_ids,
            group_ids: self.tasks[parent].group_ids,
            cpu_times: self.tasks[self.tasks[parent].leader_slot()].cpu_times.forked(),
            thread_cpu_us: 0,
            address_limit: self.address_limit(parent),
            nice: self.tasks[parent].nice,
            scheduling: scheduling.inherited(),
            command: self.tasks[parent].command,
            started_us: self.clock_elapsed,
            started_realtime_us: self.realtime,
            interrupted: InterruptedCall::None,
            vector: VectorGrant::EMPTY,
        };
        self.arguments[slot] = self.arguments[parent];
        self.slot_end = self.slot_end.max(slot + 1);
        self.prepared = Some(Prepared::Fork(slot));
        self.tasks[SERVER].frame.complete(0, 0, [pid, 0, 0, 0]);
    }

    fn deliver(&mut self, server: usize, caller: usize) {
        if server==SERVER {self.request_slice=None;}
        let frame = &self.tasks[caller].frame;
        let mut words = frame.payload();
        if matches!(frame.regs[EX], CALL_WRITE_BUFFER | CALL_READ_BUFFER | CALL_EXCHANGE_BUFFER) {
            if server == SERVER && frame.regs[EX] == CALL_EXCHANGE_BUFFER && words[1] & SPLIT_EXCHANGE != 0 {
                words[3] = (words[1] & !SPLIT_EXCHANGE) >> 16;
                words[1] &= 0xffff;
            }
            // Retain the address exclusively in the blocked client's frame.
            words[2] = if caller == SERVER && Some(server) == network_slot(self.services)
                && dcpu32_os_abi::is_network_file_origin(words[1]) {
                self.calls.owner(SERVER).map_or(0, |owner| self.tasks[owner].process_id)
            } else { 0 };
        } else if matches!(frame.regs[EX], CALL_READ_VECTOR | CALL_WRITE_VECTOR) {
            // Expose only the aggregate length and preserve the trap arguments
            // in case the client retries an untouched call.
            words[2] = 0;
            words[3] = self.tasks[caller].vector.total;
        }
        // The receive trap remains in the frame until a call or event completes it.
        let process = if self.tasks[server].frame.regs[EX] == process_abi::RECEIVE_PROCESS_EVENT {
            self.tasks[caller].process_id
        } else {
            0
        };
        self.tasks[server]
            .frame
            .complete(process, self.tasks[caller].pid, words);
        self.tasks[server].state = State::Ready;
        self.tasks[caller].state = State::AwaitingReply;
        self.calls.bind(server, caller);
    }

    fn call(&mut self, server: usize, caller: usize) {
        match self.tasks[server].state {
            State::Dead => self.tasks[caller].error(if server == SERVER { 0 } else { ESRCH }),
            State::Receiving(_) => self.deliver(server, caller),
            _ => {
                // Each queued caller is asleep, so it cannot enqueue twice.
                self.calls.enqueue(caller);
                self.tasks[caller].state = State::Sending;
            }
        }
    }

    fn wake_posix_receiver(&mut self) {
        if let State::Receiving(mode @ Receive::Events { .. }) =
            self.tasks[SERVER].state
        {
            self.receive(SERVER, mode);
        }
    }

    pub fn notify_mapping_events(&mut self, leases: [u64; vm::MAPPING_BANKS], writes: bool) {
        if self.mappings.notify(leases, writes) {
            self.wake_posix_receiver();
        }
    }

    fn recheck_terminal(&mut self) {
        self.tty_recheck = true;
        self.wake_posix_receiver();
    }

    fn receive(&mut self, server: usize, mode: Receive) {
        if server == SERVER {
            self.set_deferred_cpu_client(0);
        }
        if self.calls.owner(server).is_some() {
            self.tasks[server].fail();
            return;
        }
        let posix_events = server == SERVER && mode != Receive::Plain;
        if matches!(mode, Receive::Events { devices } if devices & dcpu32_os_abi::RECEIVE_REALTIME_STEP != 0)
            && core::mem::take(&mut self.realtime_step_pending)
        {
            self.tasks[server].frame.complete(0, 0, [0, dcpu32_os_abi::EVENT_REALTIME_STEP, 0, 0]);
            self.tasks[server].state = State::Ready;
            return;
        }
        if posix_events {
            if core::mem::take(&mut self.notif_wakeup) {
                self.tasks[server].frame.complete(0, 0, [0, dcpu32_os_abi::EVENT_SECCOMP_NOTIFY, 0, 0]);
                self.tasks[server].state = State::Ready;
                return;
            }
            if let Some((bank, leases)) = self.mappings.take_release() {
                self.tasks[server].frame.complete(
                    0, 0, [leases as u32, EVENT_FILE_MAPPING_RELEASE, (leases >> 32) as u32, bank as u32],
                );
                self.tasks[server].state = State::Ready;
                return;
            }
            if let Some(slot) = self.thread_exit_process.iter().position(|&process| process != 0) {
                let process = core::mem::take(&mut self.thread_exit_process[slot]);
                self.tasks[server].frame.complete(0, 0,
                    [self.tasks[slot].pid, dcpu32_os_abi::EVENT_THREAD_EXIT, process, 0]);
                self.tasks[server].state = State::Ready;
                return;
            }
            if let Some(pid) = self.exited.iter_mut().find(|pid| **pid != 0) {
                // Endpoint zero is reserved for events from the kernel.
                self.tasks[server].frame.complete(0, 0, [core::mem::take(pid), 0, 0, 0]);
                self.tasks[server].state = State::Ready;
                return;
            }
            if self.deferred_interrupts != 0 {
                let slot = self.deferred_interrupts.trailing_zeros() as usize;
                let pid = self.tasks[slot].pid;
                self.tasks[server].frame.complete(0, 0, [pid, EVENT_INTERRUPT, 0, 0]);
                self.tasks[server].state = State::Ready;
                return;
            }
            if core::mem::take(&mut self.tty_recheck) {
                self.tasks[server].frame.complete(0, 0, [0, EVENT_TTY_RECHECK, 0, 0]);
                self.tasks[server].state = State::Ready;
                return;
            }
            if self.mappings.take_write() {
                self.tasks[server].frame.complete(0, 0, [0, EVENT_FILE_MAPPING_WRITE, 0, 0]);
                self.tasks[server].state = State::Ready;
                return;
            }
        }
        let pid = self.tasks[server].pid;
        let posix_deadline_due = posix_events
            && self.event_deadline.is_some_and(|deadline| deadline <= self.clock_elapsed);
        let backend_deadline_due = matches!(mode, Receive::Until(at) if at <= self.clock_elapsed);
        let realtime_due = posix_events
            && self.event_realtime_deadline.is_some_and(|deadline| deadline <= self.realtime);
        let caller = if realtime_due || (posix_deadline_due && self.event_deadline_first) {
            None
        } else {
            let admission = if server == SERVER { self.sporadic_admission() } else { None };
            self.calls.receive(admission, |caller| self.tasks[caller].frame.call_target() == pid)
        };
        if let Some(caller) = caller {
            self.deliver(server, caller);
        } else if realtime_due || posix_deadline_due || backend_deadline_due {
            let event = if realtime_due { dcpu32_os_abi::EVENT_REALTIME_DEADLINE } else { EVENT_DEADLINE };
            self.tasks[server].frame.complete(0, 0, [0, event, 0, 0]);
            self.tasks[server].state = State::Ready;
        } else if let Some(record) = posix_events.then(|| self.seccomp_audit.pop()).flatten() {
            self.tasks[server].frame.complete(0, 0, record);
            self.tasks[server].state = State::Ready;
        } else if self.clients_alive(server) {
            self.tasks[server].state = State::Receiving(mode);
        } else {
            self.tasks[server].fail();
        }
    }

    fn reply(&mut self, pid: u32, mut words: [u32; 4], signal: Option<i32>) {
        let server = self.current;
        let Some(slot) = task_slot(pid).filter(|&slot| self.tasks[slot].pid == pid)
        else {
            self.tasks[server].fail();
            return;
        };
        let deferred = server == SERVER && matches!(self.tasks[slot].state, State::DeferredReply { .. });
        let client = &self.tasks[slot];
        if !deferred
            && (self.calls.owner(server) != Some(slot) || client.state != State::AwaitingReply)
        {
            self.tasks[server].fail();
            return;
        }
        if server != SERVER && words[0] == 0
            && (client.frame.regs[EX] != 0 || words[1] != client.frame.regs[C])
        {
            self.tasks[server].error(EINVAL);
            return;
        }
        let masked_call = client.frame.regs[EX] == MASKED_POSIX_CALL;
        if let Some(signal) = signal {
            if let Err(errno) = self.queue_signal(slot, signal) {
                self.tasks[server].error(errno);
                return;
            }
        }
        if masked_call && words[0] != RESTART_DEFERRED {
            // A completed inline call may already have consumed bytes.
            self.restore_exchange_mask(slot);
        }
        if deferred {
            self.finish_deferred_cpu_client(pid);
            self.deferred_interrupts &= !(1 << slot);
            let task = &mut self.tasks[slot];
            if words[0] == RESTART_DEFERRED {
                // The service deferred before consuming any arguments or data.
                task.frame.pc = task.frame.pc.wrapping_sub(4);
                task.interrupted = InterruptedCall::Retried;
            } else {
                task.frame.complete(0, SERVER_PID, words);
            }
            task.state = State::Ready;
            self.tasks[SERVER].frame.complete(0, 0, [0; 4]);
            return;
        }
        self.calls.release(server);
        let prepared = if server == SERVER { self.prepared.take() } else { None };
        let mut resumed = slot;
        match prepared {
            None if server == SERVER && words[0] == RESTART_DEFERRED => {
                // The server performed no operation. Retain the original
                // request registers and re-execute the trap on continuation.
                let task = &mut self.tasks[slot];
                task.frame.pc = task.frame.pc.wrapping_sub(4);
                task.interrupted = InterruptedCall::Retried;
            }
            Some(Prepared::Fork(child)) => {
                if words[0] == 0 && words[1] == self.tasks[child].pid {
                    words[1] = self.visible_process_id(slot, self.tasks[child].pid);
                    if matches!(self.tasks[slot].children_pid_namespace, pid_namespace::Children::AwaitingInit { .. }) {
                        self.tasks[slot].children_pid_namespace = pid_namespace::Children::WithInit(self.tasks[child].pid);
                    }
                    self.profile.fork(self.tasks[slot].leader_slot(), child);
                    self.tasks[child].state = State::Ready;
                    self.track_inherited_scheduling(child);
                    // The namespace init can exit while the service prepares the reply.
                    if let Some(init) = self.tasks[child].pid_path.init() {
                        if init != self.tasks[child].pid && !self.process_slot(init).is_some_and(|slot| self.tasks[slot].alive()) {
                            self.terminate_process(child, ChildStatus::Killed(dcpu32_os_abi::signal::SIGKILL));
                        }
                    }
                } else {
                    self.retire_task(child);
                    self.tasks[child].release();
                    if words[0] == 0 {
                        words = [EINVAL, 0, 0, 0];
                    }
                }
                self.tasks[slot].frame.complete(0, SERVER_PID, words);
            }
            Some(Prepared::Exec(image)) if words[0] == 0 => {
                // Activate only on the broker's atomic publication of all
                // credentials for this image. Older adapters may omit IDs.
                let reply = &self.tasks[server].frame;
                let published_ids = reply.regs[EX] == process_abi::REPLY_CREDENTIALS
                    && reply.regs[C] == process_abi::CredentialIds::BYTES as u32;
                self.timing_end_image(self.tasks[slot].process_id);
                self.profile.exec(self.tasks[slot].process_id, published_ids);
                let slot = self.prepare_exec_survivor(slot);
                resumed = slot;
                self.priority_ceiling.clear(slot);
                self.retire_task(slot);
                self.reset_exec_thread_clock(slot);
                self.tasks[slot].frame = Context::launch(image.root, image.pc, image.sp, image.start_block);
                self.tasks[slot].executed = true;
                self.tasks[slot].command = image.command;
                self.arguments[slot] = ProcessArguments {
                    launch: image.arguments,
                    owner: process::argument_owner(&self.tasks[slot]),
                };
                let root_uid = self.user_namespaces[self.tasks[slot].user_namespace as usize].root_uid();
                self.tasks[slot].exec_capabilities(root_uid);
                self.tasks[slot].sighand_group = self.private_sighand_group(slot);
                self.tasks[slot].signals.exec();
                self.tasks[slot].cancellation = cancellation::Cancellation::DEFAULT;
            }
            Some(Prepared::Exec(image)) => {
                self.retire_address_space(image.root);
                self.tasks[slot].frame.complete(0, SERVER_PID, words);
            }
            _ => self.tasks[slot].frame.complete(0, self.tasks[server].pid, words),
        }
        self.tasks[resumed].state = State::Ready;
        self.tasks[server].frame.complete(0, 0, [0; 4]);
    }

    fn credential_reply_owner(&self, pid: u32) -> Option<usize> {
        self.calls.owner(SERVER).filter(|&slot| {
            self.tasks[slot].pid == pid && self.tasks[slot].state == State::AwaitingReply
                && !matches!(self.prepared, Some(Prepared::Fork(_)))
        })
    }

    fn publish_credentials(&mut self, slot: usize, user: UserIds, group: [u32; 3]) {
        let process = self.tasks[slot].process_id;
        for task in &mut self.tasks[..self.slot_end] {
            if task.process_id == process && task.alive() {
                let root_uid = self.user_namespaces[task.user_namespace as usize].root_uid();
                task.change_capability_uids(user, root_uid);
                task.user_ids = user;
                task.group_ids = group;
            }
        }
    }

    fn reply_with_uids(&mut self, pid: u32, [real, effective, saved, reserved]: [u32; 4]) {
        let Some(slot) = self.credential_reply_owner(pid).filter(|_| reserved == 0) else {
            self.tasks[SERVER].error(EINVAL);
            return;
        };
        self.publish_credentials(slot, UserIds { real, effective, saved }, self.tasks[slot].group_ids);
        self.reply(pid, [0; 4], None);
    }

    fn reply_with_credentials(
        &mut self, pid: u32, address: u32, size: u32,
        transfer: &mut impl FnMut(BufferOperation<'_>) -> Result<(), u32>,
    ) {
        let Some(slot) = self.credential_reply_owner(pid) else {
            self.tasks[SERVER].error(EINVAL);
            return;
        };
        // Older POSIX services send five IDs and zero in C. An unknown saved GID
        // cannot authorize procfs access through a credential match.
        let mut bytes = [0xff; process_abi::CredentialIds::BYTES];
        let size = match size as usize {
            0 => 20,
            process_abi::CredentialIds::BYTES => bytes.len(),
            _ => return self.tasks[SERVER].error(EINVAL),
        };
        if let Err(errno) = transfer(BufferOperation::ReadUser {
            root: self.tasks[SERVER].frame.root, address, output: &mut bytes[..size],
        }) {
            return self.tasks[SERVER].error(errno);
        }
        let ids = process_abi::CredentialIds::decode(&bytes);
        let [real, effective, saved] = ids.user;
        self.publish_credentials(slot, UserIds { real, effective, saved }, ids.group);
        self.reply(pid, [0; 4], None);
    }

    fn defer_reply(&mut self, flags: u32) {
        if flags & !(DEFER_INTERRUPTIBLE | DEFER_CANCELLABLE | DEFER_CANCEL_RETURN) != 0 {
            return self.tasks[SERVER].error(EINVAL);
        }
        if let Some(slot) = self.transaction_owner() {
            self.calls.release(SERVER);
            self.tasks[slot].state = State::DeferredReply { restart: flags & DEFER_INTERRUPTIBLE == 0 };
            self.tasks[slot].cancellation.deferred = flags & (DEFER_CANCELLABLE | DEFER_CANCEL_RETURN);
            self.interrupt_for_signal(slot);
            self.notify_deferred_cancellation(slot);
            self.tasks[SERVER].frame.complete(0, 0, [0; 4]);
        }
    }

    fn cancel_deferred(&mut self, pid: u32) {
        let Some(slot) = task_slot(pid).filter(|&slot| {
            self.tasks[slot].pid == pid && matches!(self.tasks[slot].state, State::DeferredReply { .. })
                && self.deferred_interrupts & (1 << slot) != 0
        }) else {
            self.tasks[SERVER].error(EINVAL);
            return;
        };
        // Only the server can acknowledge cancellation. It has already dropped
        // the pending I/O, so the client can run a handler or submit a new call.
        self.finish_deferred_cpu_client(pid);
        self.deferred_interrupts &= !(1 << slot);
        if let Some(error) = self.acknowledge_deferred_cancellation(slot) {
            self.restore_exchange_mask(slot);
            self.tasks[slot].error(error);
            self.tasks[SERVER].frame.complete(0, 0, [0; 4]);
            return;
        }
        let task = &mut self.tasks[slot];
        let State::DeferredReply { restart } = task.state else { unreachable!() };
        // A SIGCONT may already have removed the signal that requested
        // cancellation. No bytes were transferred, so default to retrying.
        task.frame.complete(u32::MAX, 0, [RESTART_DEFERRED, 0, 0, 0]);
        task.interrupted = InterruptedCall::Deferred { restart };
        task.state = State::Ready;
        self.tasks[SERVER].frame.complete(0, 0, [0; 4]);
    }

    fn call_buffer(&mut self, server: usize, caller: usize, start: u32, len: u32) {
        let limit = if server == ARCHIVE_SLOT && self.services & BOOT_ARCHIVE != 0 {
            dcpu32_os_abi::ARCHIVE_FRAME_MAX
        } else {
            IO_BUFFER_MAX
        };
        if len == 0 || len as usize > limit {
            self.tasks[caller].error(EINVAL);
        } else if start.checked_add(len - 1).is_none() {
            self.tasks[caller].error(EFAULT);
        } else {
            self.call(server, caller);
        }
    }

    fn exchange_with_posix(&mut self, caller: usize) {
        let [_, request, start, capacity] = self.tasks[caller].frame.payload();
        if request & SPLIT_EXCHANGE != 0 {
            let input = request & 0xffff;
            let output = (request & !SPLIT_EXCHANGE) >> 16;
            if input == 0 || output == 0 || input as usize > IO_BUFFER_MAX || output as usize > IO_BUFFER_MAX {
                self.tasks[caller].error(EINVAL);
            } else if start.checked_add(input - 1).is_none() {
                self.tasks[caller].error(EFAULT);
            } else {
                self.call_buffer(SERVER, caller, capacity, output);
            }
        } else if request == 0 || request > capacity {
            self.tasks[caller].error(EINVAL);
        } else {
            self.call_buffer(SERVER, caller, start, capacity);
        }
    }

    fn copy_client_buffer(
        &mut self, to_client: bool, mut transfer: impl FnMut(BufferOperation<'_>) -> Result<(), u32>,
    ) {
        let endpoint = self.current;
        let pid = self.tasks[endpoint].frame.regs[A];
        let deferred = if to_client && endpoint == SERVER {
            task_slot(pid).filter(|&slot| {
                self.tasks[slot].pid == pid
                    && matches!(self.tasks[slot].state, State::DeferredReply { .. })
            })
        } else {
            None
        };
        if deferred.is_some_and(|slot| self.deferred_interrupts & (1 << slot) != 0) {
            return self.tasks[endpoint].error(EAGAIN);
        }
        let Some(caller) = deferred.or_else(|| self.transaction_owner()) else {
            return;
        };
        let server = &self.tasks[endpoint].frame;
        let client = &self.tasks[caller].frame;
        let [server_addr, len, _, _] = server.payload();
        if endpoint == SERVER && matches!(client.regs[EX], CALL_READ_VECTOR | CALL_WRITE_VECTOR) {
            return self.copy_vector(caller, to_client, server_addr, len, &mut transfer);
        }
        let [first, second, client_addr, capacity] = client.payload();
        let split_read = endpoint == SERVER && client.regs[EX] == CALL_EXCHANGE_BUFFER && second & SPLIT_EXCHANGE != 0;
        let request_len = if split_read { second & 0xffff } else if endpoint == SERVER { second } else { first };
        let limit = if split_read { request_len } else { capacity };
        let call = if to_client { CALL_WRITE_BUFFER } else { CALL_READ_BUFFER };
        let exchange_read = !to_client && client.regs[EX] == CALL_EXCHANGE_BUFFER && len == request_len;
        if (!exchange_read && client.regs[EX] != call) || len == 0 || len > limit {
            self.tasks[endpoint].error(EINVAL);
            return;
        }
        let server_window = (server.root, server_addr);
        let client_window = (client.root, client_addr);
        let ((source_root, source), (destination_root, destination)) = if to_client {
            (server_window, client_window)
        } else {
            (client_window, server_window)
        };
        match transfer(BufferOperation::Copy(BufferCopy { source_root, source, destination_root, destination, len })) {
            Ok(()) => {
                // Each successful copy uses one direction of the grant.
                let frame = &mut self.tasks[caller].frame;
                if split_read {
                    frame.regs[C + 1] = capacity;
                    frame.regs[Y] = (second & !SPLIT_EXCHANGE) >> 16;
                }
                frame.regs[EX] = if exchange_read { CALL_WRITE_BUFFER } else { 0 };
                if to_client && endpoint != SERVER {
                    frame.regs[C] = len;
                }
                // Consuming the split output grant commits the result. A later
                // signal must not turn a delivered event into an EINTR return.
                if to_client && endpoint == SERVER && second & SPLIT_EXCHANGE != 0 {
                    self.restore_exchange_mask(caller);
                }
                self.tasks[endpoint].frame.complete(0, 0, [0; 4]);
            }
            Err(errno) => self.tasks[endpoint].error(errno),
        }
    }

    fn syscall(
        &mut self,
        mut copy: impl FnMut(u32, usize) -> Result<u32, u32>,
        mut exec: impl FnMut(ExecRequest) -> Result<ExecImage, u32>,
        mut transfer: impl FnMut(BufferOperation<'_>) -> Result<(), u32>,
        mut virtual_memory: impl FnMut(VmRequest) -> Result<u32, u32>,
    ) {
        self.dispatch_trap(true, &mut copy, &mut exec, &mut transfer, &mut virtual_memory);
        if let Some(slot) = self.continue_trap.take() {
            // The supervisor approved the trap already stored in the blocked
            // task's context. Execute that very trap before returning to user mode.
            let supervisor = core::mem::replace(&mut self.current, slot);
            self.dispatch_trap(false, &mut copy, &mut exec, &mut transfer, &mut virtual_memory);
            self.current = supervisor;
        }
    }

    fn dispatch_trap(
        &mut self, filtered: bool,
        copy: impl FnMut(u32, usize) -> Result<u32, u32>,
        exec: impl FnMut(ExecRequest) -> Result<ExecImage, u32>,
        mut transfer: impl FnMut(BufferOperation<'_>) -> Result<(), u32>,
        mut virtual_memory: impl FnMut(VmRequest) -> Result<u32, u32>,
    ) {
        let frame = self.tasks[self.current].frame;
        let filter = self.tasks[self.current].filter;
        if filtered && filter.is_some() && !self.check_filter(&frame, filter, &mut transfer, &mut virtual_memory) { return; }
        match (frame.regs[EX], self.current) {
            (dcpu32_os_abi::seccomp::CALL, caller) => {
                if frame.regs[A] >= dcpu32_os_abi::seccomp::LISTENER_INSTALL {
                    self.listener_call(caller, frame.regs[A], frame.payload(), &mut transfer);
                } else {
                    self.seccomp_call(caller, frame.regs[A], frame.regs[B], frame.regs[C], &mut transfer);
                }
            }
            (0, _) => self.terminate(ChildStatus::Exited(frame.regs[A] as i32)),
            (dcpu32_os_abi::PUBLISH_REQUEST_SLICE, SERVER) => self.publish_request_slice(frame.regs[A],frame.payload()),
            (dcpu32_os_abi::ACCESS_REQUEST_SLICE, caller) => self.access_request_slice(caller,frame.regs[A],frame.payload(),&mut transfer),
            (dcpu32_os_abi::WRITE_USER_WORDS, caller) => {
                let [len, first, second, third] = frame.payload();
                let bytes = [first, second, third].map(u32::to_le_bytes);
                let Some(bytes) = bytes.as_flattened().get(..len as usize) else {
                    return self.tasks[caller].error(EINVAL);
                };
                match transfer(BufferOperation::WriteUser { root: frame.root, address: frame.regs[A], bytes }) {
                    Ok(()) => self.tasks[caller].frame.complete(0, 0, [0; 4]),
                    Err(errno) => self.tasks[caller].error(errno),
                }
            }
            (dcpu32_os_abi::profile::ARM, caller) => self.arm_profile(caller),
            (dcpu32_os_abi::profile::ATTACH, caller) => self.attach_profile(caller),
            (dcpu32_os_abi::profile::STOP, caller) => self.stop_profile(caller),
            (dcpu32_os_abi::profile::READ | dcpu32_os_abi::profile::READ_V1, caller) => self.read_profile(caller, &mut transfer),
            (dcpu32_os_abi::profile::READ_BATCH, SERVER) => self.read_profile_batch(&mut transfer),
            (dcpu32_os_abi::profile::MODULE_LOAD | dcpu32_os_abi::profile::MODULE_UNLOAD | dcpu32_os_abi::profile::MODULE_INFO, caller) =>
                self.profile_module(caller, frame.regs[EX], &mut transfer),
            (dcpu32_os_abi::READ_USER_WORDS, caller) => {
                let mut bytes = [0; 16];
                let Some(output) = bytes.get_mut(..frame.regs[B] as usize) else {
                    return self.tasks[caller].error(EINVAL);
                };
                match transfer(BufferOperation::ReadUser { root: frame.root, address: frame.regs[A], output }) {
                    Ok(()) => {
                        let words = core::array::from_fn(|i| u32::from_le_bytes(bytes[i*4..i*4+4].try_into().unwrap()));
                        self.tasks[caller].frame.complete(0, 0, words);
                    }
                    Err(errno) => self.tasks[caller].error(errno),
                }
            }
            (SYSTEM_IDENTITY, caller) => {
                let task = &mut self.tasks[caller];
                let address = frame.regs[A];
                if address == 0 {
                    return task.error(EFAULT);
                }
                match transfer(BufferOperation::WriteUser {
                    root: frame.root,
                    address,
                    bytes: IDENTITY.as_bytes(),
                }) {
                    Ok(()) => task.frame.complete(0, 0, [0; 4]),
                    Err(error) => task.error(error),
                }
            }
            (dcpu32_os_abi::process_control::CALL, caller) => {
                self.process_control(caller, frame.regs[A], frame.payload());
            }
            (op @ (dcpu32_os_abi::capability::GET | dcpu32_os_abi::capability::SET), caller) => {
                self.capability_call(caller, op, frame.regs[A], frame.regs[B], &mut transfer);
            }
            (dcpu32_os_abi::cgroup::CALL, caller) if caller == ARCHIVE_SLOT && self.services & BOOT_ARCHIVE != 0 => {
                self.cgroup_call(caller,frame.regs[A],frame.payload(),&mut transfer);
            }
            (process_abi::MEMORY_PAGES, caller) => {
                let mut pages = [0; 2];
                match transfer(BufferOperation::MemoryPages(&mut pages)) {
                    Ok(()) => self.tasks[caller].frame.complete(0, 0, [pages[0], pages[1], 0, 0]),
                    Err(error) => self.tasks[caller].error(error),
                }
            }
            (process_abi::PROC_ACCOUNTING, caller) if caller == ARCHIVE_SLOT && self.services & BOOT_ARCHIVE != 0 => {
                self.proc_accounting(caller, frame.regs[A], frame.regs[B], frame.regs[C], &mut transfer);
            }
            (process_abi::PROC_MAP, caller) if caller == ARCHIVE_SLOT && self.services & BOOT_ARCHIVE != 0 => {
                self.proc_map(caller, frame.regs[A], frame.regs[B], frame.regs[C], &mut transfer);
            }
            (process_abi::PROC_CMDLINE, caller) if caller == ARCHIVE_SLOT && self.services & BOOT_ARCHIVE != 0 => {
                let [address, capacity, offset, _] = frame.payload();
                self.proc_cmdline(caller, frame.regs[A], address, capacity, offset, &mut transfer);
            }
            (process_abi::CALLER_TRANSLATE_IDS, SERVER) => {
                let [groups, a, b, c] = frame.payload();
                let result = self.credential_reply_owner(frame.regs[A]).ok_or(ESRCH)
                    .and_then(|owner| self.translate_ids(owner, groups, [a, b, c]));
                match result {
                    Ok([a, b, c]) => self.tasks[SERVER].frame.complete(0, 0, [a, b, c, 0]),
                    Err(errno) => self.tasks[SERVER].error(errno),
                }
            }
            (process_abi::PROC_MAP_FILE, caller) if caller == ARCHIVE_SLOT && self.services & BOOT_ARCHIVE != 0 => {
                self.proc_map_file(caller, frame.regs[A], frame.payload(), &mut transfer);
            }
            (process_abi::PROC_ID_MAP, caller) if caller == ARCHIVE_SLOT && self.services & BOOT_ARCHIVE != 0 => {
                self.proc_id_map(caller, frame.regs[A], frame.regs[B], frame.regs[C]);
            }
            (process_abi::PROC_VIEWER, caller) if caller == ARCHIVE_SLOT && self.services & BOOT_ARCHIVE != 0 => {
                match self.proc_viewer(caller) {
                    Ok(viewer) => {
                        let pid = self.visible_process_id(viewer, self.tasks[viewer].process_id);
                        self.tasks[caller].frame.complete(0, 0, [pid, 0, 0, 0]);
                    }
                    Err(error) => self.tasks[caller].error(error),
                }
            }
            (process_abi::SNAPSHOT, caller) if !self.is_service(caller)
                || (caller == ARCHIVE_SLOT && self.services & BOOT_ARCHIVE != 0) => {
                self.snapshot_processes(caller, frame.regs[A], frame.regs[B] as usize, frame.regs[C], &mut transfer);
            }
            (process_abi::READ_ARGUMENTS, caller) if !self.is_service(caller) => {
                self.read_process_arguments(caller, frame.regs[A], frame.regs[B], frame.regs[C] as usize, &mut transfer);
            }
            (vm::ALLOC_CONTIGUOUS, slot) if slot != SERVER
                && !(slot == GRAPHICS_SLOT && self.services & BOOT_GRAPHICS != 0) => self.tasks[slot].error(EPERM),
            (operation @ (vm::MAP | vm::UNMAP | vm::PROTECT | vm::PUBLISH_PRIVATE | vm::ADVISE
                | vm::MEMORY_LOCK | vm::DMA_MAP | vm::ALLOC_CONTIGUOUS), slot) => {
                let [length, protection, flags, destination] = frame.payload();
                if operation == vm::DMA_MAP {
                    let disk = if self.services & BOOT_ARCHIVE != 0 { ARCHIVE_SLOT } else { SERVER };
                    let start = frame.regs[A];
                    let allowed = vm::VIRTIO_WINDOWS.iter().any(|&(mmio, first, limit)| {
                        let owner = match mmio {
                            vm::GPU_MMIO | vm::INPUT_MMIO | vm::SND_MMIO =>
                                slot == GRAPHICS_SLOT && self.services & BOOT_GRAPHICS != 0,
                            vm::BLK_MMIO => slot == disk,
                            vm::P9_MMIO => slot == ARCHIVE_SLOT && self.services & BOOT_ARCHIVE != 0,
                            vm::NET_MMIO => dcpu32_os_abi::network_slot(self.services) == Some(slot),
                            _ => false,
                        };
                        owner && start >= first && start < limit && start.checked_add(length).is_some_and(|end| end <= limit)
                    });
                    if !allowed { return self.tasks[slot].error(EPERM); }
                }
                if operation == vm::PUBLISH_PRIVATE && destination % vm::PAGE_SIZE != 0 {
                    return self.tasks[slot].error(EINVAL);
                }
                let request = VmRequest {
                    root: frame.root, operation, address: frame.regs[A], length, protection, flags,
                    destination,
                    address_limit: self.address_limit(slot)[0],
                    backing: None,
                };
                match virtual_memory(request) {
                    Ok(address) => self.tasks[slot].frame.complete(0, 0, [address, 0, 0, 0]),
                    Err(error) => self.tasks[slot].error(error),
                }
            }
            (vm::PUBLISH_FILE_CALLER, SERVER) => {
                let Some(caller) = self.transaction_owner() else { return; };
                let [source, length, copied, destination] = frame.payload();
                let page_mask = vm::PAGE_SIZE - 1;
                let request = VmRequest {
                    root: self.tasks[caller].frame.root, operation: vm::PUBLISH_PRIVATE,
                    address: source & !page_mask, length, protection: source & page_mask,
                    flags: copied, destination, address_limit: self.address_limit(caller)[0],
                    backing: None,
                };
                match virtual_memory(request) {
                    Ok(address) => self.tasks[SERVER].frame.complete(0, 0, [address, 0, 0, 0]),
                    Err(error) => self.tasks[SERVER].error(error),
                }
            }
            (operation @ (vm::ALIAS_ANONYMOUS_CALLER | vm::DETACH_ANONYMOUS_CALLER), SERVER) => {
                let Some(caller) = self.transaction_owner() else { return; };
                let [source, length, destination, protection] = frame.payload();
                let (address, backing) = if operation == vm::ALIAS_ANONYMOUS_CALLER {
                    (destination, Some(MappingBacking {
                        root: frame.root, staging: source, lease: 0, bytes: length, offset: 0,
                        max_write: protection & vm::PROT_WRITE != 0,
                    }))
                } else {
                    if destination != 0 || protection != 0 {
                        return self.tasks[SERVER].error(EINVAL);
                    }
                    (source, None)
                };
                let client = &self.tasks[caller];
                let request = VmRequest {
                    root: client.frame.root, operation, address, length, protection,
                    flags: 0, destination: 0, address_limit: self.address_limit(caller)[0], backing,
                };
                match virtual_memory(request) {
                    Ok(address) => self.tasks[SERVER].frame.complete(0, 0, [address, 0, 0, 0]),
                    Err(error) => self.tasks[SERVER].error(error),
                }
            }
            (operation @ (vm::MAP_SHARED_CALLER | vm::BORROW_SHARED_CALLER), SERVER) => {
                let Some(caller) = self.transaction_owner() else { return; };
                let (root, max_write, borrow_mode) = if operation == vm::BORROW_SHARED_CALLER {
                    let [_, owner, ceiling, mode] = frame.payload();
                    let source = match owner {
                        SERVER_PID => SERVER,
                        ARCHIVE_PID if self.services & BOOT_ARCHIVE != 0
                            && self.tasks[ARCHIVE_SLOT].alive() => ARCHIVE_SLOT,
                        GRAPHICS_PID if self.services & BOOT_GRAPHICS != 0
                            && self.tasks[GRAPHICS_SLOT].alive() => GRAPHICS_SLOT,
                        _ => return self.tasks[SERVER].error(EPERM),
                    };
                    if !matches!(ceiling, 0 | vm::PROT_WRITE)
                        || (mode != 0
                            && (!matches!(mode, vm::BORROW_KEEP_AVAILABLE | vm::BORROW_SELECTED_PAGES)
                                || !matches!(source, SERVER | GRAPHICS_SLOT)))
                    {
                        return self.tasks[SERVER].error(EINVAL);
                    }
                    (self.tasks[source].frame.root, ceiling == vm::PROT_WRITE, mode)
                } else {
                    (frame.root, false, 0)
                };
                let mut bytes = [0; vm::SharedMapping::BYTES];
                if let Err(error) = transfer(BufferOperation::ReadUser {
                    root: frame.root, address: frame.regs[B], output: &mut bytes,
                }) {
                    return self.tasks[SERVER].error(error);
                }
                let vm::SharedMapping { request, lease, bytes, staging } = vm::SharedMapping::from_bytes(bytes);
                let capacity = if operation == vm::BORROW_SHARED_CALLER && borrow_mode == 0 {
                    vm::MAPPING_SLOTS
                } else {
                    vm::FILE_MAPPING_SLOTS
                };
                if !(1..=capacity as u32).contains(&lease) {
                    return self.tasks[SERVER].error(EINVAL);
                }
                let request = VmRequest {
                    root: self.tasks[caller].frame.root, operation,
                    address: request.address, length: request.length,
                    protection: request.protection, flags: request.flags, destination: borrow_mode,
                    address_limit: self.address_limit(caller)[0],
                    backing: Some(MappingBacking {
                        root, staging, lease, bytes, offset: request.offset, max_write,
                    }),
                };
                match virtual_memory(request) {
                    Ok(address) => {
                        // The service cannot receive a release event while it
                        // owns this reply. A successful remap revives the lease.
                        self.mappings.revive(lease);
                        self.tasks[SERVER].frame.complete(0, 0, [address, 0, 0, 0]);
                    }
                    Err(error) => self.tasks[SERVER].error(error),
                }
            }
            (vm::SHARED_LEASES_CALLER, SERVER) => {
                let Some(caller) = self.transaction_owner() else { return; };
                let [address, length, begin, invalidate] = frame.payload();
                if begin > 1 || invalidate > 1 {
                    return self.tasks[SERVER].error(EINVAL);
                }
                let mut leases = 0;
                let request = BufferOperation::SharedMappingLeases {
                    root: self.tasks[caller].frame.root, address, length, invalidate: invalidate != 0, output: &mut leases,
                };
                if let Err(error) = transfer(request) {
                    return self.tasks[SERVER].error(error);
                }
                let mut pending = 0;
                if begin != 0 && leases != 0 {
                    let roots = self.tasks.each_ref().map(|task| task.frame.root);
                    if let Err(error) = transfer(BufferOperation::BeginMappedWriteSync {
                        leases, roots: &roots, output: &mut pending,
                    }) {
                        return self.tasks[SERVER].error(error);
                    }
                }
                self.tasks[SERVER].frame.complete(0, 0, [
                    leases as u32, (leases >> 32) as u32, pending as u32, (pending >> 32) as u32,
                ]);
            }
            (vm::ACK_MAPPED_WRITE_TIMES, SERVER) => {
                let [low, high, _, _] = frame.payload();
                let leases = u64::from(low) | (u64::from(high) << 32);
                match transfer(BufferOperation::AcknowledgeMappedWriteTimes { leases }) {
                    Ok(()) => self.tasks[SERVER].frame.complete(0, 0, [0; 4]),
                    Err(error) => self.tasks[SERVER].error(error),
                }
            }
            (vm::RELEASED_WRITE_TIMES, SERVER) => {
                let [low, high, _, _] = frame.payload();
                let leases = u64::from(low) | (u64::from(high) << 32);
                let mut pending = 0;
                match transfer(BufferOperation::BeginReleasedWriteSync { leases, output: &mut pending }) {
                    Ok(()) => self.tasks[SERVER].frame.complete(0, 0, [pending as u32, (pending >> 32) as u32, 0, 0]),
                    Err(error) => self.tasks[SERVER].error(error),
                }
            }
            (vm::ACTIVE_WRITE_TIMES, SERVER) => {
                let [low, high, x, y] = frame.payload();
                if x > vm::QUERY_WRITE_CAPABLE_LEASES || y != 0 {
                    return self.tasks[SERVER].error(EINVAL);
                }
                let leases = u64::from(low) | (u64::from(high) << 32);
                let roots = self.tasks.each_ref().map(|task| task.frame.root);
                let mut pending = 0;
                let operation = if x == vm::QUERY_WRITE_CAPABLE_LEASES {
                    BufferOperation::WritableMappingLeases { leases, roots: &roots, output: &mut pending }
                } else if leases == 0 {
                    BufferOperation::BeginActiveWriteSync { roots: &roots, output: &mut pending }
                } else {
                    BufferOperation::BeginMappedWriteSync { leases, roots: &roots, output: &mut pending }
                };
                match transfer(operation) {
                    Ok(()) => self.tasks[SERVER].frame.complete(0, 0, [pending as u32, (pending >> 32) as u32, 0, 0]),
                    Err(error) => self.tasks[SERVER].error(error),
                }
            }
            (vm::MAPPED_WRITE_RANGE, SERVER) => {
                let [lease, c, x, y] = frame.payload();
                if c != 0 || x != 0 || y != 0 {
                    return self.tasks[SERVER].error(EINVAL);
                }
                let mut range = [0; 2];
                match transfer(BufferOperation::MappedWriteRange { lease, output: &mut range }) {
                    Ok(()) => self.tasks[SERVER].frame.complete(0, 0, [range[0], range[1], 0, 0]),
                    Err(error) => self.tasks[SERVER].error(error),
                }
            }
            (vm::BORROWED_PAGE_USAGE, slot) if slot != SERVER => self.tasks[slot].error(EPERM),
            (vm::BORROWED_REGION_CALLER, SERVER) => {
                let Some(caller) = self.transaction_owner() else { return; };
                let [address, length, low, high] = frame.payload();
                let leases = u64::from(low) | (u64::from(high) << 32);
                let root = self.tasks[caller].frame.root;
                let mut output = [0; 3];
                match transfer(BufferOperation::BorrowedRegion { root, address, length, leases, output: &mut output }) {
                    Ok(()) => self.tasks[SERVER].frame.complete(0, 0, [output[0], output[1], output[2], 0]),
                    Err(error) => self.tasks[SERVER].error(error),
                }
            }
            (vm::BORROWED_PAGE_USAGE, SERVER) => {
                let [lease, first, x, y] = frame.payload();
                if frame.regs[A] != 0 || x != 0 || y != 0 {
                    return self.tasks[SERVER].error(EINVAL);
                }
                let roots = self.tasks.each_ref().map(|task| task.frame.root);
                let mut occupied = 0;
                let request = BufferOperation::BorrowedPageUsage { lease, first, roots: &roots, output: &mut occupied };
                match transfer(request) {
                    Ok(()) => self.tasks[SERVER].frame.complete(0, 0, [occupied as u32, (occupied >> 32) as u32, 0, 0]),
                    Err(error) => self.tasks[SERVER].error(error),
                }
            }
            (1, caller) if !self.is_service(caller) && frame.regs[A] == SERVER_PID => {
                self.call(SERVER, caller)
            }
            (MASKED_POSIX_CALL, caller) if !self.is_service(caller) => {
                self.call(SERVER, caller);
                if matches!(self.tasks[caller].state, State::Sending | State::AwaitingReply) {
                    self.mask_exchange(caller, frame.regs[A]);
                }
            }
            (CALL_WRITE_BUFFER | CALL_READ_BUFFER, caller) if !self.is_service(caller) && frame.regs[A] == SERVER_PID => {
                let [_, _, start, len] = frame.payload();
                self.call_buffer(SERVER, caller, start, len);
            }
            (dcpu32_os_abi::CALLER_VECTOR_OFFSET, SERVER) => {
                let [direction, c, x, y] = frame.payload();
                if direction > 1 || c != 0 || x != 0 || y != 0 {
                    return self.tasks[SERVER].error(EINVAL);
                }
                self.vector_offset(direction != 0);
            }
            (CALL_READ_VECTOR | CALL_WRITE_VECTOR, caller) if !self.is_service(caller) && frame.regs[A] == SERVER_PID => {
                self.call_vector(caller, &mut transfer);
            }
            (CALL_EXCHANGE_BUFFER, caller) if !self.is_service(caller) && frame.regs[A] == SERVER_PID => {
                self.exchange_with_posix(caller);
            }
            (MASKED_EXCHANGE_BUFFER, caller) if !self.is_service(caller) => {
                self.tasks[caller].frame.regs[EX] = CALL_EXCHANGE_BUFFER;
                self.tasks[caller].frame.regs[A] = SERVER_PID;
                self.exchange_with_posix(caller);
                // The scheduler cannot run the receiver before the mask is installed.
                if matches!(self.tasks[caller].state, State::Sending | State::AwaitingReply) {
                    self.mask_exchange(caller, frame.regs[A]);
                }
            }
            (CALL_EXCHANGE_BUFFER, caller) => {
                let [request, _, start, capacity] = frame.payload();
                match (caller, frame.regs[A]) {
                    (SERVER, NETWORK_ENDPOINT) => {
                        let Some(backend) = network_slot(self.services) else {
                            return self.tasks[caller].error(ENODEV);
                        };
                        if request == 0 || request > capacity {
                            return self.tasks[caller].error(EINVAL);
                        }
                        // Store the actual destination so receive and exit can match queued IPC.
                        self.tasks[caller].frame.regs[A] = self.tasks[backend].pid;
                        let process = if frame.regs[C] == dcpu32_os_abi::NETWORK_BROKER {
                            SERVER_PID
                        } else if dcpu32_os_abi::network_namespace_group(frame.regs[C]).is_some()
                            || dcpu32_os_abi::is_network_file_origin(frame.regs[C]) {
                            frame.regs[C]
                        } else {
                            self.calls.owner(SERVER).map_or(0, |owner| self.tasks[owner].process_id)
                        };
                        self.tasks[caller].frame.regs[C] = process;
                        self.call_buffer(backend, caller, start, capacity);
                    }
                    (SERVER, ARCHIVE_PID | GRAPHICS_PID) => {
                        let (backend, flag, missing) = if frame.regs[A] == ARCHIVE_PID {
                            (ARCHIVE_SLOT, BOOT_ARCHIVE, ESRCH)
                        } else {
                            (GRAPHICS_SLOT, BOOT_GRAPHICS, ENODEV)
                        };
                        if self.services & flag == 0 {
                            self.tasks[caller].error(missing);
                        } else if request == 0 || request > capacity {
                            self.tasks[caller].error(EINVAL);
                        } else {
                            self.call_buffer(backend, caller, start, capacity);
                        }
                    }
                    _ => self.tasks[caller].error(EPERM),
                }
            }
            (2, receiver) if self.is_service(receiver) => self.receive(receiver, Receive::Plain),
            (RECEIVE_EVENT, receiver) if network_slot(self.services) == Some(receiver)
                || receiver == GRAPHICS_SLOT && self.services & BOOT_GRAPHICS != 0 =>
            {
                let [interest, lo, hi, zero] = frame.payload();
                if interest != RECEIVE_DEADLINE || frame.regs[A] != 0 || zero != 0 {
                    return self.tasks[receiver].error(EINVAL);
                }
                self.receive(receiver, Receive::Until(u64::from(lo) | (u64::from(hi) << 32)));
            }
            (RECEIVE_EVENT | process_abi::RECEIVE_PROCESS_EVENT, SERVER) => {
                use dcpu32_os_abi::RECEIVE_REALTIME_DEADLINE;
                let interest = frame.regs[B];
                if interest & !(RECEIVE_UART | RECEIVE_KEYBOARD | RECEIVE_DEADLINE | RECEIVE_DEADLINE_FIRST | RECEIVE_REALTIME_DEADLINE | dcpu32_os_abi::RECEIVE_REALTIME_STEP) != 0
                    || interest & RECEIVE_DEADLINE_FIRST != 0 && interest & RECEIVE_DEADLINE == 0
                {
                    return self.tasks[SERVER].error(EINVAL);
                }
                self.event_deadline = (interest & RECEIVE_DEADLINE != 0)
                    .then(|| u64::from(frame.regs[C]) | (u64::from(frame.regs[C + 1]) << 32));
                self.event_deadline_first = interest & RECEIVE_DEADLINE_FIRST != 0;
                self.event_realtime_deadline = (interest & RECEIVE_REALTIME_DEADLINE != 0)
                    .then(|| u64::from(frame.regs[Y]) | (u64::from(frame.regs[A]) << 32));
                let mode = Receive::Events { devices: interest & (RECEIVE_UART | RECEIVE_KEYBOARD | dcpu32_os_abi::RECEIVE_REALTIME_STEP) };
                self.receive(SERVER, mode);
            }
            (3, receiver) if self.is_service(receiver) => self.reply(frame.regs[A], frame.payload(), None),
            (REPLY_SIGNAL, SERVER) => {
                let mut words = frame.payload();
                let signal = core::mem::take(&mut words[3]) as i32;
                self.reply(frame.regs[A], words, Some(signal));
            }
            (REPLY_UIDS, SERVER) => self.reply_with_uids(frame.regs[A], frame.payload()),
            (process_abi::REPLY_CREDENTIALS, SERVER) => {
                self.reply_with_credentials(frame.regs[A], frame.regs[B], frame.regs[C], &mut transfer)
            }
            (TTY_FOREGROUND, SERVER) => self.terminal_foreground(frame.regs[B]),
            (dcpu32_os_abi::terminal::CONTROL, SERVER) => self.terminal_control(frame.payload()),
            (TTY_INTERRUPT, SERVER) => self.terminal_interrupt(frame.regs[B]),
            (TTY_READERS, SERVER) => self.terminal_readers(frame.regs[A], frame.regs[B]),
            (TTY_ACCESS, SERVER) => self.terminal_access(frame.regs[B] as i32),
            (DEFER_REPLY, SERVER) => self.defer_reply(frame.regs[B]),
            (dcpu32_os_abi::signal::SERVICE_SIGNAL, SERVER) => self.service_signal(frame.regs[A], frame.payload()),
            (CANCEL_DEFERRED, SERVER) => self.cancel_deferred(frame.regs[A]),
            (4, SERVER) if self.calls.owner(SERVER).is_some() => {
                self.tasks[SERVER].state = State::WaitingForUart;
            }
            (process_abi::EXIT_CALLER_THREAD, SERVER) => self.exit_caller_thread(frame.regs[B], &mut virtual_memory),
            (process_abi::DETACH_THREAD, caller) if !self.is_service(caller) => self.detach_thread(caller, frame.regs[A]),
            (process_abi::JOIN_THREAD, caller) if !self.is_service(caller) => self.join_thread(caller, frame.regs[A]),
            (process_abi::THREAD_CANCEL, caller) if !self.is_service(caller) => {
                self.cancellation_call(caller, frame.regs[B], frame.regs[A]);
            }
            (process_abi::START_CALLER_THREAD, SERVER) => self.start_caller_thread(&mut transfer),
            (process_abi::PROC_PID_NAMESPACE, caller) if caller == ARCHIVE_SLOT && self.services & BOOT_ARCHIVE != 0 =>
                self.proc_pid_namespace(caller, frame.regs[A], frame.regs[B]),
            (process_abi::SETNS_CALLER_USER_FILE, SERVER) => self.setns_user_file(frame.regs[B]),
            (process_abi::SETNS_CALLER_PID_FILE, SERVER) => self.setns_caller_pid_file(frame.regs[B]),
            (process_abi::SETNS_CALLER_PID, SERVER) => self.setns_process_namespaces(frame.regs[B], frame.regs[C], false, true),
            (process_abi::SETNS_CALLER_USER, SERVER) if frame.payload()[2] <= 1 =>
                self.setns_process_namespaces(frame.regs[B], frame.regs[C], true, frame.payload()[2] != 0),
            (process_abi::UNSHARE_CALLER_PID, SERVER) => self.unshare_caller_namespaces(false, true),
            (process_abi::UNSHARE_CALLER_USER, SERVER) if frame.regs[B] <= 1 =>
                self.unshare_caller_namespaces(true, frame.regs[B] != 0),
            (FORK_CALLER, SERVER) => self.fork_caller(copy, &mut transfer),
            (EXEC_CALLER, SERVER) => self.exec_caller(exec),
            (op @ (COPY_TO_CALLER | COPY_FROM_CALLER), server) if self.is_service(server) => {
                self.copy_client_buffer(op == COPY_TO_CALLER, transfer)
            }
            (dcpu32_os_abi::CLOCK_MONOTONIC_US, caller) => self.clock_reply(caller, self.clock_elapsed),
            (dcpu32_os_abi::PROCESS_TIMES, caller) => self.times_reply(caller),
            (dcpu32_os_abi::PROCESS_USAGE, caller) => self.usage_reply(caller, frame.regs[A] as i32),
            (process_abi::SCHED_YIELD, caller) if !self.is_service(caller) => {
                self.realtime_tail(caller);
                self.tasks[caller].frame.complete(0, 0, [0; 4]);
            }
            (process_abi::SCHEDULING_INFO, SERVER) if frame.regs[A] == process_abi::SCHED_DEFERRED_PRIORITY => {
                let ready = self.highest_deferred_priority(process_abi::task_mask_from_words(frame.payload()));
                self.tasks[SERVER].frame.complete(0, 0, process_abi::task_mask_words(ready));
            }
            (process_abi::SCHEDULING_INFO, SERVER) if frame.regs[A] == process_abi::SCHED_DEFERRED_CPU => {
                let ready = self.set_deferred_cpu_client(frame.regs[B]);
                self.tasks[SERVER].frame.complete(0, 0, [u32::from(ready), 0, 0, 0]);
            }
            (process_abi::SCHEDULING_INFO, caller) if !self.is_service(caller) => {
                self.scheduling_call(caller, frame.regs[A], frame.payload(), &mut transfer);
            }
            (dcpu32_os_abi::PROCESS_CPU_CLOCK, caller) if !self.is_service(caller) => {
                self.cpu_clock_reply(caller, frame.regs[A], frame.regs[B]);
            }
            (op @ (dcpu32_os_abi::CPU_LIMIT_GET | dcpu32_os_abi::CPU_LIMIT_SET), caller)
                if !self.is_service(caller) =>
            {
                self.cpu_limit_call(caller, op, frame.regs[B], frame.regs[C]);
            }
            (op @ (dcpu32_os_abi::AS_LIMIT_GET | dcpu32_os_abi::AS_LIMIT_SET), caller)
                if !self.is_service(caller) =>
            {
                let leader = self.tasks[caller].leader_slot();
                if op == dcpu32_os_abi::AS_LIMIT_SET {
                    let [soft, hard, _, _] = frame.payload();
                    if soft > hard {
                        return self.tasks[caller].error(EINVAL);
                    }
                    if hard > self.tasks[leader].address_limit[1] && !self.tasks[caller].capable(dcpu32_os_abi::capability::SYS_RESOURCE) {
                        return self.tasks[caller].error(EPERM);
                    }
                    self.tasks[leader].address_limit = [soft, hard];
                }
                let [soft, hard] = self.tasks[leader].address_limit;
                self.tasks[caller].frame.complete(0, 0, [soft, hard, 0, 0]);
            }
            (dcpu32_os_abi::CLOCK_REALTIME_US, caller) => self.tasks[caller].frame.complete(0, 0, [
                self.realtime as u32, (self.realtime >> 32) as u32,
                self.realtime_generation as u32, (self.realtime_generation >> 32) as u32,
            ]),
            (dcpu32_os_abi::CLOCK_LAST_REALTIME_CHANGE_US, caller) => self.realtime_change_reply(caller),
            (dcpu32_os_abi::CLOCK_SET_REALTIME_US, caller) => {
                self.set_realtime(caller, frame.regs[B], frame.regs[C]);
            }
            (dcpu32_os_abi::CLOCK_SLEEP_US, caller) if !self.is_service(caller) => {
                self.sleep(caller, frame.regs[A], frame.regs[B], frame.regs[C]);
            }
            (dcpu32_os_abi::sync::FUTEX, caller) => {
                self.futex(caller, frame.regs[A], frame.payload(), &mut transfer);
            }
            (process_abi::PIDFD_SIGNAL, caller) if !self.is_service(caller) => {
                let [number, info, _, _] = frame.payload();
                let target = frame.regs[A];
                if task_slot(target).is_none() {
                    self.tasks[caller].error(EINVAL);
                } else {
                    let pid = self.visible_process_id(caller, target);
                    if pid == 0 {
                        self.tasks[caller].error(ESRCH);
                    } else if info == 0 {
                        self.kill(pid as i32, number as i32, false);
                    } else {
                        self.pidfd_signal_info(caller, pid, number, info, &mut transfer);
                    }
                }
            }
            (process_abi::PIDFD_STATE, caller) => {
                let resolving = frame.regs[B] == process_abi::PIDFD_RESOLVE_CALLER;
                let target = if resolving {
                    if caller != SERVER { return self.tasks[caller].error(EPERM); }
                    let Some(viewer) = self.transaction_owner() else { return };
                    self.visible_process_slot(viewer, frame.regs[C])
                } else if caller == SERVER {
                    self.process_slot(frame.regs[A])
                } else {
                    self.visible_process_slot(caller, frame.regs[A])
                };
                if let Some(target) = target {
                    let exited = matches!(self.tasks[target].state, State::Zombie(_));
                    let endpoint = if resolving { self.tasks[target].pid } else { 0 };
                    self.tasks[caller].frame.complete(0, 0, [u32::from(exited), endpoint, 0, 0]);
                } else {
                    self.tasks[caller].error(ESRCH);
                }
            }
            (op @ (dcpu32_os_abi::sync::WAIT_WORD | dcpu32_os_abi::sync::WAIT_SEMAPHORE
                | dcpu32_os_abi::sync::WAIT_ROBUST | dcpu32_os_abi::sync::WAIT_INHERIT
                | dcpu32_os_abi::sync::WAIT_ROBUST_INHERIT), caller)
                if !self.is_service(caller) =>
            {
                self.wait_word(caller, frame.regs[A], frame.payload(), op, &mut transfer);
            }
            (dcpu32_os_abi::sync::POST_SEMAPHORE, caller) if !self.is_service(caller) => {
                self.post_semaphore(caller, frame.regs[A], frame.regs[B], &mut transfer);
            }
            (dcpu32_os_abi::sync::WAKE_WORD, caller) if !self.is_service(caller) => {
                self.wake_word(caller, frame.regs[A], frame.regs[B], None, &mut transfer);
            }
            (dcpu32_os_abi::sync::ACQUIRE_CEILING, caller) if !self.is_service(caller) => {
                self.acquire_ceiling(caller, frame.regs[A], frame.regs[B], frame.regs[C], &mut transfer);
            }
            (dcpu32_os_abi::sync::CHANGE_CEILING, caller) if !self.is_service(caller) => {
                self.change_ceiling(caller, frame.regs[A], frame.payload(), &mut transfer);
            }
            (dcpu32_os_abi::sync::RELEASE_CEILING, caller) if !self.is_service(caller) => {
                self.release_ceiling(caller, frame.regs[A], frame.payload(), &mut transfer);
            }
            (dcpu32_os_abi::sync::RELEASE_WORD, caller) if !self.is_service(caller) => {
                self.wake_word(caller, frame.regs[A], u32::MAX, Some((frame.regs[B], frame.regs[C])), &mut transfer);
            }
            (dcpu32_os_abi::sync::CURRENT_TASK_ID, caller) if !self.is_service(caller) => {
                let task = &mut self.tasks[caller];
                task.frame.complete(0, 0, [task.pid, 0, 0, 0]);
            }
            (process_abi::CURRENT_LOCAL_TID, caller) if !self.is_service(caller) => {
                let tid = self.visible_tid(caller, caller);
                self.tasks[caller].frame.complete(0, 0, [tid, 0, 0, 0]);
            }
            (process_abi::CURRENT_PROCESS_ID, caller) => {
                let id = self.visible_process_id(caller, self.tasks[caller].process_id);
                self.tasks[caller].frame.complete(0, 0, [id, 0, 0, 0]);
            }
            (dcpu32_os_abi::sync::WAIT_WORD_RELEASE, caller) if !self.is_service(caller) => {
                self.wait_word_releasing(caller, frame.regs[A], frame.regs[B], &mut transfer);
            }
            (ALARM, caller) if !self.is_service(caller) => self.set_alarm(caller, frame.regs[A]),
            (op @ (dcpu32_os_abi::TIMER_CREATE..=dcpu32_os_abi::TIMER_GETOVERRUN | dcpu32_os_abi::TIMER_WAIT), caller)
                if !self.is_service(caller) =>
            {
                self.timer_call(caller, op, frame.regs[A], frame.payload());
            }
            (WAITPID, caller) if !self.is_service(caller) => self.waitpid(frame.regs[A] as i32, frame.regs[B]),
            (dcpu32_os_abi::WAITID, caller) if !self.is_service(caller) => {
                self.waitid(frame.regs[C], frame.regs[A], frame.regs[B]);
            }
            (op @ (GETPGID | GETPPID | GETSID | SETPGID | SETSID), caller) if !self.is_service(caller) => {
                self.process_call(op, frame.regs[A], frame.regs[B]);
            }
            (dcpu32_os_abi::PRIO_GET..=dcpu32_os_abi::PRIO_ADJUST, caller)
                if !self.is_service(caller) =>
            {
                match self.priority_call(frame.regs[EX], frame.regs[A] as i32, frame.regs[B], frame.regs[C] as i32) {
                    Ok(value) => self.tasks[caller].frame.complete(0, 0, [value as u32, 0, 0, 0]),
                    Err(error) => self.tasks[caller].error(error),
                }
            }
            (SIGSUSPEND, caller) if !self.is_service(caller) => {
                self.suspend_for_signal(caller, frame.regs[A], frame.regs[B]);
            }
            (dcpu32_os_abi::signal::SIGNAL_FD_PENDING, SERVER) => self.signal_fd(frame.regs[A], frame.payload()[0], frame.payload()[1]),
            (SIGWAIT, caller) if !self.is_service(caller) => {
                self.wait_for_pending_signal(caller, frame.regs[A], false, Ok(None));
            }
            (JUMP_STATE, caller) if !self.is_service(caller) => {
                let task = &mut self.tasks[caller];
                task.frame.complete(0, 0, task.signals.jump_state());
            }
            (JUMP_RESTORE, caller) if !self.is_service(caller) => {
                self.restore_jump(caller, frame.regs[A], frame.regs[B], transfer);
            }
            (SIGWAIT_INFO, caller) if !self.is_service(caller) => {
                let [lo, hi, mode, _] = frame.payload();
                let timeout = match mode {
                    0 => Ok(None),
                    1 => Ok(Some(u64::from(lo) | (u64::from(hi) << 32))),
                    _ => Err(EINVAL),
                };
                self.wait_for_pending_signal(caller, frame.regs[A], true, timeout);
            }
            (KILL, caller) if !self.is_service(caller) => {
                self.kill(frame.regs[A] as i32, frame.regs[B] as i32, false);
            }
            (dcpu32_os_abi::signal::KILL_GROUP_OTHERS, caller) if !self.is_service(caller) => {
                self.kill(0, frame.regs[B] as i32, true);
            }
            (op @ (SIGACTION | SIGMASK | SIGPENDING | SIGQUEUE | THREAD_KILL | SIGRAISE | SIGRETURN | SIGALTSTACK | AIO_SIGNAL), caller)
                if !self.is_service(caller) =>
            {
                self.signal_call(op, frame.regs[A], frame.payload());
            }
            _ => self.tasks[self.current].fail(),
        }
    }

    fn restore_jump(
        &mut self, caller: usize, address: u32, value: u32,
        mut transfer: impl FnMut(BufferOperation<'_>) -> Result<(), u32>,
    ) {
        let task = &mut self.tasks[caller];
        if address == 0 {
            return task.error(EFAULT);
        }
        let mut bytes = [0; JUMP_WORDS * 4];
        if let Err(errno) = transfer(BufferOperation::ReadUser {
            root: task.frame.root, address, output: &mut bytes,
        }) {
            return task.error(errno);
        }
        let [i, j, r8, r9, r10, tp, pc, sp, depth, mask, restore_mask] =
            core::array::from_fn(|word| u32::from_le_bytes(bytes[word * 4..word * 4 + 4].try_into().unwrap()));
        if pc & 3 != 0 || sp & 15 != 0 {
            return task.error(EINVAL);
        }
        if let Err(errno) = task.signals.jump_to(depth as usize, (restore_mask != 0).then_some(mask)) {
            return task.error(errno);
        }
        task.frame.regs[6..=10].copy_from_slice(&[i, j, r8, r9, r10]);
        task.frame.regs[13..=SP].copy_from_slice(&[tp, pc, sp]);
        task.frame.regs[EX] = 0;
        task.frame.regs[A] = if value == 0 { 1 } else { value };
        task.frame.pc = pc;
    }
}

fn backend_slots(services: u32) -> impl Iterator<Item = usize> {
    [
        (services & BOOT_ARCHIVE != 0).then_some(ARCHIVE_SLOT),
        (services & BOOT_GRAPHICS != 0).then_some(GRAPHICS_SLOT),
        network_slot(services),
    ].into_iter().flatten()
}

fn backend_enabled(services: u32, slot: usize) -> bool {
    network_slot(services) == Some(slot)
        || (slot == ARCHIVE_SLOT && services & BOOT_ARCHIVE != 0)
        || (slot == GRAPHICS_SLOT && services & BOOT_GRAPHICS != 0)
}

#[cfg(test)]
mod tests;
