//! Bounded process status snapshot shared by the kernel and guest.
use crate::{BOOT_SERVICES, MAX_TASKS};

/// Bit positions identify task slots, with the low word first on IPC.
pub type TaskMask = u128;

pub const fn task_mask_from_words([low, mid_low, mid_high, high]: [u32; 4]) -> TaskMask {
    low as TaskMask | (mid_low as TaskMask) << 32
        | (mid_high as TaskMask) << 64 | (high as TaskMask) << 96
}

pub const fn task_mask_words(mask: TaskMask) -> [u32; 4] {
    [mask as u32, (mask >> 32) as u32, (mask >> 64) as u32, (mask >> 96) as u32]
}

#[test]
fn task_mask_uses_all_four_ipc_words() {
    let mask = (1 << 2) | (1 << 39) | (1 << 64) | (1 << 127);
    let words = [1 << 2, 1 << 7, 1, 1 << 31];
    assert_eq!(task_mask_words(mask), words);
    assert_eq!(task_mask_from_words(words), mask);
}

/// Query a generation-sensitive process ID. B=0 while running, 1 when zombie.
pub const PIDFD_STATE: u32 = 120;
/// POSIX service PIDFD_STATE mode. A authenticates the blocked caller, C is
/// its local PID. The reply includes the stable endpoint in C.
pub const PIDFD_RESOLVE_CALLER: u32 = 1;
/// A=stable target PID, B=signo, C=optional siginfo_t in the caller's address space.
pub const PIDFD_SIGNAL: u32 = 121;

pub const SNAPSHOT: u32 = 68;
/// Aggregate allocatable and currently free physical pages, in B and C.
pub const MEMORY_PAGES: u32 = 241;
/// Archive service: process ID on whose behalf the current 9P exchange runs.
pub const PROC_VIEWER: u32 = 242;
/// Archive service: A=target endpoint, B=0 for uid_map or 1 for gid_map,
/// C=range index. Reply: local start, parent start and range length (zero at EOF).
pub const PROC_ID_MAP: u32 = 255;
/// Private archive port for an open uid_map, gid_map, or setgroups fid.
pub const PROC_MAP_FILE: u32 = 256;
/// POSIX service: select a new PID namespace for children of authenticated caller A.
pub const UNSHARE_CALLER_PID: u32 = 258;
/// POSIX service: choose the active PID namespace of generation-tagged process B for caller A's future children. C is the target's saved GID from POSIX.
pub const SETNS_CALLER_PID: u32 = 259;
/// Procfs leases a PID namespace across the lifetime of an open 9P fid.
pub const PROC_PID_NAMESPACE: u32 = 260;
pub const SETNS_CALLER_PID_FILE: u32 = 261;
/// POSIX service: move authenticated caller A into a new user namespace.
/// B=1 also selects a new PID namespace for future children in the same transaction.
pub const UNSHARE_CALLER_USER: u32 = 262;
/// POSIX service: join process B's user namespace. C is its saved GID. X=1 also selects its PID namespace.
pub const SETNS_CALLER_USER: u32 = 263;
pub const SETNS_CALLER_USER_FILE: u32 = 264;
pub mod pid_namespace_file {
    /// Select a user namespace for this procfs lookup or fid operation.
    pub const USER: u32 = 4;
    pub const LOOKUP: u32 = 0;
    pub const OPEN: u32 = 1;
    pub const CLOSE: u32 = 2;
}

/// POSIX service: A identifies its blocked caller. B marks GID lanes by bit,
/// C/D/X carry three IDs. By default the reply contains namespace IDs.
pub const CALLER_TRANSLATE_IDS: u32 = 257;
/// Request canonical IDs from namespace IDs. The unchanged-ID sentinel passes through.
pub const IDS_TO_CANONICAL: u32 = 8;
pub mod id_map {
    pub const OPEN: u32 = 0;
    pub const READ: u32 = 1;
    pub const WRITE: u32 = 2;
    pub const CLOSE: u32 = 3;
    pub const UID: u32 = 0;
    pub const GID: u32 = 1;
    pub const SETGROUPS: u32 = 2;
    /// Linux 4.16+ limit. The complete text write must also fit below PAGE_SIZE.
    pub const MAX_EXTENTS: usize = 340;
}
/// Archive service: read a visible process's live argv bytes at the given offset.
pub const PROC_CMDLINE: u32 = 243;
/// Next mapped run, as first and exclusive end virtual page numbers, protection
/// (r=1, w=2, x=4, shared=8) and initial file byte offset. End zero means EOF.
pub const PROC_MAP: u32 = 244;
/// Additional backing information returned to the local procfs service. Private
/// file positions are relative to the original mapping, kept with its lease.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct MapBacking {
    pub lease: u32,
    pub offset_high: u32,
}

