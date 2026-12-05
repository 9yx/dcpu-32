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
/// A is zero. X holds a nonempty mask of terminal events.
pub const DELIVER_EVENTS: u32 = 4;
/// X chooses the access check and Y is one when the IPC reply is deferred.
/// A identifies the live caller. A WRITE check returns 1 for a caller whose
/// terminal attributes must be checked for TOSTOP, or 0 for immediate access.
pub const ACCESS: u32 = 5;
/// The system console is addressed as zero for ACCESS checks.
pub const CONSOLE: u32 = 0;
pub const READ: u32 = 0;
pub const WRITE: u32 = 1;
pub const CHANGE: u32 = 2;

pub const INTERRUPT: u32 = 1;
pub const QUIT: u32 = 2;
pub const SUSPEND: u32 = 4;
pub const WINDOW_CHANGE: u32 = 8;
pub const EVENT_MASK: u32 = INTERRUPT | QUIT | SUSPEND | WINDOW_CHANGE;
