//! Register-only IPC. B holds operation and inline byte count (upper 16 bits);
//! C holds the source fd. For write, X/Y hold little-endian bytes. For dup2,
//! X holds the destination fd. Replies carry errno and the result in B/C.
//! A successful read also returns its bytes in X/Y.

pub type Message = [u32; 4];
/// Opt in to thread cancellation while a request waits for I/O.
pub(crate) const CANCELLABLE_IO: u32 = 1 << 14;
/// End a write with its current byte count if cancellation interrupts a retry.
pub(crate) const IO_WITH_PROGRESS: u32 = 1 << 13;
// User-space only. A server may return the ordinary errno ECANCELED.
pub(crate) const IO_CANCELED: u32 = u32::MAX;

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none"), test))]
pub(crate) fn decode_posix_reply(status: i32, words: Message) -> Result<Message, u32> {
    use dcpu32_os_abi::process::CANCEL_PENDING;
    match (status, words[0]) {
        (-1, CANCEL_PENDING) => Err(IO_CANCELED),
        (_, IO_CANCELED) => Err(crate::EIO),
        (_, errno) if errno != 0 => Err(errno),
        (0, _) => Ok(words),
        _ => Err(crate::EIO),
    }
}
/// Recover the semantic operation from the raw trap registers of a profile record.
pub fn profile_operation(sample: &dcpu32_os_abi::profile::Sample) -> u32 {
    use dcpu32_os_abi::profile::{EVENT_POSIX, PARTIAL};
    if sample.event & !PARTIAL == EVENT_POSIX {
        sample.operation & 0xffff & !(CANCELLABLE_IO | IO_WITH_PROGRESS)
    } else {
        sample.operation
    }
}
pub(crate) const WRITE: u32 = 1;
pub(crate) const GETPID: u32 = 2;
pub(crate) const CLOSE: u32 = 3;
pub(crate) const DUP: u32 = 4;
pub(crate) const DUP2: u32 = 5;
pub(crate) const READ: u32 = 6;
pub(crate) const TCGETATTR: u32 = 7;
pub(crate) const TCSETATTR: u32 = 8;
pub(crate) const OPEN_BEGIN: u32 = 9;
pub(crate) const OPEN_CHUNK: u32 = 10;
pub(crate) const LSEEK: u32 = 11;
// Internal LSEEK modes for the unsigned directory cursor stored by getdents.
pub(crate) const DIR_POSITION_GET: u32 = 3;
pub(crate) const DIR_POSITION_SET: u32 = 4;
// POSIX SEEK_DATA and SEEK_HOLE use separate IPC values from directory positions.
pub(crate) const FILE_POSITION_DATA: u32 = 5;
pub(crate) const FILE_POSITION_HOLE: u32 = 6;
pub(crate) const FORK: u32 = 12;
// EXEC_BEGIN carries path length in B[31:16] and total argument blob length
// in C. EXEC_PATH and EXEC_ARGS use the OPEN_CHUNK layout. The final
// EXEC_ARGS chunk prepares the replacement and the server reply commits it.
pub(crate) const EXEC_BEGIN: u32 = 13;
pub(crate) const EXEC_PATH: u32 = 14;
pub(crate) const EXEC_ARGS: u32 = 15;
pub(crate) const PIPE: u32 = 16;
// PIPE carries open flags in C. BEGIN selects the write endpoint and size,
// with X set to 1 if the original write exceeds PIPE_BUF. CHUNK uses the same layout as
// EXEC_ARGS. The final chunk commits the whole write (or waits for space).
pub(crate) const PIPE_WRITE_BEGIN: u32 = 17;
pub(crate) const PIPE_WRITE_CHUNK: u32 = 18;
// Subsequent parts of one read return promptly if the pipe is now empty.
pub(crate) const PIPE_READ_MORE: u32 = 19;
// C holds the fd and Y the writable buffer length. The kernel owns X
// (the caller's pointer) and delivers zero there to the server.
pub(crate) const READ_BUFFER: u32 = 20;
pub(crate) const FCNTL: u32 = 21;
pub(crate) const DUP3: u32 = 22;
// STAT_BEGIN/STAT_PATH collect a pathname. STAT_FETCH and FSTAT use the
// kernel's write-buffer call with room for one Stat; FSTAT takes the fd in C.
pub(crate) const STAT_BEGIN: u32 = 23;
pub(crate) const STAT_PATH: u32 = 24;
pub(crate) const STAT_FETCH: u32 = 25;
pub(crate) const FSTAT: u32 = 26;
// In B[31:16], request only the file identity through the staged pathname.
pub(crate) const STAT_IDENTITY: u32 = 0x8000;
// GETDENTS uses the READ_BUFFER grant, with directory flags in B[31:16].
pub(crate) const GETDENTS: u32 = 27;
// CHDIR uses the staged path layout. FCHDIR takes the fd in C.
// GETCWD uses a write-buffer grant and returns the length including NUL.
pub(crate) const CHDIR_BEGIN: u32 = 28;
pub(crate) const CHDIR_PATH: u32 = 29;
pub(crate) const GETCWD: u32 = 30;
pub(crate) const FCHDIR: u32 = 31;
// WRITE_FILE_BUFFER uses a read-only grant on the blocked caller's bytes.
pub(crate) const WRITE_FILE_BUFFER: u32 = 32;
pub(crate) const UNLINK_BEGIN: u32 = 33;
pub(crate) const UNLINK_PATH: u32 = 34;
// FTRUNCATE takes the fd in C and the signed 64-bit length in X/Y.
pub(crate) const FTRUNCATE: u32 = 35;
// Both paths are concatenated in a read-only caller grant. C is the first
// path's length and Y is the total length; neither path has a terminator.
pub(crate) const RENAME: u32 = 36;
pub(crate) const LINK: u32 = 37;
// MKDIR_BEGIN carries the requested mode in X. Both use staged paths.
pub(crate) const MKDIR_BEGIN: u32 = 38;
pub(crate) const MKDIR_PATH: u32 = 39;
pub(crate) const RMDIR_BEGIN: u32 = 40;
pub(crate) const RMDIR_PATH: u32 = 41;
// For single *at paths C holds dirfd. The input grant starts with two
// words (flags/mode for openat, mode/zero for mkdirat, flags/zero for unlinkat).
pub(crate) const OPENAT: u32 = 42;
pub(crate) const MKDIRAT: u32 = 43;
pub(crate) const UNLINKAT: u32 = 44;
// Like STAT_FETCH, with dirfd in C and flags in B[31:16].
pub(crate) const FSTATAT_FETCH: u32 = 45;
// Like RENAME/LINK, with oldfd, newfd and flags before the paths.
pub(crate) const RENAMEAT: u32 = 46;
pub(crate) const LINKAT: u32 = 47;
// SYMLINKAT uses the pair grant, with target bytes first and newfd in the
// second header word. READLINKAT_FETCH uses a staged path and output grant.
pub(crate) const SYMLINKAT: u32 = 48;
pub(crate) const READLINKAT_FETCH: u32 = 49;
// Identity calls address the authenticated caller. Setters and UMASK take
// one word in C. CHMODAT uses the *at input grant with mode and flags.
pub(crate) const GETUID: u32 = 50;
pub(crate) const GETEUID: u32 = 51;
pub(crate) const GETGID: u32 = 52;
pub(crate) const GETEGID: u32 = 53;
pub(crate) const SETUID: u32 = 54;
pub(crate) const SETEUID: u32 = 55;
pub(crate) const SETGID: u32 = 56;
pub(crate) const SETEGID: u32 = 57;
pub(crate) const UMASK: u32 = 58;
pub(crate) const UMASK_QUERY: u32 = UMASK | (1 << 16);
pub(crate) const CHMODAT: u32 = 59;
pub(crate) const FCHMOD: u32 = 60;
// Group lists use a kernel buffer grant of Y bytes, or no grant at size zero.
pub(crate) const GETGROUPS: u32 = 61;
pub(crate) const SETGROUPS: u32 = 62;
// FACCESSAT carries mode and flags in the existing *at grant. FCHOWNAT
// uses the same grant for uid and gid, with flags in B[31:16].
pub(crate) const FACCESSAT: u32 = 63;
pub(crate) const FCHOWNAT: u32 = 64;
pub(crate) const FCHOWN: u32 = 65;
// C is the executable fd. The kernel supplies the argument size in Y and
// keeps the addresses in a read-buffer grant or a vector grant.
pub(crate) const FEXECVE: u32 = 66;
pub(crate) const TCGETPGRP: u32 = 67;
pub(crate) const TCSETPGRP: u32 = 68;
// PREAD uses an in/out exchange: C is the request size and the prefix
// contains fd, count and offset. PWRITE uses a read grant with fd in C.
pub(crate) const PREAD_BUFFER: u32 = 69;
pub(crate) const PWRITE_BUFFER: u32 = 70;
pub(crate) const PREAD_HEADER: usize = 16;
pub(crate) const PWRITE_HEADER: usize = 8;
// Signed seconds (8 bytes) and nanoseconds (4 bytes) per timestamp, atime first.
// UTIMENSAT appends the pathname and carries flag bits in B[31:16].
pub(crate) const UTIMENSAT: u32 = 71;
pub(crate) const FUTIMENS: u32 = 72;
// FSYNC takes the open fd in C and a data-only selector in X.
pub(crate) const FSYNC: u32 = 73;
// Exchange: monotonic deadline followed by fd/events entries, returns revents only.
pub(crate) const POLL: u32 = 74;
// Select mode uses the same wire data, returning only requested ready bits.
pub(crate) const POLL_EPOLL: u32 = 1 << 17;
pub(crate) const POLL_SELECT: u32 = 1 << 16;
pub(crate) const SOCKETPAIR: u32 = 75;
pub(crate) const SHUTDOWN: u32 = 76;
// Socket-only buffer operations use the upper 16 bits for message flags.
pub(crate) const SOCKET_SEND: u32 = 77;
pub(crate) const SOCKET_RECV: u32 = 78;
// A socket request backed by a vector grant carries the aggregate size in Y.
pub(crate) const SOCKET_VECTOR: u32 = 1 << 31;
// For vector socket requests, the flags word also encodes the prefix length in fd words.
pub(crate) const SOCKET_RIGHTS_SHIFT: u32 = 2;
pub(crate) const SOCKET_RIGHTS_MASK: i32 = 0x3f << SOCKET_RIGHTS_SHIFT;
pub(crate) const SOCKET_RIGHTS_CLOEXEC: i32 = 1 << 8;
pub(crate) const SOCKET_RIGHTS_CLOFORK: i32 = 1 << 9;
pub(crate) const SOCKET_DONTWAIT: i32 = 1 << 10;
pub(crate) const SOCKET_RECV_UNTIL: i32 = 1 << 11;
pub(crate) const SOCKET_SEND_EOR: i32 = 1 << 11;
pub(crate) const SOCKET_RECV_UNTIMED: i32 = 1 << 12;
pub(crate) const SOCKET_RECV_FULL_LENGTH: i32 = 1 << 13;
pub(crate) const SOCKET_SEND_CAPPED: i32 = 1 << 13;
pub(crate) const SOCKET_RECORD: u32 = 1 << 31;
pub(crate) const SOCKET: u32 = 79;
pub(crate) const SOCKET_BIND: u32 = 80;
pub(crate) const SOCKET_NAME: u32 = 81;
pub(crate) const SOCKET_LISTEN: u32 = 82;
pub(crate) const SOCKET_CONNECT: u32 = 83;
pub(crate) const SOCKET_ACCEPT: u32 = 84;
// Move the socket file flags above the low 16-bit operation number.
pub(crate) const SOCKET_ACCEPT_FLAGS_SHIFT: u32 = 5;
pub(crate) const SOCKET_PEER: u32 = 85;
pub(crate) const SOCKET_GETOPT: u32 = 86;
pub(crate) const SOCKET_CONNECT_WAIT: u32 = 87;
pub(crate) const READ_VECTOR: u32 = 88;
pub(crate) const WRITE_VECTOR: u32 = 89;
pub(crate) const FILE_LOCK: u32 = 90;
pub(crate) const STATVFS_FETCH: u32 = 91;
pub(crate) const FSTATVFS: u32 = 92;
pub(crate) const GETDENTS_WIDE: u32 = 93;
// The second argument is zero for the original mkfifoat request.
pub(crate) const MKSPECIALAT: u32 = 94;
// Exchange an unterminated pathname for its NUL-terminated absolute name.
pub(crate) const REALPATH: u32 = 95;
pub(crate) const REALPATH_ALLOW_MISSING: u32 = 1 << 16;
// Returns whether real and effective user and group IDs matched at startup.
pub(crate) const STARTUP_IDS_MATCH: u32 = 96;
// C is the resource selector. X/Y carry soft and hard limits on set and in the get reply.
pub(crate) const GETRLIMIT: u32 = 97;
pub(crate) const SETRLIMIT: u32 = 98;
// A signed 64-bit length followed by the pathname in a read buffer.
pub(crate) const TRUNCATE: u32 = 99;
// PATHCONF_FETCH consumes a staged path. FPATHCONF takes the descriptor in C.
// Both receive the selector in X and return the value in the result word.
pub(crate) const PATHCONF_FETCH: u32 = 100;
pub(crate) const FPATHCONF: u32 = 101;
// Like TCSETATTR, with VMIN and VTIME in the high bytes of C.
pub(crate) const TCSETATTR_TIMED: u32 = 102;
pub(crate) const TCFLUSH: u32 = 103;
pub(crate) const TCDRAIN: u32 = 104;
// A fixed-size termios record is copied via the caller's buffer grant.
pub(crate) const TCGETATTR_BUFFER: u32 = 105;
pub(crate) const TCSETATTR_BUFFER: u32 = 106;
// The header bit declares ECHOCTL in c_lflag without changing the buffer layout.
pub(crate) const TERMIOS_ECHOCTL: u32 = 1 << 31;
// The header bit declares input and output speed codes in c_cflag.
pub(crate) const TERMIOS_SPEED: u32 = 1 << 30;
pub(crate) const TCFLOW: u32 = 107;
pub(crate) const TCGETSID: u32 = 108;
pub(crate) const TCGETWINSIZE: u32 = 109;
pub(crate) const TCSETWINSIZE: u32 = 110;
// Return a terminal device identity, with and without a descriptor.
pub(crate) const CTERMID: u32 = 111;
pub(crate) const TTYNAME: u32 = 112;
pub(crate) const PUBLISH_FILE_MAPPING: u32 = 113;
pub(crate) const PUBLISH_PINNED_FILE_MAPPING: u32 = PUBLISH_FILE_MAPPING | (1 << 16);
pub(crate) const MAP_SHARED_FILE: u32 = 114;
pub(crate) const MSYNC: u32 = 115;
// Signed 64-bit offset and length in a caller read buffer.
pub(crate) const FALLOCATE: u32 = 116;
pub(crate) const PREAD_VECTOR: u32 = 117;
pub(crate) const PWRITE_VECTOR: u32 = 118;
// The *at grant carries flags, mode, and the shared memory name.
pub(crate) const SHM_OPEN: u32 = 119;
pub(crate) const SHM_UNLINK: u32 = 120;
pub(crate) const TYPED_MEM_OPEN: u32 = 248;
pub(crate) const TYPED_MEM_INFO: u32 = 249;
pub(crate) const TYPED_MEM_OFFSET: u32 = 250;
pub(crate) const TERMINAL_OUTPUT_STATE: u32 = 251;
// Seconds low/high and nanoseconds from the service clock.
pub(crate) const REALTIME: u32 = 252;
// Set a SOL_SOCKET timeout. The upper half is the option and X/Y are microseconds.
pub(crate) const SOCKET_SET_TIMEOUT: u32 = 121;
// Snapshot an absolute receive deadline for a multi-request recv(MSG_WAITALL).
pub(crate) const SOCKET_RECV_DEADLINE: u32 = 122;
pub(crate) const SOCKET_SENDTO: u32 = 123;
pub(crate) const SOCKET_RECVFROM: u32 = 124;
pub(crate) const SOCKET_DISCONNECT: u32 = 125;
pub(crate) const SEM_OPEN: u32 = 126;
pub(crate) const SEM_UNLINK: u32 = 127;
// FADVISE takes an fd in C and a read grant with signed offset, length and advice.
pub(crate) const FADVISE: u32 = 128;
pub(crate) const FADVISE_BYTES: usize = 20;
// Terminal line-discipline queue lengths and software flow state in a single reply.
pub(crate) const TERMINAL_QUEUE_STATUS: u32 = 129;
pub(crate) const TERMINAL_PRIORITY_BYTE: u32 = 130;
pub(crate) const TERMINAL_SET_BREAK: u32 = 131;
pub(crate) const TERMINAL_SET_MODEM_LINE: u32 = 132;
pub(crate) const TERMINAL_TAKE_MODEM_STATUS: u32 = 133;
pub(crate) const TERMINAL_INPUT_HANDSHAKE: u32 = 134;
pub(crate) const TERMINAL_SET_SERIAL_ATTRIBUTES: u32 = 135;
// Copy the complete NUL-separated mount point list to a caller buffer.
pub(crate) const MOUNT_POINTS: u32 = 136;
pub(crate) const TMPFILE: u32 = 137;
pub(crate) const REMOVE: u32 = 138;
pub(crate) const GETRESUID: u32 = 139;
pub(crate) const GETRESGID: u32 = 140;
pub(crate) const SETRESUID: u32 = 141;
pub(crate) const SETRESGID: u32 = 142;
pub(crate) const SETREUID: u32 = 143;
pub(crate) const SETREGID: u32 = 144;
pub(crate) const TCSENDBREAK: u32 = 145;
pub(crate) const SYNC: u32 = 146;
pub(crate) const SYSV_MSG_GET: u32 = 147;
pub(crate) const SYSV_MSG_REMOVE: u32 = 148;
pub(crate) const SYSV_MSG_STATUS: u32 = 149;
pub(crate) const SYSV_MSG_SET: u32 = 150;
pub(crate) const SYSV_MSG_SEND: u32 = 151;
pub(crate) const SYSV_MSG_RECEIVE: u32 = 152;
pub(crate) const SYSV_NOWAIT: u32 = 0o4000;
pub(crate) const SYSV_NOERROR: u32 = 0o10000;
pub(crate) const SYSV_SEM_GET: u32 = 153;
pub(crate) const SYSV_SEM_OP: u32 = 154;
pub(crate) const SYSV_SEM_CTL: u32 = 155;
pub(crate) const SYSV_SEM_UNDO: u16 = 0o10000;
pub(crate) const SEM_RMID: u32 = 0;
pub(crate) const SEM_SET: u32 = 1;
pub(crate) const SEM_STAT: u32 = 2;
pub(crate) const SEM_GETPID: u32 = 11;
pub(crate) const SEM_GETVAL: u32 = 12;
pub(crate) const SEM_GETALL: u32 = 13;
pub(crate) const SEM_GETNCNT: u32 = 14;
pub(crate) const SEM_GETZCNT: u32 = 15;
pub(crate) const SEM_SETVAL: u32 = 16;
pub(crate) const SEM_SETALL: u32 = 17;
pub(crate) const SEM_ALTER_COUNT: u32 = 18;
pub(crate) const SEM_STATUS_BYTES: usize = 40;
pub(crate) const SEM_OP_BYTES: usize = 6;
pub(crate) const SYSV_SHM_GET: u32 = 156;
pub(crate) const SYSV_SHM_ATTACH: u32 = 157;
pub(crate) const SYSV_SHM_DETACH: u32 = 158;
pub(crate) const SYSV_SHM_STATUS: u32 = 159;
pub(crate) const SYSV_SHM_SET: u32 = 160;
pub(crate) const SYSV_SHM_REMOVE: u32 = 161;
pub(crate) const SYSV_SHM_RDONLY: u32 = 0o10000;
pub(crate) const SYSV_SHM_RND: u32 = 0o20000;
pub(crate) const SYSV_SHM_STATUS_BYTES: usize = 64;
pub(crate) const MQ_OPEN: u32 = 162;
pub(crate) const MQ_CLOSE: u32 = 163;
pub(crate) const MQ_UNLINK: u32 = 164;
pub(crate) const MQ_GETATTR: u32 = 165;
pub(crate) const MQ_SETATTR: u32 = 166;
pub(crate) const MQ_SEND: u32 = 167;
pub(crate) const MQ_RECEIVE: u32 = 168;
pub(crate) const MQ_TIMEDSEND: u32 = 169;
pub(crate) const MQ_TIMEDRECEIVE: u32 = 170;
pub(crate) const MQ_NOTIFY: u32 = 171;
// THREAD_START carries entry, aligned stack top and argument. Bit 16 requests detach.
pub(crate) const THREAD_START: u32 = 172;
pub(crate) const THREAD_EXIT: u32 = 173;
// Y is the size of the writable caller grant.
pub(crate) const GETENTROPY_BUFFER: u32 = 174;
pub(crate) const ENTROPY_MAX: usize = 256;
// The console log record is passed in a read-only caller grant.
pub(crate) const SYSLOG_WRITE: u32 = 175;
// The POSIX service owns pinned descriptions until explicitly released,
// or until the process exits or executes a new image.
pub(crate) const IO_PIN: u32 = 176;
pub(crate) const IO_PIN_FOR_MAPPING: u32 = 1;
pub(crate) const IO_PIN_FOR_SYNC: u32 = 2;
pub(crate) const IO_UNPIN: u32 = 177;
pub(crate) const IO_PIN_READ: u32 = 178;
pub(crate) const IO_PIN_WRITE: u32 = 179;
pub(crate) const IO_PIN_SYNC: u32 = 180;
pub(crate) const IO_DESCRIPTION: u32 = 181;
pub(crate) const PTY_CONTROL: u32 = 182;
pub(crate) const SYSV_IPC_SNAPSHOT: u32 = 183;
pub(crate) const SOCKET_SETOPT: u32 = 184;
pub(crate) const NETWORK_INTERFACE: u32 = 185;
pub(crate) const SOCKET_IPV6_MEMBERSHIP: u32 = 186;
pub(crate) const IPV6_MEMBERSHIP_BYTES: usize = 20;
pub(crate) const SOCKET_IPV4_MEMBERSHIP: u32 = 187;
pub(crate) const MKNOD_DEVICE_AT: u32 = 188;
pub(crate) const FILE_USAGE: u32 = 189;
pub(crate) const PIDFD_OPEN: u32 = 224;
pub(crate) const PIDFD_TARGET: u32 = 225;
pub(crate) const CLOSE_RANGE: u32 = 210;
pub(crate) const FILE_TRANSFER: u32 = 211;
pub(crate) const IPV4_MEMBERSHIP_BYTES: usize = 8;
pub(crate) const PTY_NAME: u32 = 0;
pub(crate) const PTY_GRANT: u32 = 1;
pub(crate) const PTY_UNLOCK: u32 = 2;
pub(crate) const LOG_RECORD_MAX: usize = 1024;
pub(crate) const MQ_NOTIFY_REMOVE: u32 = u32::MAX;
pub(crate) const MQ_NOTIFY_THREAD: u32 = u32::MAX - 1;
pub(crate) const MQ_NOTIFY_WAIT: u32 = u32::MAX - 2;
// Timed transfers pack the fd and value into one word, then carry
// the absolute deadline in microseconds. The all-ones deadline means EINVAL
// if the transfer would block.
pub(crate) const MQ_TIMED_HEADER: usize = 12;
pub(crate) const MQ_INVALID_DEADLINE: u64 = u64::MAX;
pub(crate) const MQ_ATTR_BYTES: usize = 16;
pub(crate) const MQ_OPEN_HEADER: usize = 12;
pub(crate) const LEGACY_SERIAL_ATTRIBUTES_LEN: usize = crate::termios::Termios::WIRE_LEN + 8;
pub(crate) const SERIAL_ATTRIBUTES_LEN: usize = LEGACY_SERIAL_ATTRIBUTES_LEN + 4;
// Mode, initial value, number of already mapped inodes, inode list, then name.
pub(crate) const SEM_OPEN_HEADER: usize = 12;
/// Registry sizes supported by earlier clients and the current client.
pub(crate) const SEM_OPEN_EXTENDED: u32 = 1 << 31;
pub(crate) const SEM_OPEN_FULL: u32 = 1 << 30;
pub(crate) const SEM_OPEN_LEGACY_MAX: usize = 16;
pub(crate) const SEM_OPEN_EXTENDED_MAX: usize = 32;
pub(crate) const SEM_OPEN_BYTES: usize =
    SEM_OPEN_HEADER + 8 * crate::tmpfs::SEMAPHORES + crate::tmpfs::NAME_BYTES + 1;
