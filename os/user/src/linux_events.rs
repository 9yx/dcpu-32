//! Linux-compatible readiness APIs backed by the POSIX broker's open file descriptions.
pub const EPOLLIN: u32 = 1;
pub const EPOLLPRI: u32 = 2;
pub const EPOLLOUT: u32 = 4;
pub const EPOLLERR: u32 = 8;
pub const EPOLLHUP: u32 = 16;
pub const EPOLLONESHOT: u32 = 1 << 30;
pub const EPOLLET: u32 = 1 << 31;
pub const EPOLL_CTL_ADD: u32 = 1;
pub const EPOLL_CTL_DEL: u32 = 2;
pub const EPOLL_CTL_MOD: u32 = 3;
pub const EFD_SEMAPHORE: u32 = 1;
pub const TFD_TIMER_ABSTIME: u32 = 1;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EpollEvent {
    pub events: u32,
    pub data: u64,
}
#[cfg(target_arch = "dcpu32")]
mod client {
    use super::*;
    use crate::{
        poll::{self, PollFd, POLLIN},
        protocol::*,
        time::{self, Itimerspec, Timespec},
        transport, EINVAL,
    };
    fn simple(req: [u32; 4]) -> Result<i32, u32> {
        transport::call_words(req).map(|w| w[1] as i32)
    }
    pub fn eventfd(initial: u32, flags: u32) -> Result<i32, u32> {
        simple([LINUX_EVENTFD, initial, flags, 0])
    }
    pub fn timerfd_create(clock: i32, flags: u32) -> Result<i32, u32> {
        simple([LINUX_TIMERFD, clock as u32, flags, 0])
    }
    pub fn signalfd(fd: i32, mask: u32, flags: u32) -> Result<i32, u32> {
        simple([LINUX_SIGNALFD, fd as u32, mask, flags])
    }
    pub fn epoll_create1(flags: u32) -> Result<i32, u32> {
        simple([LINUX_EPOLL_CREATE, flags, 0, 0])
    }
    pub fn epoll_ctl(ep: i32, op: u32, fd: i32, event: Option<EpollEvent>) -> Result<(), u32> {
        if event.is_none() && op != EPOLL_CTL_DEL {
            return Err(crate::EFAULT);
        }
        let event = event.unwrap_or_default();
        let mut b = [0; 20];
        b[0..4].copy_from_slice(&op.to_le_bytes());
        b[4..8].copy_from_slice(&fd.to_le_bytes());
        b[8..12].copy_from_slice(&event.events.to_le_bytes());
        b[12..].copy_from_slice(&event.data.to_le_bytes());
        transport::call_read_buffer(LINUX_EPOLL_CTL, ep as u32, &b).map(|_| ())
    }
    fn timer(fd: i32, flags: u32, new: Option<Itimerspec>) -> Result<Itimerspec, u32> {
        let mut packet = [0; 24];
        packet[..4].copy_from_slice(&fd.to_le_bytes());
        packet[4..8].copy_from_slice(&flags.to_le_bytes());
        let op = if let Some(spec) = new {
            packet[8..16].copy_from_slice(&time::to_micros(spec.it_value, true)?.to_le_bytes());
            packet[16..].copy_from_slice(&time::to_micros(spec.it_interval, true)?.to_le_bytes());
            LINUX_TIMER_SET
        } else {
            LINUX_TIMER_GET
        };
        transport::call_exchange_buffer(op, &mut packet, 24)?;
        let decode = |i| {
            let v = u64::from_le_bytes(packet[i..i + 8].try_into().unwrap());
            Timespec::new((v / 1_000_000) as i64, (v % 1_000_000) as i32 * 1000)
        };
        Ok(Itimerspec {
            it_value: decode(0),
            it_interval: decode(8),
        })
    }
    pub fn timerfd_settime(fd: i32, flags: u32, spec: Itimerspec) -> Result<Itimerspec, u32> {
        timer(fd, flags, Some(spec))
    }
    pub fn timerfd_gettime(fd: i32) -> Result<Itimerspec, u32> {
        timer(fd, 0, None)
    }
    pub fn epoll_wait(ep: i32, events: &mut [EpollEvent], ms: i32) -> Result<usize, u32> {
        if events.is_empty() {
            return Err(EINVAL);
        }
        let mut wire = [0; 12 * 32];
        let bytes = events.len().min(32) * 12;
        let end = if ms > 0 {
            time::monotonic_micros()?.saturating_add(ms as u64 * 1000)
        } else {
            0
        };
        loop {
            let count =
                unsafe { transport::call_buffer(LINUX_EPOLL_FETCH, ep, wire.as_mut_ptr(), bytes) }?;
            if count != 0 || ms == 0 {
                if count > bytes / 12 {
                    return Err(crate::EIO);
                }
                for (event, entry) in events.iter_mut().zip(wire[..count * 12].chunks_exact(12)) {
                    event.events = u32::from_le_bytes(entry[..4].try_into().unwrap());
                    event.data = u64::from_le_bytes(entry[4..].try_into().unwrap());
                }
                return Ok(count);
            }
            let left = if ms < 0 {
                -1
            } else {
                let now = time::monotonic_micros()?;
                if now >= end {
                    return Ok(0);
                }
                (end - now).div_ceil(1000).min(i32::MAX as u64) as i32
            };
            if poll::poll(&mut [PollFd::new(ep, POLLIN)], left)? == 0 {
                return Ok(0);
            }
        }
    }
}
#[cfg(target_arch = "dcpu32")]
pub use client::*;
