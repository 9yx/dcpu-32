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
pub use round::CpuAffinity;
mod timing;
mod profile;
mod cgroup;
mod cancellation;
mod capability;
mod seccomp;
mod seccomp_filter;
mod seccomp_notify;
mod clock;
pub use clock::DispatchTimer;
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BufferCopy {
    pub source_root: u32,
    pub source: u32,
    pub destination_root: u32,
    pub destination: u32,
    pub len: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VmRequest {
    pub root: u32,
    pub operation: u32,
    pub address: u32,
    pub length: u32,
    pub protection: u32,
    pub flags: u32,
    pub destination: u32,
    pub address_limit: u32,
    pub backing: Option<MappingBacking>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MappingBacking {
    pub root: u32,
    pub staging: u32,
    pub lease: u32,
    pub bytes: u32,
    pub offset: u64,
    pub max_write: bool,
}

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
    pending: [usize; MAX_TASKS],
    pending_count: usize,
    exited: [u32; MAX_TASKS],
    thread_exit_process: [u32; MAX_TASKS],
    released_mappings: [u64; vm::MAPPING_BANKS],
    mapped_write_notice: bool,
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
    // The POSIX task can wait for a backend while it owns an app's call.
    reply_owner: [Option<usize>; MAX_TASKS],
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
            pending: [0; MAX_TASKS],
            pending_count: 0,
            exited: [0; MAX_TASKS],
            thread_exit_process: [0; MAX_TASKS],
            released_mappings: [0; vm::MAPPING_BANKS],
            mapped_write_notice: false,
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
            reply_owner: [None; MAX_TASKS],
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
        if slot == SERVER || self.reply_owner[SERVER] == Some(slot) {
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
        if let Some(caller) = self.reply_owner[dead].take() {
            self.restore_exchange_mask(caller);
            self.tasks[caller].error(if dead == SERVER { 0 } else { ESRCH });
        }
        for owner in &mut self.reply_owner {
            if *owner == Some(dead) {
                *owner = None;
            }
        }
        for index in (0..self.pending_count).rev() {
            let caller = self.pending[index];
            if caller == dead || self.tasks[caller].frame.call_target() == pid {
                self.remove_pending(index);
                if caller != dead {
                    self.restore_exchange_mask(caller);
                    self.tasks[caller].error(if dead == SERVER { 0 } else { ESRCH });
                }
            }
        }
    }

    fn transaction_owner(&mut self) -> Option<usize> {
        let server = self.current;
        let owner = self.reply_owner[server].filter(|&slot| {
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
                self.reply_owner[SERVER].map_or(0, |owner| self.tasks[owner].process_id)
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
        self.reply_owner[server] = Some(caller);
    }

    fn call(&mut self, server: usize, caller: usize) {
        match self.tasks[server].state {
            State::Dead => self.tasks[caller].error(if server == SERVER { 0 } else { ESRCH }),
            State::Receiving(_) => self.deliver(server, caller),
            _ => {
                // Each queued caller is asleep, so it cannot enqueue twice.
                self.pending[self.pending_count] = caller;
                self.pending_count += 1;
                self.tasks[caller].state = State::Sending;
            }
        }
    }

    fn remove_pending(&mut self, index: usize) {
        self.pending.copy_within(index + 1..self.pending_count, index);
        self.pending_count -= 1;
    }

    fn wake_posix_receiver(&mut self) {
        if let State::Receiving(mode @ Receive::Events { .. }) =
            self.tasks[SERVER].state
        {
            self.receive(SERVER, mode);
        }
    }

    pub fn notify_mapping_events(&mut self, leases: [u64; vm::MAPPING_BANKS], writes: bool) {
        if leases.iter().any(|&mask| mask != 0) || writes {
            for (pending, mask) in self.released_mappings.iter_mut().zip(leases) {
                *pending |= mask;
            }
            self.mapped_write_notice |= writes;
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
        if self.reply_owner[server].is_some() {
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
            if let Some(bank) = self.released_mappings.iter().position(|&mask| mask != 0) {
                let leases = core::mem::take(&mut self.released_mappings[bank]);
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
            if core::mem::take(&mut self.mapped_write_notice) {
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
            let pending = &self.pending[..self.pending_count];
            let admission = if server == SERVER { self.sporadic_admission() } else { None };
            admission.and_then(|slot| pending.iter().position(|&caller| caller == slot))
                .or_else(|| pending.iter().position(|&caller| self.tasks[caller].frame.call_target() == pid))
        };
        if let Some(index) = caller {
            let caller = self.pending[index];
            self.remove_pending(index);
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
            && (self.reply_owner[server] != Some(slot) || client.state != State::AwaitingReply)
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
        self.reply_owner[server] = None;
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
        self.reply_owner[SERVER].filter(|&slot| {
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
            self.reply_owner[SERVER] = None;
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
                        let index = (lease - 1) as usize;
                        self.released_mappings[index / 64] &= !(1 << (index % 64));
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
                            self.reply_owner[SERVER].map_or(0, |owner| self.tasks[owner].process_id)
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
            (4, SERVER) if self.reply_owner[SERVER].is_some() => {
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
mod tests {
    use super::*;

    fn boot() -> Kernel {
        let mut kernel = Kernel::new();
        kernel.start(&[[0x2000, 0x400000, 0x7000], [0x3000, 0x400000, 0x8000]], 0);
        kernel
    }

    fn syscall(kernel: &mut Kernel, operation: u32, address: u32, words: [u32; 4]) {
        let mut frame = kernel.tasks[kernel.current].frame;
        frame.complete(operation, address, words);
        frame.pc += 4;
        kernel.trap(
            frame,
            // Mock newly allocated fork roots outside the boot and exec fixtures.
            |_, slot| Ok(0x10_0000 + (slot as u32) * vm::PAGE_SIZE),
            |_| unreachable!(),
            |_| unreachable!(),
        );
    }

    fn boot_four() -> Kernel {
        boot_four_with_archive(false)
    }

    #[test]
    fn thread_start_checks_the_request_before_publishing_a_shared_address_space() {
        use dcpu32_os_abi::{process::START_CALLER_THREAD, signal::{signal_bit, SIGUSR1, SIG_BLOCK}};
        let mut kernel = boot();
        let mask = signal_bit(SIGUSR1).unwrap();
        run(&mut kernel, CLIENT, SIGMASK, SIG_BLOCK, [mask, 1, 0, 0]);
        run(&mut kernel, CLIENT, SIGRAISE, SIGUSR1 as u32, [0; 4]);
        let start = [0x402000, 0x9000, 0x1234, process_abi::START_DETACHED];
        run(&mut kernel, CLIENT, START_CALLER_THREAD, 1, start);
        assert_eq!(kernel.tasks[CLIENT].frame.regs[EX], u32::MAX);
        run(&mut kernel, CLIENT, 1, SERVER_PID, [0; 4]);
        run(&mut kernel, SERVER, 2, 0, [0; 4]);
        run(&mut kernel, SERVER, START_CALLER_THREAD, 3, start);
        assert_eq!(kernel.tasks[SERVER].frame.regs[B], EINVAL);
        run(&mut kernel, SERVER, START_CALLER_THREAD, 1, [0x402000, 0x9001, 0, 0]);
        assert_eq!(kernel.tasks[SERVER].frame.regs[B], EINVAL);
        run(&mut kernel, SERVER, START_CALLER_THREAD, 1, [start[0], start[1], start[2], 67 << process_abi::START_SCHEDULING_SHIFT]);
        assert_eq!(kernel.tasks[SERVER].frame.regs[B], EINVAL);
        for top in [0x9000, vm::START + 16, vm::END + vm::PAGE_SIZE, 0xfffffff0] {
            run(&mut kernel, SERVER, START_CALLER_THREAD, 1, [start[0], top, 0, 1 << process_abi::START_STACK_PAGES_SHIFT]);
            assert_eq!(kernel.tasks[SERVER].frame.regs[B], EINVAL);
        }
        assert_eq!(kernel.slot_end, 2);
        for fail in [true, false] {
            kernel.current = SERVER;
            let mut frame = kernel.tasks[SERVER].frame;
            frame.complete(START_CALLER_THREAD, 1, start);
            kernel.trap(frame, |_, _| unreachable!(), |_| unreachable!(), |op| {
                let BufferOperation::WriteUser { root, address, bytes } = op else { unreachable!() };
                assert_eq!((root, address, bytes), (0x2000, 0x8fe0, &[0; 32][..]));
                if fail { Err(EFAULT) } else { Ok(()) }
            });
            if fail {
                assert_eq!(kernel.tasks[SERVER].frame.regs[B], EFAULT);
                assert_eq!(kernel.tasks[CLIENT].state, State::AwaitingReply);
                assert_eq!(kernel.slot_end, 2);
            }
        }
        assert_eq!(kernel.tasks[CLIENT].frame.payload(), [0, 3, 0, 0]);
        let thread = &kernel.tasks[2];
        assert!(thread.join == JoinStatus::Detached);
        assert_eq!((thread.pid, thread.process_id, thread.frame.root), (3, 1, 0x2000));
        assert_eq!((thread.frame.pc, thread.frame.regs[A], thread.frame.regs[SP], thread.frame.regs[TP]),
                   (0x402000, 0x1234, 0x8fe0, 0x8ff0));
        run(&mut kernel, 2, SIGMASK, 0, [0; 4]);
        assert_eq!(kernel.tasks[2].frame.regs[B], mask);
        run(&mut kernel, 2, SIGPENDING, 0, [0; 4]);
        assert_eq!(kernel.tasks[2].frame.regs[B], 0);
        run(&mut kernel, CLIENT, SIGPENDING, 0, [0; 4]);
        assert_eq!(kernel.tasks[CLIENT].frame.regs[B], mask);
        run(&mut kernel, SERVER, START_CALLER_THREAD, 1, start);
        assert_eq!(kernel.tasks[SERVER].frame.regs[B], EINVAL);
    }

    #[test]
    fn sporadic_start_reads_the_caller_record_before_publishing_the_thread() {
        use dcpu32_os_abi::process::{SporadicParams, SporadicThreadStart, START_CALLER_THREAD};

        let mut kernel = boot();
        run(&mut kernel, CLIENT, 1, SERVER_PID, [0; 4]);
        run(&mut kernel, SERVER, 2, 0, [0; 4]);
        let flags = process_abi::START_SCHEDULING_SPORADIC << process_abi::START_SCHEDULING_SHIFT;
        let start = SporadicThreadStart {
            priority: 12,
            params: SporadicParams { low_priority: 2, max_replenishments: 2, budget_us: 25, period_us: 100 },
        };
        for error in [EFAULT, EINVAL, 0] {
            kernel.current = SERVER;
            let mut frame = kernel.tasks[SERVER].frame;
            frame.complete(START_CALLER_THREAD, 1, [0x402000, 0x9000, 0x1234, flags]);
            let mut read = false;
            kernel.trap(frame, |_, _| unreachable!(), |_| unreachable!(), |op| match op {
                BufferOperation::ReadUser { root, address, output } => {
                    assert_eq!((root, address, output.len()), (0x2000, 0x8fe0, SporadicThreadStart::BYTES));
                    if error == EFAULT { return Err(error); }
                    let mut record = start;
                    if error == EINVAL { record.params.budget_us = 101; }
                    output.copy_from_slice(&record.encode());
                    read = true;
                    Ok(())
                }
                BufferOperation::WriteUser { root, address, bytes } => {
                    assert!(read && error == 0);
                    assert_eq!((root, address, bytes), (0x2000, 0x8fe0, &[0; 32][..]));
                    Ok(())
                }
                _ => unreachable!(),
            });
            if error != 0 {
                assert_eq!(kernel.tasks[SERVER].frame.regs[B], error);
                assert_eq!(kernel.tasks[CLIENT].state, State::AwaitingReply);
                assert_eq!(kernel.slot_end, 2);
            }
        }
        assert_eq!(kernel.current, 2);
        assert_eq!(kernel.tasks[2].scheduling.policy, process_abi::SCHED_SPORADIC);
        assert_eq!(kernel.tasks[2].scheduling.priority, 12);
        assert_eq!(kernel.tasks[2].scheduling.sporadic_params(), Some(start.params));
        assert_eq!(kernel.dispatch_quantum(), 25);
        assert_eq!(kernel.tasks[CLIENT].frame.payload(), [0, 3, 0, 0]);
    }

    #[test]
    fn process_identity_is_shared_and_task_identity_remains_distinct() {
        let mut kernel = boot();
        let parent = kernel.tasks[CLIENT].pid;
        let (sibling, sibling_id) = fork(&mut kernel, CLIENT);
        run(&mut kernel, sibling, process_abi::CURRENT_PROCESS_ID, 0, [0; 4]);
        assert_eq!(kernel.tasks[sibling].frame.payload(), [sibling_id, 0, 0, 0]);

        // Model a second scheduled context within the same process.
        kernel.tasks[sibling].process_id = parent;
        kernel.tasks[sibling].frame.root = kernel.tasks[CLIENT].frame.root;
        for (slot, tid) in [(CLIENT, parent), (sibling, sibling_id)] {
            run(&mut kernel, slot, process_abi::CURRENT_PROCESS_ID, u32::MAX, [u32::MAX; 4]);
            assert_eq!(kernel.tasks[slot].frame.regs[EX], 0);
            assert_eq!(kernel.tasks[slot].frame.payload(), [parent, 0, 0, 0]);
            run(&mut kernel, slot, dcpu32_os_abi::sync::CURRENT_TASK_ID, 0, [0; 4]);
            assert_eq!(kernel.tasks[slot].frame.regs[EX], 0);
            assert_eq!(kernel.tasks[slot].frame.payload(), [tid, 0, 0, 0]);
        }
        let (child, child_id) = fork(&mut kernel, sibling);
        assert_eq!(kernel.tasks[child].parent, parent);
        assert_eq!(kernel.tasks[child].process_id, child_id);
    }

    #[test]
    fn fork_from_a_worker_inherits_the_fifo_or_round_robin_process_policy() {
        use process_abi::{SCHED_FIFO, SCHED_RR};

        for (process, worker) in [(SCHED_FIFO, SCHED_RR), (SCHED_RR, SCHED_FIFO)] {
            let mut kernel = boot();
            let (sibling, _) = fork(&mut kernel, CLIENT);
            kernel.tasks[sibling].process_id = kernel.tasks[CLIENT].pid;
            kernel.tasks[sibling].frame.root = kernel.tasks[CLIENT].frame.root;
            kernel.set_scheduling(CLIENT, Scheduling::new(process, 10).unwrap(), false);
            kernel.set_scheduling(sibling, Scheduling::new(worker, 7).unwrap(), false);

            let (child, _) = fork(&mut kernel, sibling);

            assert_eq!(kernel.tasks[child].scheduling.policy, process);
            assert_eq!(kernel.tasks[child].scheduling.priority, 10);
            assert_eq!(kernel.tasks[sibling].scheduling.policy, worker);
            assert_eq!(kernel.tasks[sibling].scheduling.priority, 7);
        }
    }

    #[test]
    fn process_event_receive_attests_pid_but_replies_still_target_the_sending_task() {
        let mut kernel = boot();
        let process = kernel.tasks[CLIENT].pid;
        let (sibling, endpoint) = fork(&mut kernel, CLIENT);
        kernel.tasks[sibling].process_id = process;
        let request = [11, u32::MAX, 33, 44];
        for receive_first in [false, true] {
            if receive_first {
                run(&mut kernel, SERVER, process_abi::RECEIVE_PROCESS_EVENT, 0, [0; 4]);
                run(&mut kernel, sibling, 1, SERVER_PID, request);
            } else {
                run(&mut kernel, sibling, 1, SERVER_PID, request);
                run(&mut kernel, SERVER, process_abi::RECEIVE_PROCESS_EVENT, 0, [0; 4]);
            }
            assert_eq!(kernel.tasks[SERVER].frame.regs[EX], process);
            assert_eq!(kernel.tasks[SERVER].frame.regs[A], endpoint);
            assert_eq!(kernel.tasks[SERVER].frame.payload(), request);
            run(&mut kernel, SERVER, 3, process, [0; 4]);
            assert_eq!(kernel.tasks[SERVER].frame.regs[EX], u32::MAX);
            assert_eq!(kernel.tasks[sibling].state, State::AwaitingReply);
            run(&mut kernel, SERVER, 3, endpoint, [0, 123, 0, 0]);
            assert_eq!(kernel.tasks[sibling].frame.payload(), [0, 123, 0, 0]);
        }
        run(&mut kernel, sibling, 1, SERVER_PID, request);
        run(&mut kernel, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        assert_eq!(kernel.tasks[SERVER].frame.regs[EX], 0);
        assert_eq!(kernel.tasks[SERVER].frame.regs[A], endpoint);
    }

    #[test]
    fn original_arguments_follow_the_committed_image_and_credentials() {
        let mut kernel = boot();
        let uid = UserIds { real: 1000, effective: 1000, saved: 1000 };
        kernel.tasks[CLIENT].user_ids = uid;
        let (child, pid) = fork(&mut kernel, CLIENT);
        let arguments = LaunchArguments::capture(b"command\0original\0");
        let old = LaunchArguments::capture(b"previous\0");
        kernel.arguments[child] = ProcessArguments { launch: old, owner: Some(1000) };
        run(&mut kernel, child, 1, SERVER_PID, [88; 4]);
        run(&mut kernel, SERVER, 2, 0, [0; 4]);
        exec(&mut kernel, pid, |_| Ok(ExecImage { arguments, ..NEW_IMAGE }));
        kernel.read_process_arguments(CLIENT, pid, 0x4000, 256, &mut |op| {
            let BufferOperation::WriteUser { root, address, bytes } = op else { unreachable!() };
            assert_eq!((root, address, bytes), (0x2000, 0x4000, old.as_bytes()));
            Ok(())
        });
        assert_eq!(kernel.tasks[CLIENT].frame.payload(), [9, 0, 0, 0]);
        run(&mut kernel, SERVER, REPLY_UIDS, pid, [1000, 0, 0, 0]);
        assert_eq!(kernel.arguments[child].launch, arguments);
        assert_eq!(kernel.arguments[child].owner, None);
        kernel.tasks[child].user_ids = uid; // Permanently drop the exec-time privilege.
        kernel.read_process_arguments(CLIENT, pid, 0x4000, 256, &mut |_| unreachable!());
        assert_eq!(kernel.tasks[CLIENT].frame.payload()[0], ESRCH);
        kernel.read_process_arguments(child, pid, 0x6000, 7, &mut |op| {
            let BufferOperation::WriteUser { root, address, bytes } = op else { unreachable!() };
            assert_eq!((root, address, bytes), (NEW_IMAGE.root, 0x6000, &b"command"[..]));
            Ok(())
        });
        assert_eq!(kernel.tasks[child].frame.payload()[0], 7);
        let (grandchild, grandchild_pid) = fork(&mut kernel, child);
        assert_eq!(kernel.arguments[grandchild].launch, arguments);
        assert_eq!(kernel.arguments[grandchild].owner, None);
        kernel.tasks[CLIENT].user_ids = UserIds::ROOT;
        kernel.read_process_arguments(CLIENT, grandchild_pid + MAX_TASKS as u32, 0x4000, 256, &mut |_| unreachable!());
        assert_eq!(kernel.tasks[CLIENT].frame.payload()[0], ESRCH);
        run(&mut kernel, grandchild, 0, 0, [0; 4]);
        kernel.read_process_arguments(CLIENT, grandchild_pid, 0x4000, 256, &mut |_| unreachable!());
        assert_eq!(kernel.tasks[CLIENT].frame.payload()[0], 0);
    }

    #[test]
    fn process_start_time_survives_clock_steps_and_exec() {
        use dcpu32_os_abi::{CLOCK_SET_REALTIME_US, process::{ProcessStatus, SNAPSHOT_WITH_START_TIME, START_TIME_RECORD_BYTES}};

        let mut kernel = boot();
        let boot_time = 5u64 << 32;
        kernel.init_realtime(boot_time);
        kernel.sample_clock(1234);
        let (child, pid) = fork(&mut kernel, CLIENT);
        run(&mut kernel, CLIENT, CLOCK_SET_REALTIME_US, 0, [42, 3, 0, 0]);
        let fork_time = (3u64 << 32) + 42;
        let (_, younger) = fork(&mut kernel, CLIENT);
        run(&mut kernel, child, 1, SERVER_PID, [88; 4]);
        run(&mut kernel, SERVER, 2, 0, [0; 4]);
        exec(&mut kernel, pid, |_| Ok(NEW_IMAGE));
        run(&mut kernel, SERVER, 3, pid, [0; 4]);

        kernel.snapshot_processes(CLIENT, 0x4000, 3, SNAPSHOT_WITH_START_TIME, &mut |operation| {
            let BufferOperation::WriteUser { root, address, bytes } = operation else {
                unreachable!("start-time snapshot must not traverse page tables")
            };
            assert_eq!((root, address, bytes.len()), (0x2000, 0x4000, 3 * START_TIME_RECORD_BYTES));
            for (encoded, (pid, expected_time)) in bytes.chunks_exact(START_TIME_RECORD_BYTES)
                .zip([(1, boot_time), (pid, boot_time + 1234), (younger, fork_time)])
            {
                let row = ProcessStatus::decode_start_time(encoded.try_into().unwrap());
                assert_eq!((row.pid, row.started_realtime_us, row.virtual_kib), (pid, Some(expected_time), None));
            }
            Ok(())
        });
        assert_eq!(kernel.tasks[CLIENT].frame.payload(), [3, START_TIME_RECORD_BYTES as u32, 0, 0]);
    }

    #[test]
    fn long_snapshot_captures_wait_channels_and_counts_only_live_address_spaces() {
        use dcpu32_os_abi::process::{
            ProcessDetail, ProcessStatus, WaitChannel, FLAG_ADOPTED, FLAG_EXECUTED, FLAG_STOPPED,
            LONG_RECORD_BYTES, SNAPSHOT_LONG,
        };
        let mut kernel = boot_four_with_archive(true);
        kernel.init_realtime(1_234_567_890);
        kernel.tasks[3].executed = true;
        kernel.tasks[3].adopted = true;
        for (state, stopped, wait) in [
            (State::WaitingChild(WaitTarget::All, 0), false, WaitChannel::Child),
            (State::Sleeping, true, WaitChannel::Stop),
            (State::Sleeping, false, WaitChannel::Timer),
            (State::Zombie(ChildStatus::Exited(0)), false, WaitChannel::None),
        ] {
            kernel.tasks[3].state = state;
            kernel.tasks[3].stopped = stopped;
            let zombie = matches!(state, State::Zombie(_));
            let mut scans = 0;
            kernel.snapshot_processes(CLIENT, 0x6000, 2, SNAPSHOT_LONG, &mut |operation| {
                match operation {
                    BufferOperation::CountUserPages { root, output } => {
                        assert!(root == 0x2000 || (!zombie && root == 0x5000));
                        scans += 1;
                        *output = 17;
                    }
                    BufferOperation::WriteUser { root, address, bytes } => {
                        assert_eq!((root, address, bytes.len()), (0x2000, 0x6000, 2 * LONG_RECORD_BYTES));
                        let caller = ProcessStatus::decode_long(bytes[..LONG_RECORD_BYTES].try_into().unwrap());
                        let child = ProcessStatus::decode_long(bytes[LONG_RECORD_BYTES..].try_into().unwrap());
                        assert_eq!(caller.detail.unwrap().wait, WaitChannel::None);
                        let flags = FLAG_EXECUTED | FLAG_ADOPTED | if stopped { FLAG_STOPPED } else { 0 };
                        assert_eq!(child.detail, Some(ProcessDetail { flags, wait }));
                        assert_eq!(child.virtual_kib, Some(if zombie { 0 } else { 68 }));
                        assert_eq!(child.started_realtime_us, Some(1_234_567_890));
                    }
                    _ => unreachable!(),
                }
                Ok(())
            });
            assert_eq!(scans, if zombie { 1 } else { 2 });
            assert_eq!(kernel.tasks[CLIENT].frame.payload(), [2, LONG_RECORD_BYTES as u32, 0, 0]);
        }
    }

    #[test]
    fn process_snapshot_copies_only_visible_records_to_the_callers_root() {
        use dcpu32_os_abi::process::{
            ProcessStatus, LEGACY_RECORD_BYTES, MEMORY_RECORD_BYTES, RECORD_BYTES,
            SNAPSHOT_WITH_GROUPS, SNAPSHOT_WITH_MEMORY,
        };

        let mut kernel = boot_four_with_archive(true);
        let uid = UserIds { real: 1000, effective: 1000, saved: 1000 };
        kernel.tasks[CLIENT].user_ids = uid;
        kernel.tasks[ARCHIVE_SLOT].user_ids = uid;
        kernel.tasks[3].user_ids = uid;
        kernel.tasks[3].group_ids = [7, 8, 8];
        kernel.tasks[3].nice = 9;
        kernel.tasks[3].started_us = 1_000;
        kernel.clock_elapsed = 2_000;
        kernel.snapshot_processes(CLIENT, 0x4000, 1, SNAPSHOT_WITH_GROUPS, &mut |_| unreachable!("partial snapshot"));
        assert_eq!(kernel.tasks[CLIENT].frame.regs[EX], u32::MAX);
        kernel.snapshot_processes(CLIENT, 0x4000, 2, SNAPSHOT_WITH_GROUPS, &mut |operation| {
            let BufferOperation::WriteUser { root, address, bytes } = operation else {
                unreachable!()
            };
            assert_eq!((root, address, bytes.len()), (0x2000, 0x4000, 2 * RECORD_BYTES));
            let first = ProcessStatus::decode(bytes[..RECORD_BYTES].try_into().unwrap());
            let other = ProcessStatus::decode(bytes[RECORD_BYTES..].try_into().unwrap());
            assert_eq!((first.pid, other.pid, other.nice, other.elapsed_us), (1, 4, 9, 1_000));
            assert_eq!((other.gid, other.egid), (7, 8));
            assert_eq!(other.virtual_kib, None);
            Ok(())
        });
        assert_eq!(kernel.tasks[CLIENT].frame.payload(), [2, RECORD_BYTES as u32, 0, 0]);
        kernel.snapshot_processes(CLIENT, 0x4000, 2, 0, &mut |operation| {
            let BufferOperation::WriteUser { bytes, .. } = operation else { unreachable!() };
            assert_eq!(bytes.len(), 2 * LEGACY_RECORD_BYTES);
            assert_eq!(&bytes[LEGACY_RECORD_BYTES..LEGACY_RECORD_BYTES + 4], &4u32.to_le_bytes());
            Ok(())
        });
        assert_eq!(kernel.tasks[CLIENT].frame.payload(), [2, 0, 0, 0]);
        kernel.tasks[3].state = State::Zombie(ChildStatus::Exited(0));
        kernel.tasks[3].frame.root = 0;
        let mut scans = 0;
        kernel.snapshot_processes(CLIENT, 0x4000, 2, SNAPSHOT_WITH_MEMORY, &mut |operation| {
            match operation {
                BufferOperation::CountUserPages { root, output } => {
                    assert_eq!(root, 0x2000);
                    *output = 21;
                    scans += 1;
                }
                BufferOperation::WriteUser { bytes, .. } => {
                    assert_eq!(bytes.len(), 2 * MEMORY_RECORD_BYTES);
                    let caller = ProcessStatus::decode_memory(bytes[..MEMORY_RECORD_BYTES].try_into().unwrap());
                    let zombie = ProcessStatus::decode_memory(bytes[MEMORY_RECORD_BYTES..].try_into().unwrap());
                    assert_eq!((caller.virtual_kib, zombie.virtual_kib), (Some(84), Some(0)));
                }
                _ => unreachable!(),
            }
            Ok(())
        });
        assert_eq!(scans, 1);
        assert_eq!(kernel.tasks[CLIENT].frame.payload(), [2, MEMORY_RECORD_BYTES as u32, 0, 0]);
    }

    fn boot_four_with_archive(archive: bool) -> Kernel {
        boot_four_with_services(if archive { BOOT_ARCHIVE } else { 0 })
    }

    fn boot_four_with_services(services: u32) -> Kernel {
        let mut kernel = boot();
        kernel.start(&[
            [0x2000, 0x400000, 0x7000],
            [0x3000, 0x400000, 0x8000],
            [0x4000, 0x400000, 0x9000],
            [0x5000, 0x400000, 0xa000],
        ], services);
        kernel
    }

    #[test]
    fn borrowed_page_usage_is_private_to_the_posix_service() {
        let mut kernel = boot_four_with_services(BOOT_ARCHIVE | BOOT_GRAPHICS);
        for slot in [CLIENT, GRAPHICS_SLOT, ARCHIVE_SLOT] {
            run(&mut kernel, slot, vm::BORROWED_PAGE_USAGE, 0, [1, 0, 0, 0]);
            assert_eq!(kernel.tasks[slot].frame.regs[EX], u32::MAX);
            assert_eq!(kernel.tasks[slot].frame.payload()[0], EPERM);
        }
        kernel.current = SERVER;
        let mut frame = kernel.tasks[SERVER].frame;
        frame.complete(vm::BORROWED_PAGE_USAGE, 0, [2, 64, 0, 0]);
        let root = kernel.tasks[CLIENT].frame.root;
        kernel.trap(frame, |_, _| unreachable!(), |_| unreachable!(), |op| {
            let BufferOperation::BorrowedPageUsage { lease, first, roots, output } = op else { panic!("unexpected VM request"); };
            assert_eq!(lease, 2);
            assert_eq!(first, 64);
            assert!(roots.contains(&root));
            *output = (1 << 63) | 2;
            Ok(())
        });
        assert_eq!(kernel.tasks[SERVER].frame.regs[EX], 0);
        assert_eq!(kernel.tasks[SERVER].frame.payload(), [2, 1 << 31, 0, 0]);
    }

    #[test]
    fn only_device_tree_services_can_allocate_contiguous_ram() {
        let mut kernel = boot_four_with_services(BOOT_ARCHIVE | BOOT_GRAPHICS);
        let args = [vm::PAGE_SIZE, 0, 0, 0];
        for slot in [CLIENT, ARCHIVE_SLOT] {
            run(&mut kernel, slot, vm::ALLOC_CONTIGUOUS, 0, args);
            assert_eq!(kernel.tasks[slot].frame.regs[EX], u32::MAX);
            assert_eq!(kernel.tasks[slot].frame.payload()[0], EPERM);
        }
        for slot in [SERVER, GRAPHICS_SLOT] {
            kernel.current = slot;
            let mut frame = kernel.tasks[slot].frame;
            frame.complete(vm::ALLOC_CONTIGUOUS, 0, args);
            kernel.syscall_trap(frame, |_, _| unreachable!(), |_| unreachable!(), |_| unreachable!(), |r| {
                assert_eq!((r.root, r.operation, r.address, r.length),
                           (frame.root, vm::ALLOC_CONTIGUOUS, 0, vm::PAGE_SIZE));
                Ok(vm::START)
            });
            assert_eq!(kernel.tasks[slot].frame.regs[EX], 0);
            assert_eq!(kernel.tasks[slot].frame.payload(), [vm::START, 0, 0, 0]);
        }
        kernel.services &= !BOOT_GRAPHICS;
        run(&mut kernel, GRAPHICS_SLOT, vm::ALLOC_CONTIGUOUS, 0, args);
        assert_eq!(kernel.tasks[GRAPHICS_SLOT].frame.payload()[0], EPERM);
    }

    #[test]
    fn only_the_enabled_graphics_service_can_request_dma_pages() {
        let mut kernel = boot_four_with_services(BOOT_ARCHIVE | BOOT_GRAPHICS);
        let args = [vm::PAGE_SIZE, 0, 0, 0];
        for slot in [CLIENT, SERVER, ARCHIVE_SLOT] {
            run(&mut kernel, slot, vm::DMA_MAP, vm::GPU_DMA_START, args);
            assert_eq!(kernel.tasks[slot].frame.payload()[0], EPERM);
        }
        kernel.current = GRAPHICS_SLOT;
        let mut frame = kernel.tasks[GRAPHICS_SLOT].frame;
        frame.complete(vm::DMA_MAP, vm::GPU_DMA_START, args);
        kernel.syscall_trap(frame, |_, _| unreachable!(), |_| unreachable!(), |_| unreachable!(), |r| {
            assert_eq!((r.root, r.operation, r.address, r.length),
                       (frame.root, vm::DMA_MAP, vm::GPU_DMA_START, vm::PAGE_SIZE));
            Ok(vm::START)
        });
        assert_eq!(kernel.tasks[GRAPHICS_SLOT].frame.payload()[0], vm::START);
        kernel.services &= !BOOT_GRAPHICS;
        run(&mut kernel, GRAPHICS_SLOT, vm::DMA_MAP, vm::GPU_DMA_START, args);
        assert_eq!(kernel.tasks[GRAPHICS_SLOT].frame.payload()[0], EPERM);
    }

    #[test]
    fn dma_requests_cannot_cross_device_windows_or_service_boundaries() {
        let mut kernel = boot_four_with_services(BOOT_ARCHIVE | BOOT_GRAPHICS);
        for (slot, start, length) in [
            (SERVER, vm::BLK_DMA_START, vm::PAGE_SIZE),
            (ARCHIVE_SLOT, vm::INPUT_DMA_START, vm::PAGE_SIZE),
            (GRAPHICS_SLOT, vm::P9_DMA_START, vm::PAGE_SIZE),
            (CLIENT, vm::NET_DMA_START, vm::PAGE_SIZE),
            (ARCHIVE_SLOT, vm::BLK_DMA_END - vm::PAGE_SIZE, 2 * vm::PAGE_SIZE),
            (GRAPHICS_SLOT, vm::INPUT_DMA_START, u32::MAX),
        ] {
            run(&mut kernel, slot, vm::DMA_MAP, start, [length, 0, 0, 0]);
            assert_eq!(kernel.tasks[slot].frame.payload()[0], EPERM);
        }
    }

    #[test]
    fn file_mapping_lease_publication_requires_the_current_posix_transaction() {
        let mut kernel = boot();
        let encoded = [vm::START | vm::PROT_READ, vm::PAGE_SIZE, 1, 1];
        run(&mut kernel, CLIENT, vm::PUBLISH_FILE_CALLER, 1, encoded);
        assert_eq!(kernel.tasks[CLIENT].frame.regs[EX], u32::MAX);
        run(&mut kernel, SERVER, vm::PUBLISH_FILE_CALLER, 1, encoded);
        assert_eq!(kernel.tasks[SERVER].frame.payload()[0], EINVAL);
        run(&mut kernel, CLIENT, vm::PUBLISH_PRIVATE, vm::START, [vm::PAGE_SIZE, vm::PROT_READ, 1, 1]);
        assert_eq!(kernel.tasks[CLIENT].frame.payload()[0], EINVAL);

        run(&mut kernel, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        let mut released = [0; vm::MAPPING_BANKS];
        released[0] = (1 << 63) | 1;
        released[vm::MAPPING_BANKS - 1] = 1 << 63;
        kernel.notify_mapping_events(released, true);
        assert_eq!(kernel.tasks[SERVER].frame.payload(), [1, EVENT_FILE_MAPPING_RELEASE, 1 << 31, 0]);
        run(&mut kernel, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        assert_eq!(kernel.tasks[SERVER].frame.payload(), [
            0, EVENT_FILE_MAPPING_RELEASE, 1 << 31, vm::MAPPING_BANKS as u32 - 1,
        ]);
        run(&mut kernel, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        assert_eq!(kernel.tasks[SERVER].frame.payload(), [0, EVENT_FILE_MAPPING_WRITE, 0, 0]);
    }

    #[test]
    fn shared_mapping_revives_a_lease_before_its_release_is_delivered() {
        let mut kernel = boot();
        let lease = 7;
        let released = 1 << (lease - 1);
        run(&mut kernel, CLIENT, vm::MAP_SHARED_CALLER, 1, [0; 4]);
        assert_eq!(kernel.tasks[CLIENT].frame.regs[EX], u32::MAX);
        run(&mut kernel, CLIENT, 1, SERVER_PID, [77; 4]);
        run(&mut kernel, SERVER, 2, 0, [0; 4]);
        let mut masks = [0; vm::MAPPING_BANKS];
        masks[0] = released;
        kernel.notify_mapping_events(masks, false);

        let mapping = vm::SharedMapping {
            request: vm::SharedMapRequest {
                address: vm::START, length: vm::PAGE_SIZE, protection: vm::PROT_READ,
                flags: vm::MAP_FIXED, offset: 1 << 36,
            },
            lease, bytes: 42, staging: vm::START + vm::PAGE_SIZE,
        };
        for result in [Err(EAGAIN), Ok(vm::START)] {
            kernel.current = SERVER;
            let mut context = kernel.tasks[SERVER].frame;
            context.complete(vm::MAP_SHARED_CALLER, 1, [0x8000, 0, 0, 0]);
            kernel.syscall_trap(context, |_, _| unreachable!(), |_| unreachable!(),
                |operation| {
                    let BufferOperation::ReadUser { root, address, output } = operation else {
                        unreachable!()
                    };
                    assert_eq!((root, address), (0x3000, 0x8000));
                    output.copy_from_slice(&mapping.to_bytes());
                    Ok(())
                },
                |request| {
                    assert_eq!(request.root, 0x2000);
                    assert_eq!(request.backing, Some(MappingBacking {
                        root: 0x3000, staging: mapping.staging, lease, bytes: mapping.bytes,
                        offset: mapping.request.offset, max_write: false,
                    }));
                    result
                },
            );
            assert_eq!(kernel.released_mappings[0], if result.is_err() { released } else { 0 });
        }
    }

    #[test]
    fn shared_lease_query_is_bound_to_the_posix_transaction() {
        let mut kernel = boot();
        let address = vm::START;
        let query = [address, vm::PAGE_SIZE, 0, 0];
        run(&mut kernel, CLIENT, vm::SHARED_LEASES_CALLER, 1, query);
        assert_eq!(kernel.tasks[CLIENT].frame.regs[EX], u32::MAX);
        run(&mut kernel, SERVER, vm::SHARED_LEASES_CALLER, 1, query);
        assert_eq!(kernel.tasks[SERVER].frame.payload()[0], EINVAL);
        run(&mut kernel, CLIENT, 1, SERVER_PID, [77; 4]);
        run(&mut kernel, SERVER, 2, 0, [0; 4]);
        run(&mut kernel, SERVER, vm::SHARED_LEASES_CALLER, 2, query);
        assert_eq!(kernel.tasks[SERVER].frame.payload()[0], EINVAL);
        kernel.current = SERVER;
        let mut context = kernel.tasks[SERVER].frame;
        context.complete(vm::SHARED_LEASES_CALLER, 1, query);
        kernel.syscall_trap(context, |_, _| unreachable!(), |_| unreachable!(),
            |operation| {
                let BufferOperation::SharedMappingLeases { root, address, length, invalidate: false, output } = operation else {
                    unreachable!()
                };
                assert_eq!((root, address, length), (0x2000, vm::START, vm::PAGE_SIZE));
                *output = (1 << 63) | 2;
                Ok(())
            },
            |_| unreachable!(),
        );
        assert_eq!(kernel.tasks[SERVER].frame.payload(), [2, 1 << 31, 0, 0]);
    }

    #[test]
    fn anonymous_vm_operations_cannot_target_another_task() {
        let mut kernel = boot_four_with_archive(true);
        let source = vm::START;
        let destination = source + vm::PAGE_SIZE;
        let alias = [source, vm::PAGE_SIZE, destination, vm::PROT_READ];
        let detach = [destination, vm::PAGE_SIZE, 0, 0];
        for (operation, words) in [(vm::ALIAS_ANONYMOUS_CALLER, alias), (vm::DETACH_ANONYMOUS_CALLER, detach)] {
            for slot in [CLIENT, ARCHIVE_SLOT] {
                run(&mut kernel, slot, operation, 1, words);
                assert_eq!(kernel.tasks[slot].frame.regs[EX], u32::MAX);
            }
            run(&mut kernel, SERVER, operation, 1, words);
            assert_eq!(kernel.tasks[SERVER].frame.payload()[0], EINVAL);
        }
        run(&mut kernel, CLIENT, 1, SERVER_PID, [11; 4]);
        run(&mut kernel, SERVER, 2, 0, [0; 4]);
        run(&mut kernel, SERVER, vm::ALIAS_ANONYMOUS_CALLER, ARCHIVE_PID, alias);
        assert_eq!(kernel.tasks[SERVER].frame.payload()[0], EINVAL);
        run(&mut kernel, SERVER, vm::DETACH_ANONYMOUS_CALLER, 1, [destination, vm::PAGE_SIZE, 1, 0]);
        assert_eq!(kernel.tasks[SERVER].frame.payload()[0], EINVAL);
        for (operation, words) in [(vm::ALIAS_ANONYMOUS_CALLER, alias), (vm::DETACH_ANONYMOUS_CALLER, detach)] {
            kernel.current = SERVER;
            let mut context = kernel.tasks[SERVER].frame;
            context.complete(operation, 1, words);
            kernel.syscall_trap(context, |_, _| unreachable!(), |_| unreachable!(), |_| unreachable!(),
                |request| {
                    assert_eq!((request.root, request.operation, request.address, request.length),
                        (0x2000, operation, destination, vm::PAGE_SIZE));
                    if operation == vm::ALIAS_ANONYMOUS_CALLER {
                        assert_eq!(request.backing.unwrap().root, 0x3000);
                        assert_eq!(request.backing.unwrap().staging, source);
                    } else {
                        assert!(request.backing.is_none());
                    }
                    Ok(destination)
                },
            );
            assert_eq!(kernel.tasks[SERVER].frame.payload()[0], destination);
        }
    }

    #[test]
    fn shared_page_grants_choose_only_a_trusted_source_for_the_active_caller() {
        let mut kernel = boot_four_with_services(BOOT_ARCHIVE | BOOT_GRAPHICS);
        run(&mut kernel, CLIENT, vm::BORROW_SHARED_CALLER, 1, [0; 4]);
        assert_eq!(kernel.tasks[CLIENT].frame.regs[EX], u32::MAX);
        run(&mut kernel, SERVER, vm::BORROW_SHARED_CALLER, 1, [0; 4]);
        assert_eq!(kernel.tasks[SERVER].frame.payload()[0], EINVAL);
        run(&mut kernel, ARCHIVE_SLOT, vm::BORROW_SHARED_CALLER, 1, [0; 4]);
        assert_eq!(kernel.tasks[ARCHIVE_SLOT].frame.regs[EX], u32::MAX);
        run(&mut kernel, CLIENT, 1, SERVER_PID, [77; 4]);
        run(&mut kernel, SERVER, 2, 0, [0; 4]);
        run(&mut kernel, SERVER, vm::BORROW_SHARED_CALLER, 1, [0x8000, 1, vm::PROT_WRITE, 0]);
        assert_eq!(kernel.tasks[SERVER].frame.payload()[0], EPERM);
        run(&mut kernel, SERVER, vm::BORROW_SHARED_CALLER, 1, [0x8000, ARCHIVE_PID, vm::PROT_EXEC, 0]);
        assert_eq!(kernel.tasks[SERVER].frame.payload()[0], EINVAL);

        kernel.services &= !BOOT_GRAPHICS;
        run(&mut kernel, SERVER, vm::BORROW_SHARED_CALLER, 1, [0x8000, GRAPHICS_PID, 0, 0]);
        assert_eq!(kernel.tasks[SERVER].frame.payload()[0], EPERM);
        kernel.services |= BOOT_GRAPHICS;

        let mapping = vm::SharedMapping {
            request: vm::SharedMapRequest {
                address: vm::START, length: vm::PAGE_SIZE, protection: vm::PROT_READ,
                flags: vm::MAP_FIXED, offset: 0,
            },
            lease: 1, bytes: 42, staging: vm::START + vm::PAGE_SIZE,
        };
        for (endpoint, root, max_write) in [
            (SERVER_PID, 0x3000, 0),
            (ARCHIVE_PID, 0x4000, vm::PROT_WRITE),
            (GRAPHICS_PID, 0x5000, vm::PROT_WRITE),
        ] {
            kernel.current = SERVER;
            let mut context = kernel.tasks[SERVER].frame;
            context.complete(vm::BORROW_SHARED_CALLER, 1, [0x8000, endpoint, max_write, 0]);
            kernel.syscall_trap(context, |_, _| unreachable!(), |_| unreachable!(),
                |operation| {
                    let BufferOperation::ReadUser { root, address, output } = operation else {
                        unreachable!()
                    };
                    assert_eq!((root, address), (0x3000, 0x8000));
                    output.copy_from_slice(&mapping.to_bytes());
                    Ok(())
                },
                |request| {
                    assert_eq!(request.root, 0x2000);
                    assert_eq!(request.operation, vm::BORROW_SHARED_CALLER);
                    assert_eq!(request.backing, Some(MappingBacking {
                        root, staging: mapping.staging, lease: mapping.lease, bytes: mapping.bytes,
                        offset: 0, max_write: max_write != 0,
                    }));
                    Ok(vm::START)
                },
            );
            assert_eq!(kernel.tasks[SERVER].frame.payload()[0], vm::START);
        }
    }

    #[test]
    fn graphics_exchange_requires_the_broker_and_configured_endpoint() {
        let mut kernel = boot_four_with_archive(true);
        let request = [24, 0, 0x60000, 128];
        run(&mut kernel, SERVER, CALL_EXCHANGE_BUFFER, GRAPHICS_PID, request);
        assert_eq!(kernel.tasks[SERVER].frame.payload()[0], ENODEV);

        let mut kernel = boot_four_with_services(BOOT_ARCHIVE | BOOT_GRAPHICS);
        for caller in [CLIENT, ARCHIVE_SLOT] {
            run(&mut kernel, caller, CALL_EXCHANGE_BUFFER, GRAPHICS_PID, request);
            assert_eq!(kernel.tasks[caller].frame.payload()[0], EPERM);
        }
        run(&mut kernel, CLIENT, CALL_WRITE_BUFFER, SERVER_PID, [42, 5, 0x50000, 16]);
        run(&mut kernel, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        run(&mut kernel, SERVER, CALL_EXCHANGE_BUFFER, GRAPHICS_PID, request);
        run(&mut kernel, GRAPHICS_SLOT, 2, 0, [0; 4]);
        assert_eq!(kernel.tasks[GRAPHICS_SLOT].frame.payload(), [24, 0, 0, 128]);
        assert_eq!(kernel.reply_owner[GRAPHICS_SLOT], Some(SERVER));
        assert_eq!(kernel.reply_owner[SERVER], Some(CLIENT));
        assert!(kernel.is_service(GRAPHICS_SLOT));
    }

    #[test]
    fn network_endpoint_is_private_and_uses_the_active_process_identity() {
        use dcpu32_os_abi::BOOT_NETWORK;

        let mut kernel = boot_four();
        let request = [24, 0x1234, 0x60000, 128];
        run(&mut kernel, SERVER, CALL_EXCHANGE_BUFFER, NETWORK_ENDPOINT, request);
        assert_eq!(kernel.tasks[SERVER].frame.payload()[0], ENODEV);

        for services in [BOOT_NETWORK, BOOT_ARCHIVE | BOOT_NETWORK, BOOT_ARCHIVE | BOOT_GRAPHICS | BOOT_NETWORK] {
            let mut kernel = Kernel::new();
            kernel.start(&[
                [0x2000, 0x400000, 0x7000],
                [0x3000, 0x400000, 0x8000],
                [0x4000, 0x400000, 0x9000],
                [0x5000, 0x400000, 0xa000],
                [0x6000, 0x400000, 0xb000],
            ], services);
            let backend = network_slot(services).unwrap();
            assert!(kernel.is_service(backend));
            if services & BOOT_ARCHIVE == 0 {
                run(&mut kernel, SERVER, CALL_EXCHANGE_BUFFER, ARCHIVE_PID, request);
                assert_eq!(kernel.tasks[SERVER].frame.payload()[0], ESRCH);
                run(&mut kernel, backend, process_abi::SNAPSHOT, 0x70000, [0; 4]);
                assert_eq!(kernel.tasks[backend].frame.regs[EX], u32::MAX);
            }
            if services & BOOT_GRAPHICS == 0 {
                run(&mut kernel, SERVER, CALL_EXCHANGE_BUFFER, GRAPHICS_PID, request);
                assert_eq!(kernel.tasks[SERVER].frame.payload()[0], ENODEV);
            }
            let oversized = IO_BUFFER_MAX as u32 + 1;
            run(&mut kernel, SERVER, CALL_EXCHANGE_BUFFER, NETWORK_ENDPOINT, [7, 0, 0x60000, oversized]);
            assert_eq!(kernel.tasks[SERVER].frame.payload()[0], EINVAL);
            for endpoint in [NETWORK_ENDPOINT, kernel.tasks[backend].pid] {
                run(&mut kernel, CLIENT, CALL_EXCHANGE_BUFFER, endpoint, request);
                assert_eq!(kernel.tasks[CLIENT].frame.payload()[0], EPERM);
            }
            run(&mut kernel, CLIENT, 1, SERVER_PID, [0; 4]);
            run(&mut kernel, SERVER, 2, 0, [0; 4]);
            run(&mut kernel, SERVER, CALL_EXCHANGE_BUFFER, NETWORK_ENDPOINT, request);
            assert_eq!(kernel.tasks[SERVER].state, State::Sending);

            // Deliver the queued call even if the receive deadline has already passed.
            run(&mut kernel, backend, RECEIVE_EVENT, 0, [RECEIVE_DEADLINE, 0, 0, 0]);
            assert_eq!(kernel.tasks[backend].frame.regs[A], SERVER_PID);
            assert_eq!(kernel.tasks[backend].frame.payload(), [24, kernel.tasks[CLIENT].process_id, 0, 128]);
            assert_eq!(kernel.reply_owner[backend], Some(SERVER));
            assert_eq!(kernel.reply_owner[SERVER], Some(CLIENT));
            run(&mut kernel, backend, 3, SERVER_PID, [EINVAL, 0, 0, 0]);
            assert_eq!(kernel.tasks[SERVER].frame.payload()[0], EINVAL);
            // The namespace chooses a 9P connection. The third word exposes
            // only the authenticated application PID to the file export.
            let origin = dcpu32_os_abi::network_file_origin(1, 37);
            run(&mut kernel, SERVER, CALL_EXCHANGE_BUFFER, NETWORK_ENDPOINT, [24, origin, 0x60000, 128]);
            run(&mut kernel, backend, RECEIVE_EVENT, 0, [RECEIVE_DEADLINE, 0, 0, 0]);
            assert_eq!(kernel.tasks[backend].frame.payload(), [24, origin, kernel.tasks[CLIENT].process_id, 128]);
            run(&mut kernel, backend, 3, SERVER_PID, [0; 4]);
            assert_eq!(kernel.tasks[CLIENT].state, State::AwaitingReply);
        }
    }

    #[test]
    fn network_wait_uses_its_own_deadline_and_ends_when_posix_exits() {
        let mut kernel = boot_four_with_services(dcpu32_os_abi::BOOT_NETWORK);
        let backend = network_slot(dcpu32_os_abi::BOOT_NETWORK).unwrap();
        kernel.sample_clock(10);
        kernel.exited[CLIENT] = 17;
        kernel.event_deadline = Some(12);
        run(&mut kernel, backend, RECEIVE_EVENT, 0, [RECEIVE_DEADLINE, 30, 0, 0]);
        assert_eq!(kernel.tasks[backend].state, State::Receiving(Receive::Until(30)));
        assert_eq!(kernel.timer_delay(), 20);
        assert!(kernel.has_deadlines());
        kernel.sample_clock(29);
        assert_eq!(kernel.tasks[backend].state, State::Receiving(Receive::Until(30)));
        kernel.sample_clock(30);
        assert_eq!(kernel.tasks[backend].frame.payload(), [0, EVENT_DEADLINE, 0, 0]);
        assert_eq!(kernel.exited[CLIENT], 17);
        run(&mut kernel, backend, RECEIVE_EVENT, 0, [RECEIVE_DEADLINE, 40, 0, 0]);
        run(&mut kernel, SERVER, CALL_EXCHANGE_BUFFER, NETWORK_ENDPOINT, [7, 42, 0x60000, 128]);
        assert_eq!(kernel.tasks[backend].frame.payload(), [7, 0, 0, 128]);
        run(&mut kernel, backend, 3, SERVER_PID, [EINVAL, 0, 0, 0]);
        run(&mut kernel, backend, RECEIVE_EVENT, 0, [RECEIVE_DEADLINE, 40, 0, 0]);
        let private = dcpu32_os_abi::network_namespace_origin(2, 79);
        for (origin, expected) in [(dcpu32_os_abi::NETWORK_BROKER, SERVER_PID), (private, private)] {
            let request = [7, origin, 0x60000, 128];
            run(&mut kernel, CLIENT, CALL_EXCHANGE_BUFFER, NETWORK_ENDPOINT, request);
            assert_eq!(kernel.tasks[CLIENT].frame.payload()[0], EPERM);
            run(&mut kernel, SERVER, CALL_EXCHANGE_BUFFER, NETWORK_ENDPOINT, request);
            assert_eq!(kernel.tasks[backend].frame.payload(), [7, expected, 0, 128]);
            run(&mut kernel, backend, 3, SERVER_PID, [EINVAL, 0, 0, 0]);
            run(&mut kernel, backend, RECEIVE_EVENT, 0, [RECEIVE_DEADLINE, 40, 0, 0]);
        }
        run(&mut kernel, SERVER, 0, 0, [0; 4]);
        assert_eq!(kernel.tasks[backend].frame.regs[EX], u32::MAX);
        assert!(kernel.tasks[backend].runnable());
        assert!(!kernel.has_deadlines());
    }

    #[test]
    fn graphics_backend_receives_calls_and_monotonic_deadlines() {
        let mut kernel = boot_four_with_services(BOOT_GRAPHICS);
        kernel.sample_clock(10);
        run(&mut kernel, GRAPHICS_SLOT, RECEIVE_EVENT, 0, [RECEIVE_DEADLINE, 30, 0, 0]);
        assert_eq!(kernel.tasks[GRAPHICS_SLOT].state, State::Receiving(Receive::Until(30)));
        assert_eq!(kernel.timer_delay(), 20);
        kernel.sample_clock(30);
        assert_eq!(kernel.tasks[GRAPHICS_SLOT].frame.payload(), [0, EVENT_DEADLINE, 0, 0]);
        run(&mut kernel, GRAPHICS_SLOT, RECEIVE_EVENT, 0, [RECEIVE_DEADLINE, 40, 0, 0]);
        run(&mut kernel, SERVER, CALL_EXCHANGE_BUFFER, GRAPHICS_PID, [7, 42, 0x60000, 128]);
        assert_eq!(kernel.tasks[GRAPHICS_SLOT].frame.payload(), [7, 42, 0, 128]);
        assert_eq!(kernel.reply_owner[GRAPHICS_SLOT], Some(SERVER));
    }

    #[test]
    fn timed_waits_use_the_earliest_deadline_across_counter_wrap() {
        use dcpu32_os_abi::{CLOCK_MONOTONIC_US, CLOCK_SLEEP_US};
        let mut kernel = boot_four();
        kernel.sample_clock(u64::MAX - 5);
        run(&mut kernel, CLIENT, CLOCK_MONOTONIC_US, 0, [0; 4]);
        assert_eq!(kernel.tasks[CLIENT].frame.payload(), [u32::MAX - 5, u32::MAX, 0, 0]);

        run(&mut kernel, CLIENT, CLOCK_SLEEP_US, 1, [0, 0, 0, 0]);
        assert!(kernel.tasks[CLIENT].runnable());
        run(&mut kernel, CLIENT, CLOCK_SLEEP_US, 0, [10, 0, 0, 0]);
        run(&mut kernel, 2, CLOCK_SLEEP_US, 0, [20, 0, 0, 0]);
        assert_eq!(kernel.timer_delay(), 10);
        assert_eq!(kernel.timer_deadline(u64::MAX - 5), 4);
        kernel.sample_clock(3);
        assert_eq!(kernel.timer_delay(), 1);
        assert_eq!(kernel.timer_deadline(3), 4);
        assert!(!kernel.tasks[CLIENT].runnable());
        kernel.sample_clock(4);
        assert_eq!(kernel.timer_delay(), 10);
        assert_eq!(kernel.timer_deadline(4), 14);
        assert!(kernel.tasks[CLIENT].runnable());
        assert!(!kernel.tasks[2].runnable());
        kernel.sample_clock(14);
        assert!(kernel.tasks[2].runnable());
        assert!(!kernel.sleeping());
    }

    #[test]
    fn dispatch_latency_does_not_spend_the_next_quantum_or_postpone_ipc() {
        let mut k = boot();
        k.sample_clock(100);
        assert_eq!(k.timer_deadline(20_100), 20_100 + u64::from(k.dispatch_quantum()));

        run(&mut k, SERVER, RECEIVE_EVENT, 0, [RECEIVE_DEADLINE, 25_100, 0, 0]);
        assert_eq!(k.timer_deadline(20_100), 25_100);
        assert_eq!(k.timer_deadline(30_100), 25_100);
    }

    #[test]
    fn dispatch_latency_wraps_with_the_raw_clock() {
        let mut k = boot();
        k.sample_clock(u64::MAX - 5);
        assert_eq!(k.timer_deadline(3), 3 + u64::from(k.dispatch_quantum()));
    }

    #[test]
    fn idle_skips_dispatch_quanta_and_tracks_the_earliest_wait() {
        let mut k = boot();
        k.sample_clock(100);
        run(&mut k, CLIENT, dcpu32_os_abi::CLOCK_SLEEP_US, 0, [40_000, 0, 0, 0]);
        assert_eq!(k.timer_deadline(100), 100 + u64::from(k.dispatch_quantum()));
        run(&mut k, SERVER, RECEIVE_EVENT, 0, [RECEIVE_DEADLINE, 25_100, 0, 0]);
        assert!(k.selected(|_, _, _| Err(14)).is_null());
        assert_eq!(k.idle_deadline(), 25_100);
        k.sample_clock(25_099);
        assert!(k.select_after_idle(|_, _, _| Err(14)).is_null());
        assert_eq!(k.idle_deadline(), 25_100);
        k.sample_clock(25_100);
        assert!(!k.select_after_idle(|_, _, _| Err(14)).is_null());
        assert_eq!(k.current, SERVER);
        assert_eq!(k.tasks[SERVER].frame.payload(), [0, EVENT_DEADLINE, 0, 0]);
        assert!(!k.tasks[CLIENT].runnable());
    }

    #[test]
    fn timed_receive_variants_request_sampling_and_timer_rearm() {
        use dcpu32_os_abi::RECEIVE_REALTIME_DEADLINE;
        for op in [RECEIVE_EVENT, process_abi::RECEIVE_PROCESS_EVENT] {
            for interest in [0, RECEIVE_UART, RECEIVE_DEADLINE, RECEIVE_REALTIME_DEADLINE,
                             RECEIVE_DEADLINE | RECEIVE_REALTIME_DEADLINE] {
                let mut frame = Context::EMPTY;
                frame.complete(op, 0, [interest, 0, 0, 0]);
                let timed = interest & (RECEIVE_DEADLINE | RECEIVE_REALTIME_DEADLINE) != 0;
                assert_eq!((frame.clock_call(), frame.changes_timer()), (timed, timed),
                    "op={op} interest={interest}");
            }
        }
    }

    #[test]
    fn timed_receive_zero_at_boot_expires_without_a_tick() {
        for op in [RECEIVE_EVENT, process_abi::RECEIVE_PROCESS_EVENT] {
            let mut k = boot();
            run(&mut k, SERVER, op, 0, [RECEIVE_DEADLINE, 0, 0, 0]);
            assert!(k.tasks[SERVER].runnable());
            assert_eq!(k.tasks[SERVER].frame.payload(), [0, EVENT_DEADLINE, 0, 0]);
            assert!(!k.has_deadlines());
            run(&mut k, SERVER, op, 0, [0; 4]);
            assert!(!k.tasks[SERVER].runnable());
            assert!(!k.has_deadlines());
        }
    }

    #[test]
    fn timed_receive_and_sleep_wake_in_the_same_idle_sample() {
        let mut k = boot();
        run(&mut k, CLIENT, dcpu32_os_abi::CLOCK_SLEEP_US, 0, [500, 0, 0, 0]);
        run(&mut k, SERVER, process_abi::RECEIVE_PROCESS_EVENT, 0, [RECEIVE_DEADLINE, 500, 0, 0]);
        assert_eq!(k.idle_deadline(), 500);
        k.sample_clock(499);
        assert!(k.selected(|_, _, _| Err(14)).is_null());
        k.sample_clock(500);
        assert!(k.tasks[CLIENT].runnable() && k.tasks[SERVER].runnable());
        assert_eq!(k.tasks[SERVER].frame.payload(), [0, EVENT_DEADLINE, 0, 0]);
        assert!(!k.has_deadlines());
    }

    #[test]
    fn timed_posix_receive_wakes_at_the_deadline() {
        let mut k = boot();
        run(&mut k, SERVER, RECEIVE_EVENT, 0, [RECEIVE_DEADLINE | RECEIVE_UART, 40, 0, 0]);
        assert!(k.waiting_for_uart());
        assert!(k.has_deadlines());
        assert_eq!(k.timer_delay(), 40);
        k.sample_clock(39);
        assert!(!k.tasks[SERVER].runnable());
        assert_eq!(k.timer_delay(), 1);
        k.sample_clock(40);
        assert!(k.tasks[SERVER].runnable());
        assert!(!k.has_deadlines());
        assert_eq!(k.tasks[SERVER].frame.payload(), [0, EVENT_DEADLINE, 0, 0]);
    }

    #[test]
    fn service_signal_reservation_survives_a_full_signal_queue() {
        use dcpu32_os_abi::signal::{signal_bit, SERVICE_SIGNAL, SIGQUEUE_MAX, SIGRTMIN, SI_MESGQ, SIG_BLOCK};

        let mut kernel = boot();
        let bit = signal_bit(SIGRTMIN).unwrap();
        run(&mut kernel, CLIENT, SIGMASK, SIG_BLOCK, [bit, 1, 0, 0]);
        run(&mut kernel, CLIENT, SERVICE_SIGNAL, 1, [0; 4]);
        assert_eq!(kernel.tasks[CLIENT].frame.regs[EX], u32::MAX);
        run(&mut kernel, SERVER, SERVICE_SIGNAL, 1, [0; 4]);
        assert_eq!(kernel.tasks[SERVER].frame.regs[EX], 0);
        for value in 0..SIGQUEUE_MAX - 1 {
            run(&mut kernel, CLIENT, SIGQUEUE, 1, [SIGRTMIN as u32, value as u32, 0, 0]);
            assert_eq!(kernel.tasks[CLIENT].frame.regs[EX], 0);
        }
        run(&mut kernel, SERVER, SERVICE_SIGNAL, 1, [0; 4]);
        assert_eq!(kernel.tasks[SERVER].frame.regs[B], EAGAIN);
        run(&mut kernel, CLIENT, SIGQUEUE, 1, [SIGRTMIN as u32, 99, 0, 0]);
        assert_eq!(kernel.tasks[CLIENT].frame.regs[B], EAGAIN);
        run(&mut kernel, SERVER, SERVICE_SIGNAL, 1, [SIGRTMIN as u32, 123, 42, 17]);
        assert_eq!(kernel.tasks[SERVER].frame.regs[EX], 0);
        for _ in 0..SIGQUEUE_MAX - 1 {
            run(&mut kernel, CLIENT, SIGWAIT_INFO, bit, [0; 4]);
        }
        run(&mut kernel, CLIENT, SIGWAIT_INFO, bit, [0; 4]);
        assert_eq!(kernel.tasks[CLIENT].frame.payload(), [SIGRTMIN as u32, SI_MESGQ as u32, 42, 17]);
        assert_eq!(kernel.tasks[CLIENT].frame.regs[A], 123);
    }

    #[test]
    fn aio_signal_reserves_capacity_and_uses_its_own_origin() {
        use dcpu32_os_abi::signal::{signal_bit, SIG_BLOCK, SIGQUEUE_MAX, SIGRTMIN, SI_ASYNCIO};

        let mut kernel = boot();
        let bit = signal_bit(SIGRTMIN).unwrap();
        run(&mut kernel, CLIENT, SIGMASK, SIG_BLOCK, [bit, 1, 0, 0]);
        run(&mut kernel, CLIENT, AIO_SIGNAL, SIGRTMIN as u32, [55, 0, 0, 0]);
        assert_eq!(kernel.tasks[CLIENT].frame.regs[B], EINVAL);
        run(&mut kernel, CLIENT, AIO_SIGNAL, 0, [0; 4]);
        assert_eq!(kernel.tasks[CLIENT].frame.regs[EX], 0);
        for value in 0..SIGQUEUE_MAX - 1 {
            run(&mut kernel, CLIENT, SIGQUEUE, 1, [SIGRTMIN as u32, value as u32, 0, 0]);
            assert_eq!(kernel.tasks[CLIENT].frame.regs[EX], 0);
        }
        run(&mut kernel, CLIENT, AIO_SIGNAL, 0, [0; 4]);
        assert_eq!(kernel.tasks[CLIENT].frame.regs[B], EAGAIN);
        run(&mut kernel, CLIENT, AIO_SIGNAL, SIGRTMIN as u32, [123, 0, 0, 0]);
        assert_eq!(kernel.tasks[CLIENT].frame.regs[EX], 0);
        for _ in 0..SIGQUEUE_MAX - 1 {
            run(&mut kernel, CLIENT, SIGWAIT_INFO, bit, [0; 4]);
        }
        run(&mut kernel, CLIENT, SIGWAIT_INFO, bit, [0; 4]);
        assert_eq!(kernel.tasks[CLIENT].frame.payload()[..3], [SIGRTMIN as u32, SI_ASYNCIO as u32, 1]);
        assert_eq!(kernel.tasks[CLIENT].frame.regs[A], 123);
        run(&mut kernel, CLIENT, AIO_SIGNAL, 0, [0; 4]);
        run(&mut kernel, CLIENT, AIO_SIGNAL, u32::MAX, [0; 4]);
        assert_eq!(kernel.tasks[CLIENT].frame.regs[EX], 0);
        run(&mut kernel, CLIENT, AIO_SIGNAL, u32::MAX, [0; 4]);
        assert_eq!(kernel.tasks[CLIENT].frame.regs[B], EINVAL);
    }

    #[test]
    fn realtime_steps_wake_subscribed_receiver_and_latch_until_next_receive() {
        use dcpu32_os_abi::{CLOCK_REALTIME_US, CLOCK_SET_REALTIME_US, EVENT_REALTIME_STEP, RECEIVE_REALTIME_STEP};
        let mut kernel = boot();
        kernel.init_realtime(300);
        run(&mut kernel, SERVER, RECEIVE_EVENT, 0, [RECEIVE_REALTIME_STEP, 0, 0, 0]);
        run(&mut kernel, CLIENT, CLOCK_SET_REALTIME_US, 0, [200, 0, 0, 0]);
        assert_eq!(kernel.tasks[SERVER].frame.payload(), [0, EVENT_REALTIME_STEP, 0, 0]);
        run(&mut kernel, CLIENT, CLOCK_SET_REALTIME_US, 0, [100, 0, 0, 0]);
        run(&mut kernel, SERVER, RECEIVE_EVENT, 0, [RECEIVE_REALTIME_STEP, 0, 0, 0]);
        assert_eq!(kernel.tasks[SERVER].frame.payload(), [0, EVENT_REALTIME_STEP, 0, 0]);
        run(&mut kernel, SERVER, CLOCK_REALTIME_US, 0, [0; 4]);
        assert_eq!(kernel.tasks[SERVER].frame.payload(), [100, 0, 2, 0]);
        run(&mut kernel, SERVER, RECEIVE_EVENT, 0, [RECEIVE_REALTIME_STEP, 0, 0, 0]);
        assert!(!kernel.tasks[SERVER].runnable());
    }

    #[test]
    fn realtime_receive_tracks_clock_changes_without_changing_monotonic_deadlines() {
        use dcpu32_os_abi::{CLOCK_SET_REALTIME_US, EVENT_REALTIME_DEADLINE, RECEIVE_REALTIME_DEADLINE};

        let mut kernel = boot();
        let target = (2u64 << 32) + 60;
        kernel.init_realtime(target - 30);
        let interest = RECEIVE_DEADLINE | RECEIVE_REALTIME_DEADLINE;
        run(&mut kernel, SERVER, RECEIVE_EVENT, 2, [interest, 80, 0, 60]);
        assert_eq!(kernel.timer_delay(), 30);
        kernel.sample_clock(10);
        run(&mut kernel, CLIENT, CLOCK_SET_REALTIME_US, 0, [0, 2, 0, 0]);
        assert_eq!(kernel.timer_delay(), 60);
        kernel.sample_clock(30);
        assert!(!kernel.tasks[SERVER].runnable());
        run(&mut kernel, CLIENT, CLOCK_SET_REALTIME_US, 0, [60, 2, 0, 0]);
        assert_eq!(kernel.tasks[SERVER].frame.payload(), [0, EVENT_REALTIME_DEADLINE, 0, 0]);

        run(&mut kernel, SERVER, RECEIVE_EVENT, 0, [RECEIVE_DEADLINE, 80, 0, 0]);
        assert_eq!(kernel.timer_delay(), 50);
        kernel.sample_clock(80);
        assert_eq!(kernel.tasks[SERVER].frame.payload(), [0, EVENT_DEADLINE, 0, 0]);
    }

    #[test]
    fn only_a_prioritized_deadline_passes_a_queued_posix_call() {
        for interest in [RECEIVE_DEADLINE, RECEIVE_DEADLINE | RECEIVE_DEADLINE_FIRST] {
            let mut kernel = boot();
            kernel.sample_clock(40);
            let words = [42; 4];
            run(&mut kernel, CLIENT, 1, SERVER_PID, words);
            run(&mut kernel, SERVER, RECEIVE_EVENT, 0, [interest, 40, 0, 0]);
            if interest & RECEIVE_DEADLINE_FIRST != 0 {
                assert_eq!(kernel.tasks[SERVER].frame.payload(), [0, EVENT_DEADLINE, 0, 0]);
                run(&mut kernel, SERVER, RECEIVE_EVENT, 0, [0; 4]);
            }
            assert_eq!(kernel.tasks[SERVER].frame.payload(), words);
            assert_eq!(kernel.reply_owner[SERVER], Some(CLIENT));
        }
    }

    #[test]
    fn alarm_replaces_deadline_rounds_remaining_time_and_preserves_pending_signal() {
        use dcpu32_os_abi::signal::{signal_bit, SIGALRM, SIG_BLOCK};

        let mut k = boot();
        let bit = signal_bit(SIGALRM).unwrap();
        run(&mut k, CLIENT, SIGMASK, SIG_BLOCK, [bit, 1, 0, 0]);
        run(&mut k, CLIENT, ALARM, 2, [0; 4]);
        assert_eq!(k.tasks[CLIENT].frame.payload()[0], 0);
        assert!(k.has_deadlines());
        k.sample_clock(1_200_000);
        run(&mut k, CLIENT, ALARM, 1, [0; 4]);
        assert_eq!(k.tasks[CLIENT].frame.payload()[0], 1);
        run(&mut k, CLIENT, dcpu32_os_abi::CLOCK_SET_REALTIME_US, 0, [0, 8, 0, 0]);

        k.sample_clock(2_199_999);
        assert_eq!(k.timer_delay(), 1);
        run(&mut k, CLIENT, SIGPENDING, 0, [0; 4]);
        assert_eq!(k.tasks[CLIENT].frame.payload()[0], 0);
        k.sample_clock(2_200_000);
        assert!(!k.has_deadlines());
        run(&mut k, CLIENT, ALARM, 0, [0; 4]);
        assert_eq!(k.tasks[CLIENT].frame.payload()[0], 0);
        run(&mut k, CLIENT, SIGWAIT, bit, [0; 4]);
        assert_eq!(k.tasks[CLIENT].frame.payload()[0], SIGALRM as u32);

        run(&mut k, CLIENT, ALARM, u32::MAX, [0; 4]);
        run(&mut k, CLIENT, ALARM, 0, [0; 4]);
        assert_eq!(k.tasks[CLIENT].frame.payload()[0], u32::MAX);
        assert!(!k.has_deadlines());
        k.sample_clock(3_200_000);
        run(&mut k, CLIENT, SIGPENDING, 0, [0; 4]);
        assert_eq!(k.tasks[CLIENT].frame.payload()[0], 0);
    }

    #[test]
    fn realtime_steps_recheck_only_absolute_realtime_waits() {
        use dcpu32_os_abi::{CLOCK_MONOTONIC_US, CLOCK_REALTIME_US, CLOCK_SET_REALTIME_US, CLOCK_SLEEP_US};
        let mut kernel = boot_four();
        kernel.init_realtime(1u64 << 32);
        kernel.sample_clock(10);
        run(&mut kernel, SERVER, CLOCK_REALTIME_US, 0, [0; 4]);
        assert_eq!(kernel.tasks[SERVER].frame.payload(), [10, 1, 0, 0]);
        run(&mut kernel, CLIENT, CLOCK_SLEEP_US, 2, [100, 1, 0, 0]);
        run(&mut kernel, 2, CLOCK_SLEEP_US, 0, [100, 0, 0, 0]);
        run(&mut kernel, 3, CLOCK_SLEEP_US, 1, [100, 0, 0, 0]);

        kernel.tasks[SERVER].user_ids.effective = 1000;
        run(&mut kernel, SERVER, CLOCK_SET_REALTIME_US, 0, [100, 1, 0, 0]);
        assert_eq!(kernel.tasks[SERVER].frame.payload()[0], EPERM);
        assert_eq!(kernel.timer_delay(), 90);
        kernel.tasks[SERVER].user_ids.effective = 0;

        run(&mut kernel, SERVER, CLOCK_SET_REALTIME_US, 0, [0, 1, 0, 0]);
        kernel.sample_clock(100);
        assert!(kernel.tasks[3].runnable());
        assert!(!kernel.tasks[CLIENT].runnable());
        assert!(!kernel.tasks[2].runnable());
        run(&mut kernel, SERVER, CLOCK_MONOTONIC_US, 0, [0; 4]);
        assert_eq!(kernel.tasks[SERVER].frame.payload(), [100, 0, 0, 0]);

        run(&mut kernel, SERVER, CLOCK_SET_REALTIME_US, 0, [100, 1, 0, 0]);
        assert!(kernel.tasks[CLIENT].runnable());
        assert!(!kernel.tasks[2].runnable());
        assert_eq!(kernel.timer_delay(), 10);
        kernel.sample_clock(110);
        assert!(kernel.tasks[2].runnable());
        assert!(!kernel.sleeping());
    }

    #[test]
    fn realtime_change_reports_the_last_successful_step() {
        use dcpu32_os_abi::{CLOCK_LAST_REALTIME_CHANGE_US, CLOCK_SET_REALTIME_US};
        let mut kernel = boot_four();
        kernel.init_realtime(1u64 << 32);
        kernel.sample_clock(10);
        run(&mut kernel, CLIENT, CLOCK_LAST_REALTIME_CHANGE_US, 0, [0; 4]);
        assert_eq!(kernel.tasks[CLIENT].frame.regs[A], 0);
        assert_eq!(kernel.tasks[CLIENT].frame.payload(), [0; 4]);

        run(&mut kernel, CLIENT, CLOCK_SET_REALTIME_US, 0, [20, 2, 0, 0]);
        kernel.sample_clock(50);
        kernel.tasks[2].user_ids.effective = 1000;
        run(&mut kernel, 2, CLOCK_SET_REALTIME_US, 0, [99, 3, 0, 0]);
        assert_eq!(kernel.tasks[2].frame.payload()[0], EPERM);
        run(&mut kernel, 2, CLOCK_LAST_REALTIME_CHANGE_US, 0, [0; 4]);
        assert_eq!(kernel.tasks[2].frame.regs[A], 1);
        assert_eq!(kernel.tasks[2].frame.payload(), [10, 1, 20, 2]);

        run(&mut kernel, CLIENT, CLOCK_SET_REALTIME_US, 0, [0; 4]);
        run(&mut kernel, CLIENT, CLOCK_SET_REALTIME_US, 0, [0; 4]);
        run(&mut kernel, 2, CLOCK_LAST_REALTIME_CHANGE_US, 0, [0; 4]);
        assert_eq!(kernel.tasks[2].frame.regs[A], 1);
        assert_eq!(kernel.tasks[2].frame.payload(), [60, 2, 0, 0]);
    }

    #[test]
    fn client_exchange_requires_exact_prefix_and_consumes_each_grant_once() {
        let mut kernel = boot();
        const BUFFER: u32 = 0x60000;
        let words = [69, 16, BUFFER, 128];
        run(&mut kernel, CLIENT, CALL_EXCHANGE_BUFFER, SERVER_PID, [69, 129, BUFFER, 128]);
        assert_eq!(kernel.tasks[CLIENT].frame.payload()[0], EINVAL);
        run(&mut kernel, CLIENT, CALL_EXCHANGE_BUFFER, SERVER_PID, words);
        run(&mut kernel, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        assert_eq!(kernel.tasks[SERVER].frame.payload(), [69, 16, 0, 128]);
        let owner = 1;
        for (op, len) in [(COPY_TO_CALLER, 12), (COPY_FROM_CALLER, 15)] {
            run(&mut kernel, SERVER, op, owner, [0x70000, len, 0, 0]);
            assert_eq!(kernel.tasks[SERVER].frame.payload()[0], EINVAL);
        }
        for (op, expected) in [
            (COPY_FROM_CALLER, BufferCopy {
                source_root: 0x2000, source: BUFFER, destination_root: 0x3000, destination: 0x70000, len: 16,
            }),
            (COPY_TO_CALLER, BufferCopy {
                source_root: 0x3000, source: 0x70000, destination_root: 0x2000, destination: BUFFER, len: 64,
            }),
        ] {
            kernel.current = SERVER;
            let mut frame = kernel.tasks[SERVER].frame;
            frame.complete(op, owner, [0x70000, expected.len, 0, 0]);
            kernel.trap(frame, |_, _| unreachable!(), |_| unreachable!(), |operation| {
                let BufferOperation::Copy(copy) = operation else { panic!("expected scalar transfer") };
                assert_eq!(copy, expected);
                Ok(())
            });
            assert_eq!(kernel.tasks[SERVER].frame.regs[EX], 0);
            run(&mut kernel, SERVER, op, owner, [0x70000, expected.len, 0, 0]);
            assert_eq!(kernel.tasks[SERVER].frame.payload()[0], EINVAL);
        }
        run(&mut kernel, SERVER, 3, owner, [0, 64, 0, 0]);
        assert_eq!(kernel.tasks[CLIENT].frame.payload(), [0, 64, 0, 0]);
    }

    #[test]
    fn split_exchange_commits_only_after_copy_to_the_distinct_result_buffer() {
        let mut kernel = boot();
        let input = 0x60000;
        let output = 0x62000;
        let lens = SPLIT_EXCHANGE | (36 << 16) | 12;
        let mask = dcpu32_os_abi::signal::signal_bit(dcpu32_os_abi::signal::SIGCHLD).unwrap();
        run(&mut kernel, CLIENT, SIGACTION, dcpu32_os_abi::signal::SIGCHLD as u32, [0x500000, 0, 0, 0x500004]);
        run(&mut kernel, CLIENT, MASKED_EXCHANGE_BUFFER, mask, [74, lens, input, output]);
        run(&mut kernel, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        assert_eq!(kernel.tasks[SERVER].frame.payload(), [74, 12, 0, 36]);
        kernel.queue_signal(CLIENT, dcpu32_os_abi::signal::SIGCHLD).unwrap();
        let owner = kernel.tasks[CLIENT].pid;
        for (op, source, destination, len, result) in [
            (COPY_FROM_CALLER, input, 0x70000, 12, Ok(())),
            (COPY_TO_CALLER, 0x70000, output, 24, Err(EFAULT)),
            (COPY_TO_CALLER, 0x70000, output, 24, Ok(())),
        ] {
            kernel.current = SERVER;
            let mut frame = kernel.tasks[SERVER].frame;
            frame.complete(op, owner, [0x70000, len, 0, 0]);
            let mut attempted = false;
            kernel.trap(frame, |_, _| unreachable!(), |_| unreachable!(), |operation| {
                let BufferOperation::Copy(copy) = operation else { panic!("expected buffer copy") };
                assert_eq!((copy.source, copy.destination, copy.len), (source, destination, len));
                attempted = true;
                result
            });
            assert!(attempted);
            let [pending, blocked, ..] = kernel.tasks[CLIENT].signals.process_masks();
            let committed = op == COPY_TO_CALLER && result.is_ok();
            assert_eq!(blocked & mask, if committed { 0 } else { mask });
            assert_eq!(pending & mask, mask);
        }
    }

    #[test]
    fn signal_retracts_a_masked_exchange_before_the_server_accepts_it() {
        use dcpu32_os_abi::signal::{signal_bit, SA_RESTART, SIG_BLOCK, SIG_SETMASK, SIGUSR1, SIGUSR2};

        let mut k = boot();
        let first = signal_bit(SIGUSR1).unwrap();
        let second = signal_bit(SIGUSR2).unwrap();
        run(&mut k, CLIENT, SIGMASK, SIG_BLOCK, [first, 1, 0, 0]);
        run(&mut k, CLIENT, SIGACTION, SIGUSR1 as u32, [0x500000, 0, SA_RESTART, 0x500004]);
        run(&mut k, CLIENT, MASKED_EXCHANGE_BUFFER, second, [74, 8, 0x60000, 8]);
        assert_eq!(k.tasks[CLIENT].state, State::Sending);
        assert_eq!(k.pending_count, 1);
        k.queue_signal(CLIENT, SIGUSR1).unwrap();
        assert_eq!(k.pending_count, 0);
        assert!(k.tasks[CLIENT].runnable());
        k.rotate();
        assert!(!k.selected(no_user_write).is_null());
        assert_eq!(k.tasks[CLIENT].frame.pc, 0x500000);
        run(&mut k, CLIENT, SIGMASK, SIG_SETMASK, [0; 4]);
        assert_eq!(k.tasks[CLIENT].frame.payload()[0], first | second);
        run(&mut k, CLIENT, SIGRETURN, 0, [0; 4]);
        assert_eq!(k.tasks[CLIENT].frame.payload()[0], 4);
        run(&mut k, CLIENT, SIGMASK, SIG_SETMASK, [0; 4]);
        assert_eq!(k.tasks[CLIENT].frame.payload()[0], first);
    }

    #[test]
    fn temporary_ipc_mask_claims_blocked_process_signals_before_receive() {
        use dcpu32_os_abi::signal::{signal_bit, SIG_SETMASK, SIGUSR1, SIGUSR2};

        for op in [MASKED_POSIX_CALL, MASKED_EXCHANGE_BUFFER] {
            let mut k = boot_four();
            let process = k.tasks[CLIENT].pid;
            let worker = 3;
            k.tasks[worker].process_id = process;
            let signal = signal_bit(SIGUSR1).unwrap();
            let temporary = signal_bit(SIGUSR2).unwrap();
            run(&mut k, CLIENT, SIGMASK, SIG_SETMASK, [signal, 1, 0, 0]);
            run(&mut k, worker, SIGMASK, SIG_SETMASK, [signal, 1, 0, 0]);
            run(&mut k, CLIENT, SIGACTION, SIGUSR1 as u32, [0x500000, 0, 0, 0x500004]);
            run(&mut k, CLIENT, KILL, process, [SIGUSR1 as u32, 0, 0, 0]);

            run(&mut k, worker, op, temporary, [74, 8, 0x60000, 8]);
            assert_eq!(k.pending_count, 0);
            assert!(k.tasks[worker].runnable());
            k.current = worker;
            assert!(!k.selected(no_user_write).is_null());
            assert_eq!(k.tasks[worker].frame.pc, 0x500000);
            run(&mut k, worker, SIGMASK, SIG_SETMASK, [0; 4]);
            assert_eq!(k.tasks[worker].frame.payload()[0], signal | temporary);
            run(&mut k, worker, SIGRETURN, 0, [0; 4]);
            assert_eq!(k.tasks[worker].frame.payload()[0], 4);
            run(&mut k, worker, SIGMASK, SIG_SETMASK, [0; 4]);
            assert_eq!(k.tasks[worker].frame.payload()[0], signal);
        }
    }

    #[test]
    fn restoring_ipc_mask_delivers_process_signal_without_changing_the_completed_result() {
        use dcpu32_os_abi::signal::{signal_bit, SIG_SETMASK, SIGUSR1};

        for op in [MASKED_POSIX_CALL, MASKED_EXCHANGE_BUFFER] {
            let mut k = boot_four();
            let process = k.tasks[CLIENT].pid;
            let worker = 3;
            k.tasks[worker].process_id = process;
            let endpoint = k.tasks[worker].pid;
            let signal = signal_bit(SIGUSR1).unwrap();
            run(&mut k, CLIENT, SIGMASK, SIG_SETMASK, [signal, 1, 0, 0]);
            run(&mut k, CLIENT, SIGACTION, SIGUSR1 as u32, [0x500000, 0, 0, 0x500004]);

            run(&mut k, worker, op, signal, [74, 8, 0x60000, 8]);
            run(&mut k, SERVER, 2, 0, [0; 4]);
            run(&mut k, CLIENT, KILL, process, [SIGUSR1 as u32, 0, 0, 0]);
            run(&mut k, SERVER, 3, endpoint, [0, 6, 0, 0]);

            k.current = worker;
            assert!(!k.selected(no_user_write).is_null());
            assert_eq!(k.tasks[worker].frame.pc, 0x500000);
            run(&mut k, worker, SIGRETURN, 0, [0; 4]);
            assert_eq!(k.tasks[worker].frame.payload()[..2], [0, 6]);
            run(&mut k, worker, SIGMASK, SIG_SETMASK, [0; 4]);
            assert_eq!(k.tasks[worker].frame.payload()[0], 0);
        }
    }

    #[test]
    fn deferred_client_buffer_requires_its_live_pid_grant_and_no_interruption() {
        let mut k = boot();
        let pid = 1;
        run(&mut k, CLIENT, CALL_WRITE_BUFFER, SERVER_PID, [99, 0, 0x60000, 16]);
        run(&mut k, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        run(&mut k, SERVER, DEFER_REPLY, pid, [DEFER_INTERRUPTIBLE, 0, 0, 0]);
        assert_eq!(k.tasks[CLIENT].state, State::DeferredReply { restart: false });
        run(&mut k, SERVER, COPY_TO_CALLER, pid + MAX_TASKS as u32, [0x70000, 4, 0, 0]);
        assert_eq!(k.tasks[SERVER].frame.payload()[0], EINVAL);
        run(&mut k, SERVER, COPY_FROM_CALLER, pid, [0x70000, 4, 0, 0]);
        assert_eq!(k.tasks[SERVER].frame.payload()[0], EINVAL);
        k.current = SERVER;
        let mut frame = k.tasks[SERVER].frame;
        frame.complete(COPY_TO_CALLER, pid, [0x70000, 4, 0, 0]);
        k.trap(frame, |_, _| unreachable!(), |_| unreachable!(), |operation| {
                let BufferOperation::Copy(copy) = operation else { panic!("expected scalar transfer") };
            assert_eq!(copy, BufferCopy {
                source_root: 0x3000, source: 0x70000, destination_root: 0x2000, destination: 0x60000, len: 4,
            });
            Ok(())
        });
        assert_eq!(k.tasks[SERVER].frame.regs[EX], 0);
        assert_eq!(k.tasks[CLIENT].frame.regs[EX], 0);
        run(&mut k, SERVER, COPY_TO_CALLER, pid, [0x70000, 4, 0, 0]);
        assert_eq!(k.tasks[SERVER].frame.payload()[0], EINVAL);
        k.queue_signal(CLIENT, dcpu32_os_abi::signal::SIGUSR1).unwrap();
        run(&mut k, SERVER, COPY_TO_CALLER, pid, [0x70000, 4, 0, 0]);
        assert_eq!(k.tasks[SERVER].frame.payload()[0], EAGAIN);
    }

    #[test]
    fn archive_process_snapshot_requires_a_live_application_request() {
        use process_abi::{ProcessStatus, RECORD_BYTES, SNAPSHOT, SNAPSHOT_WITH_GROUPS, SNAPSHOT_LONG};

        let mut kernel = boot_four_with_archive(true);
        kernel.tasks[CLIENT].user_ids = UserIds { real: 1000, effective: 1000, saved: 1000 };
        let request = [MAX_TASKS as u32, SNAPSHOT_WITH_GROUPS, 0, 0];
        run(&mut kernel, ARCHIVE_SLOT, SNAPSHOT, 0x70000, request);
        assert_eq!(kernel.tasks[ARCHIVE_SLOT].frame.payload()[0], EPERM);

        run(&mut kernel, CLIENT, CALL_WRITE_BUFFER, SERVER_PID, [42, 0, 0x50000, 16]);
        run(&mut kernel, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        run(&mut kernel, SERVER, CALL_EXCHANGE_BUFFER, ARCHIVE_PID, [17, 0, 0x60000, 128]);
        run(&mut kernel, ARCHIVE_SLOT, 2, 0, [0; 4]);
        run(&mut kernel, ARCHIVE_SLOT, SNAPSHOT, 0x70000, [MAX_TASKS as u32, SNAPSHOT_LONG, 0, 0]);
        assert_eq!(kernel.tasks[ARCHIVE_SLOT].frame.payload()[0], EPERM);

        kernel.current = ARCHIVE_SLOT;
        let mut frame = kernel.tasks[ARCHIVE_SLOT].frame;
        frame.complete(SNAPSHOT, 0x70000, request);
        let mut copied = false;
        kernel.trap(frame, |_, _| unreachable!(), |_| unreachable!(), |operation| {
            let BufferOperation::WriteUser { root, address, bytes } = operation else { unreachable!() };
            assert_eq!((root, address, bytes.len()), (0x4000, 0x70000, RECORD_BYTES));
            let row = ProcessStatus::decode(bytes.try_into().unwrap());
            assert_eq!((row.pid, row.euid), (1, 1000));
            copied = true;
            Ok(())
        });
        assert!(copied);
        assert_eq!(kernel.tasks[ARCHIVE_SLOT].frame.payload(), [1, RECORD_BYTES as u32, 0, 0]);

        let mut full = [0; size_of::<process_abi::ProcessAccounting>()];
        for (capacity, length) in [(full.len() as u32, full.len()), (4096, full.len()), (0, process_abi::LEGACY_ACCOUNTING_BYTES), (17, 17)] {
            let mut copied = false;
            kernel.proc_accounting(ARCHIVE_SLOT, 1, 0x70000, capacity, &mut |op| {
                match op {
                    BufferOperation::ProcessPageCounts { output, .. } => *output = [8, 7],
                    BufferOperation::WriteUser { bytes, .. } => {
                        assert_eq!(bytes.len(), length);
                        if length == full.len() { full.copy_from_slice(bytes); }
                        else { assert_eq!(bytes, &full[..length]); }
                        copied = true;
                    }
                    _ => unreachable!(),
                }
                Ok(())
            });
            assert!(copied);
        }
        kernel.reply_owner[SERVER] = None;
        run(&mut kernel, ARCHIVE_SLOT, SNAPSHOT, 0x70000, request);
        assert_eq!(kernel.tasks[ARCHIVE_SLOT].frame.payload()[0], EPERM);
    }

    #[test]
    fn procfs_snapshot_binds_local_names_to_endpoints_in_the_authenticated_view() {
        use process_abi::{FORK_NEW_PID_NAMESPACE, PROCFS_RECORD_BYTES, SNAPSHOT, SNAPSHOT_PROCFS};
        let mut kernel = boot_four_with_archive(true);
        let (viewer, endpoint) = fork_with_pid_flags(&mut kernel, CLIENT, FORK_NEW_PID_NAMESPACE);
        let (_, child) = fork(&mut kernel, viewer);
        let (_, hidden) = fork(&mut kernel, CLIENT);
        let request = [MAX_TASKS as u32, SNAPSHOT_PROCFS, 0, 0];
        run(&mut kernel, viewer, SNAPSHOT, 0x70000, request);
        assert_eq!(kernel.tasks[viewer].frame.payload()[0], EPERM);
        run(&mut kernel, viewer, CALL_WRITE_BUFFER, SERVER_PID, [42, 0, 0x50000, 16]);
        run(&mut kernel, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        run(&mut kernel, SERVER, CALL_EXCHANGE_BUFFER, ARCHIVE_PID, [17, 0, 0x60000, 128]);
        run(&mut kernel, ARCHIVE_SLOT, 2, 0, [0; 4]);
        run(&mut kernel, ARCHIVE_SLOT, process_abi::PROC_VIEWER, 0, [0; 4]);
        assert_eq!(kernel.tasks[ARCHIVE_SLOT].frame.payload()[0], 1);
        for op in [process_abi::PROC_ACCOUNTING, process_abi::PROC_CMDLINE, process_abi::PROC_MAP] {
            run(&mut kernel, ARCHIVE_SLOT, op, hidden, [0; 4]);
            assert_eq!(kernel.tasks[ARCHIVE_SLOT].frame.payload()[0], ESRCH);
        }
        let mut frame = kernel.tasks[ARCHIVE_SLOT].frame;
        frame.complete(SNAPSHOT, 0x70000, request);
        kernel.current = ARCHIVE_SLOT;
        kernel.trap(frame, |_, _| unreachable!(), |_| unreachable!(), |op| {
            let BufferOperation::WriteUser { bytes, .. } = op else { unreachable!() };
            assert_eq!(bytes.len(), 2 * PROCFS_RECORD_BYTES);
            for (record, expected) in bytes.chunks_exact(PROCFS_RECORD_BYTES).zip([(1, 0, endpoint), (2, 1, child)]) {
                let row = process_abi::ProcessStatus::decode_procfs(record.try_into().unwrap());
                assert_eq!((row.pid, row.parent, row.endpoint), expected);
            }
            Ok(())
        });
        assert_eq!(kernel.tasks[ARCHIVE_SLOT].frame.payload(), [2, PROCFS_RECORD_BYTES as u32, 0, 0]);
    }

    #[test]
    fn archive_exchange_keeps_outer_reply_and_hides_its_grant() {
        let mut kernel = boot_four_with_archive(true);
        let exchange = [17, 0, 0x60000, dcpu32_os_abi::ARCHIVE_FRAME_MAX as u32];
        let reply_len = IO_BUFFER_MAX as u32 + 11;
        run(&mut kernel, CLIENT, CALL_EXCHANGE_BUFFER, ARCHIVE_PID, exchange);
        assert_eq!(kernel.tasks[CLIENT].frame.payload()[0], EPERM);
        run(&mut kernel, CLIENT, CALL_WRITE_BUFFER, SERVER_PID, [42, 5, 0x50000, 16]);
        run(&mut kernel, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        run(&mut kernel, 3, 1, SERVER_PID, [4; 4]);
        run(&mut kernel, SERVER, CALL_EXCHANGE_BUFFER, ARCHIVE_PID, exchange);
        run(&mut kernel, ARCHIVE_SLOT, 2, 0, [0; 4]);
        assert_eq!(kernel.tasks[ARCHIVE_SLOT].frame.payload(), [17, 0, 0, exchange[3]]);
        assert_eq!(kernel.tasks[ARCHIVE_SLOT].frame.regs[A], SERVER_PID);
        assert_eq!(kernel.reply_owner[SERVER], Some(CLIENT));
        assert_eq!(kernel.reply_owner[ARCHIVE_SLOT], Some(SERVER));

        for (op, pid, words) in [
            (COPY_TO_CALLER, 1, [0x70000, 1, 0, 0]),
            (COPY_TO_CALLER, SERVER_PID, [0x70000, 1, 0, 0]),
            (COPY_FROM_CALLER, SERVER_PID, [0x70000, 18, 0, 0]),
            (3, 1, [0; 4]),
        ] {
            run(&mut kernel, ARCHIVE_SLOT, op, pid, words);
            assert_eq!(kernel.tasks[ARCHIVE_SLOT].frame.regs[EX], u32::MAX);
        }

        for (op, expected) in [
            (COPY_FROM_CALLER, BufferCopy {
                source_root: 0x3000, source: 0x60000, destination_root: 0x4000, destination: 0x70000, len: 17,
            }),
            (COPY_TO_CALLER, BufferCopy {
                source_root: 0x4000, source: 0x70000, destination_root: 0x3000, destination: 0x60000, len: reply_len,
            }),
        ] {
            kernel.current = ARCHIVE_SLOT;
            let mut frame = kernel.tasks[ARCHIVE_SLOT].frame;
            frame.complete(op, SERVER_PID, [0x70000, expected.len, 0, 0]);
            kernel.trap(frame, |_, _| unreachable!(), |_| unreachable!(), |operation| {
                let BufferOperation::Copy(copy) = operation else { panic!("expected scalar transfer") };
                assert_eq!(copy, expected);
                Ok(())
            });
            assert_eq!(kernel.tasks[ARCHIVE_SLOT].frame.regs[EX], 0);
            run(&mut kernel, ARCHIVE_SLOT, op, SERVER_PID, [0x70000, expected.len, 0, 0]);
            assert_eq!(kernel.tasks[ARCHIVE_SLOT].frame.regs[EX], u32::MAX);
        }
        run(&mut kernel, ARCHIVE_SLOT, 3, SERVER_PID, [0, reply_len + 1, 0, 0]);
        assert_eq!(kernel.tasks[SERVER].state, State::AwaitingReply);
        run(&mut kernel, ARCHIVE_SLOT, 3, SERVER_PID, [0, reply_len, 0, 0]);
        assert_eq!(kernel.tasks[SERVER].frame.payload(), [0, reply_len, 0, 0]);
        assert_eq!(kernel.tasks[CLIENT].state, State::AwaitingReply);
        run(&mut kernel, SERVER, 3, 1, [0; 4]);
        run(&mut kernel, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        assert_eq!(kernel.tasks[SERVER].frame.regs[A], 4);
    }

    #[test]
    fn the_larger_frame_limit_is_private_to_the_archive_endpoint() {
        let mut kernel = boot_four_with_services(BOOT_ARCHIVE | BOOT_GRAPHICS);
        let extended = IO_BUFFER_MAX as u32 + 1;
        run(&mut kernel, CLIENT, CALL_WRITE_BUFFER, SERVER_PID, [42, 0, 0x50000, extended]);
        assert_eq!(kernel.tasks[CLIENT].frame.payload()[0], EINVAL);
        run(&mut kernel, SERVER, CALL_EXCHANGE_BUFFER, GRAPHICS_PID, [17, 0, 0x60000, extended]);
        assert_eq!(kernel.tasks[SERVER].frame.payload()[0], EINVAL);
        let oversized = dcpu32_os_abi::ARCHIVE_FRAME_MAX as u32 + 1;
        run(&mut kernel, SERVER, CALL_EXCHANGE_BUFFER, ARCHIVE_PID, [17, 0, 0x60000, oversized]);
        assert_eq!(kernel.tasks[SERVER].frame.payload()[0], EINVAL);
    }

    #[test]
    fn archive_death_releases_only_its_queued_or_delivered_call() {
        for delivered in [false, true] {
            let mut kernel = boot_four_with_archive(true);
            run(&mut kernel, CLIENT, 1, SERVER_PID, [1; 4]);
            run(&mut kernel, SERVER, RECEIVE_EVENT, 0, [0; 4]);
            run(&mut kernel, 3, 1, SERVER_PID, [4; 4]);
            let exchange = [20, 0, 0x8000, 64];
            run(&mut kernel, SERVER, CALL_EXCHANGE_BUFFER, ARCHIVE_PID, exchange);
            if delivered {
                run(&mut kernel, ARCHIVE_SLOT, 2, 0, [0; 4]);
            }
            run(&mut kernel, ARCHIVE_SLOT, 0, 0, [0; 4]);
            assert_eq!(kernel.tasks[SERVER].state, State::Ready);
            assert_eq!(kernel.tasks[SERVER].frame.payload()[0], ESRCH);
            assert_eq!(kernel.tasks[CLIENT].state, State::AwaitingReply);
            run(&mut kernel, SERVER, CALL_EXCHANGE_BUFFER, ARCHIVE_PID, exchange);
            assert_eq!(kernel.tasks[SERVER].frame.payload()[0], ESRCH);
            run(&mut kernel, SERVER, 3, 1, [0; 4]);
            run(&mut kernel, SERVER, RECEIVE_EVENT, 0, [0; 4]);
            assert_eq!(kernel.tasks[SERVER].frame.regs[A], 4);
            run(&mut kernel, SERVER, FORK_CALLER, 4, [0; 4]);
            assert_eq!(kernel.tasks[SERVER].frame.payload()[0], 5);
        }
    }

    #[test]
    fn uart_interest_ends_when_ipc_or_uart_wakes_the_receiver() {
        let mut k = boot_four();
        run(&mut k, SERVER, RECEIVE_EVENT, 0, [RECEIVE_UART, 0, 0, 0]);
        assert!(k.waiting_for_uart());
        run(&mut k, CLIENT, 1, SERVER_PID, [7; 4]);
        assert!(!k.waiting_for_uart());
        k.uart_ready();
        assert_eq!(k.tasks[SERVER].frame.regs[A], 1);
        assert_eq!(k.tasks[SERVER].frame.payload(), [7; 4]);
        run(&mut k, SERVER, 3, 1, [0; 4]);

        run(&mut k, SERVER, RECEIVE_EVENT, 0, [RECEIVE_UART, 0, 0, 0]);
        assert!(k.waiting_for_uart());
        k.uart_ready();
        assert!(!k.waiting_for_uart());
        assert_eq!(k.tasks[SERVER].frame.regs[A], 0);
        assert_eq!(k.tasks[SERVER].frame.payload(), [0, EVENT_UART, 0, 0]);

        run(&mut k, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        k.uart_ready();
        assert_eq!(k.tasks[SERVER].state, State::Receiving(Receive::Events { devices: 0 }));
    }

    #[test]
    fn keyboard_irq_wakes_only_a_receiver_watching_keyboard() {
        let mut kernel = boot_four();
        run(&mut kernel, SERVER, RECEIVE_EVENT, 0, [RECEIVE_UART, 0, 0, 0]);
        kernel.keyboard_ready();
        assert!(kernel.waiting_for_uart());
        kernel.uart_ready();
        run(&mut kernel, SERVER, RECEIVE_EVENT, 0, [RECEIVE_KEYBOARD, 0, 0, 0]);
        assert!(!kernel.waiting_for_uart());
        assert!(kernel.waiting_for_keyboard());
        kernel.uart_ready();
        assert!(kernel.waiting_for_keyboard());
        kernel.keyboard_ready();
        assert!(!kernel.waiting_for_keyboard());
        assert_eq!(kernel.tasks[SERVER].frame.payload(), [0, EVENT_KEYBOARD, 0, 0]);
    }

    #[test]
    fn a_deferred_call_stays_asleep_until_cancellation_is_acknowledged() {
        use dcpu32_os_abi::signal::{RESTART_DEFERRED, SA_RESTART, SIGUSR1};

        for flags in [0, SA_RESTART] {
            let mut k = boot_four();
            let signal = SIGUSR1 as u32;
            run(&mut k, CLIENT, SIGACTION, signal, [0x500000, 0, flags, 0x500004]);
            run(&mut k, CLIENT, 1, SERVER_PID, [0; 4]);
            run(&mut k, SERVER, RECEIVE_EVENT, 0, [0; 4]);
            if flags == 0 {
                // A signal can arrive before the service enters the deferred state.
                run(&mut k, 3, KILL, 1, [signal, 0, 0, 0]);
                assert_eq!(k.tasks[CLIENT].state, State::AwaitingReply);
                run(&mut k, SERVER, DEFER_REPLY, 1, [0; 4]);
                run(&mut k, SERVER, RECEIVE_EVENT, 0, [0; 4]);
            } else {
                run(&mut k, SERVER, DEFER_REPLY, 1, [0; 4]);
                run(&mut k, SERVER, RECEIVE_EVENT, 0, [RECEIVE_UART, 0, 0, 0]);
                assert!(k.waiting_for_uart());
                run(&mut k, 3, KILL, 1, [signal, 0, 0, 0]);
                assert!(!k.waiting_for_uart());
            }
            assert_eq!(k.tasks[SERVER].frame.regs[A], 0);
            assert_eq!(k.tasks[SERVER].frame.payload(), [1, EVENT_INTERRUPT, 0, 0]);
            run(&mut k, 3, CANCEL_DEFERRED, 1, [0; 4]);
            assert_eq!(k.tasks[3].frame.regs[EX], u32::MAX);
            run(&mut k, SERVER, CANCEL_DEFERRED, 1 + MAX_TASKS as u32, [0; 4]);
            assert_eq!(k.tasks[SERVER].frame.regs[EX], u32::MAX);
            assert_eq!(k.tasks[CLIENT].state, State::DeferredReply { restart: true });
            run(&mut k, SERVER, CANCEL_DEFERRED, 1, [0; 4]);
            assert_eq!(k.tasks[SERVER].frame.regs[EX], 0);
            assert_eq!(k.deferred_interrupts, 0);
            k.current = CLIENT;
            assert!(!k.selected(no_user_write).is_null());
            assert_eq!(k.tasks[CLIENT].frame.pc, 0x500000);
            run(&mut k, CLIENT, SIGRETURN, 0, [0; 4]);
            let frame = k.tasks[CLIENT].frame;
            assert_eq!(frame.regs[EX], u32::MAX);
            assert_eq!(frame.regs[B], if flags == 0 { 4 } else { RESTART_DEFERRED });
        }
    }

    #[test]
    fn deferred_thread_cancellation_waits_for_server_acknowledgment() {
        for request_early in [false, true] {
            let mut k = boot_four();
            k.tasks[3].process_id = k.tasks[CLIENT].process_id;
            let cancellation = process_abi::THREAD_CANCEL;
            let request = [process_abi::CANCEL_REQUEST, 0, 0, 0];
            run(&mut k, CLIENT, 1, SERVER_PID, [0; 4]);
            run(&mut k, SERVER, RECEIVE_EVENT, 0, [0; 4]);
            if request_early {
                run(&mut k, 3, cancellation, 1, request);
                assert_eq!(k.tasks[CLIENT].state, State::AwaitingReply);
            }
            run(&mut k, SERVER, DEFER_REPLY, 1, [DEFER_CANCELLABLE, 0, 0, 0]);
            run(&mut k, SERVER, RECEIVE_EVENT, 0, [0; 4]);
            if !request_early {
                run(&mut k, 3, cancellation, 1, request);
            }
            assert_eq!(k.tasks[SERVER].frame.payload(), [1, EVENT_INTERRUPT, 0, 0]);
            assert_eq!(k.tasks[CLIENT].state, State::DeferredReply { restart: true });
            run(&mut k, 3, CANCEL_DEFERRED, 1, [0; 4]);
            assert_eq!(k.tasks[3].frame.regs[EX], u32::MAX);
            run(&mut k, SERVER, CANCEL_DEFERRED, 1, [0; 4]);
            assert_eq!(k.tasks[CLIENT].state, State::Ready);
            assert_eq!(k.tasks[CLIENT].frame.payload()[0], process_abi::CANCEL_PENDING);
            assert_eq!(k.deferred_interrupts, 0);
        }
    }

    #[test]
    fn cancelled_masked_exchange_preserves_the_original_mask_and_pending_signal() {
        use dcpu32_os_abi::signal::{signal_bit, SIGPENDING, SIGUSR1, SIG_BLOCK};

        let mut k = boot_four();
        k.tasks[3].process_id = k.tasks[CLIENT].process_id;
        let bit = signal_bit(SIGUSR1).unwrap();
        run(&mut k, CLIENT, SIGMASK, SIG_BLOCK, [bit, 1, 0, 0]);
        run(&mut k, CLIENT, MASKED_EXCHANGE_BUFFER, 0, [0, 8, 0x60000, 8]);
        run(&mut k, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        run(&mut k, SERVER, DEFER_REPLY, 1, [DEFER_CANCELLABLE | DEFER_INTERRUPTIBLE, 0, 0, 0]);
        run(&mut k, 3, process_abi::THREAD_CANCEL, 1, [process_abi::CANCEL_REQUEST, 0, 0, 0]);
        k.queue_signal(CLIENT, SIGUSR1).unwrap();
        run(&mut k, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        assert_eq!(k.tasks[SERVER].frame.payload(), [1, EVENT_INTERRUPT, 0, 0]);
        run(&mut k, SERVER, CANCEL_DEFERRED, 1, [0; 4]);
        assert_eq!(k.tasks[CLIENT].frame.payload()[0], process_abi::CANCEL_PENDING);
        k.current = CLIENT;
        assert!(!k.selected(no_user_write).is_null());
        assert_eq!(k.tasks[CLIENT].frame.payload()[0], process_abi::CANCEL_PENDING);
        run(&mut k, CLIENT, SIGPENDING, 0, [0; 4]);
        assert_eq!(k.tasks[CLIENT].frame.payload()[0], bit);
        run(&mut k, CLIENT, SIGMASK, SIG_BLOCK, [0; 4]);
        assert_eq!(k.tasks[CLIENT].frame.payload()[0], bit);
    }

    #[test]
    fn posix_service_reads_the_current_top_priority_of_deferred_clients() {
        use dcpu32_os_abi::process::{SCHEDULING_INFO, SCHED_DEFERRED_PRIORITY, SCHED_FIFO};
        let mut k = boot_four();
        for slot in [CLIENT, 3] {
            k.tasks[slot].state = State::DeferredReply { restart: true };
        }
        let candidates = (1 << CLIENT) | (1 << 3);
        let request = [candidates | (1 << SERVER), 0, 0, 1 << 31];
        let query = |k: &mut Kernel| {
            run(k, SERVER, SCHEDULING_INFO, SCHED_DEFERRED_PRIORITY, request);
            let [ready, second, third, fourth] = k.tasks[SERVER].frame.payload();
            assert_eq!([second, third, fourth], [0; 3]);
            ready
        };
        assert_eq!(query(&mut k), candidates);
        k.set_scheduling(3, Scheduling::new(SCHED_FIFO, 2).unwrap(), false);
        assert_eq!(query(&mut k), 1 << 3);
        k.deferred_interrupts = 1 << 3;
        assert_eq!(query(&mut k), 1 << CLIENT);
        k.tasks[CLIENT].state = State::Ready;
        run(&mut k, CLIENT, SCHEDULING_INFO, SCHED_DEFERRED_PRIORITY, request);
        assert_eq!(k.tasks[CLIENT].frame.regs[EX], u32::MAX);
    }

    #[test]
    fn completing_a_deferred_call_invalidates_the_cancellation() {
        use dcpu32_os_abi::signal::SIGUSR1;
        let mut k = boot_four();
        let signal = SIGUSR1 as u32;
        run(&mut k, CLIENT, SIGACTION, signal, [0x500000, 0, 0, 0x500004]);
        run(&mut k, CLIENT, 1, SERVER_PID, [0; 4]);
        run(&mut k, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        run(&mut k, SERVER, DEFER_REPLY, 1, [0; 4]);
        run(&mut k, 3, KILL, 1, [signal, 0, 0, 0]);
        let data = [0, 1, u32::from(b'Q'), 0];
        run(&mut k, SERVER, 3, 1, data);
        assert_eq!(k.deferred_interrupts, 0);
        run(&mut k, SERVER, CANCEL_DEFERRED, 1, [0; 4]);
        assert_eq!(k.tasks[SERVER].frame.regs[EX], u32::MAX);
        k.current = CLIENT;
        assert!(!k.selected(no_user_write).is_null());
        assert_eq!(k.tasks[CLIENT].frame.pc, 0x500000);
        run(&mut k, CLIENT, SIGRETURN, 0, [0; 4]);
        assert_eq!(k.tasks[CLIENT].frame.payload(), data);
        run(&mut k, CLIENT, 1, SERVER_PID, [0; 4]);
        run(&mut k, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        assert_eq!(k.tasks[SERVER].frame.regs[A], 1);
        run(&mut k, SERVER, CANCEL_DEFERRED, 1, [0; 4]);
        assert_eq!(k.tasks[SERVER].frame.regs[EX], u32::MAX);
        assert_eq!(k.tasks[CLIENT].state, State::AwaitingReply);
    }

    #[test]
    fn cancelled_deferred_call_retries_when_continue_discards_the_stop_signal() {
        use dcpu32_os_abi::signal::{SIGCONT, SIGTTIN};

        let mut k = boot();
        let (slot, child) = fork(&mut k, CLIENT);
        run(&mut k, slot, SIGACTION, SIGTTIN as u32, [0x500000, 0, 0, 0x500004]);
        run(&mut k, slot, 1, SERVER_PID, [77, 0, 0, 0]);
        run(&mut k, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        run(&mut k, SERVER, DEFER_REPLY, child, [0; 4]);
        run(&mut k, CLIENT, KILL, child, [SIGTTIN as u32, 0, 0, 0]);
        run(&mut k, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        assert_eq!(k.tasks[SERVER].frame.payload(), [child, EVENT_INTERRUPT, 0, 0]);
        run(&mut k, CLIENT, KILL, child, [SIGCONT as u32, 0, 0, 0]);
        run(&mut k, SERVER, CANCEL_DEFERRED, child, [0; 4]);
        k.current = slot;
        assert!(!k.selected(no_user_write).is_null());
        assert_eq!(k.tasks[slot].frame.payload(), [RESTART_DEFERRED, 0, 0, 0]);
    }

    #[test]
    fn deferred_signal_reply_targets_the_waiting_writer() {
        use dcpu32_os_abi::signal::{signal_bit, SIGPIPE, SIG_BLOCK};
        let mut kernel = boot_four();
        let bit = signal_bit(SIGPIPE).unwrap();
        run(&mut kernel, CLIENT, SIGMASK, SIG_BLOCK, [bit, 1, 0, 0]);
        run(&mut kernel, CLIENT, 1, SERVER_PID, [0; 4]);
        run(&mut kernel, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        run(&mut kernel, SERVER, DEFER_REPLY, 1, [0; 4]);
        run(&mut kernel, SERVER, REPLY_SIGNAL, 3, [32, 0, 0, SIGPIPE as u32]);
        assert_eq!(kernel.tasks[SERVER].frame.regs[EX], u32::MAX);
        assert_eq!(kernel.tasks[CLIENT].state, State::DeferredReply { restart: true });
        run(&mut kernel, SERVER, REPLY_SIGNAL, 1, [32, 0, 0, SIGPIPE as u32]);
        assert_eq!(kernel.tasks[CLIENT].frame.payload(), [32, 0, 0, 0]);
        run(&mut kernel, CLIENT, SIGPENDING, 0, [0; 4]);
        assert_eq!(kernel.tasks[CLIENT].frame.payload(), [bit, 0, 0, 0]);
    }

    #[test]
    fn calls_queue_during_uart_wait_and_replies_follow_fifo() {
        let mut kernel = boot_four();
        syscall(&mut kernel, 1, SERVER_PID, [1; 4]);
        syscall(&mut kernel, 2, 0, [0; 4]); // server receives client 1
        kernel.current = SERVER;
        syscall(&mut kernel, 4, 0, [0; 4]); // server waits for UART
        syscall(&mut kernel, 1, SERVER_PID, [3; 4]); // client 3 queues
        syscall(&mut kernel, 1, SERVER_PID, [4; 4]); // client 4 queues

        assert!(kernel.selected(no_user_write).is_null());
        kernel.uart_ready();
        assert!(!kernel.selected(no_user_write).is_null());
        assert_eq!(kernel.tasks[SERVER].frame.regs[EX], 0);
        syscall(&mut kernel, 3, 3, [0; 4]); // cannot reply to a queued client
        assert_eq!(kernel.tasks[SERVER].frame.regs[EX], u32::MAX);
        assert_eq!(kernel.reply_owner[SERVER], Some(0));
        syscall(&mut kernel, 3, 1, [1; 4]);

        for pid in [3, 4] {
            kernel.current = SERVER;
            syscall(&mut kernel, 2, 0, [0; 4]);
            assert_eq!(kernel.tasks[SERVER].frame.regs[A], pid);
            assert_eq!(kernel.tasks[SERVER].frame.payload(), [pid; 4]);
            kernel.current = SERVER;
            syscall(&mut kernel, 3, pid, [pid; 4]);
        }
        assert_eq!(kernel.pending_count, 0);
        assert_eq!(kernel.reply_owner[SERVER], None);
    }

    #[test]
    fn server_death_releases_all_queued_callers_and_reply_owner() {
        let mut kernel = boot_four();
        syscall(&mut kernel, 1, SERVER_PID, [1; 4]);
        syscall(&mut kernel, 2, 0, [0; 4]);
        syscall(&mut kernel, 1, SERVER_PID, [3; 4]);
        syscall(&mut kernel, 1, SERVER_PID, [4; 4]);
        syscall(&mut kernel, 0, 0, [0; 4]);
        for slot in [0, 2, 3] {
            assert_eq!(kernel.tasks[slot].state, State::Ready);
            assert_eq!(kernel.tasks[slot].frame.regs[EX], u32::MAX);
        }
        assert_eq!(kernel.tasks[SERVER].state, State::Dead);
    }

    #[test]
    fn deferred_reply_survives_another_call_and_requires_the_exact_pid() {
        let mut kernel = boot_four();
        run(&mut kernel, CLIENT, 1, SERVER_PID, [1; 4]);
        run(&mut kernel, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        run(&mut kernel, SERVER, DEFER_REPLY, 3, [0; 4]);
        assert_eq!(kernel.tasks[SERVER].frame.regs[EX], u32::MAX);
        assert_eq!(kernel.reply_owner[SERVER], Some(CLIENT));
        run(&mut kernel, SERVER, DEFER_REPLY, 1, [0; 4]);
        assert_eq!(kernel.tasks[CLIENT].state, State::DeferredReply { restart: true });
        assert_eq!(kernel.reply_owner[SERVER], None);

        run(&mut kernel, 2, 1, SERVER_PID, [3; 4]);
        run(&mut kernel, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        run(&mut kernel, SERVER, 3, 1 + MAX_TASKS as u32, [0; 4]);
        assert_eq!(kernel.tasks[SERVER].frame.regs[EX], u32::MAX);
        assert_eq!(kernel.tasks[CLIENT].state, State::DeferredReply { restart: true });
        run(&mut kernel, SERVER, 3, 1, [7; 4]);
        assert_eq!(kernel.tasks[CLIENT].frame.payload(), [7; 4]);
        assert_eq!(kernel.tasks[CLIENT].state, State::Ready);
        assert_eq!(kernel.reply_owner[SERVER], Some(2));
        run(&mut kernel, SERVER, DEFER_REPLY, 3, [0; 4]);
        run(&mut kernel, SERVER, 0, 0, [0; 4]);
        assert_eq!(kernel.tasks[2].state, State::Ready);
        assert_eq!(kernel.tasks[2].frame.regs[EX], u32::MAX);
    }

    #[test]
    fn exit_notifications_bypass_queued_calls_and_wake_the_receiver() {
        let mut kernel = boot_four();
        run(&mut kernel, CLIENT, 1, SERVER_PID, [1; 4]);
        run(&mut kernel, 2, 0, 0, [0; 4]);
        run(&mut kernel, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        assert_eq!(kernel.tasks[SERVER].frame.regs[A], 0);
        assert_eq!(kernel.tasks[SERVER].frame.payload(), [3, 0, 0, 0]);
        assert_eq!(kernel.reply_owner[SERVER], None);
        run(&mut kernel, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        assert_eq!(kernel.tasks[SERVER].frame.regs[A], 1);
        run(&mut kernel, SERVER, 3, 1, [0; 4]);
        run(&mut kernel, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        assert_eq!(kernel.tasks[SERVER].state, State::Receiving(Receive::Events { devices: 0 }));
        run(&mut kernel, 3, 0, 0, [0; 4]);
        assert_eq!(kernel.tasks[SERVER].state, State::Ready);
        assert_eq!(kernel.tasks[SERVER].frame.payload(), [4, 0, 0, 0]);
    }

    #[test]
    fn write_buffer_is_bounded_to_the_authenticated_outstanding_call() {
        let mut kernel = boot_four();
        for (start, size, error) in [
            (0x50000, 0, EINVAL),
            (0x50000, IO_BUFFER_MAX as u32 + 1, EINVAL),
            (u32::MAX - 2, 4, EFAULT),
        ] {
            run(&mut kernel, CLIENT, CALL_WRITE_BUFFER, SERVER_PID, [42, 5, start, size]);
            assert_eq!(kernel.tasks[CLIENT].frame.payload()[0], error);
        }
        run(&mut kernel, CLIENT, CALL_WRITE_BUFFER, SERVER_PID, [42, 5, 0x50000, 128]);
        run(&mut kernel, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        assert_eq!(kernel.tasks[SERVER].frame.payload(), [42, 5, 0, 128]);
        for (slot, pid, size) in [
            (2, 1, 128),
            (SERVER, 1 + MAX_TASKS as u32, 128),
            (SERVER, 1, 129),
        ] {
            run(&mut kernel, slot, COPY_TO_CALLER, pid, [0x60000, size, 0, 0]);
            assert_eq!(kernel.tasks[slot].frame.regs[EX], u32::MAX);
        }
        kernel.current = SERVER;
        let mut frame = kernel.tasks[SERVER].frame;
        frame.complete(COPY_TO_CALLER, 1, [0x60000, 127, 0, 0]);
        kernel.trap(frame, |_, _| unreachable!(), |_| unreachable!(), |operation| {
                let BufferOperation::Copy(copy) = operation else { panic!("expected scalar transfer") };
            assert_eq!(copy, BufferCopy {
                source_root: 0x3000,
                source: 0x60000,
                destination_root: 0x2000,
                destination: 0x50000,
                len: 127,
            });
            Ok(())
        });
        assert_eq!(kernel.tasks[SERVER].frame.regs[EX], 0);
        run(&mut kernel, SERVER, COPY_TO_CALLER, 1, [0x60000, 1, 0, 0]);
        assert_eq!(kernel.tasks[SERVER].frame.payload()[0], EINVAL);
        run(&mut kernel, SERVER, 3, 1, [0, 127, 0, 0]);
        assert_eq!(kernel.tasks[CLIENT].frame.payload(), [0, 127, 0, 0]);
        run(&mut kernel, SERVER, COPY_TO_CALLER, 1, [0x60000, 1, 0, 0]);
        assert_eq!(kernel.tasks[SERVER].frame.payload()[0], EINVAL);
        run(&mut kernel, CLIENT, 1, SERVER_PID, [42, 5, 0x50000, 128]);
        run(&mut kernel, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        run(&mut kernel, SERVER, COPY_TO_CALLER, 1, [0x60000, 1, 0, 0]);
        assert_eq!(kernel.tasks[SERVER].frame.payload()[0], EINVAL);
    }

    #[test]
    fn read_buffer_only_copies_from_the_blocked_client_and_consumes_the_grant() {
        let mut kernel = boot_four();
        run(&mut kernel, CLIENT, CALL_READ_BUFFER, SERVER_PID, [42, 5, 0x50000, 128]);
        run(&mut kernel, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        assert_eq!(kernel.tasks[SERVER].frame.payload(), [42, 5, 0, 128]);
        run(&mut kernel, SERVER, COPY_TO_CALLER, 1, [0x60000, 128, 0, 0]);
        assert_eq!(kernel.tasks[SERVER].frame.payload()[0], EINVAL);
        run(&mut kernel, SERVER, COPY_FROM_CALLER, 3, [0x60000, 128, 0, 0]);
        assert_eq!(kernel.tasks[SERVER].frame.regs[EX], u32::MAX);
        run(&mut kernel, SERVER, COPY_FROM_CALLER, 1, [0x60000, 129, 0, 0]);
        assert_eq!(kernel.tasks[SERVER].frame.payload()[0], EINVAL);
        kernel.current = SERVER;
        let mut frame = kernel.tasks[SERVER].frame;
        frame.complete(COPY_FROM_CALLER, 1, [0x60000, 128, 0, 0]);
        kernel.trap(frame, |_, _| unreachable!(), |_| unreachable!(), |operation| {
                let BufferOperation::Copy(copy) = operation else { panic!("expected scalar transfer") };
            assert_eq!(copy, BufferCopy {
                source_root: 0x2000,
                source: 0x50000,
                destination_root: 0x3000,
                destination: 0x60000,
                len: 128,
            });
            Ok(())
        });
        assert_eq!(kernel.tasks[SERVER].frame.regs[EX], 0);
        run(&mut kernel, SERVER, COPY_FROM_CALLER, 1, [0x60000, 1, 0, 0]);
        assert_eq!(kernel.tasks[SERVER].frame.payload()[0], EINVAL);
    }

    #[test]
    fn call_reply_works_in_both_rendezvous_orders() {
        for server_first in [true, false] {
            let mut kernel = boot();
            if server_first {
                kernel.current = SERVER;
                syscall(&mut kernel, 2, 99, [88; 4]);
                assert_eq!(kernel.current, CLIENT);
                assert_eq!(kernel.tasks[SERVER].state, State::Receiving(Receive::Plain));
            }
            syscall(&mut kernel, 1, 2, [1, 2, 3, 4]);
            assert_eq!(kernel.current, SERVER);
            if !server_first {
                assert_eq!(kernel.tasks[CLIENT].state, State::Sending);
                syscall(&mut kernel, 2, 99, [88; 4]);
            }
            assert_eq!(kernel.tasks[CLIENT].state, State::AwaitingReply);
            let received = kernel.tasks[SERVER].frame;
            assert_eq!((received.regs[EX], received.regs[A]), (0, 1));
            assert_eq!(received.payload(), [1, 2, 3, 4]);
            assert_eq!((received.regs[SP], received.regs[TP]), (0x7fe0, 0x7ff0));
            assert_eq!(received.root, 0x3000);
            // An invalid reply or premature receive leaves the outstanding call intact.
            for (op, dest) in [(3, 2), (2, 0)] {
                syscall(&mut kernel, op, dest, [0; 4]);
                assert_eq!(kernel.tasks[SERVER].frame.regs[EX], u32::MAX);
                assert_eq!(kernel.tasks[CLIENT].state, State::AwaitingReply);
            }
            syscall(&mut kernel, 3, 1, [8, 7, 6, 5]);
            assert_eq!(kernel.current, CLIENT);
            let reply = kernel.tasks[CLIENT].frame;
            assert_eq!((reply.regs[EX], reply.regs[A]), (0, 2));
            assert_eq!(reply.payload(), [8, 7, 6, 5]);
            assert_eq!(
                (reply.pc, reply.root, reply.regs[SP], reply.regs[TP]),
                (0x400004, 0x2000, 0x6fe0, 0x6ff0)
            );
        }
    }

    #[test]
    fn peer_fault_wakes_receiver_and_subsequent_receive_fails() {
        let mut kernel = boot();
        kernel.current = SERVER;
        syscall(&mut kernel, 2, 0, [0; 4]);
        let fault = kernel.tasks[CLIENT].frame;
        kernel.fault_trap(fault, UserFault { kind: FaultKind::Unmapped, address: 0 }, no_user_write);
        assert_eq!(kernel.current, SERVER);
        assert_eq!(kernel.tasks[CLIENT].state, State::Dead);
        assert_eq!(kernel.tasks[SERVER].frame.regs[EX], u32::MAX);
        syscall(&mut kernel, 2, 0, [77; 4]);
        assert_eq!(kernel.tasks[SERVER].frame.regs[EX], u32::MAX);
        assert_eq!(kernel.tasks[SERVER].frame.payload(), [0; 4]);
        syscall(&mut kernel, 0, 0, [0; 4]);
        assert!(kernel.selected(no_user_write).is_null());
    }

    #[test]
    fn server_death_wakes_pending_call_before_or_after_receive() {
        for receive in [false, true] {
            let mut kernel = boot();
            syscall(&mut kernel, 1, 2, [12; 4]);
            if receive {
                syscall(&mut kernel, 2, 0, [0; 4]);
            }
            syscall(&mut kernel, 0, 0, [0; 4]);
            assert_eq!(kernel.current, CLIENT);
            assert_eq!(kernel.tasks[CLIENT].frame.regs[EX], u32::MAX);
            syscall(&mut kernel, 1, 2, [99; 4]);
            assert_eq!(kernel.tasks[CLIENT].frame.regs[EX], u32::MAX);
        }
    }

    #[test]
    fn roles_and_destinations_do_not_confer_reply_rights() {
        for (task, op, dest) in [
            (CLIENT, 1, 1),
            (CLIENT, 2, 0),
            (CLIENT, 3, 1),
            (CLIENT, 4, 0),
            (SERVER, 1, 2),
            (SERVER, 3, 1),
            (SERVER, 4, 0),
            (CLIENT, 99, 1),
            (CLIENT, dcpu32_os_abi::CALLER_VECTOR_OFFSET, 1),
        ] {
            let mut kernel = boot();
            kernel.current = task;
            syscall(&mut kernel, op, dest, [99; 4]);
            assert_eq!(kernel.tasks[task].frame.regs[EX], u32::MAX);
            assert_eq!(kernel.tasks[task].state, State::Ready);
            assert_eq!(kernel.tasks[1 - task].frame.payload(), [0; 4]);
        }
    }

    #[test]
    fn prefixed_vector_grants_one_extra_span_without_raising_the_payload_limit() {
        use dcpu32_os_abi::{IO_GRANT_SPANS_MAX, IO_VECTOR_MAX, PREFIXED_VECTOR};
        use vectors::VectorSpan;

        for count in [IO_GRANT_SPANS_MAX as u32, PREFIXED_VECTOR, PREFIXED_VECTOR | IO_GRANT_SPANS_MAX as u32] {
            let mut kernel = boot();
            run(&mut kernel, CLIENT, CALL_WRITE_VECTOR, SERVER_PID, [117, 6, 0x7000, count]);
            assert_eq!(kernel.tasks[CLIENT].frame.regs[EX], u32::MAX);
            assert_eq!(kernel.tasks[CLIENT].frame.regs[B], EINVAL);
        }

        let mut kernel = boot();
        kernel.current = CLIENT;
        kernel.tasks[CLIENT].frame.complete(
            CALL_WRITE_VECTOR, SERVER_PID, [117, 6, 0x7000, PREFIXED_VECTOR | IO_VECTOR_MAX as u32],
        );
        kernel.syscall(
            |_, _| unreachable!(), |_| unreachable!(),
            |operation| {
                let BufferOperation::Describe { address, spans, .. } = operation else { unreachable!() };
                assert_eq!(address, 0x7000);
                assert_eq!(spans.len(), IO_GRANT_SPANS_MAX);
                spans.fill(VectorSpan { address: 0x9000, length: 1 });
                spans[0].length = 4;
                spans[IO_VECTOR_MAX].address = 0xa000;
                Ok(())
            },
            |_| unreachable!(),
        );
        run(&mut kernel, SERVER, 2, 0, [0; 4]);
        let total = 4 + IO_VECTOR_MAX as u32;
        assert_eq!(kernel.tasks[SERVER].frame.payload(), [117, 6, 0, total]);
        kernel.copy_vector(CLIENT, true, 0xb000, total, &mut |operation| {
            let BufferOperation::Vector(vector) = operation else { unreachable!() };
            assert_eq!(vector.spans.len(), IO_GRANT_SPANS_MAX);
            assert_eq!(vector.spans[0].length, 4);
            assert_eq!(vector.spans[IO_VECTOR_MAX].address, 0xa000);
            assert_eq!(vector.offset, 0);
            assert_eq!(vector.count, total);
            Ok(())
        });
        assert_eq!(kernel.tasks[SERVER].frame.regs[EX], 0);
        kernel.copy_vector(CLIENT, true, 0xb000, 1, &mut |_| unreachable!());
        assert_eq!(kernel.tasks[SERVER].frame.regs[B], EINVAL);
    }

    #[test]
    fn positioned_vector_offset_is_frozen_and_bound_to_the_active_grant() {
        use dcpu32_os_abi::{CALLER_VECTOR_OFFSET, POSITIONED_VECTOR};
        use vectors::VectorSpan;

        let mut kernel = boot();
        let caller = kernel.tasks[CLIENT].pid;
        let offset = 0x1234_5678_89ab_cdefu64;
        let mut prefix = [0; 12];
        prefix[..8].copy_from_slice(&offset.to_le_bytes());
        prefix[8..].copy_from_slice(&0x7000u32.to_le_bytes());
        let mut source = VectorSpan { address: 0x9000, length: 10 };
        kernel.current = CLIENT;
        kernel.tasks[CLIENT].frame.complete(
            CALL_WRITE_VECTOR, SERVER_PID, [117, 6, 0x5ffc, POSITIONED_VECTOR | 1],
        );
        kernel.syscall(
            |_, _| unreachable!(), |_| unreachable!(),
            |operation| {
                match operation {
                    BufferOperation::ReadUser { address: 0x5ffc, output, .. } => output.copy_from_slice(&prefix),
                    BufferOperation::Describe { address: 0x7000, spans, .. } => spans[0] = source,
                    _ => unreachable!(),
                }
                Ok(())
            },
            |_| unreachable!(),
        );
        assert_eq!(kernel.tasks[CLIENT].state, State::Sending);
        prefix.fill(0);
        source.address = 0xa000;
        run(&mut kernel, SERVER, 2, 0, [0; 4]);
        assert_eq!(kernel.tasks[SERVER].frame.payload(), [117, 6, 0, 10]);
        for (pid, direction) in [(caller + MAX_TASKS as u32, 1), (caller, 0)] {
            run(&mut kernel, SERVER, CALLER_VECTOR_OFFSET, pid, [direction, 0, 0, 0]);
            assert_eq!(kernel.tasks[SERVER].frame.regs[EX], u32::MAX);
            assert_eq!(kernel.tasks[SERVER].frame.regs[B], EINVAL);
        }
        run(&mut kernel, SERVER, CALLER_VECTOR_OFFSET, caller, [1, 0, 0, 0]);
        assert_eq!(kernel.tasks[SERVER].frame.payload(), [offset as u32, (offset >> 32) as u32, 0, 0]);
        kernel.copy_vector(CLIENT, true, 0xb000, 10, &mut |operation| {
            let BufferOperation::Vector(vector) = operation else { unreachable!() };
            assert_ne!(vector.spans[0].address, source.address);
            assert_eq!(vector.spans[0].address, 0x9000);
            assert_eq!(vector.offset, 0);
            Ok(())
        });
        run(&mut kernel, SERVER, CALLER_VECTOR_OFFSET, caller, [1, 0, 0, 0]);
        assert_eq!(kernel.tasks[SERVER].frame.payload(), [offset as u32, (offset >> 32) as u32, 0, 0]);

        run(&mut kernel, SERVER, 3, caller, [0; 4]);
        kernel.current = CLIENT;
        kernel.tasks[CLIENT].frame.complete(CALL_WRITE_VECTOR, SERVER_PID, [117, 6, 0x7000, 1]);
        kernel.syscall(
            |_, _| unreachable!(), |_| unreachable!(),
            |operation| {
                let BufferOperation::Describe { spans, .. } = operation else { unreachable!() };
                spans[0] = source;
                Ok(())
            },
            |_| unreachable!(),
        );
        run(&mut kernel, SERVER, 2, 0, [0; 4]);
        run(&mut kernel, SERVER, CALLER_VECTOR_OFFSET, caller, [1, 0, 0, 0]);
        assert_eq!(kernel.tasks[SERVER].frame.regs[EX], u32::MAX);
        assert_eq!(kernel.tasks[SERVER].frame.regs[B], EINVAL);
    }

    fn run(kernel: &mut Kernel, slot: usize, op: u32, a: u32, words: [u32; 4]) {
        assert!(kernel.tasks[slot].runnable(), "task {slot} cannot execute a syscall");
        kernel.current = slot;
        syscall(kernel, op, a, words);
    }

    fn prepare(kernel: &mut Kernel, parent: usize) -> (usize, u32) {
        run(kernel, parent, 1, SERVER_PID, [77; 4]);
        run(kernel, SERVER, 2, 0, [0; 4]);
        let owner = kernel.tasks[parent].pid;
        assert_eq!(kernel.tasks[SERVER].frame.regs[A], owner);
        run(kernel, SERVER, FORK_CALLER, owner, [0; 4]);
        let pid = kernel.tasks[SERVER].frame.regs[B];
        assert_eq!(kernel.tasks[SERVER].frame.regs[EX], 0);
        let slot = task_slot(pid).unwrap();
        assert_eq!(kernel.tasks[slot].state, State::ForkPending);
        assert_eq!(kernel.tasks[slot].frame.payload(), [0; 4]);
        assert_eq!(
            kernel.tasks[slot].frame.regs[SP],
            kernel.tasks[parent].frame.regs[SP]
        );
        assert_eq!(kernel.tasks[slot].frame.pc, kernel.tasks[parent].frame.pc);
        assert_ne!(
            kernel.tasks[slot].frame.root,
            kernel.tasks[parent].frame.root
        );
        (slot, pid)
    }

    fn fork(kernel: &mut Kernel, parent: usize) -> (usize, u32) {
        let (slot, child) = prepare(kernel, parent);
        let pid = kernel.tasks[parent].pid;
        run(kernel, SERVER, 3, pid, [0, child, 0, 0]);
        assert_eq!(kernel.tasks[slot].state, State::Ready);
        (slot, child)
    }

    #[test]
    fn fork_peer_must_not_jump_a_ready_process() {
        let mut k = Kernel::new();
        k.start(&[[0x2000, 10, 0], [0x3000, 20, 0], [0x4000, 30, 0]], 0);
        let (child, pid) = fork(&mut k, CLIENT);
        k.current = CLIENT;
        k.tasks[SERVER].stopped = true;
        assert!(k.fork_peer(CLIENT, child).is_none());
        assert_eq!(k.current, CLIENT);
        k.rotate();
        assert_eq!(k.current, 2);
        k.current = CLIENT;
        k.tasks[2].stopped = true;
        assert_eq!(k.fork_peer(CLIENT, child).unwrap().0, pid);
        k.set_scheduling(child, Scheduling::new(process_abi::SCHED_FIFO, 5).unwrap(), false);
        assert!(k.fork_peer(CLIENT, child).is_none());
        assert_eq!(k.current, CLIENT);
        k.rotate();
        assert_eq!(k.current, child);
    }

    #[test]
    fn fork_peer_requires_two_ready_independent_processes() {
        let mut k = boot();
        let (child, pid) = prepare(&mut k, CLIENT);
        k.current = CLIENT;
        assert!(k.fork_peer(CLIENT, child).is_none());
        let parent = k.selected_pid();
        run(&mut k, SERVER, 3, parent, [0, pid, 0, 0]);
        k.current = CLIENT;
        assert!(k.fork_peer(CLIENT, child).is_none());
        k.tasks[SERVER].stopped = true;
        assert_eq!(k.fork_peer(CLIENT, child).unwrap().0, pid);
        k.current = child;
        assert_eq!(k.fork_peer(CLIENT, child).unwrap().0, parent);
        k.tasks[CLIENT].stopped = true;
        assert!(k.fork_peer(CLIENT, child).is_none());
        k.tasks[CLIENT].stopped = false;
        k.tasks[child].frame.root = k.tasks[CLIENT].frame.root;
        assert!(k.fork_peer(CLIENT, child).is_none());
    }

    #[test]
    fn cpu_profile_survives_reap_and_checks_each_sample_destination() {
        use dcpu32_os_abi::profile::{Sample, ARM, READ, READ_V1, V1_BYTES};
        let mut k = boot();
        let (child, pid) = fork(&mut k, CLIENT);
        run(&mut k, child, ARM, 0, [0; 4]);
        assert_eq!(k.tasks[child].frame.regs[EX], 0);
        let mut frame = k.tasks[child].frame;
        frame.regs[SP] = 0x7ffc;
        k.current = child;
        k.profile_interrupt(&frame, 10, |_| panic!("armed before exec"));
        k.profile.exec(pid, true);
        for pc in 0..400 {
            frame.pc = pc * 4;
            k.profile_interrupt(&frame, 10, |op| {
                let BufferOperation::ReadUser { root, address, output } = op else { unreachable!() };
                assert_eq!(root, frame.root);
                if address == 0x8000 { return Err(EFAULT); }
                assert_eq!(address, 0x7ffc);
                output.copy_from_slice(&0x55112233u32.to_le_bytes());
                Ok(())
            });
        }
        run(&mut k, CLIENT, dcpu32_os_abi::profile::READ_V1, pid, [0x8000, 0, 0, 0]);
        assert_eq!(k.tasks[CLIENT].frame.regs[B], EAGAIN);
        run(&mut k, child, 0, 0, [0; 4]);
        run(&mut k, CLIENT, WAITPID, pid, [0; 4]);
        let (new_slot, later) = fork(&mut k, CLIENT);
        assert_eq!(new_slot, child);
        assert_ne!(pid, later);
        run(&mut k, new_slot, READ, pid, [0x8000, 0, 0, 0]);
        assert_eq!(k.tasks[new_slot].frame.regs[B], ESRCH);
        run(&mut k, SERVER, READ, pid, [0x8000, 1, 0, 0]);
        assert_eq!(k.tasks[SERVER].frame.regs[B], EPERM);
        let mut late = false;
        for i in 0..65 {
            k.tasks[CLIENT].frame.complete(READ_V1, pid, [0x8000, 0, 0, 0]);
            if i == 0 {
                k.read_profile(CLIENT, &mut |_| Err(EFAULT));
                assert_eq!(k.tasks[CLIENT].frame.regs[B], EFAULT);
                k.tasks[CLIENT].frame.complete(READ_V1, pid, [0x8000, 0, 0, 0]);
            }
            k.read_profile(CLIENT, &mut |op| {
                assert!(i < 64);
                let BufferOperation::WriteUser { address, bytes, .. } = op else { unreachable!() };
                assert_eq!(address, 0x8000);
                let mut sample = Sample::EMPTY;
                assert_eq!(bytes.len(), V1_BYTES);
                sample.as_bytes_mut()[..V1_BYTES].copy_from_slice(bytes);
                assert_eq!((sample.stack_len, sample.stack[0], sample.tid), (1, 0x55112233, pid));
                assert!(sample.stack[1..].iter().all(|w| *w == 0));
                late |= sample.pc >= 350 * 4;
                Ok(())
            });
            assert_eq!(k.tasks[CLIENT].frame.payload(), [u32::from(i < 64), 336, 0, 0]);
        }

        assert!(late);
        run(&mut k, new_slot, ARM, 0, [0; 4]);
        assert_eq!(k.tasks[new_slot].frame.regs[EX], 0);
        k.profile.exec(later, true);
        k.tasks[new_slot].group_ids = [42; 3];
        k.check_profile_credentials();
        k.current = new_slot;
        k.profile_interrupt(&frame, 100, |_| panic!("credentials changed"));
        run(&mut k, CLIENT, READ, later, [0x8000, 0, 0, 0]);
        assert_eq!(k.tasks[CLIENT].frame.payload(), [0; 4]);
    }

    #[test]
    fn profile_batch_keeps_fifo_and_uses_the_authenticated_reader() {
        use dcpu32_os_abi::profile::{Sample, ATTACH, READ_BATCH, RING, STOP};
        let mut kernel = boot();
        let (target, pid) = fork(&mut kernel, CLIENT);
        run(&mut kernel, CLIENT, ATTACH, pid, [0; 4]);
        let owner = kernel.tasks[CLIENT].pid;
        for pc in 1..=20 {
            kernel.profile_publish(target, Sample { pc, ..Sample::EMPTY });
        }
        let start = 0x8000;
        let call = |kernel: &mut Kernel, caller| {
            kernel.tasks[SERVER].frame.complete(READ_BATCH, pid, [start, caller, RING.slots(), 0]);
        };
        kernel.reply_owner[SERVER] = Some(CLIENT);
        call(&mut kernel, owner + MAX_TASKS as u32);
        kernel.read_profile_batch(&mut |_| panic!("wrong client cannot consume records"));
        assert_eq!(kernel.tasks[SERVER].frame.regs[B], EPERM);

        call(&mut kernel, owner);
        let mut writes = 0;
        kernel.read_profile_batch(&mut |_| {
            writes += 1;
            if writes == 2 { Err(EFAULT) } else { Ok(()) }
        });
        assert_eq!(kernel.tasks[SERVER].frame.regs[B], EFAULT);

        let mut pc = 1;
        for count in [RING.slots(), 20 - RING.slots()] {
            call(&mut kernel, owner);
            let mut offset = 0;
            kernel.read_profile_batch(&mut |op| {
                let BufferOperation::WriteUser { address, bytes, .. } = op else { unreachable!() };
                assert_eq!(address, start + offset);
                assert_eq!(u32::from_le_bytes(bytes[..4].try_into().unwrap()), pc);
                offset += bytes.len() as u32;
                pc += 1;
                Ok(())
            });
            assert_eq!(kernel.tasks[SERVER].frame.payload(), [count, 0, 0, 0]);
        }
        call(&mut kernel, owner);
        kernel.read_profile_batch(&mut |_| panic!("empty active stream"));
        assert_eq!(kernel.tasks[SERVER].frame.regs[B], EAGAIN);
        run(&mut kernel, CLIENT, STOP, pid, [0; 4]);
        kernel.reply_owner[SERVER] = Some(CLIENT);
        call(&mut kernel, owner);
        kernel.read_profile_batch(&mut |_| panic!("empty stopped stream"));
        assert_eq!(kernel.tasks[SERVER].frame.payload(), [0; 4]);
    }

    #[test]
    fn concurrent_collectors_limit_their_own_stack_and_legacy_prefix() {
        use dcpu32_os_abi::profile::{self, Sample, ATTACH, READ, READ_V1};
        let mut k = boot();
        let (target, pid) = fork(&mut k, CLIENT);
        let (small, _) = fork(&mut k, CLIENT);
        let (legacy, _) = fork(&mut k, CLIENT);
        run(&mut k, CLIENT, ATTACH, pid, [0, profile::STACK_WORDS as u32 + 1, 0, 0]);
        assert_eq!(k.tasks[CLIENT].frame.regs[B], EINVAL);
        run(&mut k, CLIENT, ATTACH, pid, [0, 512, 0, 0]);
        run(&mut k, small, ATTACH, pid, [0, 7, 0, 0]);
        run(&mut k, legacy, ATTACH, pid, [0, 128, 0, 0]);
        let mut frame = k.tasks[target].frame;
        frame.regs[SP] = 0x7ffc;
        k.current = target;
        k.profile_interrupt(&frame, 99, |op| {
            let BufferOperation::ReadUser {address, output, ..} = op else { unreachable!() };
            for (i, dst) in output.chunks_exact_mut(4).enumerate() {
                dst.copy_from_slice(&(address + 4*i as u32).to_le_bytes());
            }
            Ok(())
        });
        run(&mut k, target, 0, 0, [0; 4]);
        for (reader, op, expected) in [(CLIENT, READ, 512usize), (small, READ, 7), (legacy, READ_V1, 64)] {
            k.tasks[reader].frame.complete(op, pid, [0x8000, 0, 0, 0]);
            k.read_profile(reader, &mut |op| {
                let BufferOperation::WriteUser {bytes, ..} = op else { unreachable!() };
                let mut sample = Sample::EMPTY;
                assert_eq!(bytes.len(), if reader == legacy { profile::V1_BYTES } else { sample.as_bytes().len() });
                sample.as_bytes_mut()[..bytes.len()].copy_from_slice(bytes);
                assert_eq!(sample.stack_len as usize, expected);
                assert_eq!(sample.stack[expected-1], 0x7ffc + 4*(expected as u32 - 1));
                assert!(sample.stack[expected..].iter().all(|&word| word == 0));
                Ok(())
            });
            assert_eq!(k.tasks[reader].frame.regs[EX], 0);
        }
    }

    #[test]
    fn cpu_profile_streams_across_fork_exec_and_unload_for_independent_collectors() {
        use dcpu32_os_abi::profile::{self, Module, Sample, ATTACH, FOLLOW, MODULE_INFO, MODULE_LOAD, MODULE_UNLOAD, READ, STOP};
        let mut k = boot();
        let (target, pid) = fork(&mut k, CLIENT);
        let (sibling, _) = fork(&mut k, CLIENT);
        let (before_attach, before_pid) = fork(&mut k, target);
        run(&mut k, CLIENT, ATTACH, pid, [FOLLOW, 0, 0, 0]);
        assert_eq!(k.tasks[CLIENT].frame.regs[EX], 0);
        run(&mut k, sibling, ATTACH, pid, [0; 4]);
        assert_eq!(k.tasks[sibling].frame.regs[EX], 0);
        let (child, child_pid) = fork(&mut k, target);
        let read = |k: &mut Kernel, collector, pid| {
            let mut record = Sample::EMPTY;
            k.tasks[collector as usize].frame.complete(READ, pid, [0x8000, 0, 0, 0]);
            k.read_profile(collector, &mut |op| {
                let BufferOperation::WriteUser { bytes, .. } = op else { unreachable!() };
                record.as_bytes_mut().copy_from_slice(bytes);
                Ok(())
            });
            assert_eq!(k.tasks[collector].frame.regs[EX], 0);
            record
        };
        // One reader continuously drains while the other reaches capacity.
        for pc in 1..160 {
            k.profile_publish(target, Sample { pc, ..Sample::EMPTY });
            let sample = read(&mut k, CLIENT, pid);
            assert_eq!((sample.pid, sample.pc), (pid, pc));
        }
        let sample = read(&mut k, sibling, pid);
        assert_eq!(sample.pc, 1);
        assert_eq!(k.tasks[sibling].frame.regs[C], 95);
        k.profile_publish(before_attach, Sample::EMPTY);
        assert_eq!(read(&mut k, CLIENT, pid).pid, before_pid);
        k.profile_publish(child, Sample::EMPTY);
        assert_eq!(read(&mut k, CLIENT, pid).pid, child_pid);

        let module = Module { start: 0x9000, end: 0xa000, bias: 0x9000, ..Module::EMPTY };
        k.tasks[child].frame.complete(MODULE_LOAD, 0x8000, [0; 4]);
        k.profile_module(child, MODULE_LOAD, &mut |op| {
            let BufferOperation::ReadUser { output, .. } = op else { unreachable!() };
            output.copy_from_slice(module.as_bytes());
            Ok(())
        });
        assert_eq!(k.tasks[child].frame.regs[EX], 0);
        let old = k.profile_image_id(child);
        let captured = k.profile_snapshot(child, &k.tasks[child].frame, &mut |_| Err(EFAULT));
        k.profile_publish(child, captured);
        run(&mut k, child, MODULE_UNLOAD, module.start, [0; 4]);
        k.profile.exec(child_pid, true);
        let captured = read(&mut k, CLIENT, pid);
        assert_eq!(captured.image_id, old);
        assert_ne!(k.profile_image_id(child), old);
        let key = captured.modules[0];
        assert_ne!(key, 0);
        k.tasks[CLIENT].frame.complete(MODULE_INFO, pid, [key, 0x8000, 0, 0]);
        k.profile_module(CLIENT, MODULE_INFO, &mut |op| {
            let BufferOperation::WriteUser { bytes, .. } = op else { unreachable!() };
            assert_eq!(bytes, module.as_bytes()); Ok(())
        });
        assert_eq!(k.tasks[CLIENT].frame.regs[EX], 0);
        run(&mut k, sibling, MODULE_INFO, pid, [key, 0x8000, 0, 0]);
        assert_eq!(k.tasks[sibling].frame.regs[B], ESRCH);
        k.profile.exec(pid, true);
        run(&mut k, target, 0, 0, [0; 4]);
        run(&mut k, CLIENT, READ, pid, [0; 4]);
        assert_eq!(k.tasks[CLIENT].frame.regs[B], EAGAIN);
        run(&mut k, CLIENT, STOP, pid, [0; 4]);
        run(&mut k, CLIENT, READ, pid, [0; 4]);
        assert_eq!(k.tasks[CLIENT].frame.payload(), [0; 4]);
        run(&mut k, CLIENT, ATTACH, SERVER_PID, [profile::TIMING, 0, 0, 0]);
        assert_eq!(k.tasks[CLIENT].frame.regs[B], ESRCH); // Services are hidden from process lookup.
    }

    fn fork_with_pid_flags(k: &mut Kernel, parent: usize, flags: u32) -> (usize, u32) {
        let owner = k.tasks[parent].pid;
        run(k, parent, 1, SERVER_PID, [77; 4]);
        run(k, SERVER, 2, 0, [0; 4]);
        run(k, SERVER, FORK_CALLER, owner, [flags, 0, 0, 0]);
        let endpoint = k.tasks[SERVER].frame.regs[B];
        run(k, SERVER, 3, owner, [0, endpoint, 0, 0]);
        (task_slot(endpoint).unwrap(), k.tasks[parent].frame.payload()[1])
    }

    #[test]
    fn legacy_credential_reply_reads_five_ids_and_marks_the_saved_gid_unknown() {
        let mut kernel = boot();
        let owner = kernel.tasks[CLIENT].pid;
        run(&mut kernel, CLIENT, 1, SERVER_PID, [0; 4]);
        run(&mut kernel, SERVER, 2, 0, [0; 4]);
        kernel.current = SERVER;
        let mut frame = kernel.tasks[SERVER].frame;
        frame.complete(process_abi::REPLY_CREDENTIALS, owner, [0x6000, 0, 0, 0]);
        kernel.trap(frame, |_, _| unreachable!(), |_| unreachable!(), |op| {
            let BufferOperation::ReadUser { output, .. } = op else { unreachable!() };
            assert_eq!(output.len(), 20);
            for (dst, id) in output.chunks_exact_mut(4).zip([11u32, 12, 13, 14, 15]) {
                dst.copy_from_slice(&id.to_le_bytes());
            }
            Ok(())
        });
        assert_eq!(kernel.tasks[CLIENT].group_ids, [14, 15, u32::MAX]);
    }

    #[test]
    fn proc_pid_namespace_pins_last_until_the_last_fid_is_closed() {
        use process_abi::pid_namespace_file::{OPEN, CLOSE};
        let mut kernel = boot_four_with_archive(true);
        let (init, endpoint) = fork_with_pid_flags(&mut kernel, CLIENT, process_abi::FORK_NEW_PID_NAMESPACE);
        let viewer = kernel.tasks[CLIENT].pid;
        run(&mut kernel, CLIENT, 1, SERVER_PID, [0; 4]);
        run(&mut kernel, SERVER, 2, 0, [0; 4]);
        run(&mut kernel, SERVER, CALL_EXCHANGE_BUFFER, ARCHIVE_PID, [17, 0, 0x60000, 128]);
        run(&mut kernel, ARCHIVE_SLOT, 2, 0, [0; 4]);
        for _ in 0..2 {
            run(&mut kernel, ARCHIVE_SLOT, process_abi::PROC_PID_NAMESPACE, OPEN, [endpoint, 0, 0, 0]);
            assert_eq!(kernel.tasks[ARCHIVE_SLOT].frame.regs[B], endpoint);
        }
        run(&mut kernel, ARCHIVE_SLOT, 3, SERVER_PID, [EINVAL, 0, 0, 0]);
        run(&mut kernel, init, 0, 0, [0; 4]);
        run(&mut kernel, ARCHIVE_SLOT, process_abi::PROC_PID_NAMESPACE, CLOSE, [endpoint, 0, 0, 0]);
        run(&mut kernel, SERVER, process_abi::SETNS_CALLER_PID_FILE, viewer, [endpoint, 0, 0, 0]);
        assert_eq!(kernel.tasks[SERVER].frame.regs[EX], 0);
        assert!(kernel.tasks[CLIENT].children_pid_namespace == pid_namespace::Children::WithInit(endpoint));
        run(&mut kernel, ARCHIVE_SLOT, process_abi::PROC_PID_NAMESPACE, CLOSE, [endpoint, 0, 0, 0]);
        run(&mut kernel, SERVER, process_abi::SETNS_CALLER_PID_FILE, viewer, [endpoint, 0, 0, 0]);
        assert_eq!(kernel.tasks[SERVER].frame.regs[B], EINVAL);
    }

    #[test]
    fn pidfd_setns_checks_namespace_owner_and_retains_the_selection_on_error() {
        let mut kernel = boot();
        let both = process_abi::FORK_NEW_PID_NAMESPACE | process_abi::FORK_NEW_USER_NAMESPACE;
        let (init, init_pid) = fork_with_pid_flags(&mut kernel, CLIENT, both);
        let (other, other_pid) = fork_with_pid_flags(&mut kernel, CLIENT, both);
        assert_ne!(kernel.tasks[init].user_namespace, kernel.tasks[other].user_namespace);
        let join = |k: &mut Kernel, caller: usize, target| {
            let pid = k.tasks[caller].pid;
            run(k, caller, 1, SERVER_PID, [0; 4]);
            run(k, SERVER, 2, 0, [0; 4]);
            run(k, SERVER, process_abi::SETNS_CALLER_PID, pid, [target, 0, 0, 0]);
            let errno = k.tasks[SERVER].frame.regs[B];
            run(k, SERVER, 3, pid, [errno, 0, 0, 0]);
            errno
        };
        assert_eq!(join(&mut kernel, CLIENT, init_pid), 0);
        assert_eq!(join(&mut kernel, init, other_pid), EPERM);
        assert!(kernel.tasks[init].children_pid_namespace == pid_namespace::Children::Current);
        assert_eq!(join(&mut kernel, CLIENT, init_pid + MAX_TASKS as u32), ESRCH);
        assert!(kernel.tasks[CLIENT].children_pid_namespace == pid_namespace::Children::WithInit(init_pid));
        let (member, _) = fork_with_pid_flags(&mut kernel, CLIENT, 0);
        assert_eq!(kernel.visible_process_id(member, init_pid), 1);
    }

    #[test]
    fn pending_pid_namespace_keeps_its_owner_when_caller_unshares_user() {
        let mut kernel = boot();
        let owner = kernel.tasks[CLIENT].pid;
        for op in [process_abi::UNSHARE_CALLER_PID, process_abi::UNSHARE_CALLER_USER] {
            run(&mut kernel, CLIENT, 1, SERVER_PID, [0; 4]);
            run(&mut kernel, SERVER, 2, 0, [0; 4]);
            run(&mut kernel, SERVER, op, owner, [0; 4]);
            assert_eq!(kernel.tasks[SERVER].frame.regs[EX], 0);
            run(&mut kernel, SERVER, 3, owner, [0; 4]);
        }
        let (init, _) = fork_with_pid_flags(&mut kernel, CLIENT, 0);
        assert_ne!(kernel.tasks[CLIENT].user_namespace, 0);
        assert_eq!(kernel.tasks[init].user_namespace, kernel.tasks[CLIENT].user_namespace);
        assert_eq!(kernel.tasks[init].pid_namespace_owner, 0);
    }

    #[test]
    fn failed_fork_reply_preserves_unshare_for_the_next_child() {
        let mut kernel = boot();
        let owner = kernel.tasks[CLIENT].pid;
        run(&mut kernel, CLIENT, 1, SERVER_PID, [0; 4]);
        run(&mut kernel, SERVER, 2, 0, [0; 4]);
        run(&mut kernel, SERVER, process_abi::UNSHARE_CALLER_PID, owner, [0; 4]);
        assert_eq!(kernel.tasks[SERVER].frame.regs[EX], 0);
        run(&mut kernel, SERVER, 3, owner, [0; 4]);
        run(&mut kernel, CLIENT, 1, SERVER_PID, [0; 4]);
        run(&mut kernel, SERVER, 2, 0, [0; 4]);
        run(&mut kernel, SERVER, FORK_CALLER, owner, [0; 4]);
        let aborted = kernel.tasks[SERVER].frame.regs[B];
        run(&mut kernel, SERVER, 3, owner, [EINVAL, 0, 0, 0]);
        let (child, external) = fork_with_pid_flags(&mut kernel, CLIENT, 0);
        assert_ne!(external, aborted);
        assert_eq!(kernel.visible_process_id(child, external), 1);
        assert_eq!(kernel.tasks[CLIENT].pid_path.depth(), 0);
    }

    #[test]
    fn namespace_init_exiting_during_fork_does_not_leave_a_runnable_child() {
        let mut kernel = boot();
        let owner = kernel.tasks[CLIENT].pid;
        let (init, endpoint) = fork_with_pid_flags(&mut kernel, CLIENT, process_abi::FORK_NEW_PID_NAMESPACE);
        kernel.tasks[CLIENT].children_pid_namespace = pid_namespace::Children::WithInit(endpoint);
        run(&mut kernel, CLIENT, 1, SERVER_PID, [0; 4]);
        run(&mut kernel, SERVER, 2, 0, [0; 4]);
        run(&mut kernel, SERVER, FORK_CALLER, owner, [0; 4]);
        let child = kernel.tasks[SERVER].frame.regs[B];
        run(&mut kernel, init, 0, 0, [0; 4]);
        run(&mut kernel, SERVER, 3, owner, [0, child, 0, 0]);
        assert_eq!(kernel.tasks[CLIENT].frame.payload()[1], child);
        assert!(matches!(kernel.tasks[task_slot(child).unwrap()].state, State::Zombie(_)));
    }

    #[test]
    fn fork_inherits_empty_private_user_maps_and_scoped_capabilities() {
        let mut kernel = boot();
        let (owner, _) = fork_with_pid_flags(&mut kernel, CLIENT, process_abi::FORK_NEW_USER_NAMESPACE);
        let (child, _) = fork_with_pid_flags(&mut kernel, owner, 0);
        let namespace = kernel.tasks[owner].user_namespace;
        assert_ne!(namespace, kernel.tasks[CLIENT].user_namespace);
        assert_eq!(kernel.tasks[child].user_namespace, namespace);
        assert!(!kernel.tasks[child].capable(dcpu32_os_abi::capability::SYS_ADMIN));
        for kind in [process_abi::id_map::UID, process_abi::id_map::GID] {
            assert_eq!(kernel.map_row(CLIENT, child, kind, 0), Ok([0; 4]));
        }
        let endpoint = kernel.tasks[child].pid;
        run(&mut kernel, child, 1, SERVER_PID, [0; 4]);
        run(&mut kernel, SERVER, 2, 0, [0; 4]);
        use dcpu32_os_abi::{capability::SYS_ADMIN, process_control as ctl};
        run(&mut kernel, SERVER, ctl::CALL, ctl::CALLER_MAY_EXEC_SETID, [endpoint, 0, 0, 0]);
        assert_eq!(kernel.tasks[SERVER].frame.payload(), [0; 4]);
        for (bit, policy, expected) in [(dcpu32_os_abi::capability::SETUID, 0, 1),
            (dcpu32_os_abi::capability::SETGID, 0, 1), (dcpu32_os_abi::capability::SETGID, 1, 0)] {
            run(&mut kernel, SERVER, ctl::CALL, ctl::CALLER_ID_CAPABLE, [endpoint, bit, policy, 0]);
            assert_eq!(kernel.tasks[SERVER].frame.payload(), [expected, 0, 0, 0]);
        }
        run(&mut kernel, SERVER, ctl::CALL, ctl::CALLER_GLOBAL_CAPABLE, [endpoint, SYS_ADMIN, 0, 0]);
        assert_eq!(kernel.tasks[SERVER].frame.payload(), [0; 4]);
        run(&mut kernel, SERVER, ctl::CALL, ctl::CALLER_GLOBAL_CAPABLE, [endpoint + 1, SYS_ADMIN, 0, 0]);
        assert_eq!(kernel.tasks[SERVER].frame.payload()[0], ESRCH);
        run(&mut kernel, SERVER, process_abi::CALLER_TRANSLATE_IDS, endpoint, [2, 10, 20, 30]);
        assert_eq!(kernel.tasks[SERVER].frame.payload(), [65534, 65534, 65534, 0]);
        let reverse = process_abi::IDS_TO_CANONICAL;
        run(&mut kernel, SERVER, process_abi::CALLER_TRANSLATE_IDS, endpoint, [reverse | 2, 0, u32::MAX, u32::MAX]);
        assert_eq!(kernel.tasks[SERVER].frame.payload()[0], EINVAL);
        run(&mut kernel, SERVER, process_abi::CALLER_TRANSLATE_IDS, endpoint, [reverse | 2, u32::MAX, u32::MAX, u32::MAX]);
        assert_eq!(kernel.tasks[SERVER].frame.payload(), [u32::MAX, u32::MAX, u32::MAX, 0]);
        run(&mut kernel, SERVER, process_abi::CALLER_TRANSLATE_IDS, endpoint + 1, [0; 4]);
        assert_eq!(kernel.tasks[SERVER].frame.payload()[0], ESRCH);
        assert_eq!(kernel.free_user_namespace(child), Err(EPERM));
    }

    #[test]
    fn nested_pid_namespaces_translate_fork_getpid_getppid_and_wait() {
        let mut k = boot();
        let (outer, external) = fork_with_pid_flags(&mut k, CLIENT, process_abi::FORK_NEW_PID_NAMESPACE);
        assert_eq!(external, k.tasks[outer].pid);
        let (inner, pid) = fork_with_pid_flags(&mut k, outer, process_abi::FORK_NEW_PID_NAMESPACE);
        assert_eq!(pid, 2);
        let (child, pid) = fork_with_pid_flags(&mut k, inner, 0);
        assert_eq!(pid, 2);
        assert_eq!(k.visible_process_id(outer, k.tasks[child].pid), 3);
        for (slot, pid, ppid) in [(outer, 1, 0), (inner, 1, 0), (child, 2, 1)] {
            run(&mut k, slot, process_abi::CURRENT_PROCESS_ID, 0, [0; 4]);
            assert_eq!(k.tasks[slot].frame.payload()[0], pid);
            run(&mut k, slot, GETPPID, 0, [0; 4]);
            assert_eq!(k.tasks[slot].frame.payload()[0], ppid);
        }
        run(&mut k, inner, WAITPID, pid, [0; 4]);
        run(&mut k, child, 0, 42, [0; 4]);
        assert_eq!(k.tasks[inner].frame.payload(), [2, 42 << 8, 0, 0]);
    }

    #[test]
    fn signal_targets_and_sender_ids_follow_the_receiving_pid_namespace() {
        use dcpu32_os_abi::signal::{signal_bit, SIGRTMIN, SIG_BLOCK, SI_QUEUE, SI_USER};
        let mut k = boot();
        let (left, _) = fork_with_pid_flags(&mut k, CLIENT, process_abi::FORK_NEW_PID_NAMESPACE);
        let (right, _) = fork_with_pid_flags(&mut k, CLIENT, process_abi::FORK_NEW_PID_NAMESPACE);
        let (a, _) = fork_with_pid_flags(&mut k, left, 0);
        let (b, _) = fork_with_pid_flags(&mut k, right, 0);
        let signal = SIGRTMIN as u32;
        let mask = signal_bit(SIGRTMIN).unwrap();
        for child in [a, b] {
            run(&mut k, child, SIGMASK, SIG_BLOCK, [mask, 1, 0, 0]);
        }
        run(&mut k, left, SIGQUEUE, 2, [signal, 71, 0, 0]);
        run(&mut k, right, KILL, 2, [signal, 0, 0, 0]);
        run(&mut k, a, SIGWAIT_INFO, mask, [0; 4]);
        assert_eq!(k.tasks[a].frame.payload(), [signal, SI_QUEUE as u32, 1, 0]);
        assert_eq!(k.tasks[a].frame.regs[A], 71);
        run(&mut k, b, SIGWAIT_INFO, mask, [0; 4]);
        assert_eq!(k.tasks[b].frame.payload(), [signal, SI_USER as u32, 1, 0]);
        let endpoint = k.tasks[b].pid;
        run(&mut k, left, process_abi::PIDFD_SIGNAL, endpoint, [0; 4]);
        assert_eq!(k.tasks[left].frame.regs[B], ESRCH);
        run(&mut k, CLIENT, KILL, endpoint, [signal, 0, 0, 0]);
        run(&mut k, b, SIGWAIT_INFO, mask, [0; 4]);
        assert_eq!(k.tasks[b].frame.payload(), [signal, SI_USER as u32, 0, 0]);
    }

    #[test]
    fn namespace_init_adopts_orphans_and_its_exit_retires_nested_members() {
        let mut k = boot();
        let (outer, endpoint) = fork_with_pid_flags(&mut k, CLIENT, process_abi::FORK_NEW_PID_NAMESPACE);
        let (parent, _) = fork_with_pid_flags(&mut k, outer, 0);
        let (orphan, _) = fork_with_pid_flags(&mut k, parent, 0);
        run(&mut k, parent, 0, 0, [0; 4]);
        run(&mut k, orphan, GETPPID, 0, [0; 4]);
        assert_eq!(k.tasks[orphan].frame.payload()[0], 1);
        let (inner, _) = fork_with_pid_flags(&mut k, orphan, process_abi::FORK_NEW_PID_NAMESPACE);
        let (leaf, _) = fork_with_pid_flags(&mut k, inner, 0);
        run(&mut k, CLIENT, WAITPID, endpoint, [0; 4]);
        run(&mut k, outer, 0, 23, [0; 4]);
        assert_eq!(k.tasks[CLIENT].frame.payload(), [endpoint, 23 << 8, 0, 0]);
        for slot in [outer, parent, orphan, inner, leaf] {
            assert_eq!(k.tasks[slot].state, State::Dead);
        }
    }

    #[test]
    fn cgroup_members_cpu_clocks_and_scheduling_use_the_viewers_pid() {
        use dcpu32_os_abi::{cgroup, PROCESS_CPU_CLOCK};
        let mut k = boot_four_with_archive(true);
        let (viewer, _) = fork_with_pid_flags(&mut k, CLIENT, process_abi::FORK_NEW_PID_NAMESPACE);
        let (child, endpoint) = fork(&mut k, viewer);
        let (_, hidden) = fork(&mut k, CLIENT);
        run(&mut k, viewer, PROCESS_CPU_CLOCK, 2, [0; 4]);
        assert_eq!(k.tasks[viewer].frame.payload()[2], 2);
        for id in [2, hidden] {
            run(&mut k, viewer, process_abi::SCHEDULING_INFO, id, [process_abi::SCHED_PROCESS_GET, 0, 0, 0]);
            assert_eq!(k.tasks[viewer].frame.regs[EX], if id == 2 { 0 } else { u32::MAX });
        }
        run(&mut k, viewer, PROCESS_CPU_CLOCK, hidden, [0; 4]);
        assert_eq!(k.tasks[viewer].frame.payload()[0], ESRCH);
        run(&mut k, viewer, CALL_WRITE_BUFFER, SERVER_PID, [42, 0, 0x50000, 16]);
        run(&mut k, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        run(&mut k, SERVER, CALL_EXCHANGE_BUFFER, ARCHIVE_PID, [17, 0, 0x60000, 128]);
        run(&mut k, ARCHIVE_SLOT, 2, 0, [0; 4]);
        run(&mut k, ARCHIVE_SLOT, cgroup::CALL, cgroup::MOVE, [0, hidden, 0, 0]);
        assert_eq!(k.tasks[ARCHIVE_SLOT].frame.payload()[0], ESRCH);
        run(&mut k, ARCHIVE_SLOT, cgroup::CALL, cgroup::MOVE, [0, 2, 0, 0]);
        assert_eq!(k.tasks[ARCHIVE_SLOT].frame.regs[EX], 0);
        run(&mut k, ARCHIVE_SLOT, cgroup::CALL, cgroup::MEMBER, [0, child as u32, 0, 0]);
        assert_ne!(endpoint, 2);
        assert_eq!(k.tasks[ARCHIVE_SLOT].frame.payload(), [2, 0, 0, 0]);
    }

    #[test]
    fn opening_pidfd_resolves_the_blocked_callers_local_pid() {
        use process_abi::{FORK_NEW_PID_NAMESPACE, PIDFD_RESOLVE_CALLER, PIDFD_STATE};
        let mut k = boot();
        let (parent, caller) = fork_with_pid_flags(&mut k, CLIENT, FORK_NEW_PID_NAMESPACE);
        let (_, endpoint) = fork(&mut k, parent);
        let query = [PIDFD_RESOLVE_CALLER, 2, 0, 0];
        run(&mut k, parent, PIDFD_STATE, caller, query);
        assert_eq!(k.tasks[parent].frame.payload()[0], EPERM);
        run(&mut k, parent, 1, SERVER_PID, [77; 4]);
        run(&mut k, SERVER, 2, 0, [0; 4]);
        run(&mut k, SERVER, PIDFD_STATE, caller, query);
        assert_eq!(k.tasks[SERVER].frame.payload(), [0, endpoint, 0, 0]);
        run(&mut k, SERVER, PIDFD_STATE, caller, [PIDFD_RESOLVE_CALLER, endpoint, 0, 0]);
        assert_eq!(k.tasks[SERVER].frame.payload()[0], ESRCH);
        run(&mut k, SERVER, PIDFD_STATE, endpoint, [0; 4]);
        assert_eq!(k.tasks[SERVER].frame.payload(), [0; 4]);
    }

    #[test]
    fn private_process_group_survives_leader_reaping_and_slot_reuse() {
        let mut k = boot();
        let (outer, _) = fork_with_pid_flags(&mut k, CLIENT, process_abi::FORK_NEW_PID_NAMESPACE);
        run(&mut k, outer, SETSID, 0, [0; 4]);
        assert_eq!(k.tasks[outer].frame.payload()[0], 1);
        let (leader, _) = fork(&mut k, outer);
        run(&mut k, leader, SETPGID, 0, [0; 4]);
        let (member, _) = fork(&mut k, leader);
        run(&mut k, leader, 0, 0, [0; 4]);
        run(&mut k, outer, WAITPID, 2, [0; 4]);
        let (reused, _) = fork(&mut k, outer);
        assert_eq!(reused, leader);
        run(&mut k, member, GETPGID, 0, [0; 4]);
        assert_eq!(k.tasks[member].frame.payload()[0], 2);
        run(&mut k, outer, KILL, (-2i32) as u32, [0; 4]);
        assert_eq!(k.tasks[outer].frame.regs[EX], 0);
        run(&mut k, member, 0, 27, [0; 4]);
        run(&mut k, outer, WAITPID, (-2i32) as u32, [0; 4]);
        assert_eq!(k.tasks[outer].frame.payload(), [3, 27 << 8, 0, 0]);
    }

    #[test]
    fn priority_changes_are_atomic_across_group_members() {
        use dcpu32_os_abi::{PRIO_GET, PRIO_PGRP, PRIO_PROCESS, PRIO_SET, PRIO_USER};

        let mut kernel = boot_four();
        kernel.tasks[CLIENT].user_ids = UserIds { real: 1000, effective: 2000, saved: 0 };
        kernel.tasks[2].user_ids = UserIds { real: 2000, effective: 1000, saved: 0 };
        kernel.tasks[3].user_ids = UserIds { real: 1000, effective: 3000, saved: 1000 };
        run(&mut kernel, CLIENT, PRIO_SET, PRIO_PGRP as u32, [0, 10, 0, 0]);
        assert_eq!(kernel.tasks[CLIENT].frame.regs[EX], u32::MAX);
        assert_eq!(kernel.tasks[CLIENT].frame.regs[B], EPERM);
        assert_eq!(kernel.tasks.map(|task| task.nice), [0; MAX_TASKS]);

        let target = kernel.tasks[2].pid;
        run(&mut kernel, CLIENT, PRIO_SET, PRIO_PROCESS as u32, [target, 9, 0, 0]);
        assert_eq!(kernel.tasks[CLIENT].frame.regs[EX], 0);
        run(&mut kernel, CLIENT, PRIO_GET, PRIO_USER as u32, [1000, 0, 0, 0]);
        assert_eq!(kernel.tasks[CLIENT].frame.regs[B], 9);
        run(&mut kernel, CLIENT, PRIO_GET, PRIO_USER as u32, [0; 4]);
        assert_eq!(kernel.tasks[CLIENT].frame.regs[B], 0);
    }

    #[test]
    fn renice_uses_saved_ownership_and_each_targets_own_priority() {
        use dcpu32_os_abi::{PRIO_ADJUST, PRIO_GET, PRIO_PGRP, PRIO_PROCESS, PRIO_USER};

        let mut kernel = boot_four();
        kernel.tasks[CLIENT].user_ids = UserIds { real: 1000, effective: 2000, saved: 3000 };
        kernel.tasks[2].user_ids = UserIds { real: 4000, effective: 4000, saved: 3000 };
        kernel.tasks[3].user_ids = UserIds { real: 5000, effective: 2000, saved: 5000 };
        kernel.tasks[2].nice = 8;
        let other = kernel.tasks[3].pid;
        for (which, id) in [(PRIO_PGRP, 1), (PRIO_PROCESS, other)] {
            run(&mut kernel, CLIENT, PRIO_ADJUST, which as u32, [id, 3, 0, 0]);
            assert_eq!(kernel.tasks[CLIENT].frame.regs[EX], u32::MAX);
            assert_eq!(kernel.tasks[CLIENT].frame.regs[B], EPERM);
            assert_eq!((kernel.tasks[CLIENT].nice, kernel.tasks[2].nice, kernel.tasks[3].nice), (0, 8, 0));
        }
        run(&mut kernel, CLIENT, PRIO_ADJUST, PRIO_USER as u32, [3000, 3, 0, 0]);
        assert_eq!(kernel.tasks[CLIENT].frame.regs[EX], 0);
        assert_eq!((kernel.tasks[CLIENT].nice, kernel.tasks[2].nice, kernel.tasks[3].nice), (3, 11, 0));
        run(&mut kernel, CLIENT, PRIO_ADJUST, PRIO_USER as u32, [3000, u32::MAX, 0, 0]);
        assert_eq!(kernel.tasks[CLIENT].frame.regs[B], 13); // EACCES
        assert_eq!((kernel.tasks[CLIENT].nice, kernel.tasks[2].nice), (3, 11));
        run(&mut kernel, CLIENT, PRIO_ADJUST, PRIO_USER as u32, [0, 2, 0, 0]);
        assert_eq!(kernel.tasks[CLIENT].frame.regs[B], ESRCH);
        run(&mut kernel, CLIENT, PRIO_GET, PRIO_USER as u32, [3000, 0, 0, 0]);
        assert_eq!(kernel.tasks[CLIENT].frame.regs[B], ESRCH);
    }

    #[test]
    fn credential_replies_change_permissions_for_every_task_in_the_callers_process() {
        let mut k = boot_four_with_archive(true);
        let (sibling, endpoint) = fork(&mut k, CLIENT);
        let pid = k.tasks[CLIENT].pid;
        k.tasks[sibling].process_id = pid;
        let target = k.tasks[3].pid;
        run(&mut k, sibling, 1, SERVER_PID, [0; 4]);
        run(&mut k, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        k.current = SERVER;
        let mut frame = k.tasks[SERVER].frame;
        frame.complete(process_abi::REPLY_CREDENTIALS, endpoint, [0x6000, process_abi::CredentialIds::BYTES as u32, 0, 0]);
        k.trap(frame, |_, _| unreachable!(), |_| unreachable!(), |op| {
            let BufferOperation::ReadUser { output, .. } = op else { unreachable!() };
            output.copy_from_slice(&process_abi::CredentialIds {
                user: [1000; 3], group: [41, 42, 43],
            }.encode());
            Ok(())
        });
        for slot in [CLIENT, sibling] {
            assert_eq!(k.tasks[slot].group_ids, [41, 42, 43]);
            run(&mut k, slot, KILL, target, [0; 4]);
            assert_eq!(k.tasks[slot].frame.payload()[0], EPERM);
        }
        run(&mut k, CLIENT, 1, SERVER_PID, [0; 4]);
        run(&mut k, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        run(&mut k, SERVER, REPLY_UIDS, pid, [2000, 2001, 2002, 0]);
        for slot in [CLIENT, sibling] {
            let ids = k.tasks[slot].user_ids;
            assert_eq!([ids.real, ids.effective, ids.saved], [2000, 2001, 2002]);
            assert_eq!(k.tasks[slot].group_ids, [41, 42, 43]);
        }
        let ids = k.tasks[3].user_ids;
        assert_eq!([ids.real, ids.effective, ids.saved], [0; 3]);
        assert_eq!(k.tasks[3].group_ids, [0; 3]);
    }

    #[test]
    fn kill_checks_the_published_credentials_and_process_generation() {
        let mut k = boot_four_with_archive(true);
        let sender = CLIENT;
        let target = 3;
        let target_pid = k.tasks[target].pid;
        let sender_pid = k.tasks[sender].pid;

        run(&mut k, sender, 1, SERVER_PID, [0; 4]);
        run(&mut k, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        run(&mut k, target, REPLY_UIDS, sender_pid, [1, 1, 1, 0]);
        assert_eq!(k.tasks[target].frame.regs[EX], u32::MAX);
        run(&mut k, SERVER, REPLY_UIDS, target_pid, [1, 1, 1, 0]);
        assert_eq!(k.tasks[SERVER].frame.regs[EX], u32::MAX);
        assert_eq!(k.tasks[sender].state, State::AwaitingReply);
        run(&mut k, SERVER, REPLY_UIDS, sender_pid, [1000, 2000, 1000, 0]);

        let (slot, child) = fork(&mut k, sender);
        run(&mut k, slot, KILL, target_pid, [0; 4]);
        assert_eq!(k.tasks[slot].frame.payload()[0], EPERM);
        run(&mut k, slot, KILL, ARCHIVE_PID, [0; 4]);
        assert_eq!(k.tasks[slot].frame.payload()[0], ESRCH);

        run(&mut k, target, 1, SERVER_PID, [0; 4]);
        run(&mut k, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        run(&mut k, SERVER, REPLY_UIDS, target_pid, [3000, 2000, 3000, 0]);
        run(&mut k, slot, KILL, target_pid, [0; 4]);
        assert_eq!(k.tasks[slot].frame.payload()[0], EPERM);

        run(&mut k, target, 1, SERVER_PID, [0; 4]);
        run(&mut k, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        run(&mut k, SERVER, REPLY_UIDS, target_pid, [3000, 3000, 2000, 0]);
        run(&mut k, slot, KILL, target_pid, [0; 4]);
        assert_eq!(k.tasks[slot].frame.regs[EX], 0);
        run(&mut k, slot, 0, 42, [0; 4]);
        run(&mut k, sender, KILL, child, [0; 4]);
        assert_eq!(k.tasks[sender].frame.regs[EX], 0);
        run(&mut k, sender, WAITPID, child, [0; 4]);
        run(&mut k, sender, KILL, child, [0; 4]);
        assert_eq!(k.tasks[sender].frame.payload()[0], ESRCH);
    }

    #[test]
    fn signal_wait_accepts_pending_stop_before_a_later_continue_can_discard_it() {
        use dcpu32_os_abi::signal::{signal_bit, SIGCONT, SIGTSTP, SIG_BLOCK};

        let mut k = boot();
        let stop = signal_bit(SIGTSTP).unwrap();
        run(&mut k, CLIENT, SIGMASK, SIG_BLOCK, [stop, 1, 0, 0]);
        k.queue_signal(CLIENT, SIGTSTP).unwrap();
        run(&mut k, CLIENT, SIGWAIT, stop, [0; 4]);
        k.queue_signal(CLIENT, SIGCONT).unwrap();

        let task = &k.tasks[CLIENT];
        assert!(task.runnable());
        assert_eq!(task.frame.regs[EX], 0);
        assert_eq!(task.frame.payload(), [SIGTSTP as u32, 0, 0, 0]);
        run(&mut k, CLIENT, SIGPENDING, 0, [0; 4]);
        assert_eq!(k.tasks[CLIENT].frame.payload(), [0; 4]);
    }

    #[test]
    fn signal_suspend_ignores_default_stops_and_can_wake_from_child_notification() {
        use dcpu32_os_abi::signal::{signal_bit, SA_RESTART, SIGCHLD, SIGSTOP, SIGCONT, SIGTSTP, SIG_BLOCK};

        let mut k = boot();
        let stop = signal_bit(SIGTSTP).unwrap();
        run(&mut k, CLIENT, SIGMASK, SIG_BLOCK, [stop, 1, 0, 0]);
        run(&mut k, CLIENT, SIGACTION, SIGCHLD as u32, [0x500000, 0, SA_RESTART, 0x500004]);
        run(&mut k, CLIENT, SIGRAISE, SIGTSTP as u32, [0; 4]);
        run(&mut k, CLIENT, SIGSUSPEND, 1, [0; 4]);
        assert!(k.tasks[CLIENT].runnable());
        k.current = CLIENT;
        assert!(!k.deliver_user_signal(&mut no_user_write));
        assert_eq!(k.tasks[CLIENT].state, State::WaitingSignal(SignalWait::Suspend(stop)));
        assert!(!k.tasks[CLIENT].runnable());
        assert!(k.can_wait());

        k.queue_signal(CLIENT, SIGSTOP).unwrap();
        k.queue_signal(CLIENT, SIGCONT).unwrap();
        assert_eq!(k.tasks[CLIENT].state, State::WaitingSignal(SignalWait::Suspend(stop)));
        assert!(!k.tasks[CLIENT].runnable());

        k.tasks[CLIENT].signals.child_notification(false, signal::SignalOrigin::KERNEL);
        assert!(k.tasks[CLIENT].runnable());
        assert!(k.deliver_user_signal(&mut no_user_write));
        assert_eq!(k.tasks[CLIENT].frame.pc, 0x500000);
        run(&mut k, CLIENT, SIGRETURN, 0, [0; 4]);
        assert_eq!(k.tasks[CLIENT].frame.regs[EX], u32::MAX);
        assert_eq!(k.tasks[CLIENT].frame.payload(), [4, 0, 0, 0]);
        run(&mut k, CLIENT, SIGMASK, SIG_BLOCK, [0; 4]);
        assert_eq!(k.tasks[CLIENT].frame.payload()[0], stop);
    }

    #[test]
    fn kill_wakes_waitpid_and_sigreturn_uses_the_interrupted_action() {
        use dcpu32_os_abi::signal::{signal_bit, SA_RESTART, SIGUSR1, SIG_BLOCK, SIG_IGN};

        for flags in [0, SA_RESTART] {
            let mut k = boot();
            let (slot, child) = fork(&mut k, CLIENT);
            run(&mut k, CLIENT, SIGACTION, SIGUSR1 as u32, [0x500000, 0, flags, 0x500004]);
            run(&mut k, CLIENT, SIGACTION, 1, [SIG_IGN, 0, 0, 0]);
            run(&mut k, CLIENT, SIGMASK, SIG_BLOCK, [signal_bit(2).unwrap(), 1, 0, 0]);
            let trap_pc = k.tasks[CLIENT].frame.pc;
            run(&mut k, CLIENT, WAITPID, child, [0; 4]);
            for signal in [1, 2] {
                run(&mut k, slot, KILL, 1, [signal, 0, 0, 0]);
                assert_eq!(k.tasks[CLIENT].state, State::WaitingChild(WaitTarget::Process(child), dcpu32_os_abi::WEXITED));
            }
            run(&mut k, slot, KILL, 1, [SIGUSR1 as u32, 0, 0, 0]);
            k.current = CLIENT;
            assert!(!k.selected(no_user_write).is_null());
            assert_eq!(k.tasks[CLIENT].frame.pc, 0x500000);
            run(&mut k, CLIENT, SIGRETURN, 0, [0; 4]);
            let frame = k.tasks[CLIENT].frame;
            if flags == SA_RESTART {
                assert_eq!((frame.pc, frame.regs[EX], frame.regs[A]), (trap_pc, WAITPID, child));
            } else {
                assert_eq!((frame.pc, frame.regs[EX], frame.regs[B]), (trap_pc + 4, u32::MAX, 4));
            }
            run(&mut k, CLIENT, WAITPID, child, [0; 4]);
            run(&mut k, slot, 0, 42, [0; 4]);
            assert_eq!(k.tasks[CLIENT].frame.payload(), [child, 42 << 8, 0, 0]);
        }
    }

    #[test]
    fn only_the_posix_service_can_change_or_interrupt_the_console_group() {
        let mut k = boot();
        let (_, child) = fork(&mut k, CLIENT);
        run(&mut k, CLIENT, SETPGID, child, [0; 4]);
        run(&mut k, CLIENT, TTY_FOREGROUND, 1, [child, 0, 0, 0]);
        assert_eq!(k.tasks[CLIENT].frame.regs[EX], u32::MAX);
        run(&mut k, CLIENT, TTY_INTERRUPT, 0, [0; 4]);
        assert_eq!(k.tasks[CLIENT].frame.regs[EX], u32::MAX);
        run(&mut k, SERVER, TTY_FOREGROUND, 1, [child, 0, 0, 0]);
        assert_eq!(k.tasks[SERVER].frame.regs[EX], u32::MAX);
        run(&mut k, CLIENT, 1, SERVER_PID, [0; 4]);
        run(&mut k, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        run(&mut k, SERVER, TTY_FOREGROUND, child, [child, 0, 0, 0]);
        assert_eq!(k.tasks[SERVER].frame.regs[EX], u32::MAX);
        assert_eq!(k.foreground_group, 1);
        run(&mut k, SERVER, TTY_FOREGROUND, 1, [child, 0, 0, 0]);
        assert_eq!(k.tasks[SERVER].frame.regs[EX], 0);
        assert_eq!(k.foreground_group, child);
        run(&mut k, SERVER, TTY_FOREGROUND, 1, [0; 4]);
        assert_eq!(k.tasks[SERVER].frame.payload(), [child, 1, 0, 0]);
    }

    #[test]
    fn pty_access_rechecks_a_deferred_reader_when_the_foreground_changes() {
        use dcpu32_os_abi::signal::{SIGCONT, SIGTTOU, SIG_IGN};
        use dcpu32_os_abi::terminal::{ACCESS, ATTACH, CONTROL, READ, SET_FOREGROUND};
        let mut kernel = boot();
        let (shell, session) = fork(&mut kernel, CLIENT);
        run(&mut kernel, shell, SETSID, 0, [0; 4]);
        let (worker, job) = fork(&mut kernel, shell);
        run(&mut kernel, shell, SETPGID, job, [job, 0, 0, 0]);
        run(&mut kernel, shell, SIGACTION, SIGTTOU as u32, [SIG_IGN, 0, 0, 0]);
        run(&mut kernel, shell, 1, SERVER_PID, [0; 4]);
        run(&mut kernel, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        run(&mut kernel, SERVER, CONTROL, session, [ATTACH, 9, 0, 0]);
        run(&mut kernel, SERVER, CONTROL, session, [SET_FOREGROUND, 9, job, 0]);
        assert_eq!(kernel.tasks[SERVER].frame.regs[EX], 0);
        run(&mut kernel, SERVER, 3, session, [0; 4]);

        run(&mut kernel, worker, 1, SERVER_PID, [0; 4]);
        run(&mut kernel, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        run(&mut kernel, SERVER, CONTROL, job, [ACCESS, 9, READ, 0]);
        assert_eq!(kernel.tasks[SERVER].frame.regs[EX], 0);
        run(&mut kernel, SERVER, DEFER_REPLY, job, [0; 4]);

        run(&mut kernel, shell, 1, SERVER_PID, [0; 4]);
        run(&mut kernel, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        run(&mut kernel, SERVER, CONTROL, session, [SET_FOREGROUND, 9, session, 0]);
        run(&mut kernel, SERVER, CONTROL, job, [ACCESS, 9, READ, 1]);
        assert_eq!(kernel.tasks[SERVER].frame.payload()[0], EAGAIN);
        assert!(kernel.tasks[worker].stopped);
        assert!(matches!(kernel.tasks[worker].state, State::DeferredReply { .. }));
        run(&mut kernel, SERVER, CONTROL, session, [SET_FOREGROUND, 9, job, 0]);
        run(&mut kernel, SERVER, 3, session, [0; 4]);
        run(&mut kernel, shell, KILL, job, [SIGCONT as u32, 0, 0, 0]);
        run(&mut kernel, SERVER, CONTROL, job, [ACCESS, 9, READ, 1]);
        assert_eq!(kernel.tasks[SERVER].frame.regs[EX], 0);
    }

    #[test]
    fn terminal_control_authenticates_the_session_and_releases_it_on_exit() {
        use dcpu32_os_abi::terminal::{ATTACH, CONTROL, GET};
        let mut kernel = boot();
        let (leader_slot, leader) = fork(&mut kernel, CLIENT);
        run(&mut kernel, leader_slot, SETSID, 0, [0; 4]);
        let (other_slot, other) = fork(&mut kernel, CLIENT);
        run(&mut kernel, other_slot, SETSID, 0, [0; 4]);

        run(&mut kernel, leader_slot, CONTROL, leader, [ATTACH, 7, 0, 0]);
        assert_eq!(kernel.tasks[leader_slot].frame.regs[EX], u32::MAX);
        run(&mut kernel, leader_slot, 1, SERVER_PID, [0; 4]);
        run(&mut kernel, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        run(&mut kernel, SERVER, CONTROL, other, [ATTACH, 7, 0, 0]);
        assert_eq!(kernel.tasks[SERVER].frame.payload()[0], EINVAL);
        run(&mut kernel, SERVER, CONTROL, leader, [ATTACH, 7, 0, 0]);
        assert_eq!(kernel.tasks[SERVER].frame.regs[EX], 0);
        run(&mut kernel, SERVER, 3, leader, [0; 4]);

        run(&mut kernel, other_slot, 1, SERVER_PID, [0; 4]);
        run(&mut kernel, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        run(&mut kernel, SERVER, CONTROL, other, [ATTACH, 7, 0, 0]);
        assert_eq!(kernel.tasks[SERVER].frame.payload()[0], 1); // EPERM
        run(&mut kernel, SERVER, CONTROL, other, [GET, 7, 0, 0]);
        assert_eq!(kernel.tasks[SERVER].frame.payload()[0], 25); // ENOTTY
        run(&mut kernel, SERVER, 3, other, [0; 4]);

        kernel.current = leader_slot;
        kernel.terminate(ChildStatus::Exited(0));
        run(&mut kernel, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        run(&mut kernel, other_slot, 1, SERVER_PID, [0; 4]);
        run(&mut kernel, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        run(&mut kernel, SERVER, CONTROL, other, [ATTACH, 7, 0, 0]);
        assert_eq!(kernel.tasks[SERVER].frame.regs[EX], 0);
        run(&mut kernel, SERVER, CONTROL, other, [GET, 0, 0, 0]);
        assert_eq!(kernel.tasks[SERVER].frame.payload(), [7, other, other, 0]);
    }

    #[test]
    fn console_suspend_keeps_deferred_input_with_the_foreground_job() {
        use dcpu32_os_abi::signal::{SIGCONT, SIGKILL, SIGTSTP, SIGTTIN, SIGTTOU, SIG_IGN};
        use dcpu32_os_abi::WUNTRACED;

        let mut k = boot();
        let (slot, child) = fork(&mut k, CLIENT);
        run(&mut k, CLIENT, SETPGID, child, [0; 4]);
        run(&mut k, CLIENT, SIGACTION, SIGTTOU as u32, [SIG_IGN, 0, 0, 0]);
        run(&mut k, CLIENT, TTY_ACCESS, child, [SIGTTIN as u32, 0, 0, 0]);
        assert_eq!(k.tasks[CLIENT].frame.regs[EX], u32::MAX);
        run(&mut k, CLIENT, TTY_READERS, 0, [0; 4]);
        assert_eq!(k.tasks[CLIENT].frame.regs[EX], u32::MAX);
        run(&mut k, CLIENT, 1, SERVER_PID, [0; 4]);
        run(&mut k, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        run(&mut k, SERVER, TTY_FOREGROUND, 1, [child, 0, 0, 0]);
        run(&mut k, SERVER, 3, 1, [0; 4]);

        run(&mut k, slot, 1, SERVER_PID, [0; 4]);
        run(&mut k, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        run(&mut k, SERVER, TTY_READERS, 0, [0; 4]);
        assert_eq!(k.tasks[SERVER].frame.payload()[0], 1 << slot);
        run(&mut k, SERVER, TTY_INTERRUPT, 0, [SIGKILL as u32, 0, 0, 0]);
        assert_eq!(k.tasks[SERVER].frame.payload()[0], EINVAL);
        run(&mut k, SERVER, TTY_INTERRUPT, 0, [SIGTSTP as u32, 0, 0, 0]);
        run(&mut k, SERVER, DEFER_REPLY, child, [0; 4]);
        assert!(k.tasks[slot].stopped);
        assert_eq!(k.deferred_interrupts, 0);
        run(&mut k, CLIENT, WAITPID, child, [WUNTRACED, 0, 0, 0]);
        assert_eq!(k.tasks[CLIENT].frame.payload(), [child, (SIGTSTP as u32) << 8 | 0x7f, 0, 0]);

        // Even after SIGCONT the old read cannot consume input while the shell owns the console.
        run(&mut k, CLIENT, 1, SERVER_PID, [0; 4]);
        run(&mut k, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        run(&mut k, SERVER, TTY_FOREGROUND, 1, [1, 0, 0, 0]);
        run(&mut k, SERVER, 3, 1, [0; 4]);
        run(&mut k, CLIENT, KILL, child, [SIGCONT as u32, 0, 0, 0]);
        assert_eq!(k.tasks[slot].state, State::DeferredReply { restart: true });
        assert!(!k.tasks[slot].stopped);
        run(&mut k, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        assert_eq!(k.tasks[SERVER].frame.payload()[1], EVENT_TTY_RECHECK);
        run(&mut k, SERVER, TTY_READERS, 0, [1 << slot, 0, 0, 0]);
        assert_eq!(k.tasks[SERVER].frame.payload(), [0; 4]);
        run(&mut k, CLIENT, WAITPID, child, [WUNTRACED, 0, 0, 0]);
        assert_eq!(k.tasks[CLIENT].frame.payload(), [child, (SIGTTIN as u32) << 8 | 0x7f, 0, 0]);
        run(&mut k, CLIENT, 1, SERVER_PID, [0; 4]);
        run(&mut k, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        run(&mut k, SERVER, TTY_FOREGROUND, 1, [child, 0, 0, 0]);
        run(&mut k, SERVER, 3, 1, [0; 4]);
        run(&mut k, CLIENT, KILL, child, [SIGCONT as u32, 0, 0, 0]);
        run(&mut k, SERVER, TTY_READERS, 0, [1 << slot, 0, 0, 0]);
        assert_eq!(k.tasks[SERVER].frame.payload()[0], 1 << slot);
    }

    #[test]
    fn terminal_readiness_reports_an_immediate_background_read_error() {
        use dcpu32_os_abi::signal::{SIGTTIN, SIG_IGN};

        let mut k = boot();
        let (slot, child) = fork(&mut k, CLIENT);
        run(&mut k, CLIENT, SETPGID, child, [0; 4]);
        run(&mut k, slot, SIGACTION, SIGTTIN as u32, [SIG_IGN, 0, 0, 0]);
        run(&mut k, slot, 1, SERVER_PID, [0; 4]);
        run(&mut k, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        assert_eq!(k.tasks[slot].state, State::AwaitingReply);

        run(&mut k, SERVER, TTY_READERS, u32::MAX, [u32::MAX, 0, 0, 0]);
        assert_eq!(k.tasks[SERVER].frame.regs[EX], u32::MAX);
        assert_eq!(k.tasks[SERVER].frame.payload()[0], EINVAL);
        assert_eq!(k.tasks[slot].state, State::AwaitingReply);
        run(&mut k, SERVER, TTY_READERS, 0, [1 << slot, 0, 0, 0]);
        assert_eq!(k.tasks[SERVER].frame.payload(), [0, 1 << slot, 0, 0]);
    }

    #[test]
    fn terminal_readiness_uses_the_selected_high_task_bank() {
        let mut kernel = boot();
        let slot = 2 * u32::BITS as usize + 1;
        kernel.tasks[slot].state = State::DeferredReply { restart: true };
        kernel.tasks[slot].pid = slot as u32 + 1;
        run(&mut kernel, SERVER, TTY_READERS, 0, [0; 4]);
        assert_eq!(kernel.tasks[SERVER].frame.payload(), [0; 4]);
        run(&mut kernel, SERVER, TTY_READERS, 2, [0; 4]);
        assert_eq!(kernel.tasks[SERVER].frame.payload(), [2, 0, 0, 0]);
        kernel.deferred_interrupts = 1 << slot;
        run(&mut kernel, SERVER, TTY_READERS, 2, [0; 4]);
        assert_eq!(kernel.tasks[SERVER].frame.payload(), [0; 4]);
    }

    #[test]
    fn terminal_stop_respects_masks_handlers_and_orphaned_groups() {
        use dcpu32_os_abi::signal::{signal_bit, SIGCONT, SIGTSTP, SIG_BLOCK, SIG_UNBLOCK};

        let mut k = boot();
        let (slot, child) = fork(&mut k, CLIENT);
        let stop = signal_bit(SIGTSTP).unwrap();
        let cont = signal_bit(SIGCONT).unwrap();
        run(&mut k, slot, SIGRAISE, SIGTSTP as u32, [0; 4]);
        assert!(!k.tasks[slot].stopped); // The parent's group is also the child's group.

        run(&mut k, CLIENT, SETPGID, child, [0; 4]);
        run(&mut k, slot, SIGMASK, SIG_BLOCK, [stop | cont, 1, 0, 0]);
        run(&mut k, CLIENT, KILL, child, [SIGCONT as u32, 0, 0, 0]);
        run(&mut k, CLIENT, KILL, child, [SIGTSTP as u32, 0, 0, 0]);
        run(&mut k, slot, SIGPENDING, 0, [0; 4]);
        assert_eq!(k.tasks[slot].frame.payload()[0], stop);
        assert!(!k.tasks[slot].stopped);
        run(&mut k, CLIENT, KILL, child, [SIGCONT as u32, 0, 0, 0]);
        run(&mut k, slot, SIGPENDING, 0, [0; 4]);
        assert_eq!(k.tasks[slot].frame.payload()[0], cont);
        run(&mut k, CLIENT, KILL, child, [SIGTSTP as u32, 0, 0, 0]);
        run(&mut k, slot, SIGMASK, SIG_UNBLOCK, [stop | cont, 1, 0, 0]);
        k.current = slot;
        let _ = k.selected(no_user_write);
        assert!(k.tasks[slot].stopped);

        run(&mut k, CLIENT, KILL, child, [SIGCONT as u32, 0, 0, 0]);
        run(&mut k, slot, SIGACTION, SIGTSTP as u32, [0x500000, 0, 0, 0x500004]);
        run(&mut k, slot, SIGRAISE, SIGTSTP as u32, [0; 4]);
        k.current = slot;
        assert!(!k.selected(no_user_write).is_null());
        assert_eq!(k.tasks[slot].frame.pc, 0x500000);
        assert_eq!(k.tasks[slot].frame.regs[A], SIGTSTP as u32);
        assert!(!k.tasks[slot].stopped);
    }

    #[test]
    fn child_handler_preserves_the_result_of_a_matching_wait() {
        use dcpu32_os_abi::signal::SIGCHLD;

        let mut k = boot();
        let (slot, child) = fork(&mut k, CLIENT);
        run(&mut k, CLIENT, SIGACTION, SIGCHLD as u32, [0x500000, 0, 0, 0x500004]);
        run(&mut k, CLIENT, WAITPID, child, [0; 4]);
        run(&mut k, slot, 0, 42, [0; 4]);
        assert_eq!(k.tasks[CLIENT].frame.payload(), [child, 42 << 8, 0, 0]);
        k.current = CLIENT;
        assert!(!k.selected(no_user_write).is_null());
        assert_eq!(k.tasks[CLIENT].frame.pc, 0x500000);
        assert_eq!(k.tasks[CLIENT].frame.regs[A], SIGCHLD as u32);
        run(&mut k, CLIENT, SIGRETURN, 0, [0; 4]);
        assert_eq!(k.tasks[CLIENT].frame.payload(), [child, 42 << 8, 0, 0]);
        assert_eq!(k.tasks[CLIENT].frame.regs[EX], 0);
    }

    #[test]
    fn blocked_sigchld_tracks_unconsumed_child_status() {
        use dcpu32_os_abi::signal::{signal_bit, SIGCHLD, SIG_BLOCK};

        let mut k = boot();
        let (left, first) = fork(&mut k, CLIENT);
        let (right, second) = fork(&mut k, CLIENT);
        let bit = signal_bit(SIGCHLD).unwrap();
        run(&mut k, CLIENT, SIGACTION, SIGCHLD as u32, [0x500000, 0, 0, 0x500004]);
        run(&mut k, CLIENT, SIGMASK, SIG_BLOCK, [bit, 1, 0, 0]);
        run(&mut k, left, 0, 42, [0; 4]);
        run(&mut k, right, 0, 43, [0; 4]);
        run(&mut k, CLIENT, WAITPID, first, [0; 4]);
        run(&mut k, CLIENT, SIGPENDING, 0, [0; 4]);
        assert_eq!(k.tasks[CLIENT].frame.payload()[0], bit);
        run(&mut k, CLIENT, WAITPID, second, [0; 4]);
        run(&mut k, CLIENT, SIGPENDING, 0, [0; 4]);
        assert_eq!(k.tasks[CLIENT].frame.payload()[0], 0);
    }

    #[test]
    fn discarded_exits_finish_a_wait_only_when_its_child_set_is_empty() {
        use dcpu32_os_abi::signal::{SA_NOCLDWAIT, SIGCHLD, SIG_IGN};

        for (handler, flags) in [(SIG_IGN, 0), (0x500000, SA_NOCLDWAIT)] {
            let mut k = boot();
            let (left, _) = fork(&mut k, CLIENT);
            let (right, _) = fork(&mut k, CLIENT);
            let (other_slot, other) = fork(&mut k, CLIENT);
            run(&mut k, CLIENT, SETPGID, other, [0; 4]);
            run(&mut k, CLIENT, SIGACTION, SIGCHLD as u32, [handler, 0, flags, 0x500004]);
            run(&mut k, CLIENT, WAITPID, 0, [0; 4]);
            let waiting = State::WaitingChild(WaitTarget::Group(1), dcpu32_os_abi::WEXITED);
            run(&mut k, left, 0, 42, [0; 4]);
            assert_eq!(k.tasks[left].state, State::Dead);
            assert_eq!(k.tasks[CLIENT].state, waiting);
            run(&mut k, right, 0, 43, [0; 4]);
            assert_eq!(k.tasks[right].state, State::Dead);
            assert_eq!(k.tasks[CLIENT].frame.payload()[0], ECHILD);
            assert_eq!(k.tasks[CLIENT].frame.regs[EX], u32::MAX);
            assert!(k.tasks[other_slot].alive());
            k.current = CLIENT;
            assert!(!k.selected(no_user_write).is_null());
            assert_ne!(k.tasks[CLIENT].frame.pc, 0x500000);
        }
    }

    #[test]
    fn child_self_stop_can_interrupt_its_parents_deferred_io() {
        use dcpu32_os_abi::signal::{SIGCHLD, SIGSTOP};

        let mut k = boot();
        let (slot, _) = fork(&mut k, CLIENT);
        run(&mut k, CLIENT, SIGACTION, SIGCHLD as u32, [0x500000, 0, 0, 0x500004]);
        run(&mut k, CLIENT, 1, SERVER_PID, [0; 4]);
        run(&mut k, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        run(&mut k, SERVER, DEFER_REPLY, 1, [0; 4]);
        run(&mut k, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        run(&mut k, slot, SIGRAISE, SIGSTOP as u32, [0; 4]);
        assert!(k.tasks[slot].stopped);
        assert_eq!(k.tasks[SERVER].frame.payload(), [1, EVENT_INTERRUPT, 0, 0]);
        assert_eq!(k.tasks[CLIENT].state, State::DeferredReply { restart: true });
    }

    #[test]
    fn stopping_a_task_preserves_its_awaiting_ipc_and_original_reply() {
        use dcpu32_os_abi::signal::{SIGCONT, SIGSTOP};
        use dcpu32_os_abi::{WCONTINUED, WUNTRACED};

        let mut k = boot_four();
        let sender = 3;
        let (slot, child) = fork(&mut k, CLIENT);
        run(&mut k, slot, CALL_WRITE_BUFFER, SERVER_PID, [42, 5, 0x50000, 16]);
        run(&mut k, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        run(&mut k, CLIENT, WAITPID, child, [WUNTRACED, 0, 0, 0]);
        run(&mut k, sender, KILL, child, [SIGSTOP as u32, 0, 0, 0]);
        let stop_status = (SIGSTOP as u32) << 8 | 0x7f;
        assert_eq!(k.tasks[CLIENT].frame.payload(), [child, stop_status, 0, 0]);
        assert_eq!(k.tasks[slot].state, State::AwaitingReply);
        assert_eq!(k.reply_owner[SERVER], Some(slot));

        k.current = SERVER;
        let mut frame = k.tasks[SERVER].frame;
        frame.complete(COPY_TO_CALLER, child, [0x60000, 4, 0, 0]);
        k.trap(frame, |_, _| unreachable!(), |_| unreachable!(), |operation| {
                let BufferOperation::Copy(copy) = operation else { panic!("expected scalar transfer") };
            assert_eq!(copy.source, 0x60000);
            assert_eq!(copy.destination, 0x50000);
            assert_eq!(copy.len, 4);
            Ok(())
        });
        assert_eq!(k.tasks[SERVER].frame.regs[EX], 0);
        let reply = [0, 4, 0, 0];
        run(&mut k, SERVER, 3, child, reply);
        assert!(!k.tasks[slot].runnable());
        run(&mut k, CLIENT, WAITPID, child, [WCONTINUED, 0, 0, 0]);

        // With a different UID, another member of this session may continue it.
        k.tasks[sender].user_ids = UserIds { real: 1000, effective: 1000, saved: 1000 };
        run(&mut k, sender, KILL, child, [SIGCONT as u32, 0, 0, 0]);
        assert_eq!(k.tasks[sender].frame.regs[EX], 0);
        assert_eq!(k.tasks[CLIENT].frame.payload(), [child, 0xffff, 0, 0]);
        assert!(k.tasks[slot].runnable());
        assert_eq!(k.tasks[slot].frame.payload(), reply);

        run(&mut k, CLIENT, KILL, child, [SIGSTOP as u32, 0, 0, 0]);
        run(&mut k, sender, SETSID, 0, [0; 4]);
        run(&mut k, sender, KILL, child, [SIGCONT as u32, 0, 0, 0]);
        assert_eq!(k.tasks[sender].frame.payload()[0], EPERM);
        assert!(k.tasks[slot].stopped);
    }

    #[test]
    fn stopped_parent_keeps_a_completed_wait_until_continued() {
        use dcpu32_os_abi::signal::{SIGCONT, SIGSTOP};

        let mut k = boot();
        let (slot, child) = fork(&mut k, CLIENT);
        let (sender, _) = fork(&mut k, CLIENT);
        run(&mut k, CLIENT, WAITPID, child, [0; 4]);
        run(&mut k, sender, KILL, 1, [SIGSTOP as u32, 0, 0, 0]);
        assert!(k.tasks[CLIENT].stopped);
        run(&mut k, slot, 0, 42, [0; 4]);
        assert!(!k.tasks[CLIENT].runnable());
        run(&mut k, sender, KILL, 1, [SIGCONT as u32, 0, 0, 0]);
        assert!(k.tasks[CLIENT].runnable());
        assert_eq!(k.tasks[CLIENT].frame.payload(), [child, 42 << 8, 0, 0]);
    }

    #[test]
    fn wait_blocks_and_reaps_child_once_and_slot_reuse_changes_pid() {
        let mut k = boot();
        let (slot, child) = fork(&mut k, CLIENT);
        run(&mut k, CLIENT, WAITPID, child, [WNOHANG, 0, 0, 0]);
        assert_eq!(k.tasks[CLIENT].frame.payload(), [0; 4]);
        run(&mut k, CLIENT, WAITPID, child, [0; 4]);
        assert_eq!(k.tasks[CLIENT].state, State::WaitingChild(WaitTarget::Process(child), dcpu32_os_abi::WEXITED));
        run(&mut k, slot, 0, 0x12a, [0; 4]);
        assert_eq!(k.tasks[CLIENT].state, State::Ready);
        assert_eq!(k.tasks[CLIENT].frame.payload(), [child, 42 << 8, 0, 0]);
        run(&mut k, CLIENT, WAITPID, child, [0; 4]);
        assert_eq!(k.tasks[CLIENT].frame.regs[EX], u32::MAX);
        assert_eq!(k.tasks[CLIENT].frame.regs[B], ECHILD);
        let (new_slot, next) = fork(&mut k, CLIENT);
        assert_eq!(slot, new_slot);
        assert_eq!(next, child + MAX_TASKS as u32);
        run(&mut k, slot, 1, SERVER_PID, [12; 4]);
        run(&mut k, SERVER, 2, 0, [0; 4]);
        assert_eq!(k.tasks[SERVER].frame.regs[A], next);
        run(&mut k, SERVER, FORK_CALLER, child, [0; 4]);
        assert_eq!(k.tasks[SERVER].frame.regs[EX], u32::MAX);
        run(&mut k, SERVER, 3, child, [0; 4]);
        assert_eq!(k.tasks[slot].state, State::AwaitingReply);
        run(&mut k, SERVER, 3, next, [0; 4]);
        k.current = slot;
        k.fault_trap(
            k.tasks[slot].frame, UserFault { kind: FaultKind::Unmapped, address: 0 }, no_user_write,
        );
        assert_eq!(k.tasks[slot].state, State::Zombie(ChildStatus::Killed(11)));
        run(&mut k, CLIENT, WAITPID, ANY_CHILD, [0; 4]);
        assert_eq!(k.tasks[CLIENT].frame.payload(), [next, 11, 0, 0]);
        assert_eq!(k.tasks[slot].state, State::Dead);
    }

    #[test]
    fn fork_rollback_on_clone_error_bad_reply_or_server_death() {
        let mut k = boot();
        run(&mut k, CLIENT, 1, SERVER_PID, [77; 4]);
        run(&mut k, SERVER, 2, 0, [0; 4]);
        k.current = SERVER;
        let mut frame = k.tasks[SERVER].frame;
        frame.complete(FORK_CALLER, 1, [0; 4]);
        k.trap(
            frame,
            |root, slot| {
                assert_eq!((root, slot), (0x2000, 2));
                Err(12)
            },
            |_| unreachable!(),
            |_| unreachable!(),
        );
        assert!(k.prepared.is_none());
        assert_eq!(k.tasks[SERVER].frame.regs[B], 12);
        run(&mut k, SERVER, FORK_CALLER, 1, [0; 4]);
        let first = k.tasks[SERVER].frame.regs[B];
        run(&mut k, SERVER, 3, 1, [0, first + 1, 0, 0]);
        assert_eq!(k.tasks[CLIENT].frame.regs[B], EINVAL);
        assert_eq!(k.tasks[2].state, State::Dead);
        let mut retired = std::vec::Vec::new();
        k.release_retired(|root| retired.push(root));
        assert_eq!(retired, [0x10_2000]);
        let (slot, second) = prepare(&mut k, CLIENT);
        assert_ne!(first, second);
        run(&mut k, SERVER, 0, 0, [0; 4]);
        assert_eq!(k.tasks[slot].state, State::Dead);
        assert_eq!(k.tasks[CLIENT].frame.regs[EX], u32::MAX);
    }

    #[test]
    fn orphan_adoption_and_parentless_cleanup() {
        let mut k = boot();
        let (child, _) = fork(&mut k, CLIENT);
        let (grandchild, grand_pid) = fork(&mut k, child);
        let (zombie, _) = fork(&mut k, child);
        run(&mut k, zombie, 0, 1, [0; 4]);
        run(&mut k, child, 0, 2, [0; 4]);
        assert_eq!(k.tasks[zombie].state, State::Dead);
        assert_eq!(k.tasks[grandchild].parent, 1);
        run(&mut k, CLIENT, WAITPID, grand_pid, [0; 4]);
        run(&mut k, grandchild, 0, 3, [0; 4]);
        assert_eq!(k.tasks[CLIENT].frame.payload(), [grand_pid, 3 << 8, 0, 0]);
        let (last, _) = fork(&mut k, CLIENT);
        run(&mut k, CLIENT, 0, 0, [0; 4]);
        assert_eq!(k.tasks[last].parent, 0);
        run(&mut k, last, 0, 0, [0; 4]);
        assert_eq!(k.tasks[last].state, State::Dead);
    }

    #[test]
    fn last_linking_member_exit_notifies_the_entire_stopped_group() {
        use dcpu32_os_abi::signal::{signal_bit, SIGCONT, SIGHUP, SIGSTOP, SIG_BLOCK};
        use dcpu32_os_abi::{WCONTINUED, WUNTRACED};

        let mut k = boot();
        let (parent, _) = fork(&mut k, CLIENT);
        let (leader, group) = fork(&mut k, parent);
        run(&mut k, parent, SETPGID, group, [0; 4]);
        let (inside, _) = fork(&mut k, leader);
        let (outside, link) = fork(&mut k, CLIENT);
        run(&mut k, CLIENT, SETPGID, link, [group, 0, 0, 0]);

        let signals = signal_bit(SIGHUP).unwrap() | signal_bit(SIGCONT).unwrap();
        for slot in [leader, inside] {
            run(&mut k, slot, SIGMASK, SIG_BLOCK, [signals, 1, 0, 0]);
        }
        run(&mut k, leader, SIGRAISE, SIGSTOP as u32, [0; 4]);
        run(&mut k, parent, WAITPID, group, [WUNTRACED, 0, 0, 0]);
        run(&mut k, parent, 0, 0, [0; 4]);
        assert_eq!(k.tasks[leader].parent, 1);
        assert!(k.tasks[leader].stopped);
        assert!(!k.orphaned_group(k.tasks[leader].membership));
        run(&mut k, inside, SIGPENDING, 0, [0; 4]);
        assert_eq!(k.tasks[inside].frame.payload()[0], 0);

        run(&mut k, outside, 0, 0, [0; 4]);
        assert!(k.orphaned_group(k.tasks[leader].membership));
        assert!(!k.tasks[leader].stopped);
        run(&mut k, CLIENT, WAITPID, group, [WCONTINUED, 0, 0, 0]);
        assert_eq!(k.tasks[CLIENT].frame.payload(), [group, 0xffff, 0, 0]);
        for slot in [leader, inside] {
            run(&mut k, slot, SIGPENDING, 0, [0; 4]);
            assert_eq!(k.tasks[slot].frame.payload()[0], signals);
        }
    }

    #[test]
    fn exit_does_not_continue_a_group_that_was_already_orphaned() {
        use dcpu32_os_abi::signal::SIGSTOP;

        let mut k = boot();
        let (stopped, _) = fork(&mut k, CLIENT);
        let (other, _) = fork(&mut k, CLIENT);
        assert!(k.orphaned_group(k.tasks[stopped].membership));
        run(&mut k, stopped, SIGRAISE, SIGSTOP as u32, [0; 4]);
        run(&mut k, other, 0, 0, [0; 4]);
        assert!(k.tasks[stopped].stopped);
    }

    #[test]
    fn group_wait_tracks_members_after_the_group_leader_exits() {
        let mut k = boot();
        let (leader, pgid) = fork(&mut k, CLIENT);
        let (member, member_pid) = fork(&mut k, CLIENT);
        let group_selector = (-(pgid as i32)) as u32;
        run(&mut k, CLIENT, SETPGID, pgid, [0; 4]);
        assert_eq!(k.tasks[CLIENT].frame.regs[EX], 0);
        run(&mut k, CLIENT, SETPGID, member_pid, [pgid, 0, 0, 0]);
        assert_eq!(k.tasks[CLIENT].frame.regs[EX], 0);
        run(&mut k, leader, 0, 19, [0; 4]);
        run(&mut k, CLIENT, WAITPID, group_selector, [0; 4]);
        assert_eq!(k.tasks[CLIENT].frame.payload(), [pgid, 19 << 8, 0, 0]);
        run(&mut k, CLIENT, GETPGID, member_pid, [0; 4]);
        assert_eq!(k.tasks[CLIENT].frame.payload(), [pgid, 0, 0, 0]);
        run(&mut k, CLIENT, WAITPID, group_selector, [0; 4]);
        assert_eq!(k.tasks[CLIENT].state, State::WaitingChild(WaitTarget::Group(pgid), dcpu32_os_abi::WEXITED));
        run(&mut k, member, SETSID, 0, [0; 4]);
        assert_eq!(k.tasks[member].frame.payload(), [member_pid, 0, 0, 0]);
        assert_eq!(k.tasks[CLIENT].state, State::Ready);
        assert_eq!(k.tasks[CLIENT].frame.payload(), [ECHILD, 0, 0, 0]);
        run(&mut k, CLIENT, SETPGID, member_pid, [1, 0, 0, 0]);
        assert_eq!(k.tasks[CLIENT].frame.payload(), [1, 0, 0, 0]); // EPERM
        run(&mut k, member, 0, 0, [0; 4]);
        run(&mut k, CLIENT, WAITPID, (-(member_pid as i32)) as u32, [0; 4]);
        assert_eq!(k.tasks[CLIENT].frame.payload(), [member_pid, 0, 0, 0]);
    }

    #[test]
    fn user_process_limit_and_invalid_wait_arguments() {
        let mut k = boot();
        let (sibling, _) = fork(&mut k, CLIENT);
        k.tasks[sibling].process_id = k.tasks[CLIENT].pid;
        k.tasks[sibling].frame.root = k.tasks[CLIENT].frame.root;
        for _ in 1..dcpu32_os_abi::CHILD_MAX {
            fork(&mut k, sibling);
        }
        run(&mut k, CLIENT, 1, SERVER_PID, [77; 4]);
        run(&mut k, SERVER, 2, 0, [0; 4]);
        run(&mut k, SERVER, FORK_CALLER, 1, [0; 4]);
        assert_eq!(k.tasks[SERVER].frame.regs[B], EAGAIN);
        run(&mut k, SERVER, 3, 1, [EAGAIN, 0, 0, 0]);
        run(&mut k, CLIENT, WAITPID, ANY_CHILD, [8, 0, 0, 0]);
        assert_eq!(k.tasks[CLIENT].frame.regs[B], EINVAL);
        run(&mut k, CLIENT, WAITPID, i32::MIN as u32, [0; 4]);
        assert_eq!(k.tasks[CLIENT].frame.regs[B], ECHILD);
    }

    #[test]
    fn wait_syscalls_deliver_pending_cancellation_before_returning_argument_errors() {
        use dcpu32_os_abi::{P_PID, WAITID};
        use process_abi::{CANCEL_DISABLE, CANCEL_ENABLE, CANCEL_PENDING, CANCEL_REQUEST, CANCEL_SET_STATE, THREAD_CANCEL};

        for (opcode, id, arguments) in [
            (WAITPID, ANY_CHILD, [8, 0, 0, 0]),
            (WAITID, 1, [0, P_PID, 0, 0]),
        ] {
            let mut k = boot();
            let thread = k.tasks[CLIENT].pid;
            run(&mut k, CLIENT, THREAD_CANCEL, CANCEL_DISABLE, [CANCEL_SET_STATE, 0, 0, 0]);
            run(&mut k, CLIENT, THREAD_CANCEL, thread, [CANCEL_REQUEST, 0, 0, 0]);
            run(&mut k, CLIENT, opcode, id, arguments);
            assert_eq!(k.tasks[CLIENT].frame.regs[B], EINVAL);
            run(&mut k, CLIENT, THREAD_CANCEL, CANCEL_ENABLE, [CANCEL_SET_STATE, 0, 0, 0]);
            run(&mut k, CLIENT, opcode, id, arguments);
            assert_eq!(k.tasks[CLIENT].frame.regs[B], CANCEL_PENDING);
            assert_eq!(k.tasks[CLIENT].state, State::Ready);
        }
    }

    const NEW_IMAGE: ExecImage = ExecImage {
        root: 0x17000,
        pc: 0x500000,
        sp: 0x7fff_f000,
        start_block: 0x7fff_f040,
        command: [b'n'; NAME_BYTES],
        arguments: LaunchArguments::EMPTY,
    };

    #[test]
    fn private_signal_handlers_use_groups_above_64_processes() {
        let mut kernel = Kernel::new();
        kernel.start(&[[0x2000, 0x400000, 0x7000]; 65], 0);

        assert_eq!(kernel.private_sighand_group(65), 65);
        assert_eq!(kernel.private_sighand_group(64), 64);
        kernel.tasks[32].state = State::Dead;
        assert_eq!(kernel.private_sighand_group(65), 32);
    }

    fn exec(k: &mut Kernel, pid: u32, load: impl FnMut(ExecRequest) -> Result<ExecImage, u32>) {
        k.current = SERVER;
        let mut frame = k.tasks[SERVER].frame;
        frame.complete(EXEC_CALLER, pid, [0x420000, 8192, 0x490000, 32]);
        k.trap(frame, |_, _| unreachable!(), load, |_| unreachable!());
    }

    #[test]
    fn shared_address_space_retires_once_after_both_contexts_exit() {
        let sibling = 2;
        for (first, last) in [(CLIENT, sibling), (sibling, CLIENT)] {
            let mut k = boot_four();
            let root = k.tasks[CLIENT].frame.root;
            k.tasks[sibling].frame.root = root;
            k.tasks[last].stopped = true;

            run(&mut k, first, 0, 0, [0; 4]);
            k.release_retired(|_| panic!("stopped context still owns the root"));
            assert_eq!(k.tasks[last].frame.root, root);

            k.tasks[last].stopped = false;
            run(&mut k, last, 0, 0, [0; 4]);
            let mut retired = std::vec::Vec::new();
            k.release_retired(|address| retired.push(address));
            assert_eq!(retired, [root]);
            k.release_retired(|_| panic!("root already retired"));
        }
    }

    #[test]
    fn clone_vm_validates_the_new_stack_and_exec_separates_signal_handlers() {
        let mut kernel = boot();
        let owner = kernel.tasks[CLIENT].pid;
        let root = kernel.tasks[CLIENT].frame.root;
        let group = kernel.tasks[CLIENT].sighand_group;
        run(&mut kernel, CLIENT, 1, SERVER_PID, [0; 4]);
        run(&mut kernel, SERVER, 2, 0, [0; 4]);
        let flags = process_abi::FORK_SHARE_VM | process_abi::FORK_SHARE_SIGHAND;
        for outcome in [Err(EFAULT), Ok(())] {
            kernel.current = SERVER;
            kernel.tasks[SERVER].frame.complete(FORK_CALLER, owner, [flags, 0x402000, 0x9000, 0x1234]);
            kernel.syscall(|_, _| panic!("shared VM was copied"), |_| unreachable!(), |op| {
                let BufferOperation::WriteUser { root: target, address, bytes } = op else { unreachable!() };
                assert_eq!((target, address, bytes), (root, 0x8fe0, &[0; 32][..]));
                outcome
            }, |_| unreachable!());
            if outcome.is_err() {
                assert_eq!(kernel.tasks[SERVER].frame.regs[B], EFAULT);
                assert!(kernel.prepared.is_none());
            }
        }
        let pid = kernel.tasks[SERVER].frame.regs[B];
        let child = task_slot(pid).unwrap();
        run(&mut kernel, SERVER, 3, owner, [0, pid, 0, 0]);
        let frame = kernel.tasks[child].frame;
        assert_eq!((frame.root, frame.pc, frame.regs[A], frame.regs[SP]), (root, 0x402000, 0x1234, 0x8fe0));
        assert_eq!(kernel.tasks[child].sighand_group, group);
        run(&mut kernel, child, 1, SERVER_PID, [0; 4]);
        run(&mut kernel, SERVER, 2, 0, [0; 4]);
        exec(&mut kernel, pid, |_| Ok(NEW_IMAGE));
        run(&mut kernel, SERVER, 3, pid, [0; 4]);
        assert_ne!(kernel.tasks[child].sighand_group, group);
        assert_eq!(kernel.tasks[CLIENT].frame.root, root);
        kernel.release_retired(|_| panic!("parent still uses the original image"));
    }

    #[test]
    fn exec_replaces_one_context_without_retiring_its_shared_root() {
        let mut k = boot_four();
        let sibling = 2;
        let root = k.tasks[CLIENT].frame.root;
        k.tasks[sibling].frame.root = root;
        run(&mut k, CLIENT, 1, SERVER_PID, [66, 0, 0, 0]);
        run(&mut k, SERVER, 2, 0, [0; 4]);
        exec(&mut k, 1, |_| Ok(NEW_IMAGE));
        run(&mut k, SERVER, 3, 1, [0; 4]);
        k.release_retired(|_| panic!("other context still owns the replaced root"));
        assert_eq!(k.tasks[CLIENT].frame.root, NEW_IMAGE.root);
        assert_eq!(k.tasks[sibling].frame.root, root);

        run(&mut k, sibling, 0, 0, [0; 4]);
        let mut retired = std::vec::Vec::new();
        k.release_retired(|address| retired.push(address));
        assert_eq!(retired, [root]);
    }

    #[test]
    fn worker_exec_publishes_the_image_under_the_process_pid() {
        use dcpu32_os_abi::{process::SCHED_FIFO, signal::{signal_bit, SIG_SETMASK, SIGUSR1}};

        let mut kernel = boot();
        let process = kernel.tasks[CLIENT].pid;
        let (worker, endpoint) = fork(&mut kernel, CLIENT);
        let old_root = kernel.tasks[CLIENT].frame.root;
        kernel.tasks[worker].process_id = process;
        kernel.tasks[worker].frame.root = old_root;
        kernel.tasks[worker].no_new_privs = true;
        kernel.set_scheduling(CLIENT, Scheduling::new(SCHED_FIFO, 10).unwrap(), false);
        let mask = signal_bit(SIGUSR1).unwrap();
        run(&mut kernel, worker, SIGMASK, SIG_SETMASK, [mask, 1, 0, 0]);

        kernel.current = SERVER;
        kernel.service_signal(process, [0; 4]);
        assert_eq!(kernel.tasks[SERVER].frame.regs[EX], 0);
        run(&mut kernel, worker, 1, SERVER_PID, [88; 4]);
        run(&mut kernel, SERVER, 2, 0, [0; 4]);
        exec(&mut kernel, endpoint, |_| Err(EINVAL));
        assert_eq!(kernel.tasks[SERVER].frame.payload()[0], EINVAL);
        run(&mut kernel, SERVER, 3, endpoint, [EINVAL, 0, 0, 0]);
        assert_eq!(kernel.tasks[worker].frame.root, old_root);
        assert_eq!(kernel.tasks[CLIENT].frame.root, old_root);
        assert!(!kernel.tasks[CLIENT].no_new_privs);

        run(&mut kernel, worker, 1, SERVER_PID, [88; 4]);
        run(&mut kernel, SERVER, 2, 0, [0; 4]);
        exec(&mut kernel, endpoint, |_| Ok(NEW_IMAGE));
        assert_eq!(kernel.tasks[SERVER].frame.regs[EX], 0);
        run(&mut kernel, SERVER, 3, endpoint, [0; 4]);

        assert_eq!(kernel.tasks[CLIENT].pid, process);
        assert_eq!(kernel.tasks[CLIENT].frame.root, NEW_IMAGE.root);
        assert_eq!(kernel.tasks[CLIENT].state, State::Ready);
        assert_eq!(kernel.tasks[CLIENT].scheduling.policy, SCHED_FIFO);
        assert_eq!(kernel.tasks[CLIENT].scheduling.priority, 10);
        assert!(kernel.tasks[CLIENT].no_new_privs);
        assert_eq!(kernel.tasks[worker].state, State::Dead);
        kernel.current = SERVER;
        kernel.service_signal(process, [u32::MAX, 0, 0, 0]);
        assert_eq!(kernel.tasks[SERVER].frame.regs[EX], 0);
        run(&mut kernel, CLIENT, SIGMASK, SIG_SETMASK, [0; 4]);
        assert_eq!(kernel.tasks[CLIENT].frame.payload()[0], mask);
    }

    #[test]
    fn exec_retains_kill_signal_sent_to_the_process_but_not_to_the_worker() {
        use dcpu32_os_abi::signal::{signal_bit, SIG_BLOCK, SIGPENDING, SIGUSR1, SIGUSR2, THREAD_KILL};

        let mut kernel = boot();
        let process = kernel.tasks[CLIENT].pid;
        let (worker, endpoint) = fork(&mut kernel, CLIENT);
        kernel.tasks[worker].process_id = process;
        kernel.tasks[worker].frame.root = kernel.tasks[CLIENT].frame.root;
        let process_signal = signal_bit(SIGUSR1).unwrap();
        let thread_signal = signal_bit(SIGUSR2).unwrap();
        let both = process_signal | thread_signal;
        run(&mut kernel, CLIENT, SIGMASK, SIG_BLOCK, [both, 1, 0, 0]);
        run(&mut kernel, CLIENT, KILL, process, [SIGUSR1 as u32, 0, 0, 0]);
        run(&mut kernel, worker, SIGMASK, SIG_BLOCK, [both, 1, 0, 0]);
        run(&mut kernel, CLIENT, THREAD_KILL, endpoint, [SIGUSR2 as u32, 0, 0, 0]);
        run(&mut kernel, worker, SIGPENDING, 0, [0; 4]);
        assert_eq!(kernel.tasks[worker].frame.payload()[0], both);

        run(&mut kernel, CLIENT, 1, SERVER_PID, [88; 4]);
        run(&mut kernel, SERVER, 2, 0, [0; 4]);
        exec(&mut kernel, process, |_| Ok(NEW_IMAGE));
        run(&mut kernel, SERVER, 3, process, [0; 4]);

        assert_eq!(kernel.tasks[worker].state, State::Dead);
        assert_eq!(kernel.tasks[CLIENT].frame.root, NEW_IMAGE.root);
        run(&mut kernel, CLIENT, SIGPENDING, 0, [0; 4]);
        assert_eq!(kernel.tasks[CLIENT].frame.payload()[0], process_signal);
    }

    #[test]
    fn exec_retains_process_notifications_queued_to_a_retired_worker() {
        use dcpu32_os_abi::signal::{signal_bit, AIO_SIGNAL, SIG_BLOCK, SIGPENDING, SIGRTMIN, SIGUSR1, THREAD_KILL};

        let mut kernel = boot();
        let process = kernel.tasks[CLIENT].pid;
        let (worker, endpoint) = fork(&mut kernel, CLIENT);
        kernel.tasks[worker].process_id = process;
        kernel.tasks[worker].frame.root = kernel.tasks[CLIENT].frame.root;
        let process_signal = signal_bit(SIGRTMIN).unwrap();
        let thread_signal = signal_bit(SIGUSR1).unwrap();
        let both = process_signal | thread_signal;
        run(&mut kernel, CLIENT, SIGMASK, SIG_BLOCK, [both, 1, 0, 0]);
        run(&mut kernel, CLIENT, AIO_SIGNAL, 0, [0; 4]);
        run(&mut kernel, CLIENT, AIO_SIGNAL, SIGRTMIN as u32, [55, 0, 0, 0]);
        run(&mut kernel, worker, SIGMASK, SIG_BLOCK, [both, 1, 0, 0]);
        run(&mut kernel, CLIENT, THREAD_KILL, endpoint, [SIGUSR1 as u32, 0, 0, 0]);
        run(&mut kernel, worker, SIGPENDING, 0, [0; 4]);
        assert_eq!(kernel.tasks[worker].frame.payload()[0], both);
        run(&mut kernel, CLIENT, SIGPENDING, 0, [0; 4]);
        assert_eq!(kernel.tasks[CLIENT].frame.payload()[0], process_signal);

        run(&mut kernel, CLIENT, 1, SERVER_PID, [88; 4]);
        run(&mut kernel, SERVER, 2, 0, [0; 4]);
        exec(&mut kernel, process, |_| Ok(NEW_IMAGE));
        run(&mut kernel, SERVER, 3, process, [0; 4]);

        assert_eq!(kernel.tasks[worker].state, State::Dead);
        assert_eq!(kernel.tasks[CLIENT].frame.root, NEW_IMAGE.root);
        run(&mut kernel, CLIENT, SIGPENDING, 0, [0; 4]);
        assert_eq!(kernel.tasks[CLIENT].frame.payload()[0], process_signal);
    }

    #[test]
    fn exec_resets_only_the_initial_thread_clock_after_the_final_broker_charge() {
        use dcpu32_os_abi::{CPU_CLOCK_THREAD, PROCESS_CPU_CLOCK};

        for success in [false, true] {
            let mut k = boot();
            let pid = k.tasks[CLIENT].pid;
            k.current = CLIENT;
            k.account_dispatch(100);
            k.account_trap(170, true);
            run(&mut k, CLIENT, 1, SERVER_PID, [88; 4]);
            k.account_kernel(170, 180);
            run(&mut k, SERVER, 2, 0, [0; 4]);
            exec(&mut k, pid, |_| Ok(NEW_IMAGE));
            assert_eq!(k.tasks[CLIENT].thread_cpu_us, 80);
            assert_eq!(k.tasks[CLIENT].cpu_times.total_us(), 80);

            k.current = SERVER;
            k.account_dispatch(180);
            k.account_trap(190, true);
            run(&mut k, SERVER, 3, pid, [if success { 0 } else { EINVAL }, 0, 0, 0]);
            k.account_kernel(190, 195);
            assert_eq!(k.tasks[CLIENT].frame.root == NEW_IMAGE.root, success);
            run(&mut k, CLIENT, PROCESS_CPU_CLOCK, 0, [CPU_CLOCK_THREAD, 0, 0, 0]);
            assert_eq!(k.tasks[CLIENT].frame.payload()[..2], [if success { 0 } else { 95 }, 0]);
            run(&mut k, CLIENT, PROCESS_CPU_CLOCK, 0, [0; 4]);
            assert_eq!(k.tasks[CLIENT].frame.payload()[..2], [95, 0]);

            k.current = CLIENT;
            k.account_dispatch(195);
            k.account_trap(198, false);
            run(&mut k, CLIENT, PROCESS_CPU_CLOCK, 0, [CPU_CLOCK_THREAD, 0, 0, 0]);
            assert_eq!(k.tasks[CLIENT].frame.payload()[..2], [if success { 3 } else { 98 }, 0]);
        }
    }

    #[test]
    fn exec_commits_fresh_entry_registers_after_authenticated_reply() {
        let mut k = boot();
        k.set_boot_names(&[[b'o'; NAME_BYTES]]);
        let (child, pid) = fork(&mut k, CLIENT);
        let (grandchild, _) = fork(&mut k, child);
        run(&mut k, child, dcpu32_os_abi::profile::ARM, 0, [0; 4]);
        assert_eq!(k.tasks[child].frame.regs[EX], 0);
        k.tasks[child].frame.regs[9] = 0xfeed;
        run(&mut k, child, 1, SERVER_PID, [88; 4]);
        run(&mut k, SERVER, 2, 0, [0; 4]);
        let old = k.tasks[child].frame;
        exec(&mut k, pid + MAX_TASKS as u32, |_| unreachable!());
        assert_eq!(k.tasks[SERVER].frame.regs[B], EINVAL);
        exec(&mut k, pid, |request| {
            assert_eq!(
                request,
                ExecRequest {
                    server_root: 0x3000,
                    image: 0x420000,
                    image_len: 8192,
                    args: 0x490000,
                    args_len: 32,
                    address_limit: dcpu32_os_abi::RLIM_INFINITY,
                }
            );
            Ok(NEW_IMAGE)
        });
        assert_eq!(k.tasks[SERVER].frame.regs[EX], 0);
        run(&mut k, SERVER, FORK_CALLER, pid, [0; 4]);
        assert_eq!(k.tasks[SERVER].frame.regs[B], EAGAIN);
        exec(&mut k, pid, |_| unreachable!());
        assert_eq!(k.tasks[SERVER].frame.regs[B], EAGAIN);
        run(&mut k, SERVER, 3, pid + MAX_TASKS as u32, [0; 4]);
        assert_eq!(k.tasks[child].state, State::AwaitingReply);
        assert_eq!(k.tasks[child].frame.regs, old.regs);
        assert_eq!(k.tasks[child].command, [b'o'; NAME_BYTES]);
        run(&mut k, SERVER, process_abi::REPLY_CREDENTIALS, pid + MAX_TASKS as u32, [0x6000, 0, 0, 0]);
        assert_eq!(k.tasks[SERVER].frame.regs[B], EINVAL);
        k.current = SERVER;
        let mut frame = k.tasks[SERVER].frame;
        frame.complete(process_abi::REPLY_CREDENTIALS, pid, [0x6000, process_abi::CredentialIds::BYTES as u32, 0, 0]);
        k.trap(frame, |_, _| unreachable!(), |_| unreachable!(), |_| Err(EFAULT));
        assert_eq!(k.tasks[SERVER].frame.regs[B], EFAULT);
        assert_eq!(k.tasks[child].state, State::AwaitingReply);
        assert_eq!((k.tasks[child].user_ids.effective, k.tasks[child].group_ids), (0, [0; 3]));
        assert_eq!(k.tasks[child].command, [b'o'; NAME_BYTES]);
        k.current = SERVER;
        k.trap(frame, |_, _| unreachable!(), |_| unreachable!(), |operation| {
            let BufferOperation::ReadUser { root, address, output } = operation else { unreachable!() };
            assert_eq!((root, address), (0x3000, 0x6000));
            output.copy_from_slice(&process_abi::CredentialIds {
                user: [0, 2001, 2001], group: [42, 2002, 2002],
            }.encode());
            Ok(())
        });
        let mut retired = std::vec::Vec::new();
        k.release_retired(|root| retired.push(root));
        assert_eq!(retired, [old.root]);
        let process = &k.tasks[child];
        assert_eq!(
            (process.pid, process.parent, process.state),
            (pid, 1, State::Ready)
        );
        assert_eq!(k.tasks[grandchild].parent, pid);
        assert_eq!(process.command, NEW_IMAGE.command);
        assert_eq!((process.user_ids.effective, process.group_ids), (2001, [42, 2002, 2002]));
        assert_eq!(k.tasks[grandchild].group_ids, [0; 3]);
        assert_eq!(k.tasks[grandchild].command, [b'o'; NAME_BYTES]);
        assert_eq!(
            (process.frame.pc, process.frame.root),
            (NEW_IMAGE.pc, NEW_IMAGE.root)
        );
        let mut registers = [0; 16];
        registers[A] = NEW_IMAGE.start_block;
        registers[TP] = NEW_IMAGE.sp - 16;
        registers[SP] = NEW_IMAGE.sp - 32;
        assert_eq!(process.frame.regs, registers);
        let frame = process.frame;
        k.current = child;
        k.profile_interrupt(&frame, 201, |_| panic!("privilege-changing exec sampled"));
        run(&mut k, CLIENT, dcpu32_os_abi::profile::READ, pid, [0; 4]);
        assert_eq!(k.tasks[CLIENT].frame.regs[EX], 0);
        assert_eq!(k.tasks[CLIENT].frame.payload(), [0; 4]);
    }

    #[test]
    fn collecting_or_detaching_the_initial_thread_preserves_the_process() {
        use process_abi::{DETACH_THREAD, EXIT_CALLER_THREAD, JOIN_THREAD};
        for detached in [false, true] {
            let mut k = boot();
            let (leader, pid) = fork(&mut k, CLIENT);
            let (worker, _) = fork(&mut k, leader);
            let root = k.tasks[leader].frame.root;
            k.tasks[worker].process_id = pid;
            k.tasks[worker].frame.root = root;
            if detached {
                run(&mut k, worker, DETACH_THREAD, pid, [0; 4]);
                assert_eq!(k.tasks[worker].frame.regs[EX], 0);
            } else {
                run(&mut k, worker, JOIN_THREAD, pid, [0; 4]);
                assert_eq!(k.tasks[worker].state, State::WaitingJoin(pid));
            }
            run(&mut k, leader, 1, SERVER_PID, [98; 4]);
            run(&mut k, SERVER, 2, 0, [0; 4]);
            run(&mut k, SERVER, EXIT_CALLER_THREAD, pid, [73, 0, 0, 0]);
            assert_eq!(k.tasks[worker].state, State::Ready);
            if !detached { assert_eq!(k.tasks[worker].frame.payload()[0], 73); }
            assert_eq!(k.process_slot(pid), Some(leader));
            assert_eq!(k.tasks[leader].frame.root, root);
            assert!(!k.tasks[leader].runnable());
            assert_eq!(k.live_recipient(leader), worker);
            k.queue_signal(leader, dcpu32_os_abi::signal::SIGSTOP).unwrap();
            assert!(k.tasks[worker].stopped);
            k.queue_signal(leader, dcpu32_os_abi::signal::SIGCONT).unwrap();
            assert!(!k.tasks[worker].stopped);
        }
    }

    #[test]
    fn detach_reclaims_the_worker_before_or_after_exit_and_respects_a_join_claim() {
        use process_abi::{DETACH_THREAD, EXIT_CALLER_THREAD, JOIN_THREAD};
        for detach_first in [true, false] {
            let mut k = boot();
            let (worker, id) = fork(&mut k, CLIENT);
            k.tasks[worker].process_id = k.tasks[CLIENT].pid;
            k.tasks[worker].frame.root = k.tasks[CLIENT].frame.root;
            if detach_first {
                run(&mut k, worker, DETACH_THREAD, id, [0; 4]);
                assert_eq!(k.tasks[worker].frame.regs[EX], 0);
                run(&mut k, CLIENT, JOIN_THREAD, id, [0; 4]);
                assert_eq!(k.tasks[CLIENT].frame.regs[B], EINVAL);
            }
            run(&mut k, worker, 1, SERVER_PID, [98; 4]);
            run(&mut k, SERVER, 2, 0, [0; 4]);
            run(&mut k, SERVER, EXIT_CALLER_THREAD, id, [123, 0, 0, 0]);
            if !detach_first {
                run(&mut k, CLIENT, DETACH_THREAD, id, [0; 4]);
                assert_eq!(k.tasks[CLIENT].frame.regs[EX], 0);
            }
            assert_eq!(k.tasks[worker].state, State::Dead);
            run(&mut k, CLIENT, DETACH_THREAD, id, [0; 4]);
            assert_eq!(k.tasks[CLIENT].frame.regs[B], ESRCH);
        }
        let mut k = boot();
        let (worker, id) = fork(&mut k, CLIENT);
        k.tasks[worker].process_id = k.tasks[CLIENT].pid;
        run(&mut k, CLIENT, JOIN_THREAD, id, [0; 4]);
        k.queue_signal(CLIENT, dcpu32_os_abi::signal::SIGUSR1).unwrap();
        assert_eq!(k.tasks[CLIENT].state, State::Ready);
        run(&mut k, worker, DETACH_THREAD, id, [0; 4]);
        assert_eq!(k.tasks[worker].frame.regs[B], EINVAL);
        run(&mut k, worker, 1, SERVER_PID, [98; 4]);
        run(&mut k, SERVER, 2, 0, [0; 4]);
        run(&mut k, SERVER, EXIT_CALLER_THREAD, id, [123, 0, 0, 0]);
        run(&mut k, CLIENT, JOIN_THREAD, id, [0; 4]);
        assert_eq!(k.tasks[CLIENT].frame.payload(), [123, 0, 0, 0]);
    }

    #[test]
    fn address_limit_is_shared_by_threads_and_inherited_by_fork() {
        use dcpu32_os_abi::{AS_LIMIT_GET, AS_LIMIT_SET, RLIM_INFINITY};
        let mut k = boot();
        let (worker, _) = fork(&mut k, CLIENT);
        let (other, _) = fork(&mut k, CLIENT);
        k.tasks[worker].process_id = k.tasks[CLIENT].pid;
        k.tasks[worker].frame.root = k.tasks[CLIENT].frame.root;
        run(&mut k, worker, AS_LIMIT_SET, 0, [4096, 8192, 0, 0]);
        run(&mut k, CLIENT, AS_LIMIT_GET, 0, [0; 4]);
        assert_eq!(k.tasks[CLIENT].frame.payload(), [4096, 8192, 0, 0]);
        k.tasks[CLIENT].user_ids.effective = 1000;
        run(&mut k, CLIENT, AS_LIMIT_SET, 0, [8192, 16384, 0, 0]);
        assert_eq!(k.tasks[CLIENT].frame.regs[B], EPERM);
        run(&mut k, other, AS_LIMIT_GET, 0, [0; 4]);
        assert_eq!(k.tasks[other].frame.payload(), [RLIM_INFINITY, RLIM_INFINITY, 0, 0]);

        let (child, _) = fork(&mut k, worker);
        run(&mut k, CLIENT, AS_LIMIT_SET, 0, [2048, 4096, 0, 0]);
        run(&mut k, child, AS_LIMIT_GET, 0, [0; 4]);
        assert_eq!(k.tasks[child].frame.payload(), [4096, 8192, 0, 0]);
        k.current = worker;
        let mut frame = k.tasks[worker].frame;
        frame.complete(vm::MAP, 0, [vm::PAGE_SIZE, vm::PROT_READ, 0, 0]);
        k.syscall_trap(frame, |_, _| unreachable!(), |_| unreachable!(), |_| unreachable!(), |request| {
            assert_eq!(request.address_limit, 2048);
            Err(12)
        });
        assert_eq!(k.tasks[worker].frame.regs[B], 12);
    }

    fn install_test_listener(kernel: &mut Kernel) {
        kernel.tasks[CLIENT].no_new_privs = true;
        kernel.install_filter_with_listener(CLIENT,0,8,&mut |op| {
            let BufferOperation::ReadUser {address,output,..} = op else {unreachable!()};
            if address == 8 {output.copy_from_slice(&[1,0,0,0,16,0,0,0]);}
            else {
                output.copy_from_slice(&[6,0,0,0,0,0,0xc0,0x7f]);
            }
            Ok(())
        }, Some(7)).unwrap();
    }

    #[test]
    fn seccomp_notification_is_scoped_to_its_listener_and_only_consumed_after_copyout() {
        use dcpu32_os_abi::seccomp::*;
        let mut kernel = boot();
        install_test_listener(&mut kernel);
        let viewer = kernel.tasks[SERVER].pid;
        run(&mut kernel,CLIENT,dcpu32_os_abi::CLOCK_SET_REALTIME_US,0,[100,0,0,0]);
        let State::SeccompWait {id,received:false,..} = kernel.tasks[CLIENT].state else {panic!()};
        kernel.listener_call(SERVER,LISTENER_RECV,[7,32,viewer,0],&mut |_|Err(14));
        assert_eq!(kernel.tasks[SERVER].frame.payload()[0],14);
        kernel.listener_call(SERVER,LISTENER_RECV,[7,32,viewer,0],&mut |op| {
            let BufferOperation::WriteUser {bytes,..} = op else {unreachable!()};
            assert_eq!(u64::from_le_bytes(bytes[..8].try_into().unwrap()),id);
            Ok(())
        });
        kernel.listener_call(SERVER,LISTENER_VALIDATE,[8,id as u32,0,0],&mut |_|unreachable!());
        assert_eq!(kernel.tasks[SERVER].frame.payload()[0],2);
        kernel.listener_call(SERVER,LISTENER_VALIDATE,[7,id as u32,0,0],&mut |_|unreachable!());
        assert_eq!(kernel.tasks[SERVER].frame.regs[EX],0);
        kernel.listener_call(SERVER,LISTENER_CLOSE,[7,0,0,0],&mut |_|unreachable!());
        assert_eq!(kernel.tasks[CLIENT].frame.payload()[0],38);
        assert_eq!(kernel.realtime,0);
        run(&mut kernel,CLIENT,dcpu32_os_abi::CLOCK_SET_REALTIME_US,0,[100,0,0,0]);
        assert_eq!(kernel.tasks[CLIENT].frame.payload()[0],38);
    }

    #[test]
    fn signal_interrupt_invalidates_notification_and_preserves_a_restartable_trap() {
        let mut kernel = boot();
        use dcpu32_os_abi::seccomp::*;
        install_test_listener(&mut kernel);
        run(&mut kernel,CLIENT,dcpu32_os_abi::CLOCK_SET_REALTIME_US,0,[100,0,0,0]);
        let viewer = kernel.tasks[SERVER].pid;
        kernel.listener_call(SERVER,LISTENER_RECV,[7,32,viewer,0],&mut |_|Ok(()));
        let State::SeccompWait {id,received:true,..} = kernel.tasks[CLIENT].state else {panic!()};
        kernel.queue_signal(CLIENT,dcpu32_os_abi::signal::SIGUSR1).unwrap();
        assert_eq!(kernel.tasks[CLIENT].state,State::Ready);
        assert!(matches!(kernel.tasks[CLIENT].interrupted,InterruptedCall::Wait));
        assert_eq!(kernel.tasks[CLIENT].frame.regs[EX],dcpu32_os_abi::CLOCK_SET_REALTIME_US);
        assert_eq!(kernel.tasks[CLIENT].frame.payload()[0],100);
        kernel.listener_call(SERVER,dcpu32_os_abi::seccomp::LISTENER_VALIDATE,[7,id as u32,0,0],&mut |_|unreachable!());
        assert_eq!(kernel.tasks[SERVER].frame.payload()[0],2);
    }

    #[test]
    fn seccomp_kill_thread_retires_only_the_worker_and_reports_its_resources_before_slot_reuse() {
        let mut kernel = boot();
        let process = kernel.tasks[CLIENT].pid;
        let (worker, id) = fork(&mut kernel, CLIENT);
        let root = kernel.tasks[CLIENT].frame.root;
        kernel.tasks[worker].process_id = process;
        kernel.tasks[worker].frame.root = root;
        kernel.tasks[worker].stack_mapping = Some((vm::START, vm::PAGE_SIZE));
        kernel.tasks[worker].join = JoinStatus::Detached;
        kernel.tasks[worker].no_new_privs = true;
        kernel.install_filter(worker, 0, 8, &mut |operation| {
            let BufferOperation::ReadUser { address, output, .. } = operation else { unreachable!() };
            match address {
                8 => output.copy_from_slice(&[1, 0, 0, 0, 16, 0, 0, 0]),
                16 => output.copy_from_slice(&[6, 0, 0, 0, 0, 0, 0, 0]), // RET KILL_THREAD
                _ => unreachable!(),
            }
            Ok(())
        }).unwrap();
        kernel.current = worker;
        let mut frame = kernel.tasks[worker].frame;
        frame.complete(dcpu32_os_abi::CLOCK_SET_REALTIME_US, 0, [123, 0, 0, 0]);
        let mut unmapped = false;
        kernel.syscall_trap(frame, |_, _| unreachable!(), |_| unreachable!(), |_| unreachable!(), |r| {
            assert_eq!((r.operation, r.root, r.address, r.length), (vm::UNMAP, root, vm::START, vm::PAGE_SIZE));
            unmapped = true;
            Ok(0)
        });
        assert!(unmapped);
        assert_eq!(kernel.realtime, 0);
        assert_eq!(kernel.tasks[worker].state, State::Dead);
        assert!(kernel.tasks[CLIENT].alive());
        assert_ne!(kernel.free_task().unwrap().0, worker);
        run(&mut kernel, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        assert_eq!(kernel.tasks[SERVER].frame.payload(), [id, dcpu32_os_abi::EVENT_THREAD_EXIT, process, 0]);
        assert_eq!(kernel.free_task().unwrap().0, worker);
    }

    #[test]
    fn managed_stack_unmap_precedes_exit_and_can_be_retried() {
        let mut kernel = boot();
        let (worker, id) = fork(&mut kernel, CLIENT);
        let root = kernel.tasks[CLIENT].frame.root;
        kernel.tasks[worker].process_id = kernel.tasks[CLIENT].pid;
        kernel.tasks[worker].frame.root = root;
        let length = 2 * vm::PAGE_SIZE;
        kernel.tasks[worker].stack_mapping = Some((vm::START, length));
        run(&mut kernel, CLIENT, process_abi::JOIN_THREAD, id, [0; 4]);
        run(&mut kernel, worker, 1, SERVER_PID, [98; 4]);
        run(&mut kernel, SERVER, 2, 0, [0; 4]);
        for fail in [true, false] {
            kernel.current = SERVER;
            let mut frame = kernel.tasks[SERVER].frame;
            frame.complete(process_abi::EXIT_CALLER_THREAD, id, [73, 0, 0, 0]);
            kernel.syscall_trap(frame, |_, _| unreachable!(), |_| unreachable!(), |_| unreachable!(), |request| {
                assert_eq!((request.operation, request.root, request.address, request.length), (vm::UNMAP, root, vm::START, length));
                if fail { Err(EINVAL) } else { Ok(0) }
            });
            if fail {
                assert_eq!(kernel.tasks[SERVER].frame.regs[B], EINVAL);
                assert_eq!(kernel.tasks[worker].stack_mapping, Some((vm::START, length)));
                assert_eq!(kernel.tasks[CLIENT].state, State::WaitingJoin(id));
            }
        }
        assert_eq!(kernel.tasks[worker].state, State::Dead);
        assert_eq!(kernel.tasks[CLIENT].frame.payload(), [73, 0, 0, 0]);
    }

    #[test]
    fn worker_exit_retains_its_result_until_one_join_in_either_order() {
        use process_abi::{EXIT_CALLER_THREAD, JOIN_THREAD};
        for wait_first in [true, false] {
            let mut k = boot();
            let (worker, id) = fork(&mut k, CLIENT);
            let root = k.tasks[CLIENT].frame.root;
            k.tasks[worker].process_id = k.tasks[CLIENT].pid;
            k.tasks[worker].frame.root = root;
            let (other, _) = fork(&mut k, CLIENT);
            run(&mut k, other, JOIN_THREAD, id, [0; 4]);
            assert_eq!(k.tasks[other].frame.regs[B], ESRCH);
            if wait_first {
                run(&mut k, CLIENT, JOIN_THREAD, id, [0; 4]);
                assert_eq!(k.tasks[CLIENT].state, State::WaitingJoin(id));
            }
            run(&mut k, worker, 1, SERVER_PID, [98; 4]);
            run(&mut k, SERVER, 2, 0, [0; 4]);
            run(&mut k, SERVER, EXIT_CALLER_THREAD, 1, [0; 4]);
            assert_eq!(k.tasks[SERVER].frame.regs[B], EINVAL);
            run(&mut k, SERVER, EXIT_CALLER_THREAD, id, [0xfedcba98, 0, 0, 0]);
            assert_eq!(k.tasks[SERVER].frame.regs[EX], 0);
            if !wait_first {
                assert_eq!(k.tasks[worker].state, State::ThreadExited(0xfedcba98));
                assert!(!k.tasks[worker].alive());
                run(&mut k, CLIENT, JOIN_THREAD, id, [0; 4]);
            }
            assert_eq!(k.tasks[CLIENT].frame.payload(), [0xfedcba98, 0, 0, 0]);
            assert_eq!(k.tasks[CLIENT].state, State::Ready);
            assert_eq!(k.tasks[CLIENT].frame.root, root);
            assert_eq!(k.tasks[worker].state, State::Dead);
            assert!(k.exited.iter().all(|&pid| pid == 0));
            k.release_retired(|_| panic!("live address space released"));
            let (_, next) = fork(&mut k, CLIENT);
            assert_ne!(id, next);
            run(&mut k, CLIENT, JOIN_THREAD, id, [0; 4]);
            assert_eq!(k.tasks[CLIENT].frame.regs[B], ESRCH);
        }
    }

    #[test]
    fn exit_from_a_sibling_reaps_one_process_and_discards_group_ipc() {
        let mut kernel = boot();
        let (leader, pid) = fork(&mut kernel, CLIENT);
        let (caller, caller_tid) = fork(&mut kernel, CLIENT);
        let (blocked, blocked_tid) = fork(&mut kernel, CLIENT);
        let root = kernel.tasks[leader].frame.root;
        for sibling in [caller, blocked] {
            kernel.tasks[sibling].process_id = pid;
            kernel.tasks[sibling].frame.root = root;
        }
        assert_eq!(kernel.process_slot(caller_tid), None);
        run(&mut kernel, blocked, 1, SERVER_PID, [81; 4]);
        run(&mut kernel, SERVER, 2, 0, [0; 4]);
        run(&mut kernel, SERVER, DEFER_REPLY, blocked_tid, [0; 4]);
        kernel.deferred_interrupts |= 1 << blocked;
        run(&mut kernel, leader, 1, SERVER_PID, [82; 4]);
        assert_eq!(kernel.pending_count, 1);
        run(&mut kernel, caller, 0, 7, [0; 4]);
        assert_eq!(kernel.tasks[leader].state, State::Zombie(ChildStatus::Exited(7)));
        assert_eq!(kernel.tasks[caller].state, State::Dead);
        assert_eq!(kernel.tasks[blocked].state, State::Dead);
        assert_eq!((kernel.pending_count, kernel.deferred_interrupts), (0, 0));
        let mut retired = std::vec::Vec::new();
        kernel.release_retired(|address| retired.push(address));
        assert_eq!(retired, [root]);
        run(&mut kernel, SERVER, RECEIVE_EVENT, 0, [0; 4]);
        assert_eq!(kernel.tasks[SERVER].frame.payload(), [pid, 0, 0, 0]);
        assert!(kernel.exited.iter().all(|&id| id == 0));
        run(&mut kernel, CLIENT, WAITPID, pid, [0; 4]);
        assert_eq!(kernel.tasks[CLIENT].frame.payload(), [pid, 7 << 8, 0, 0]);
        run(&mut kernel, CLIENT, WAITPID, blocked_tid, [0; 4]);
        assert_eq!(kernel.tasks[CLIENT].frame.regs[B], ECHILD);
    }

    #[test]
    fn successful_exec_retires_sibling_contexts_without_a_process_exit() {
        let mut kernel = boot();
        let pid = kernel.tasks[CLIENT].pid;
        let root = kernel.tasks[CLIENT].frame.root;
        let (sibling, endpoint) = fork(&mut kernel, CLIENT);
        kernel.tasks[sibling].frame.root = root;
        kernel.tasks[sibling].process_id = pid;
        run(&mut kernel, sibling, 1, SERVER_PID, [81; 4]);
        run(&mut kernel, SERVER, 2, 0, [0; 4]);
        run(&mut kernel, SERVER, DEFER_REPLY, endpoint, [0; 4]);

        run(&mut kernel, CLIENT, 1, SERVER_PID, [66; 4]);
        run(&mut kernel, SERVER, 2, 0, [0; 4]);
        exec(&mut kernel, pid, |_| Ok(NEW_IMAGE));
        run(&mut kernel, SERVER, 3, pid, [0; 4]);
        assert_eq!(kernel.tasks[sibling].state, State::Dead);
        assert_eq!(kernel.tasks[CLIENT].frame.root, NEW_IMAGE.root);
        assert_eq!(kernel.tasks[CLIENT].process_id, pid);
        assert!(kernel.exited.iter().all(|&id| id == 0));
        let mut retired = std::vec::Vec::new();
        kernel.release_retired(|address| retired.push(address));
        assert_eq!(retired, [root]);
    }

    #[test]
    fn exec_load_failure_reply_error_and_server_death_preserve_old_memory_and_pc() {
        for server_dies in [false, true] {
            let mut k = boot();
            k.set_boot_names(&[[b'o'; NAME_BYTES]]);
            run(&mut k, CLIENT, 1, SERVER_PID, [66; 4]);
            run(&mut k, SERVER, 2, 0, [0; 4]);
            let old = k.tasks[CLIENT].frame;
            exec(&mut k, 1, |_| Err(8)); // ENOEXEC
            assert!(k.prepared.is_none());
            assert_eq!(k.tasks[SERVER].frame.regs[B], 8);
            assert_eq!(k.tasks[CLIENT].frame.regs, old.regs);
            exec(&mut k, 1, |_| Ok(NEW_IMAGE));
            if server_dies {
                run(&mut k, SERVER, 0, 0, [0; 4]);
                assert_eq!(k.tasks[CLIENT].frame.regs[EX], u32::MAX);
            } else {
                run(&mut k, SERVER, 3, 1, [7, 0, 0, 0]);
                assert_eq!(k.tasks[CLIENT].frame.regs[B], 7);
            }
            assert!(k.prepared.is_none());
            let mut retired = std::vec::Vec::new();
            k.release_retired(|root| retired.push(root));
            assert!(retired.contains(&NEW_IMAGE.root));
            assert!(!retired.contains(&old.root));
            assert_eq!(k.tasks[CLIENT].state, State::Ready);
            assert_eq!(k.tasks[CLIENT].command, [b'o'; NAME_BYTES]);
            assert_eq!(
                (k.tasks[CLIENT].frame.pc, k.tasks[CLIENT].frame.root),
                (old.pc, old.root)
            );
            assert_eq!(k.tasks[CLIENT].frame.regs[SP], old.regs[SP]);
        }
    }
}