const _: () = assert!(SEM_OPEN_BYTES <= dcpu32_os_abi::IO_BUFFER_MAX);

pub(crate) const fn terminal_path(device: crate::terminal::TerminalDevice) -> &'static core::ffi::CStr {
    use crate::terminal::TerminalDevice;
    match device {
        TerminalDevice::Controlling => c"/dev/tty",
        TerminalDevice::SystemConsole => c"/dev/console",
    }
}

// A blocking pipe write completed a prefix of a vector larger than PIPE_BUF.
pub(crate) const WRITE_VECTOR_MORE: u32 = 1;
// In an EPIPE reply, X set to this value suppresses SIGPIPE for local shutdown.
pub(crate) const NO_SIGPIPE: u32 = 1;
// In an EFBIG reply, X identifies a process limit rather than a filesystem limit.
pub(crate) const FILE_SIZE_SIGNAL: u32 = 1;
pub(crate) const TIMES_HEADER: usize = 24;
pub(crate) const AT_PATH_HEADER: usize = 8;
pub(crate) const AT_PAIR_HEADER: usize = 12;
pub(crate) const INLINE: usize = 8;
// A path can contain a full exFAT name (255 three-byte BMP code points)
// and still fit an absolute prefix, a terminator and two-path IPC requests.
pub(crate) const PATH_MAX: usize = 1024;
pub(crate) const ABSOLUTE_MEMBER_MAX: usize = PATH_MAX - 2;
const _: () = assert!(AT_PAIR_HEADER + 2 * (PATH_MAX - 1) <= dcpu32_os_abi::IO_BUFFER_MAX);
// A complete regular-file chunk may be followed by another request. Terminal
// reads preserve the user's short-read boundary even when the chunk is full.
pub(crate) const READ_REGULAR: u32 = 1 << 31;
// Buffered reads from pipes and terminals complete in one request.
pub(crate) const READ_PIPE: u32 = 1 << 30;

