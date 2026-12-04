//! Scheduler wait and wake on a word in writable user RAM.

/// A is the word address, B the expected value, C the deadline clock.
/// X and Y carry the absolute deadline in microseconds, low word first.
pub const WAIT_WORD: u32 = 81;
/// OR into the WAIT_WORD clock selector to observe deferred cancellation.
pub const WAIT_WORD_CANCELABLE: u32 = 1 << 31;
/// A is the word address and B the maximum number of tasks to wake.
/// A limited wake gives precedence to higher scheduling priorities and then older waits.
/// B returns the number of tasks made ready.
pub const WAKE_WORD: u32 = 82;
/// B returns the generation-sensitive identity of the calling task.
pub const CURRENT_TASK_ID: u32 = 91;
/// A is the word address, B the expected value. Clear the matching word and
/// wake all its waiters in one trap. C can specify ROBUST_NOT_RECOVERABLE instead of zero.
/// A mismatch returns EAGAIN without waking.
pub const RELEASE_WORD: u32 = 92;
/// A points to six words: wait address, release address, expected release
/// value, deadline clock and absolute microseconds (low and high).
/// Validate both words, clear the matching release word, wake its waiters
/// and then wait on the first word in one trap. EINTR and ETIMEDOUT indicate
/// that the release completed. EAGAIN leaves both words unchanged.
pub const WAIT_WORD_RELEASE: u32 = 93;
/// B flag for condition waits. ECANCELED also indicates that the release completed.
/// A zero release address with this flag waits without unlocking a recursive mutex.
pub const CANCELABLE_CONDITION: u32 = 1;
/// Like CANCELABLE_CONDITION, with a robust mutex released as unrecoverable.
pub const CANCELABLE_ROBUST_RELEASE: u32 = 3;

/// A is the semaphore word address. C, X and Y carry the clock and deadline.
/// A successful return delivers one token directly from POST_SEMAPHORE.
/// Deferred cancellation returns ECANCELED without taking a token.
pub const WAIT_SEMAPHORE: u32 = 107;
/// A is the semaphore word address and B its expected contended value.
/// Deliver one token to a waiting task or increment the available count.
pub const POST_SEMAPHORE: u32 = 108;
pub const SEM_CONTENDED: u32 = 1 << 31;

/// Like WAIT_WORD. The low 31 bits of B identify the mutex owner.
/// C = ROBUST_CHECK checks the owner without sleeping. A dead owner returns EOWNERDEAD.
pub const WAIT_ROBUST: u32 = 110;
/// Compare and wait on a mutex word with a thread ID in the low 31 bits.
/// While blocked, donate priority to a live owner with access to the same word.
pub const WAIT_INHERIT: u32 = 111;
/// Like WAIT_INHERIT, with owner death detection and recovery.
pub const WAIT_ROBUST_INHERIT: u32 = 112;
pub const MUTEX_WAITERS: u32 = 1 << 31;
/// A identifies the owner word. B is zero, or the word for a dead robust owner.
/// C is the requested priority ceiling. Acquire the word and apply the ceiling together.
pub const ACQUIRE_CEILING: u32 = 113;
/// A identifies the owned word. B is its expected value, C its replacement
/// (zero or ROBUST_NOT_RECOVERABLE), X the ceiling to drop on successful release.
pub const RELEASE_CEILING: u32 = 114;
/// A identifies an owned mutex. B is its current ceiling, C its new ceiling,
/// X the expected owner word. Update the stored ceiling and its contribution together.
pub const CHANGE_CEILING: u32 = 115;
/// The ABI of a ceiling mutex places its kind and ceiling in the third word.
pub const MUTEX_KIND_OFFSET: u32 = 8;
pub const MUTEX_CEILING_SHIFT: u32 = 8;
pub const MUTEX_CEILING_MASK: u32 = 0x3f << MUTEX_CEILING_SHIFT;
/// For an atomic condition wait that releases a ceiling mutex, add the ceiling
/// to the WAIT_WORD_RELEASE flags by shifting it left by this many bits.
pub const RELEASE_CEILING_SHIFT: u32 = 8;
pub const ROBUST_CHECK: u32 = u32::MAX;
/// No allocated task ID can produce this word, including with the waiter bit set.
pub const ROBUST_NOT_RECOVERABLE: u32 = u32::MAX;
pub const ROBUST_OWNER_DEAD: u32 = 130;

pub const NO_DEADLINE: u32 = 0;
pub const MONOTONIC: u32 = 1;
pub const REALTIME: u32 = 2;


/// A=futex word; B=Linux command (WAIT/WAKE, optionally PRIVATE), C=value,
/// X=relative timespec pointer for WAIT; Y selects its layout. Returns the wake count in B.
pub const FUTEX: u32 = 119;
pub const FUTEX_WAIT: u32 = 0;
pub const FUTEX_WAKE: u32 = 1;
pub const FUTEX_PRIVATE_FLAG: u32 = 128;
pub const FUTEX_NATIVE_TIME: u32 = 0;
pub const FUTEX_TIME32: u32 = 1;
pub const FUTEX_TIME64: u32 = 2;
