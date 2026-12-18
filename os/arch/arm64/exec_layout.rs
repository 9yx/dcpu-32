//! Shared EL0 loader and EL1 exec scratch window, in the active process bank.
pub const EXEC: usize = 0x44c00000;
pub const LIMIT: usize = 0x200000;
pub const ARGS: usize = EXEC + LIMIT;
