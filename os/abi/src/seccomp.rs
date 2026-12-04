//! DCPU-32 native trap numbering for seccomp_data.nr. A is args[0], B is args[1].
pub const CALL: u32 = 249;
pub const SET_MODE_FILTER: u32 = 1;
pub const GET_ACTION_AVAIL: u32 = 2;
pub const FILTER_FLAG_TSYNC: u32 = 1;
pub const RET_KILL_PROCESS: u32 = 0x80000000;
pub const RET_ERRNO: u32 = 0x00050000;
pub const RET_ALLOW: u32 = 0x7fff0000;
// The DCPU32-ELF1 ABI uses EM_NONE, ELFCLASS32 and little-endian words.
pub const AUDIT_ARCH_DCPU32: u32 = 0x40000000;
