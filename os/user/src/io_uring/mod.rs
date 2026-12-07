//! Linux submission and completion ring layout. The POSIX service is the single
//! consumer of SQEs and producer of CQEs, including across dup and fork.
pub const SQ_RING: u64 = 0;
pub const CQ_RING: u64 = 0x0800_0000;
pub const SQES: u64 = 0x1000_0000;
pub const MAX: u32 = 32768;
pub const SETUP_CQSIZE: u32 = 1 << 3;
pub const SETUP_CLAMP: u32 = 1 << 4;
pub(crate) const BATCH_MAX: u32 = u8::MAX as u32;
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
#[derive(Clone, Copy)]
pub(crate) struct RingLayout {
    pub(crate) sq: u32,
    pub(crate) cq: u32,
}
impl RingLayout {
    pub(crate) fn new(entries: u32, requested_cq: u32, flags: u32) -> Result<Self, u32> {
        if flags & !(SETUP_CQSIZE | SETUP_CLAMP) != 0 {
            return Err(crate::EINVAL);
        }
        let round = |value: u32, max: u32| {
            if value == 0 || (value > max && flags & SETUP_CLAMP == 0) {
                Err(crate::EINVAL)
            } else {
                Ok(value.min(max).next_power_of_two())
            }
        };
        let sq = round(entries, MAX)?;
        let cq = if flags & SETUP_CQSIZE != 0 {
            round(requested_cq, 2 * MAX)?
        } else {
            2 * sq
        };
        if cq < sq {
            return Err(crate::EINVAL);
        }
        Ok(Self { sq, cq })
    }

    pub(crate) fn sq_array(self) -> usize {
        if SQ_ARRAY + self.sq as usize * 4 <= CQ_HEAD {
            SQ_ARRAY
        } else {
            (CQES + self.cq as usize * size_of::<Cqe>()).next_multiple_of(64)
        }
    }

    pub(crate) fn rings_bytes(self) -> usize {
        (self.sq_array() + self.sq as usize * 4)
            .max(CQES + self.cq as usize * size_of::<Cqe>())
            .next_multiple_of(4096)
    }

    pub(crate) fn sqes_bytes(self) -> usize {
        (self.sq as usize * size_of::<Sqe>()).next_multiple_of(4096)
    }

    pub(crate) fn bytes(self) -> u32 {
        (self.rings_bytes() + self.sqes_bytes()) as u32
    }

    pub(crate) fn mapping(self, offset: u64, length: u32) -> Result<u64, u32> {
        match offset {
            SQ_RING | CQ_RING if length as usize <= self.rings_bytes() => Ok(0),
            SQES if length as usize <= self.sqes_bytes() => Ok(self.rings_bytes() as u64),
            _ => Err(crate::EINVAL),
        }
    }

    fn params(self, flags: u32) -> Params {
        Params {
            sq_entries: self.sq,
            cq_entries: self.cq,
            flags,
            features: 1,
            sq_off: Offsets {
                head: 0,
                tail: 4,
                ring_mask: 8,
                ring_entries: 12,
                flags_or_overflow: 16,
                dropped_or_cqes: 20,
                array_or_flags: self.sq_array() as u32,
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
        }
    }
}

impl Params {
    pub fn layout(entries: u32) -> Result<Self, u32> {
        Ok(RingLayout::new(entries, 0, 0)?.params(0))
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_geometry_honors_linux_limits_and_maps_only_negotiated_pages() {
        let small = RingLayout::new(3, 0, 0).unwrap();
        assert_eq!(
            (small.sq_array(), small.sq, small.cq, small.bytes()),
            (64, 4, 8, 8192)
        );
        let large = RingLayout::new(100, 500, SETUP_CQSIZE).unwrap();
        assert_eq!((large.sq, large.cq), (128, 512));
        assert!(large.sq_array() >= CQES + large.cq as usize * size_of::<Cqe>());
        assert_eq!(large.mapping(CQ_RING, 8192), Ok(0));
        assert_eq!(large.mapping(SQES, 8192), Ok(large.rings_bytes() as u64));
        assert_eq!(large.mapping(SQES, 8193), Err(crate::EINVAL));
        assert!(RingLayout::new(2, 1, SETUP_CQSIZE).is_err());
        assert!(RingLayout::new(MAX + 1, 0, 0).is_err());
        let clamped = RingLayout::new(u32::MAX, u32::MAX, SETUP_CLAMP | SETUP_CQSIZE).unwrap();
        assert_eq!((clamped.sq, clamped.cq), (MAX, 2 * MAX));
        assert!(clamped.bytes() <= crate::sysmem::MAX_COLLECTION_BYTES);
    }
}

#[cfg(target_arch = "dcpu32")]
mod client;
#[cfg(target_arch = "dcpu32")]
pub use client::*;
