//! exFAT limits reported by pathconf and enforced by the filesystem.

/// POSIX pathconf reports this limit as a signed guest long.
pub(crate) const LINK_MAX: u32 = i32::MAX as u32;

pub(crate) const ACCESS_SECONDS_PER_TICK: u8 = 2;
pub(crate) const ACCESS_RESOLUTION_NS: u32 = ACCESS_SECONDS_PER_TICK as u32 * 1_000_000_000;
