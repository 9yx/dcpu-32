//! Kernel authorization and the Linux capability data layout used by guest libc.
pub const GET: u32 = 246;
pub const SET: u32 = 247;
pub const VERSION_1: u32 = 0x19980330;
pub const VERSION_2: u32 = 0x20071026;
pub const VERSION_3: u32 = 0x20080522;

pub const CHOWN: u32 = 0;
pub const DAC_OVERRIDE: u32 = 1;
pub const DAC_READ_SEARCH: u32 = 2;
pub const FOWNER: u32 = 3;
pub const FSETID: u32 = 4;
pub const FILE_CAPS: u32 = (1 << CHOWN) | (1 << DAC_OVERRIDE) | (1 << DAC_READ_SEARCH) | (1 << FOWNER) | (1 << FSETID);
pub const KILL: u32 = 5;
pub const SETGID: u32 = 6;
pub const SETUID: u32 = 7;
pub const SETFCAP: u32 = 31;
pub const SETPCAP: u32 = 8;
pub const NET_ADMIN: u32 = 12;
pub const SYS_PTRACE: u32 = 19;
pub const SYS_ADMIN: u32 = 21;
pub const SYS_NICE: u32 = 23;
pub const SYS_RESOURCE: u32 = 24;
pub const SYS_TIME: u32 = 25;
pub const MKNOD: u32 = 27;
pub const SUPPORTED: u64 = FILE_CAPS as u64 | 1 << KILL
    | 1 << SETGID | 1 << SETUID | 1 << SETFCAP
    | 1 << SETPCAP
    | 1 << NET_ADMIN
    | 1 << SYS_PTRACE
    | 1 << SYS_ADMIN
    | 1 << SYS_NICE
    | 1 << SYS_RESOURCE
    | 1 << SYS_TIME | 1 << MKNOD;

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct Header {
    pub version: u32,
    pub pid: i32,
}
#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct Data {
    pub effective: u32,
    pub permitted: u32,
    pub inheritable: u32,
}
