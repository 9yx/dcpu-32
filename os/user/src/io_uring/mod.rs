//! Linux submission and completion ring layout. The POSIX service is the single
//! consumer of SQEs and producer of CQEs, including across dup and fork.
pub const SQ_RING: u64 = 0;
pub const CQ_RING: u64 = 0x0800_0000;
pub const SQES: u64 = 0x1000_0000;
pub const MAX: u32 = 32;
pub const SQ_ARRAY: usize = 64;
pub const CQ_HEAD: usize = 256;
pub const CQ_TAIL: usize = 260;
pub const CQES: usize = 320;
pub const NOP: u8 = 0;
pub const POLL_ADD: u8 = 6;
pub const POLL_REMOVE: u8 = 7;
pub const ASYNC_CANCEL: u8 = 14;
pub const READ: u8 = 22;
pub const WRITE: u8 = 23;
pub const OPS: [u8; 6] = [NOP, POLL_ADD, POLL_REMOVE, ASYNC_CANCEL, READ, WRITE];
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Offsets {
    pub head: u32,
    pub tail: u32,
    pub ring_mask: u32,
    pub ring_entries: u32,
    pub flags_or_overflow: u32,
    pub dropped_or_cqes: u32,
    pub array_or_flags: u32,
    pub resv1: u32,
    pub user_addr: u64,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Params {
    pub sq_entries: u32,
    pub cq_entries: u32,
    pub flags: u32,
    pub sq_thread_cpu: u32,
    pub sq_thread_idle: u32,
    pub features: u32,
    pub wq_fd: u32,
    pub resv: [u32; 3],
    pub sq_off: Offsets,
    pub cq_off: Offsets,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Sqe {
    pub opcode: u8,
    pub flags: u8,
    pub ioprio: u16,
    pub fd: i32,
    pub off: u64,
    pub addr: u64,
    pub len: u32,
    pub op_flags: u32,
    pub user_data: u64,
    pub buf_index: u16,
    pub personality: u16,
    pub splice_fd_in: i32,
    pub addr3: u64,
    pub pad2: u64,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Cqe {
    pub user_data: u64,
    pub res: i32,
    pub flags: u32,
}
const _: () =
    assert!(size_of::<Params>() == 120 && size_of::<Sqe>() == 64 && size_of::<Cqe>() == 16);
impl Params {
    pub fn layout(entries: u32) -> Result<Self, u32> {
        if entries == 0 || entries > MAX {
            return Err(crate::EINVAL);
        }
        let n = entries.next_power_of_two();
        Ok(Self {
            sq_entries: n,
            cq_entries: n * 2,
            features: 1,
            sq_off: Offsets {
                head: 0,
                tail: 4,
                ring_mask: 8,
                ring_entries: 12,
                flags_or_overflow: 16,
                dropped_or_cqes: 20,
                array_or_flags: SQ_ARRAY as u32,
                ..Default::default()
            },
            cq_off: Offsets {
                head: CQ_HEAD as u32,
                tail: CQ_TAIL as u32,
                ring_mask: 264,
                ring_entries: 268,
                flags_or_overflow: 272,
                dropped_or_cqes: CQES as u32,
                array_or_flags: 276,
                ..Default::default()
            },
            ..Default::default()
        })
    }
}
#[cfg(target_arch = "dcpu32")]
mod client;
#[cfg(target_arch = "dcpu32")]
pub use client::*;
