//! Guest APIs for opening and configuring a pseudo-terminal through /dev.
use core::ffi::CStr;
use crate::{
    protocol::{PTY_CONTROL, PTY_GRANT, PTY_NAME, PTY_UNLOCK},
    pty::PtyId,
    transport::call,
    EAGAIN, EINVAL, EIO, ENOSPC, O_ACCMODE, O_CLOEXEC, O_CLOFORK, O_NOCTTY, O_RDWR,
};

/// Open a new master and reserve its locked slave.
pub fn posix_openpt(flags: u32) -> Result<i32, u32> {
    if flags & O_ACCMODE != O_RDWR || flags & !(O_RDWR | O_CLOEXEC | O_CLOFORK | O_NOCTTY) != 0 {
        return Err(EINVAL);
    }
    crate::client::open_internal(b"/dev/ptmx", flags).map_err(|error| if error == ENOSPC { EAGAIN } else { error })
}

pub fn grantpt(fd: i32) -> Result<(), u32> {
    call([PTY_CONTROL, fd as u32, PTY_GRANT, 0]).map(|_| ())
}

pub fn unlockpt(fd: i32) -> Result<(), u32> {
    call([PTY_CONTROL, fd as u32, PTY_UNLOCK, 0]).map(|_| ())
}

/// Write and return the NUL-terminated absolute path of the master's slave.
pub fn ptsname_r(fd: i32, output: &mut [u8]) -> Result<&CStr, u32> {
    let number = call([PTY_CONTROL, fd as u32, PTY_NAME, 0])?;
    PtyId::from_number(number).ok_or(EIO)?.slave_path(output)
}