/// File-backed ELF program ranges for the Linux process stat record.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImageBounds {
    pub code_start: u32,
    pub code_end: u32,
    pub data_start: u32,
    pub data_end: u32,
}

impl ImageBounds {
    pub const EMPTY: Self = Self { code_start: 0, code_end: 0, data_start: 0, data_end: 0 };

    /// Both loaders supply validated guest addresses; page zero is reserved.
    pub fn include(&mut self, start: u32, file_end: u32, executable: bool) {
        if executable {
            if self.code_start == 0 || start < self.code_start { self.code_start = start; }
            self.code_end = self.code_end.max(file_end);
        }
        self.data_start = self.data_start.max(start);
        self.data_end = self.data_end.max(file_end);
    }
}

/// Read process resource accounting for the authenticated 9P client.
pub const PROC_ACCOUNTING: u32 = 245;
/// Older archive servers omit the capacity and receive the prefix through argv.
pub const LEGACY_ACCOUNTING_BYTES: usize = core::mem::offset_of!(ProcessAccounting, env_bytes);
const _: () = assert!(LEGACY_ACCOUNTING_BYTES == 96);

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct ProcessAccounting {
    pub cpu_micros: [u64; 4],
    pub start_micros: u64,
    pub mapped_pages: u32,
    pub resident_pages: u32,
    pub threads: u32,
    pub terminal: u32,
    pub foreground: i32,
    pub rt_priority: u32,
    pub policy: u32,
    pub exit_code: u32,
    pub signal_masks: [u32; 4],
    pub argv: [u32; 2],
    pub env_bytes: u32,
    pub stack_start: u32,
    pub image: ImageBounds,
    pub minor_faults: [u32; 2],
    pub task_flags: u32,
    pub wchan: u32,
}

// All fields are fixed-width integers. Verify the wire layout has no padding.
const _: () = assert!(core::mem::size_of::<ProcessAccounting>() == 136);

impl ProcessAccounting {
    /// Native-endian wire record, truncated for older 9P clients.
    pub fn reply_bytes(&self, capacity: u32) -> &[u8] {
        let limit = if capacity == 0 { LEGACY_ACCOUNTING_BYTES } else { capacity as usize };
        let len = limit.min(core::mem::size_of::<Self>());
        // SAFETY: repr(C), integer fields only, no padding (size checked above).
        // The returned slice is bounded by the record and borrows it.
        unsafe { core::slice::from_raw_parts(core::ptr::from_ref(self).cast(), len) }
    }
}

#[test]
fn accounting_reply_respects_legacy_and_bounded_reads() {
    let record = ProcessAccounting { env_bytes: 0x11223344, ..Default::default() };
    assert_eq!(record.reply_bytes(0).len(), 96);
    assert_eq!(record.reply_bytes(1).len(), 1);
    assert_eq!(&record.reply_bytes(100)[96..], &0x11223344u32.to_ne_bytes());
    assert_eq!(record.reply_bytes(u32::MAX).len(), 136);
}