pub(crate) const LINUX_EVENTFD:u32=212;
pub(crate) const LINUX_TIMERFD:u32=213;
pub(crate) const LINUX_TIMER_SET:u32=214;
pub(crate) const LINUX_TIMER_GET:u32=215;
pub(crate) const LINUX_SIGNALFD:u32=216;
pub(crate) const LINUX_EPOLL_CREATE:u32=217;
pub(crate) const LINUX_EPOLL_CTL:u32=218;
pub(crate) const LINUX_EPOLL_FETCH:u32=219;

pub(crate) const MEMFD_CREATE: u32 = 230;

pub(crate) const INOTIFY_INIT:u32=235;
pub(crate) const INOTIFY_ADD:u32=236;
pub(crate) const INOTIFY_REMOVE:u32=237;

pub(crate) const UTS_UNSHARE:u32=226;
pub(crate) const UTS_SETNS:u32=227;
pub(crate) const UTS_UNAME:u32=228;
pub(crate) const UTS_SETHOSTNAME:u32=229;

pub(crate) const CLONE_THREAD_START:u32=231;

pub(crate) const URING_BIND:u32=238;
pub(crate) const URING_OP:u32=239;

pub(crate) const BIND_MOUNT: u32 = 240;
pub(crate) const PIVOT_ROOT: u32 = 241;

