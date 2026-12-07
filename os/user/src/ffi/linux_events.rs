//! C ABI for the Linux-compatible event descriptors.
use super::{failure, EFAULT};
use crate::{linux_events as api, time::Itimerspec, EINVAL};
use core::ffi::c_int;
fn result(r: Result<i32, u32>) -> i32 {
    r.unwrap_or_else(|e| failure(e as i32) as i32)
}
fn read_words<T>(pointer: *const T, bytes: u32) -> Result<[u32; 4], u32> {
    let reply = crate::transport::invoke(dcpu32_os_abi::READ_USER_WORDS, pointer as u32, [bytes, 0, 0, 0]);
    if reply.status == 0 { Ok(reply.words) } else { Err(reply.words[0]) }
}

fn read_mask(mask: *const crate::signal::SigSet) -> Result<Option<u32>, u32> {
    (!mask.is_null()).then(|| read_words(mask, 4).map(|w| w[0])).transpose()
}

#[no_mangle]
pub extern "C" fn eventfd(init: u32, flags: c_int) -> c_int {
    result(api::eventfd(init, flags as u32))
}
#[no_mangle]
pub unsafe extern "C" fn eventfd_read(fd: c_int, v: *mut u64) -> c_int {
    if v.is_null() {
        return failure(EFAULT as i32) as i32;
    }
    let mut b = [0; 8];
    result(crate::read(fd, &mut b).and_then(|n| {
        if n != 8 {
            return Err(crate::EIO);
        }
        unsafe {
            v.write_unaligned(u64::from_le_bytes(b));
        }
        Ok(0)
    }))
}
#[no_mangle]
pub extern "C" fn eventfd_write(fd: c_int, v: u64) -> c_int {
    result(crate::write(fd, &v.to_le_bytes()).and_then(|n| {
        if n == 8 {
            Ok(0)
        } else {
            Err(crate::EIO)
        }
    }))
}
#[no_mangle]
pub extern "C" fn timerfd_create(clock: c_int, flags: c_int) -> c_int {
    result(api::timerfd_create(clock, flags as u32))
}
#[no_mangle]
pub unsafe extern "C" fn timerfd_settime(
    fd: c_int,
    flags: c_int,
    setting: *const Itimerspec,
    old: *mut Itimerspec,
) -> c_int {
    if setting.is_null() {
        return failure(EFAULT as i32) as i32;
    }
    result(
        api::timerfd_settime(fd, flags as u32, unsafe { setting.read() }).map(|s| {
            if !old.is_null() {
                unsafe {
                    old.write(s);
                }
            }
            0
        }),
    )
}
#[no_mangle]
pub unsafe extern "C" fn timerfd_gettime(fd: c_int, value: *mut Itimerspec) -> c_int {
    if value.is_null() {
        return failure(EFAULT as i32) as i32;
    }
    result(api::timerfd_gettime(fd).map(|s| {
        unsafe {
            value.write(s);
        }
        0
    }))
}
#[no_mangle]
pub unsafe extern "C" fn signalfd(fd: c_int, mask: *const u32, flags: c_int) -> c_int {
    if mask.is_null() {
        return failure(EFAULT as i32) as i32;
    }
    result(api::signalfd(fd, unsafe { mask.read() }, flags as u32))
}
#[no_mangle]
pub extern "C" fn epoll_create1(flags: c_int) -> c_int {
    result(api::epoll_create1(flags as u32))
}
#[no_mangle]
pub extern "C" fn epoll_create(size: c_int) -> c_int {
    result(api::epoll_create(size))
}
#[repr(C, packed)]
pub struct Event {
    events: u32,
    data: u64,
}
#[no_mangle]
pub unsafe extern "C" fn epoll_ctl(ep: c_int, op: c_int, fd: c_int, e: *const Event) -> c_int {
    result((|| {
        let event = if e.is_null() || op as u32 == api::EPOLL_CTL_DEL {
            None
        } else {
            let [events, lo, hi, _] = read_words(e, 12)?;
            Some(api::EpollEvent { events, data: u64::from(lo) | (u64::from(hi) << 32) })
        };
        api::epoll_ctl(ep, op as u32, fd, event).map(|_| 0)
    })())
}
#[no_mangle]
pub unsafe extern "C" fn epoll_wait(
    ep: c_int,
    out: *mut Event,
    max: c_int,
    timeout: c_int,
) -> c_int {
    unsafe { epoll_pwait(ep, out, max, timeout, core::ptr::null()) }
}

#[no_mangle]
pub unsafe extern "C" fn epoll_pwait(
    ep: c_int, out: *mut Event, max: c_int, timeout: c_int, mask: *const crate::signal::SigSet,
) -> c_int {
    let duration = (timeout >= 0).then(|| timeout as u64 * 1000);
    result(read_mask(mask).and_then(|mask| unsafe { wait_events(ep, out, max, duration, mask) }))
}

#[no_mangle]
pub unsafe extern "C" fn epoll_pwait2(
    ep: c_int, out: *mut Event, max: c_int, timeout: *const crate::time::Timespec,
    mask: *const crate::signal::SigSet,
) -> c_int {
    unsafe { wait_timespec(ep, out, max, timeout, mask, false) }
}

pub(super) unsafe fn wait_timespec(
    ep: c_int, out: *mut Event, max: c_int, timeout: *const crate::time::Timespec,
    mask: *const crate::signal::SigSet, kernel_time64: bool,
) -> c_int {
    result((|| {
        let timeout = if timeout.is_null() {
            None
        } else {
            let [lo, hi, ns, upper] = read_words(timeout, 16)?;
            if kernel_time64 && upper != 0 {
                return Err(EINVAL);
            }
            Some(crate::time::Timespec::new((u64::from(lo) | (u64::from(hi) << 32)) as i64, ns as i32))
        };
        let duration = crate::poll::duration_micros(timeout)?;
        unsafe { wait_events(ep, out, max, duration, read_mask(mask)?) }
    })())
}

unsafe fn wait_events(
    ep: c_int, out: *mut Event, max: c_int, duration: Option<u64>, mask: Option<crate::signal::SigSet>,
) -> Result<c_int, u32> {
    if max <= 0 || max > c_int::MAX / 12 {
        return Err(EINVAL);
    }
    if out.is_null() {
        return Err(EFAULT as u32);
    }
    unsafe { api::wait_raw(ep, out.cast(), max as usize, duration, mask) }.map(|n| n as i32)
}

#[no_mangle]
pub extern "C" fn inotify_init() -> c_int {
    inotify_init1(0)
}
#[no_mangle]
pub extern "C" fn inotify_init1(flags: c_int) -> c_int {
    result(crate::linux_inotify::inotify_init1(flags as u32))
}
#[no_mangle]
pub unsafe extern "C" fn inotify_add_watch(
    fd: c_int,
    path: *const core::ffi::c_char,
    mask: u32,
) -> c_int {
    result(
        unsafe { super::bounded_string(path, crate::PATH_MAX, crate::ENAMETOOLONG) }
            .and_then(|p| crate::linux_inotify::inotify_add_watch(fd, p, mask)),
    )
}
#[no_mangle]
pub extern "C" fn inotify_rm_watch(fd: c_int, wd: c_int) -> c_int {
    result(crate::linux_inotify::inotify_rm_watch(fd, wd).map(|()| 0))
}
