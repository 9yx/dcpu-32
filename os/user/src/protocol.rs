//! Register-only IPC. B holds operation and inline byte count (upper 16 bits);
//! C holds the source fd. For write, X/Y hold little-endian bytes. For dup2,
//! X holds the destination fd. Replies carry errno and the result in B/C.

pub type Message = [u32; 4];
pub(crate) const WRITE: u32 = 1;
pub(crate) const GETPID: u32 = 2;
pub(crate) const CLOSE: u32 = 3;
pub(crate) const DUP: u32 = 4;
pub(crate) const DUP2: u32 = 5;
pub(crate) const INLINE: usize = 8;
