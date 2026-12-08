#![no_std]

//! Launch and IPC constants shared by the image builder, kernel and userspace.

pub mod capability;
pub mod cgroup;
pub mod elf;
pub mod process;
pub mod process_control;
pub mod profile;
pub mod shared_ring;
pub mod seccomp;
pub mod signal;
pub mod sync;
pub mod terminal;
pub mod utsname;
pub mod vm;

/// Room for a 64-thread process and every boot service.
pub const MAX_TASKS: usize = 72;
pub const CHILD_MAX: usize = 25;
pub const MAX_BOOT_TASKS: usize = 8;
const _: () = assert!(MAX_TASKS <= process::TaskMask::BITS as usize);
pub const SERVER_SLOT: usize = 1;
pub const SERVER_PID: u32 = SERVER_SLOT as u32 + 1;
pub const ARCHIVE_SLOT: usize = 2;
pub const ARCHIVE_PID: u32 = ARCHIVE_SLOT as u32 + 1;
pub const GRAPHICS_SLOT: usize = 3;
pub const GRAPHICS_PID: u32 = GRAPHICS_SLOT as u32 + 1;

pub const BOOT_TASKS: u32 = 0x1000;
/// The words are PTBR, initial EPC and the top of the zeroed user stack.
pub type BootTask = [u32; 3];
/// Initial runtime block above the stack pointer, aligned to 16 bytes.
/// The first word, addressed by TP, holds the guest C errno. The second holds the pthread cleanup list head.
pub const THREAD_CONTROL_BYTES: u32 = 16;
pub const ENTRY_ARGUMENT_HOME_BYTES: u32 = 16;
pub const BOOT_TASK_COUNT: u32 = BOOT_TASKS + (MAX_BOOT_TASKS * core::mem::size_of::<BootTask>()) as u32;
pub const BOOT_FREE_RAM: u32 = BOOT_TASK_COUNT + 4;
pub const BOOT_SERVICES: u32 = BOOT_FREE_RAM + 4;
/// Optional startup-block virtual address for the first client, zero for legacy entry.
pub const BOOT_CLIENT_START: u32 = process::BOOT_NAMES + (MAX_BOOT_TASKS * process::NAME_BYTES) as u32;
/// Virtual start and byte length of the boot client's argv text (excluding envp).
pub const BOOT_CLIENT_ARGV: u32 = BOOT_CLIENT_START + 4;
/// Length of the environment text immediately following the boot argv text.
pub const BOOT_CLIENT_ENV_BYTES: u32 = BOOT_CLIENT_ARGV + 8;
/// Image bounds for each initial task, in boot slot order.
pub const BOOT_IMAGE_BOUNDS: u32 = BOOT_CLIENT_ENV_BYTES + 4;
pub const BOOT_IMAGE_HASHES: u32 = BOOT_IMAGE_BOUNDS + (MAX_BOOT_TASKS * core::mem::size_of::<process::ImageBounds>()) as u32;
const _: () = assert!(BOOT_IMAGE_HASHES as usize + MAX_BOOT_TASKS * 8 <= BOOT_ARCHIVE_CONFIG as usize);
pub const BOOT_ARCHIVE: u32 = 1;
pub const BOOT_GRAPHICS: u32 = 2;
pub const BOOT_NETWORK: u32 = 4;
/// Logical IPC address for the boot network service, outside the PID range.
pub const NETWORK_ENDPOINT: u32 = 0x8000_0000;
/// Ask the network endpoint to act under the POSIX broker's own authority.
pub const NETWORK_BROKER: u32 = u32::MAX;
/// The POSIX broker labels each private 9P connection with its slot and
/// generation. A slot may be recycled only after its final socket and handle close.
pub const NETWORK_NAMESPACES: usize = 32;
/// A one-byte private broker exchange retires this generation's 9P sessions.
pub const NETWORK_RELEASE_FRAME: u8 = 0;
const NETWORK_SLOT_BITS: u32 = NETWORK_NAMESPACES.ilog2();
const _: () = assert!(NETWORK_NAMESPACES.is_power_of_two());
pub fn network_namespace_origin(group: usize, generation: u32) -> u32 {
    0x8000_0000 | ((generation << NETWORK_SLOT_BITS) & 0x1fff_ffff) | group as u32
}
/// A distinct 9P connection exposes files under the requesting process identity.
pub fn network_file_origin(group: usize, generation: u32) -> u32 {
    network_namespace_origin(group, generation) | 0x4000_0000
}

pub fn is_network_file_origin(origin: u32) -> bool {
    origin >> 29 == 6
}

pub fn network_namespace_group(origin: u32) -> Option<usize> {
    let group = origin as usize & (NETWORK_NAMESPACES - 1);
    (origin >> 30 == 2 && group != 0).then_some(group)
}


