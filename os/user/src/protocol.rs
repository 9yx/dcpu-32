//! Register-only IPC. B holds operation and inline byte count (upper 16 bits);
//! C holds fd, X/Y carry bytes in little-endian order. On reply B/C hold errno/value.

pub type Message = [u32; 4];
pub(crate) const WRITE: u32 = 1;
pub(crate) const GETPID: u32 = 2;
pub(crate) const INLINE: usize = 8;
