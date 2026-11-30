//! Virtual-memory operations and the reserved user address range.

pub const MAP: u32 = 43;
pub const UNMAP: u32 = 44;
pub const PROTECT: u32 = 45;
/// Publish prepared private pages. A is the staging address, B the length,
/// C the requested protection, X the byte count read, and Y the fixed
/// destination or zero to publish in place.
pub const PUBLISH_PRIVATE: u32 = 71;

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