pub const REPLY_CREDENTIALS: u32 = 69;
pub const READ_ARGUMENTS: u32 = 70;
/// Return the current task's process ID in B.
pub const CURRENT_PROCESS_ID: u32 = 94;
/// Calling thread ID in its active PID namespace.
pub const CURRENT_LOCAL_TID: u32 = 254;
/// Like RECEIVE_EVENT, with the authenticated sender's process ID in EX on calls.
pub const RECEIVE_PROCESS_EVENT: u32 = 95;
/// POSIX service: A=calling task, B=user entry, C=aligned exclusive stack top,
/// X=entry argument, Y=detach flag and optional stack mapping page count. Success completes the client reply with its new TID in C.
pub const START_CALLER_THREAD: u32 = 97;
/// Private FORK_CALLER flags for creating child namespaces.
pub const FORK_SHARE_SIGHAND: u32 = 0x800;
pub const FORK_SHARE_VM: u32 = 0x100;
pub const FORK_NEW_USER_NAMESPACE: u32 = 0x1000_0000;
pub const FORK_NEW_PID_NAMESPACE: u32 = 0x2000_0000;

/// Start with no joinable result. The scheduler releases the task slot at exit.
pub const START_DETACHED: u32 = 1;
/// Return a Linux TID to the client of clone. The service still gets the endpoint.
pub const START_LOCAL_TID: u32 = 1 << 16;
/// Bits 1..7 encode inherited scheduling (zero), explicit OTHER (one),
/// FIFO 1..32 (2..33), RR 1..32 (34..65), or explicit sporadic (66).
pub const START_SCHEDULING_SHIFT: u32 = 1;
pub const START_SCHEDULING_MASK: u32 = 0x7f << START_SCHEDULING_SHIFT;
pub const START_SCHEDULING_SPORADIC: u32 = 66;
/// Bits 8..15 count pages owned by the worker, ending at the page boundary
/// at or above C. Zero leaves stack ownership with the application.
pub const START_STACK_PAGES_SHIFT: u32 = 8;
pub const START_STACK_PAGES_MASK: u32 = 0xff << START_STACK_PAGES_SHIFT;
/// POSIX service: finish the caller's thread, or return EXIT_LAST_THREAD to its runtime.
pub const EXIT_CALLER_THREAD: u32 = 98;
/// Client reply in C: run normal process termination while the final stack is mapped.
pub const EXIT_LAST_THREAD: u32 = 1;
/// A identifies a thread of the caller's process. B returns its exit value once.
pub const JOIN_THREAD: u32 = 99;
/// A identifies a thread of the caller's process. Discard its result on exit.
pub const DETACH_THREAD: u32 = 100;
/// A carries the target TID, new state, or async cancellation entry.
/// B selects the cancellation operation.
pub const THREAD_CANCEL: u32 = 109;
pub const CANCEL_REQUEST: u32 = 0;
pub const CANCEL_SET_STATE: u32 = 1;
pub const CANCEL_TEST: u32 = 2;
/// A zero selects deferred cancellation. An aligned user entry selects async cancellation.
pub const CANCEL_SET_TYPE: u32 = 3;
pub const CANCEL_DEFERRED: u32 = 0;
pub const CANCEL_ASYNCHRONOUS: u32 = 1;
pub const CANCEL_ENABLE: u32 = 0;
pub const CANCEL_DISABLE: u32 = 1;
pub const CANCELED_VALUE: u32 = u32::MAX;
/// Internal cancellation-point result, consumed by the calling runtime.
pub const CANCEL_PENDING: u32 = 125;
/// A selects a PID (zero for self) or a TID. B selects the operation.
/// A successful reply reports policy, priority and quantum in microseconds.
pub const SCHEDULING_INFO: u32 = 101;
pub const SCHED_PROCESS_GET: u32 = 0;
pub const SCHED_PROCESS_SET: u32 = 1;
pub const SCHED_THREAD_GET: u32 = 2;
pub const SCHED_THREAD_SET: u32 = 3;
pub const SCHED_PROCESS_PRIORITY: u32 = 4;
pub const SCHED_THREAD_PRIORITY: u32 = 5;
/// POSIX service only. The payload is a candidate task mask. The reply masks
/// the highest-priority deferred clients, using the same four-word layout.
pub const SCHED_DEFERRED_PRIORITY: u32 = 6;
/// POSIX service only. B identifies the ready deferred caller, or zero to end
/// an unfinished attempt. B in the reply reports whether the attempt may proceed.
pub const SCHED_DEFERRED_CPU: u32 = 7;
pub const SCHED_YIELD: u32 = 102;
pub const SCHED_OTHER: i32 = 0;
pub const SCHED_FIFO: i32 = 1;
pub const SCHED_RR: i32 = 2;
pub const SCHED_SPORADIC: i32 = 3;
pub const SCHED_RT_MAX: i32 = 32;
pub const SS_REPL_MAX: u32 = 8;

