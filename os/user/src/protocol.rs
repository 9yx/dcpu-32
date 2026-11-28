//! Register-only IPC. B holds operation and inline byte count (upper 16 bits);
//! C holds the source fd. For write, X/Y hold little-endian bytes. For dup2,
//! X holds the destination fd. Replies carry errno and the result in B/C.
//! A successful read also returns its bytes in X/Y.

pub type Message = [u32; 4];
pub(crate) const WRITE: u32 = 1;
pub(crate) const GETPID: u32 = 2;
pub(crate) const CLOSE: u32 = 3;
pub(crate) const DUP: u32 = 4;
pub(crate) const DUP2: u32 = 5;
pub(crate) const READ: u32 = 6;
pub(crate) const TCGETATTR: u32 = 7;
pub(crate) const TCSETATTR: u32 = 8;
pub(crate) const INLINE: usize = 8;
