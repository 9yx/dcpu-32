//! Scheduler wait and wake on a word in writable user RAM.

/// A is the word address, B the expected value, C the deadline clock.
/// X and Y carry the absolute deadline in microseconds, low word first.
pub const WAIT_WORD: u32 = 81;
/// A is the word address and B the maximum number of tasks to wake.
/// B returns the number of tasks made ready.
pub const WAKE_WORD: u32 = 82;

pub const NO_DEADLINE: u32 = 0;
pub const MONOTONIC: u32 = 1;
pub const REALTIME: u32 = 2;