#[cfg(test)]
#[test]
fn private_network_origins_retain_all_slot_bits_and_connection_classes() {
    for group in 1..NETWORK_NAMESPACES {
        for generation in [0, 1, 0xabcde, u32::MAX] {
            let origin = network_namespace_origin(group, generation);
            let files = network_file_origin(group, generation);
            assert_eq!(network_namespace_group(origin), Some(group));
            assert!(!is_network_file_origin(origin));
            assert!(is_network_file_origin(files));
            assert_eq!(network_namespace_group(files & !0x4000_0000), Some(group));
            assert_ne!(origin, NETWORK_BROKER);
        }
    }
}

pub const fn network_slot(services: u32) -> Option<usize> {
    if services & BOOT_NETWORK == 0 {
        return None;
    }
    Some(ARCHIVE_SLOT + (services & BOOT_ARCHIVE != 0) as usize
        + (services & BOOT_GRAPHICS != 0) as usize)
}

/// Private configuration page in the boot archive service's address space.
pub const BOOT_ARCHIVE_CONFIG: u32 = 0x2000;
pub const BOOT_MOUNT_PATH_BYTES: usize = 1024;

/// Validate a canonical absolute path and return its mount member.
pub fn boot_mount_member(path: &[u8]) -> Option<&[u8]> {
    let member = path.strip_prefix(b"/")?;
    if path.len() >= BOOT_MOUNT_PATH_BYTES || path.contains(&0) {
        return None;
    }
    if member.is_empty() {
        return Some(member);
    }
    let mut components = member.split(|&byte| byte == b'/');
    let first = components.next()?;
    if [b"tmp".as_slice(), b"dev", b"proc"].iter().any(|name| first.eq_ignore_ascii_case(name)) {
        return None;
    }
    core::iter::once(first).chain(components)
        .all(|name| name.len() <= 765 && !matches!(name, b"" | b"." | b".."))
        .then_some(member)
}