/// For SCHEDULING_INFO, the fourth request word can point to this
/// little-endian record for sporadic SET, PROCESS_PRIORITY, or GET.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SporadicParams {
    pub low_priority: u32,
    pub max_replenishments: u32,
    pub budget_us: u64,
    pub period_us: u64,
}

impl SporadicParams {
    pub const BYTES: usize = 24;

    pub fn encode(self) -> [u8; Self::BYTES] {
        let mut bytes = [0; Self::BYTES];
        bytes[..4].copy_from_slice(&self.low_priority.to_le_bytes());
        bytes[4..8].copy_from_slice(&self.max_replenishments.to_le_bytes());
        bytes[8..16].copy_from_slice(&self.budget_us.to_le_bytes());
        bytes[16..].copy_from_slice(&self.period_us.to_le_bytes());
        bytes
    }

    pub fn decode(bytes: &[u8; Self::BYTES]) -> Self {
        Self {
            low_priority: u32::from_le_bytes(bytes[..4].try_into().unwrap()),
            max_replenishments: u32::from_le_bytes(bytes[4..8].try_into().unwrap()),
            budget_us: u64::from_le_bytes(bytes[8..16].try_into().unwrap()),
            period_us: u64::from_le_bytes(bytes[16..].try_into().unwrap()),
        }
    }
}

/// For START_SCHEDULING_SPORADIC, the caller places this record at the
/// bottom of the reserved entry argument and thread control area. The
/// kernel consumes the record before initializing that area for the child.
#[derive(Clone, Copy)]
pub struct SporadicThreadStart {
    pub priority: i32,
    pub params: SporadicParams,
}

impl SporadicThreadStart {
    pub const BYTES: usize = 4 + SporadicParams::BYTES;

    pub fn encode(self) -> [u8; Self::BYTES] {
        let mut bytes = [0; Self::BYTES];
        bytes[..4].copy_from_slice(&self.priority.to_le_bytes());
        bytes[4..].copy_from_slice(&self.params.encode());
        bytes
    }

    pub fn decode(bytes: &[u8; Self::BYTES]) -> Self {
        Self {
            priority: i32::from_le_bytes(bytes[..4].try_into().unwrap()),
            params: SporadicParams::decode(bytes[4..].try_into().unwrap()),
        }
    }
}

const _: () = assert!(SporadicThreadStart::BYTES <= (crate::ENTRY_ARGUMENT_HOME_BYTES + crate::THREAD_CONTROL_BYTES) as usize);
pub const ARGUMENT_BYTES: usize = 256;
pub const SNAPSHOT_WITH_GROUPS: u32 = 1;
pub const SNAPSHOT_WITH_MEMORY: u32 = 2;
pub const SNAPSHOT_WITH_START_TIME: u32 = 3;
pub const SNAPSHOT_LONG: u32 = 4;
/// Archive-service snapshot for binding a procfs fid to a stable endpoint.
pub const SNAPSHOT_PROCFS: u32 = 5;
/// Same wire layout, with credentials projected for user-visible procfs text.
pub const SNAPSHOT_PROCFS_LOCAL: u32 = 6;
pub const PROCFS_RECORD_BYTES: usize = RECORD_BYTES + 4;
pub const NAME_BYTES: usize = 32;
pub type CommandName = [u8; NAME_BYTES];
pub const BOOT_NAMES: u32 = BOOT_SERVICES + 4;
pub const LEGACY_RECORD_BYTES: usize = 48 + NAME_BYTES;
pub const RECORD_BYTES: usize = LEGACY_RECORD_BYTES + 8;
pub const MEMORY_RECORD_BYTES: usize = RECORD_BYTES + 4;
pub const START_TIME_RECORD_BYTES: usize = RECORD_BYTES + 8;
pub const LONG_RECORD_BYTES: usize = START_TIME_RECORD_BYTES + 8;
pub const SNAPSHOT_OUTPUT_MAX: usize = MAX_TASKS * LONG_RECORD_BYTES;

