//! Process control used by the guest prctl adapter and the trusted exec broker.
pub const CALL: u32 = 248;
pub const SET_NO_NEW_PRIVS: u32 = 38;
pub const GET_NO_NEW_PRIVS: u32 = 39;
pub const CALLER_NO_NEW_PRIVS: u32 = 0x10000;
pub const GET_SECCOMP: u32 = 21;
pub const SET_SECCOMP: u32 = 22;
