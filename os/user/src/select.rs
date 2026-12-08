//! POSIX descriptor sets and the select/pselect guest interfaces.
use crate::descriptors::OPEN_MAX;
#[cfg(target_arch = "dcpu32")]
use crate::{
    poll::{timespec_wait, PollFd, POLLIN, POLLOUT, POLLPRI},
    protocol::POLL_SELECT,
    signal::SigSet,
    time::Timespec,
    EINVAL,
};

pub const FD_SETSIZE: usize = OPEN_MAX;
const _: () = assert!(FD_SETSIZE == u32::BITS as usize);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct FdSet {
    bits: u32,
}

impl FdSet {
    pub const fn new() -> Self {
        Self { bits: 0 }
    }

    pub fn insert(&mut self, fd: i32) {
        self.bits |= Self::bit(fd);
    }

    pub fn remove(&mut self, fd: i32) {
        self.bits &= !Self::bit(fd);
    }

    pub fn contains(&self, fd: i32) -> bool {
        self.bits & Self::bit(fd) != 0
    }

    pub fn clear(&mut self) {
        self.bits = 0;
    }

    fn bit(fd: i32) -> u32 {
        1u32.checked_shl(fd as u32).unwrap_or(0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Timeval {
    pub tv_sec: i64,
    pub tv_usec: i32,
}

#[cfg(target_arch = "dcpu32")]
impl Timeval {
    pub(crate) fn timespec(self) -> Result<Timespec, u32> {
        if !(0..1_000_000).contains(&self.tv_usec) {
            return Err(EINVAL);
        }
        Ok(Timespec::new(self.tv_sec, self.tv_usec * 1000))
    }
}

/// Select descriptors with a relative timeout in seconds and microseconds.
#[cfg(target_arch = "dcpu32")]
pub fn select(
    nfds: i32, read: Option<&mut FdSet>, write: Option<&mut FdSet>,
    exceptions: Option<&mut FdSet>, timeout: Option<Timeval>,
) -> Result<usize, u32> {
    crate::pthread::cancellation::pthread_testcancel();
    let timeout = timeout.map(Timeval::timespec).transpose()?;
    select_wait(nfds, read, write, exceptions, timeout, None)
}

/// Select descriptors with a relative timeout and an optional temporary signal mask.
#[cfg(target_arch = "dcpu32")]
pub fn pselect(
    nfds: i32, read: Option<&mut FdSet>, write: Option<&mut FdSet>,
    exceptions: Option<&mut FdSet>, timeout: Option<Timespec>, mask: Option<SigSet>,
) -> Result<usize, u32> {
    crate::pthread::cancellation::pthread_testcancel();
    select_wait(nfds, read, write, exceptions, timeout, mask)
}

#[cfg(target_arch = "dcpu32")]
fn select_wait(
    nfds: i32, read: Option<&mut FdSet>, write: Option<&mut FdSet>,
    exceptions: Option<&mut FdSet>, timeout: Option<Timespec>, mask: Option<SigSet>,
) -> Result<usize, u32> {
    if !(0..=FD_SETSIZE as i32).contains(&nfds) {
        return Err(EINVAL);
    }
    let sets = [read, write, exceptions];
    let requested = sets.each_ref().map(|set| set.as_deref().map_or(0, |set| set.bits));
    let limit = u32::MAX.checked_shr(FD_SETSIZE as u32 - nfds as u32).unwrap_or(0);
    let mut pending = (requested[0] | requested[1] | requested[2]) & limit;
    let mut fds = [PollFd::new(-1, 0); FD_SETSIZE];
    let mut len = 0;
    let flags = [POLLIN, POLLOUT, POLLPRI];
    while pending != 0 {
        let fd = pending.trailing_zeros() as i32;
        let bit = 1 << fd;
        pending &= pending - 1;
        let mut events = 0;
        for (set, flag) in requested.into_iter().zip(flags) {
            if set & bit != 0 {
                events |= flag;
            }
        }
        fds[len] = PollFd::new(fd, events);
        len += 1;
    }

    timespec_wait(&mut fds[..len], timeout, mask, POLL_SELECT)?;
    let mut ready = [FdSet::new(); 3];
    for fd in &fds[..len] {
        for (set, flag) in ready.iter_mut().zip(flags) {
            if fd.revents & flag != 0 {
                set.insert(fd.fd);
            }
        }
    }

    let mut count = 0;
    for (set, result) in sets.into_iter().zip(ready) {
        if let Some(set) = set {
            *set = result;
            count += result.bits.count_ones() as usize;
        }
    }
    Ok(count)
}