pub const FORK_CALLER: u32 = 5;
pub const WAITPID: u32 = 6;
pub const EXEC_CALLER: u32 = 7;
pub const DEFER_REPLY: u32 = 8;
pub const RECEIVE_EVENT: u32 = 9;
/// Flag in B for RECEIVE_EVENT. Only arm UART while the receiver sleeps.
pub const RECEIVE_UART: u32 = 1;
/// RECEIVE_EVENT uses an absolute monotonic deadline in C and X.
pub const RECEIVE_DEADLINE: u32 = 2;
/// Deliver a due RECEIVE_DEADLINE before queued client calls.
pub const RECEIVE_DEADLINE_FIRST: u32 = 4;
pub const RECEIVE_KEYBOARD: u32 = 8;
/// Also wait for an absolute CLOCK_REALTIME deadline in Y (low) and A (high).
pub const RECEIVE_REALTIME_DEADLINE: u32 = 16;
/// Wake the receiver when CLOCK_REALTIME changes discontinuously.
pub const RECEIVE_REALTIME_STEP: u32 = 32;
/// DEFER_REPLY suppresses SA_RESTART for this request.
pub const DEFER_INTERRUPTIBLE: u32 = 1;
/// The receiver can discard this pending request to acknowledge thread cancellation.
pub const DEFER_CANCELLABLE: u32 = 2;
/// End the deferred call with EINTR, leaving the thread cancellation pending.
pub const DEFER_CANCEL_RETURN: u32 = 4;
/// Kernel event at endpoint zero, with this selector in C.
pub const EVENT_UART: u32 = 2;
/// A resumed or regrouped process may have a pending console read.
pub const EVENT_TTY_RECHECK: u32 = 3;
/// The deadline for the POSIX service's event wait has elapsed.
pub const EVENT_DEADLINE: u32 = 4;
/// B and X carry the low and high halves of the set of released mapping leases.
pub const EVENT_FILE_MAPPING_RELEASE: u32 = 5;
/// A live shared file mapping may have unreported writes.
pub const EVENT_FILE_MAPPING_WRITE: u32 = 6;
/// The graphical keyboard mailbox can be drained by the graphics service.
pub const EVENT_KEYBOARD: u32 = 7;
pub const EVENT_REALTIME_DEADLINE: u32 = 8;
pub const EVENT_REALTIME_STEP: u32 = 9;
/// Forced thread retirement; B carries the thread ID and X its process ID.
pub const EVENT_THREAD_EXIT: u32 = 10;
pub const EVENT_SECCOMP_NOTIFY: u32 = 12;
pub const EVENT_SECCOMP_LOG: u32 = 11;
pub const CALL_WRITE_BUFFER: u32 = 10;
pub const COPY_TO_CALLER: u32 = 11;
pub const CALL_READ_BUFFER: u32 = 12;
pub const COPY_FROM_CALLER: u32 = 13;
pub const GETPGID: u32 = 14;
pub const SETPGID: u32 = 15;
pub const GETSID: u32 = 16;
pub const SETSID: u32 = 17;
pub const GETPPID: u32 = 18;
pub const CALL_EXCHANGE_BUFFER: u32 = 25;
/// POSIX server only. A authenticates the caller, B is zero for get or the new PGID.
/// On get, the reply contains the foreground PGID in B and the console SID in C.
pub const TTY_FOREGROUND: u32 = 29;
/// POSIX server only. Signal the console's foreground group. B is SIGINT,
/// SIGQUIT, SIGTSTP, SIGWINCH, or zero (the original SIGINT request).
pub const TTY_INTERRUPT: u32 = 30;
/// POSIX server only. A selects a 32-slot word, starting at zero.
/// Within that word, B lists deferred console readers to check for SIGTTIN.
/// The reply reports readable slots in B and slots that must receive EIO in C.
pub const TTY_READERS: u32 = 31;
/// POSIX server only. A identifies the current caller and B selects SIGTTIN or SIGTTOU.
pub const TTY_ACCESS: u32 = 32;
/// Get elapsed microseconds in B (low) and C (high).
pub const CLOCK_MONOTONIC_US: u32 = 33;
/// A selects a delay (0), monotonic deadline (1), or realtime deadline (2).
/// B/C hold microseconds. EINTR replies carry the unexpired delay in C/X.
pub const CLOCK_SLEEP_US: u32 = 34;
/// Get Unix microseconds in B (low) and C (high).
/// B/C return realtime microseconds and X/Y the discontinuous clock-step generation.
pub const CLOCK_REALTIME_US: u32 = 35;
/// Set the guest's Unix clock from B (low) and C (high). Requires effective UID 0.
pub const CLOCK_SET_REALTIME_US: u32 = 36;
/// A is 1 if the clock has stepped. B/C and X/Y carry the old and new Unix
/// microseconds, low word first. A and all payload words are zero otherwise.
pub const CLOCK_LAST_REALTIME_CHANGE_US: u32 = 117;
/// A replaces the process's SIGALRM timer in seconds; B returns the previous time left.
pub const ALARM: u32 = 39;
/// Copy up to four words from the calling address space. A holds the user
/// address, B the byte count; out-of-range addresses return EFAULT.
pub const READ_USER_WORDS: u32 = 270;
/// Copy up to 12 bytes from C/X/Y into the calling address space at A.
pub const WRITE_USER_WORDS: u32 = 271;
/// Split a POSIX exchange into read and write grants. C packs this flag,
/// the output capacity in bits 16..30, and the input length in bits 0..15.
/// X and Y carry the respective input and output addresses.
pub const SPLIT_EXCHANGE: u32 = 1 << 31;
/// Interruptible exchange with the POSIX service; A holds a temporary signal mask.
pub const MASKED_EXCHANGE_BUFFER: u32 = 40;
/// Interruptible inline POSIX call with a temporary signal mask in A.
pub const MASKED_POSIX_CALL: u32 = 116;
/// Scatter/gather calls carry a pointer to pairs of little-endian u32s
/// (address and length), and the number of pairs. The receiver sees the total.
pub const CALL_WRITE_VECTOR: u32 = 41;
pub const CALL_READ_VECTOR: u32 = 42;
/// A returns elapsed ticks, B/C/X/Y return own and waited-child CPU ticks.
pub const PROCESS_TIMES: u32 = 46;
pub const CLK_TCK: usize = 100;
/// A=id, B=options, C=idtype. Reply B/C/X/Y carry PID, CLD code, status, real UID.
pub const WAITID: u32 = 47;
pub const TIMER_CREATE: u32 = 51;
pub const TIMER_DELETE: u32 = 52;
pub const TIMER_GETTIME: u32 = 53;
pub const TIMER_SET_RELATIVE: u32 = 54;
pub const TIMER_SET_ABSOLUTE: u32 = 55;
pub const TIMER_GETOVERRUN: u32 = 56;
/// Wait for an owned SIGEV_THREAD timer. A selects a timer ID or zero for any.
/// B returns the ID of the expired timer.
pub const TIMER_WAIT: u32 = 281;
/// A selects self or waited descendants. B/C and X/Y carry 64-bit user and system microseconds.
pub const PROCESS_USAGE: u32 = 59;
/// A selects zero for self or a full PID. B/C return CPU microseconds and X returns the PID.
pub const PROCESS_CPU_CLOCK: u32 = 85;
/// Public clock ID for the calling process's CPU time.
pub const CLOCK_PROCESS_CPUTIME_ID: i32 = 2;
/// B selects the caller's thread group for PROCESS_CPU_CLOCK. A is a full
/// thread ID, or zero to select the calling thread.
pub const CPU_CLOCK_THREAD: u32 = 1;
/// Dedicated thread clocks encode the full thread ID above this base.
pub const CLOCK_THREAD_CPUTIME_ID: i32 = 3;
/// B/C return or supply the soft and hard CPU limits in seconds.
pub const CPU_LIMIT_GET: u32 = 60;
pub const CPU_LIMIT_SET: u32 = 61;
/// B/C return or supply the soft and hard address space limits in bytes.
pub const AS_LIMIT_GET: u32 = 62;
pub const AS_LIMIT_SET: u32 = 63;
/// A selects a process, group or user, B supplies the ID, C the new nice value.
/// PRIO_GET returns the signed value in B. NICE_ADJUST takes an increment in B
/// and returns the signed result there.
pub const PRIO_GET: u32 = 64;
pub const PRIO_SET: u32 = 65;
pub const NICE_ADJUST: u32 = 66;
/// Adjust each selected process's own nice value by C. B is an explicit ID.
/// PRIO_USER selects by saved set-user-ID for this operation.
pub const PRIO_ADJUST: u32 = 67;
pub const PRIO_PROCESS: i32 = 0;
pub const PRIO_PGRP: i32 = 1;
pub const PRIO_USER: i32 = 2;
pub const NZERO: i32 = 20;
pub const RLIMIT_CPU: i32 = 0;
pub const RLIMIT_AS: i32 = 9;
pub const RLIM_INFINITY: u32 = u32::MAX;
pub const RUSAGE_SELF: i32 = 0;
pub const RUSAGE_CHILDREN: i32 = -1;
pub const TIMER_MAX: usize = 32;
pub const SIGEV_NONE: u32 = 0;
pub const SIGEV_SIGNAL: u32 = 1;
pub const SIGEV_THREAD: u32 = 2;
pub const SIGEV_DEFAULT: u32 = 3;
pub const P_ALL: u32 = 0;
pub const P_PID: u32 = 1;
pub const P_PGID: u32 = 2;
pub const IO_VECTOR_MAX: usize = 16;
pub const IO_BUFFER_MAX: usize = 4096;
/// Private POSIX-to-archive exchange, including the 9P header for a full page.
pub const ARCHIVE_FRAME_MAX: usize = IO_BUFFER_MAX + 24;
/// When set in Y, X points to a little-endian i64 offset and a u32 span table address.
pub const POSITIONED_VECTOR: u32 = 1 << 31;
pub const POSITIONED_VECTOR_BYTES: usize = 12;
/// When set in Y, the span table begins with one extra span before the Y payload spans.
pub const PREFIXED_VECTOR: u32 = 1 << 30;
pub const IO_GRANT_SPANS_MAX: usize = IO_VECTOR_MAX + 1;
/// POSIX service operation. A is the current caller PID, B is one for a
/// destination vector or zero for a source vector. Returns the offset in B/C.
pub const CALLER_VECTOR_OFFSET: u32 = 80;
pub const WNOHANG: u32 = 1;
pub const WUNTRACED: u32 = 2;
pub const WCONTINUED: u32 = 4;
pub const WEXITED: u32 = 8;
pub const WNOWAIT: u32 = 16;
pub const WSTOPPED: u32 = WUNTRACED;
/// Combined argument and environment strings (including NUL) and pointer vectors.
pub const ARG_MAX: usize = 5128;
/// The exec transfer starts with two little-endian u16 counts.
pub const EXEC_ARG_HEADER_BYTES: usize = 4;
/// The transfer replaces the vector terminators with its header and omits pointers.
pub const EXEC_ARG_MAX: usize = ARG_MAX - exec_argument_bytes(0, 0) + EXEC_ARG_HEADER_BYTES;

pub const fn exec_argument_bytes(text_bytes: usize, strings: usize) -> usize {
    text_bytes + (strings + 2) * core::mem::size_of::<u32>()
}

/// Boot PIDs are one-based. Each reuse adds MAX_TASKS, preserving the slot.
/// Access checks must compare the complete PID against the current owner.
pub fn task_slot(pid: u32) -> Option<usize> {
    if pid == 0 || pid > i32::MAX as u32 {
        return None;
    }
    Some((pid - 1) as usize % MAX_TASKS)
}

/// POSIX grants its device backend a bounded buffer for the active IPC request.
pub const PUBLISH_REQUEST_SLICE:u32=250;
pub const ACCESS_REQUEST_SLICE:u32=251;
