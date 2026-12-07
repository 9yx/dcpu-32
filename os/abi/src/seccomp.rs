//! DCPU-32 native trap numbering for seccomp_data.nr. A is args[0], B is args[1].
pub const CALL: u32 = 249;
pub const SET_MODE_FILTER: u32 = 1;
pub const GET_ACTION_AVAIL: u32 = 2;
pub const FILTER_FLAG_TSYNC: u32 = 1;
pub const RET_KILL_THREAD: u32 = 0;
pub const RET_KILL_PROCESS: u32 = 0x80000000;
pub const RET_TRAP: u32 = 0x00030000;
pub const RET_TRACE: u32 = 0x7ff00000;
pub const RET_ERRNO: u32 = 0x00050000;
pub const RET_LOG: u32 = 0x7ffc0000;
pub const RET_ALLOW: u32 = 0x7fff0000;
// The DCPU32-ELF1 ABI uses EM_NONE, ELFCLASS32 and little-endian words.
pub const AUDIT_ARCH_DCPU32: u32 = 0x40000000;

pub const GET_NOTIF_SIZES: u32 = 3;
pub const FILTER_FLAG_NEW_LISTENER: u32 = 8;
pub const RET_USER_NOTIF: u32 = 0x7fc00000;
pub const NOTIF_BYTES: usize = 80;
pub const RESPONSE_BYTES: usize = 24;
pub const DATA_BYTES: usize = 64;
pub const NOTIF_CONTINUE: u32 = 1;

// Private POSIX-service operations, authenticated by the microkernel.
pub const LISTENER_INSTALL: u32 = 0x100;
pub const LISTENER_CLOSE: u32 = 0x101;
pub const LISTENER_READY: u32 = 0x102;
pub const LISTENER_RECV: u32 = 0x103;
pub const LISTENER_REQUEUE: u32 = 0x104;
pub const LISTENER_RESPOND: u32 = 0x105;
pub const LISTENER_VALIDATE: u32 = 0x106;
pub const IOCTL_RECV: u32 = 0xc0502100;
pub const IOCTL_SEND: u32 = 0xc0182101;
pub const IOCTL_ID_VALID: u32 = 0x40082102;

pub const FILTER_FLAG_LOG: u32 = 2;
pub const IOCTL_ADDFD: u32 = 0x40182103;
pub const ADDFD_SETFD: u32 = 1;
pub const ADDFD_SEND: u32 = 2;
