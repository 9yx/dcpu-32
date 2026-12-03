//! Scheduler wait and wake on a word in writable user RAM.

/// A is the word address, B the expected value, C the deadline clock.
/// X and Y carry the absolute deadline in microseconds, low word first.
pub const WAIT_WORD: u32 = 81;
/// A is the word address and B the maximum number of tasks to wake.
/// A limited wake gives precedence to higher scheduling priorities and then older waits.
/// B returns the number of tasks made ready.
pub const WAKE_WORD: u32 = 82;
/// B returns the generation-sensitive identity of the calling task.
pub const CURRENT_TASK_ID: u32 = 91;
/// A is the word address, B the expected value. Clear the matching word and
/// wake all its waiters in one trap. A mismatch returns EAGAIN without waking.
pub const RELEASE_WORD: u32 = 92;
/// A points to six words: wait address, release address, expected release
/// value, deadline clock and absolute microseconds (low and high).
/// Validate both words, clear the matching release word, wake its waiters
/// and then wait on the first word in one trap. EINTR and ETIMEDOUT indicate
/// that the release completed. EAGAIN leaves both words unchanged.
pub const WAIT_WORD_RELEASE: u32 = 93;

pub const NO_DEADLINE: u32 = 0;
pub const MONOTONIC: u32 = 1;
pub const REALTIME: u32 = 2;
