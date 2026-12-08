//! POSIX I/O readiness and the client side of the readiness request.
use crate::descriptors::OPEN_MAX;
#[cfg(target_arch = "dcpu32")]
use crate::{protocol::{CANCELLABLE_IO, POLL}, signal::SigSet, time::{self, Timespec}, transport, EINVAL, EOVERFLOW};
#[cfg(target_arch = "dcpu32")]
use dcpu32_os_abi::signal::RESTART_DEFERRED;

pub const POLLIN: i16 = 0x001;
pub const POLLPRI: i16 = 0x002;
pub const POLLOUT: i16 = 0x004;
pub const POLLERR: i16 = 0x008;
pub const POLLHUP: i16 = 0x010;
pub const POLLNVAL: i16 = 0x020;
pub const POLLRDNORM: i16 = 0x040;
pub const POLLRDBAND: i16 = 0x080;
pub const POLLRDHUP: i16 = 0x2000;
pub const POLLWRNORM: i16 = POLLOUT;
pub const POLLWRBAND: i16 = 0x200;

pub(crate) const READ_EVENTS: i16 = POLLIN | POLLRDNORM;
pub(crate) const ALWAYS_EVENTS: i16 = POLLERR | POLLHUP | POLLNVAL;
pub(crate) const HEADER: usize = 8;
pub(crate) const ENTRY: usize = 8;
pub(crate) const WIRE_MAX: usize = HEADER + OPEN_MAX * ENTRY;
pub(crate) const INFINITE: u64 = u64::MAX;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct PollFd {
    pub fd: i32,
    pub events: i16,
    pub revents: i16,
}

impl PollFd {
    pub const fn new(fd: i32, events: i16) -> Self {
        Self { fd, events, revents: 0 }
    }
}

/// Wait up to timeout_ms milliseconds. Zero checks immediately; negative waits indefinitely.
#[cfg(target_arch = "dcpu32")]
pub fn poll(fds: &mut [PollFd], timeout_ms: i32) -> Result<usize, u32> {
    crate::pthread::cancellation::pthread_testcancel();
    poll_request(fds, timeout_ms)
}

#[cfg(target_arch = "dcpu32")]
pub(crate) fn poll_request(fds: &mut [PollFd], timeout_ms: i32) -> Result<usize, u32> {
    let duration = (timeout_ms >= 0).then(|| timeout_ms as u64 * 1000);
    wait(fds, duration, None, 0)
}

/// Wait with an optional relative timeout and a temporary signal mask.
#[cfg(target_arch = "dcpu32")]
pub fn ppoll(
    fds: &mut [PollFd], timeout: Option<Timespec>, mask: Option<SigSet>,
) -> Result<usize, u32> {
    crate::pthread::cancellation::pthread_testcancel();
    timespec_wait(fds, timeout, mask, 0)
}

#[cfg(target_arch = "dcpu32")]
pub(crate) fn timespec_wait(
    fds: &mut [PollFd], timeout: Option<Timespec>, mask: Option<SigSet>, flags: u32,
) -> Result<usize, u32> {
    wait(fds, duration_micros(timeout)?, mask, flags)
}

#[cfg(target_arch = "dcpu32")]
pub(crate) fn duration_micros(timeout: Option<Timespec>) -> Result<Option<u64>, u32> {
    match timeout.map(|value| time::to_micros(value, true)).transpose() {
        Err(EOVERFLOW) => Ok(Some(u64::MAX)),
        result => result,
    }
}

#[cfg(target_arch = "dcpu32")]
pub(crate) fn deadline(duration: Option<u64>) -> Result<u64, u32> {
    Ok(match duration {
        None => INFINITE,
        Some(0) => 0,
        Some(micros) => time::monotonic_micros()?.saturating_add(micros).min(INFINITE - 1),
    })
}

#[cfg(target_arch = "dcpu32")]
fn wait(
    fds: &mut [PollFd], duration: Option<u64>, mask: Option<SigSet>, flags: u32,
) -> Result<usize, u32> {
    if fds.len() > OPEN_MAX {
        return Err(EINVAL);
    }
    let deadline = deadline(duration)?;
    let mut wire = [0; WIRE_MAX];
    wire[..HEADER].copy_from_slice(&deadline.to_le_bytes());
    let length = HEADER + fds.len() * ENTRY;
    for (entry, item) in wire[HEADER..length].chunks_exact_mut(ENTRY).zip(fds.iter()) {
        entry[..4].copy_from_slice(&item.fd.to_le_bytes());
        entry[4..6].copy_from_slice(&item.events.to_le_bytes());
    }
    let operation = POLL | flags | CANCELLABLE_IO;
    let count = loop {
        let request = &mut wire[..length];
        let result = match mask {
            Some(mask) => transport::masked_exchange(operation, request, length, mask),
            None => transport::call_exchange_buffer(operation, request, length),
        };
        match result {
            Err(RESTART_DEFERRED) => continue,
            result => break result?,
        }
    };
    for (item, value) in fds.iter_mut().zip(wire.chunks_exact(2)) {
        item.revents = i16::from_le_bytes([value[0], value[1]]);
    }
    Ok(count)
}
