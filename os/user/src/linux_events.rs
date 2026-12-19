//! Linux-compatible readiness APIs backed by the POSIX broker's open file descriptions.
pub(crate) const EPOLL_BATCH: usize = dcpu32_os_abi::IO_BUFFER_MAX / 12;
pub const EPOLL_CLOEXEC: u32 = crate::O_CLOEXEC;
pub const EPOLLIN: u32 = 1;
pub const EPOLLPRI: u32 = 2;
pub const EPOLLOUT: u32 = 4;
pub const EPOLLERR: u32 = 8;
pub const EPOLLHUP: u32 = 16;
pub const EPOLLRDNORM: u32 = 0x40;
pub const EPOLLRDBAND: u32 = 0x80;
pub const EPOLLWRNORM: u32 = 0x100;
pub const EPOLLWRBAND: u32 = 0x200;
pub const EPOLLMSG: u32 = 0x400;
pub const EPOLLRDHUP: u32 = 0x2000;
pub const EPOLLEXCLUSIVE: u32 = 1 << 28;
pub const EPOLLWAKEUP: u32 = 1 << 29;
pub const EPOLLONESHOT: u32 = 1 << 30;
pub const EPOLLET: u32 = 1 << 31;
pub const EPOLL_CTL_ADD: u32 = 1;
pub const EPOLL_CTL_DEL: u32 = 2;
pub const EPOLL_CTL_MOD: u32 = 3;
pub const EFD_SEMAPHORE: u32 = 1;
pub const TFD_TIMER_ABSTIME: u32 = 1;
pub const TFD_TIMER_CANCEL_ON_SET: u32 = 2;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EpollEvent {
    pub events: u32,
    pub data: u64,
}
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
mod client {
    use super::*;
    use crate::{
        poll, signal::SigSet,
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
    #[cfg(target_arch = "dcpu32")]
    pub fn signalfd(fd: i32, mask: u32, flags: u32) -> Result<i32, u32> {
        simple([LINUX_SIGNALFD, fd as u32, mask, flags])
    }
    pub fn epoll_create(size: i32) -> Result<i32, u32> {
        if size <= 0 { Err(EINVAL) } else { epoll_create1(0) }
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
        wait(ep, events, (ms >= 0).then(|| ms as u64 * 1000), None)
    }

    #[cfg(target_arch = "dcpu32")]
    pub fn epoll_pwait(ep: i32, events: &mut [EpollEvent], ms: i32, mask: Option<SigSet>) -> Result<usize, u32> {
        let duration = (ms >= 0).then(|| ms as u64 * 1000);
        wait(ep, events, duration, mask)
    }

    #[cfg(target_arch = "dcpu32")]
    pub fn epoll_pwait2(ep: i32, events: &mut [EpollEvent], timeout: Option<Timespec>, mask: Option<SigSet>) -> Result<usize, u32> {
        wait(ep, events, poll::duration_micros(timeout)?, mask)
    }

    fn wait(ep: i32, events: &mut [EpollEvent], duration: Option<u64>, mask: Option<SigSet>) -> Result<usize, u32> {
        let mut wire = [0; 12 * EPOLL_BATCH];
        #[cfg(all(target_arch = "aarch64", target_os = "none"))]
        let count = {
            if mask.is_some() { return Err(crate::ENOSYS); }
            let (request, bytes) = wait_request(ep, events.len(), duration)?;
            transport::transfer(POLL | POLL_EPOLL, 12, &request, &mut wire[..bytes as usize])?
        };
        #[cfg(target_arch = "dcpu32")]
        let count = unsafe { wait_raw(ep, wire.as_mut_ptr(), events.len(), duration, mask)? };
        for (event, entry) in events.iter_mut().zip(wire[..count * 12].chunks_exact(12)) {
            event.events = u32::from_le_bytes(entry[..4].try_into().unwrap());
            event.data = u64::from_le_bytes(entry[4..].try_into().unwrap());
        }
        Ok(count)
    }

    fn wait_request(ep: i32, entries: usize, duration: Option<u64>) -> Result<([u8; 12], u32), u32> {
        if entries == 0 || entries > i32::MAX as usize / 12 {
            return Err(EINVAL);
        }
        let bytes = entries.min(EPOLL_BATCH) as u32 * 12;
        let mut request = [0; 12];
        request[..8].copy_from_slice(&poll::deadline(duration)?.to_le_bytes());
        request[8..].copy_from_slice(&ep.to_le_bytes());
        Ok((request, bytes))
    }

    /// The caller grants the broker write access to the packed epoll result array.
    #[cfg(target_arch = "dcpu32")]
    pub(crate) unsafe fn wait_raw(ep: i32, out: *mut u8, entries: usize, duration: Option<u64>, mask: Option<SigSet>) -> Result<usize, u32> {
        use dcpu32_os_abi::signal::RESTART_DEFERRED;
        crate::pthread::cancellation::pthread_testcancel();
        let (request, bytes) = wait_request(ep, entries, duration)?;
        let op = POLL | POLL_EPOLL | CANCELLABLE_IO;
        loop {
            match unsafe { transport::split_exchange(op, &request, out, bytes, mask) } {
                Err(RESTART_DEFERRED) => continue,
                Ok(count) if count > bytes as usize / 12 => return Err(crate::EIO),
                result => return result,
            }
        }
    }
}
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub use client::*;