pub(crate) const SECCOMP_LISTEN: u32 = 242;
pub(crate) const SECCOMP_RECV: u32 = 243;
pub(crate) const SECCOMP_RESPOND: u32 = 244;
pub(crate) const SECCOMP_ID_VALID: u32 = 245;
pub(crate) const SECCOMP_ADDFD: u32 = 246;

pub(crate) const LINUX_BPF: u32 = 247;

/// Display name for common POSIX service requests recorded by a tracepoint.
pub fn request_name(op: u32) -> Option<&'static str> {
    macro_rules! names {
        ($($name:ident),+) => {
            match op { $($name => Some(stringify!($name)),)+ _ => None }
        };
    }
    names!(WRITE, GETPID, CLOSE, DUP, DUP2, READ, OPEN_BEGIN, OPEN_CHUNK, LSEEK,
        FORK, EXEC_BEGIN, EXEC_PATH, EXEC_ARGS, PIPE, PIPE_WRITE_BEGIN, PIPE_WRITE_CHUNK,
        PIPE_READ_MORE, READ_BUFFER, FCNTL, DUP3, STARTUP_IDS_MATCH, STAT_BEGIN, STAT_PATH, STAT_FETCH, FSTAT,
        WRITE_FILE_BUFFER, OPENAT, MKDIRAT, UNLINKAT, FSTATAT_FETCH, POLL, READ_VECTOR,
        WRITE_VECTOR, GETDENTS, SOCKET_SEND, SOCKET_RECVFROM, SOCKET_CONNECT, LINUX_BPF)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_kernel_cancellation_reply_reaches_the_cleanup_path() {
        let canceled = [crate::ECANCELED, 0, 0, 0];
        assert_eq!(decode_posix_reply(-1, canceled), Err(IO_CANCELED));
        assert_eq!(decode_posix_reply(0, canceled), Err(crate::ECANCELED));
        assert_eq!(decode_posix_reply(0, [IO_CANCELED, 0, 0, 0]), Err(crate::EIO));
    }
}
