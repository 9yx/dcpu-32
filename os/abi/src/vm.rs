//! Virtual-memory operations and the reserved user address range.

pub const MAP: u32 = 43;
pub const UNMAP: u32 = 44;
pub const PROTECT: u32 = 45;
/// Publish prepared private pages in the calling task. A is the staging
/// address, B the length, C the protection, X the copied byte count, and Y
/// the fixed destination or zero to publish in place.
pub const PUBLISH_PRIVATE: u32 = 71;
/// POSIX service operation for its current caller. A is the caller PID.
/// B combines the aligned staging address and protection. C is length,
/// X is the byte count read, and Y combines the aligned destination
/// (zero to publish in place), the mapping lease, and FILE_MAPPING_SHARED.
pub const PUBLISH_FILE_CALLER: u32 = 72;

pub const FILE_MAPPING_SLOTS: usize = 64;
/// A file mapping whose frames are shared at fork and can never be writable.
pub const FILE_MAPPING_SHARED: u32 = 1 << 8;

#[derive(Clone, Copy)]
pub struct PreparedMapping {
    pub address: u32,
    pub length: u32,
    pub protection: u32,
    pub copied: u32,
    pub destination: u32,
}

impl PreparedMapping {
    pub const BYTES: usize = 20;

    pub fn to_bytes(self) -> [u8; Self::BYTES] {
        [self.address, self.length, self.protection, self.copied, self.destination]
            .map(u32::to_le_bytes).as_flattened().try_into().expect("five VM words")
    }

    pub fn from_bytes(bytes: [u8; Self::BYTES]) -> Self {
        let words: &[[u8; 4]; 5] = bytes.as_chunks::<4>().0.try_into().expect("five VM words");
        let [address, length, protection, copied, destination] = words.map(u32::from_le_bytes);
        Self { address, length, protection, copied, destination }
    }
}
pub const PAGE_SIZE: u32 = 4096;
pub const START: u32 = 0x4000_0000;
pub const END: u32 = 0x6000_0000;

pub const PROT_NONE: u32 = 0;
pub const PROT_READ: u32 = 1;
pub const PROT_WRITE: u32 = 2;
pub const PROT_EXEC: u32 = 4;

pub const MAP_SHARED: u32 = 1;
pub const MAP_PRIVATE: u32 = 2;
pub const MAP_FIXED: u32 = 0x10;
pub const MAP_ANONYMOUS: u32 = 0x20;
