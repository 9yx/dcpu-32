//! Process control used by the guest prctl adapter and the trusted exec broker.
pub const CALL: u32 = 248;
pub const SET_NO_NEW_PRIVS: u32 = 38;
pub const GET_NO_NEW_PRIVS: u32 = 39;
pub const CALLER_NO_NEW_PRIVS: u32 = 0x10000;
/// POSIX service: check an effective capability in the initial user namespace.
pub const CALLER_GLOBAL_CAPABLE: u32 = 0x10001;
/// POSIX service: effective SETUID/SETGID in the caller's user namespace.
/// For SETGID, word 2 also requests the namespace's setgroups policy check.
pub const CALLER_ID_CAPABLE: u32 = 0x10002;
/// POSIX exec broker: both inode owners must map and no_new_privs must be clear.
pub const CALLER_MAY_EXEC_SETID: u32 = 0x10003;
/// POSIX broker: [tid, inode uid, inode gid, use real IDs]. Returns file capability bits.
pub const CALLER_FILE_CAPS: u32 = 0x10004;
pub const GET_SECCOMP: u32 = 21;
pub const SET_SECCOMP: u32 = 22;
