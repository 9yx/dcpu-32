//! Identity, keys and access rules shared by XSI IPC objects.

use crate::EACCES;

pub const IPC_PRIVATE: i32 = 0;
pub const IPC_CREAT: u32 = 0o1000;
pub const IPC_EXCL: u32 = 0o2000;
pub const EIDRM: u32 = 43;
pub(crate) const READ: u32 = 4;
pub(crate) const ALTER: u32 = 2;

/// Identity and time supplied by the POSIX adapter for an authenticated request.
#[derive(Clone, Copy)]
pub struct Caller {
    pub pid: i32,
    pub effective_uid: u32,
    pub effective_gid: u32,
    pub privileged: bool,
    pub now: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Permissions {
    pub owner: u32,
    pub group: u32,
    pub creator: u32,
    pub creator_group: u32,
    pub mode: u32,
}

impl Permissions {
    pub(crate) fn new(caller: Caller, flags: u32) -> Self {
        Self {
            owner: caller.effective_uid,
            group: caller.effective_gid,
            creator: caller.effective_uid,
            creator_group: caller.effective_gid,
            mode: flags & 0o777,
        }
    }

    pub(crate) fn can_administer(self, caller: Caller) -> bool {
        caller.privileged || self.user_matches(caller)
    }

    pub(crate) fn can_report(self, caller: Caller) -> bool {
        self.can_administer(caller) || self.require(caller, READ).is_ok()
    }

    fn user_matches(self, caller: Caller) -> bool {
        caller.effective_uid == self.owner || caller.effective_uid == self.creator
    }

    pub(crate) fn require_requested(self, caller: Caller, flags: u32) -> Result<(), u32> {
        self.require(caller, (flags | (flags >> 3) | (flags >> 6)) & (READ | ALTER))
    }

    pub(crate) fn require(self, caller: Caller, rights: u32) -> Result<(), u32> {
        if caller.privileged {
            return Ok(());
        }
        let shift = if self.user_matches(caller) {
            6
        } else if caller.effective_gid == self.group || caller.effective_gid == self.creator_group {
            3
        } else {
            0
        };
        if (self.mode >> shift) & rights == rights {
            Ok(())
        } else {
            Err(EACCES)
        }
    }
}
