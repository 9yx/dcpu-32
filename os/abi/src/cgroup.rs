//! Archive service port for the unified CPU and memory hierarchy.
pub const CALL: u32 = 253;
/// The kernel stores a compact group owner with each physical page and task.
pub const GROUPS: usize = u8::MAX as usize + 1;
pub const MAX: u32 = u32::MAX;
pub const CREATE: u32 = 0;
pub const REMOVE: u32 = 1;
pub const MOVE: u32 = 2;
pub const MEMBER: u32 = 3;
pub const CPU_GET: u32 = 4;
pub const CPU_SET: u32 = 5;
pub const MEMORY_GET: u32 = 6;
pub const MEMORY_SET: u32 = 7;
pub const CPU_STAT: u32 = 8;
