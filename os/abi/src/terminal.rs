//! Process-group operations for a logical terminal owned by the POSIX server.

/// POSIX server only. A authenticates the caller for attach, get and set.
/// B selects the operation, C carries an opaque nonzero terminal ID (zero
/// queries the caller's controlling terminal), and X holds the new PGID.
/// A get returns the terminal ID, SID and foreground PGID in B, C and X.
pub const CONTROL: u32 = 105;
pub const ATTACH: u32 = 0;
pub const GET: u32 = 1;
pub const SET_FOREGROUND: u32 = 2;
/// A is zero. Release the association and signal the foreground group.
pub const HANGUP: u32 = 3;