pub const FLAG_EXECUTED: u8 = 0o1;
pub const FLAG_ADOPTED: u8 = 0o2;
pub const FLAG_STOPPED: u8 = 0o4;

/// Scheduler wait categories with no kernel or client addresses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum WaitChannel {
    None = 0,
    Ipc = 1,
    Deferred = 2,
    Uart = 3,
    Child = 4,
    Timer = 5,
    Signal = 6,
    Stop = 7,
    Word = 8,
}

impl WaitChannel {
    fn decode(value: u8) -> Self {
        match value {
            1 => Self::Ipc,
            2 => Self::Deferred,
            3 => Self::Uart,
            4 => Self::Child,
            5 => Self::Timer,
            6 => Self::Signal,
            7 => Self::Stop,
            8 => Self::Word,
            _ => Self::None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProcessDetail {
    pub flags: u8,
    pub wait: WaitChannel,
}

pub fn command_name(bytes: &[u8]) -> CommandName {
    let length = bytes.iter().take(NAME_BYTES).take_while(|&&byte| byte != 0).count();
    let mut name = [0; NAME_BYTES];
    name[..length].copy_from_slice(&bytes[..length]);
    name
}

/// The process identifiers published by the POSIX service in one reply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CredentialIds {
    pub user: [u32; 3],
    pub group: [u32; 3],
}

impl CredentialIds {
    pub const BYTES: usize = 24;

    pub fn encode(self) -> [u8; Self::BYTES] {
        let mut bytes = [0; Self::BYTES];
        for (output, value) in bytes.chunks_exact_mut(4).zip(self.user.into_iter().chain(self.group)) {
            output.copy_from_slice(&value.to_le_bytes());
        }
        bytes
    }

    pub fn decode(bytes: &[u8; Self::BYTES]) -> Self {
        let word = |offset| u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap());
        Self { user: [word(0), word(4), word(8)], group: [word(12), word(16), word(20)] }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProcessStatus {
    pub endpoint: u32,
    pub pid: u32,
    pub parent: u32,
    pub pgid: u32,
    pub sid: u32,
    pub uid: u32,
    pub euid: u32,
    pub gid: u32,
    pub egid: u32,
    pub nice: i32,
    pub state: u8,
    pub console: bool,
    pub elapsed_us: u64,
    pub cpu_us: u64,
    pub command: CommandName,
    /// Present only when the snapshot includes memory accounting.
    pub virtual_kib: Option<u32>,
    /// Unix time at process creation, from the start-time snapshot.
    pub started_realtime_us: Option<u64>,
    /// Present in the long process snapshot.
    pub detail: Option<ProcessDetail>,
}

impl ProcessStatus {
    pub const EMPTY: Self = Self {
        endpoint: 0, pid: 0, parent: 0, pgid: 0, sid: 0, uid: 0, euid: 0, gid: 0, egid: 0, nice: 0,
        state: 0, console: false, elapsed_us: 0, cpu_us: 0, command: [0; NAME_BYTES],
        virtual_kib: None, started_realtime_us: None, detail: None,
    };

    pub fn encode_procfs(self, output: &mut [u8; PROCFS_RECORD_BYTES]) {
        let (row, endpoint) = output.split_at_mut(RECORD_BYTES);
        self.encode(row.try_into().unwrap());
        endpoint.copy_from_slice(&self.endpoint.to_le_bytes());
    }

    pub fn decode_procfs(input: &[u8; PROCFS_RECORD_BYTES]) -> Self {
        let (row, endpoint) = input.split_at(RECORD_BYTES);
        Self { endpoint: u32::from_le_bytes(endpoint.try_into().unwrap()), ..Self::decode(row.try_into().unwrap()) }
    }

    pub fn encode_long(self, output: &mut [u8; LONG_RECORD_BYTES]) {
        let (process, extra) = output.split_at_mut(START_TIME_RECORD_BYTES);
        self.encode_start_time(process.try_into().unwrap());
        let detail = self.detail.expect("long process snapshot");
        extra[..4].copy_from_slice(&self.virtual_kib.expect("memory snapshot size").to_le_bytes());
        extra[4..].copy_from_slice(&[detail.flags, detail.wait as u8, 0, 0]);
    }

    pub fn encode_start_time(self, output: &mut [u8; START_TIME_RECORD_BYTES]) {
        let (process, start_time) = output.split_at_mut(RECORD_BYTES);
        self.encode(process.try_into().unwrap());
        start_time.copy_from_slice(&self.started_realtime_us.expect("process start time").to_le_bytes());
    }

    pub fn encode_memory(self, output: &mut [u8; MEMORY_RECORD_BYTES]) {
        let (process, memory) = output.split_at_mut(RECORD_BYTES);
        self.encode(process.try_into().unwrap());
        memory.copy_from_slice(&self.virtual_kib.expect("memory snapshot size").to_le_bytes());
    }

    pub fn encode(self, output: &mut [u8; RECORD_BYTES]) {
        let (legacy, groups) = output.split_at_mut(LEGACY_RECORD_BYTES);
        self.encode_legacy(legacy.try_into().unwrap());
        groups[..4].copy_from_slice(&self.gid.to_le_bytes());
        groups[4..].copy_from_slice(&self.egid.to_le_bytes());
    }

    pub fn encode_legacy(self, output: &mut [u8; LEGACY_RECORD_BYTES]) {
        let words = [
            self.pid, self.parent, self.pgid, self.sid, self.uid, self.euid, self.nice as u32,
            u32::from(self.state) | (u32::from(self.console) << 8),
        ];
        for (bytes, word) in output.chunks_exact_mut(4).zip(words) {
            bytes.copy_from_slice(&word.to_le_bytes());
        }
        output[32..40].copy_from_slice(&self.elapsed_us.to_le_bytes());
        output[40..48].copy_from_slice(&self.cpu_us.to_le_bytes());
        output[48..].copy_from_slice(&self.command);
    }

    pub fn decode(input: &[u8; RECORD_BYTES]) -> Self {
        let word = |offset| u32::from_le_bytes(input[offset..offset + 4].try_into().unwrap());
        let micros = |offset| u64::from_le_bytes(input[offset..offset + 8].try_into().unwrap());
        Self {
            endpoint: 0, pid: word(0), parent: word(4), pgid: word(8), sid: word(12),
            uid: word(16), euid: word(20), nice: word(24) as i32,
            state: input[28], console: input[29] != 0,
            elapsed_us: micros(32), cpu_us: micros(40),
            command: input[48..LEGACY_RECORD_BYTES].try_into().unwrap(),
            gid: word(LEGACY_RECORD_BYTES), egid: word(LEGACY_RECORD_BYTES + 4),
            virtual_kib: None, started_realtime_us: None, detail: None,
        }
    }

    pub fn decode_memory(input: &[u8; MEMORY_RECORD_BYTES]) -> Self {
        let (process, memory) = input.split_at(RECORD_BYTES);
        Self {
            virtual_kib: Some(u32::from_le_bytes(memory.try_into().unwrap())),
            ..Self::decode(process.try_into().unwrap())
        }
    }

    pub fn decode_start_time(input: &[u8; START_TIME_RECORD_BYTES]) -> Self {
        let (process, start_time) = input.split_at(RECORD_BYTES);
        Self {
            started_realtime_us: Some(u64::from_le_bytes(start_time.try_into().unwrap())),
            ..Self::decode(process.try_into().unwrap())
        }
    }

    pub fn decode_long(input: &[u8; LONG_RECORD_BYTES]) -> Self {
        let (process, extra) = input.split_at(START_TIME_RECORD_BYTES);
        Self {
            virtual_kib: Some(u32::from_le_bytes(extra[..4].try_into().unwrap())),
            detail: Some(ProcessDetail { flags: extra[4], wait: WaitChannel::decode(extra[5]) }),
            ..Self::decode_start_time(process.try_into().unwrap())
        }
    }
}
