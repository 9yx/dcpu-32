//! POSIX I/O readiness and the client side of the readiness request.
use crate::descriptors::OPEN_MAX;
#[cfg(target_arch = "dcpu32")]
use crate::{protocol::POLL, time, transport, EINVAL};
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
    if fds.len() > OPEN_MAX {
        return Err(EINVAL);
    }
    let deadline = match timeout_ms {
        ..=-1 => INFINITE,
        0 => 0,
        millis => time::monotonic_micros()?.saturating_add(millis as u64 * 1000),
    };
    let mut wire = [0; WIRE_MAX];
    wire[..HEADER].copy_from_slice(&deadline.to_le_bytes());
    let length = HEADER + fds.len() * ENTRY;
    for (entry, item) in wire[HEADER..length].chunks_exact_mut(ENTRY).zip(fds.iter()) {
        entry[..4].copy_from_slice(&item.fd.to_le_bytes());
        entry[4..6].copy_from_slice(&item.events.to_le_bytes());
    }
    let count = loop {
        match transport::call_exchange_buffer(POLL, &mut wire[..length], length) {
            Err(RESTART_DEFERRED) => continue,
            result => break result?,
        }
    };
    for (item, value) in fds.iter_mut().zip(wire.chunks_exact(2)) {
        item.revents = i16::from_le_bytes([value[0], value[1]]);
    }
    Ok(count)
}
