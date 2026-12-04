//! C ABI for the Linux-compatible event descriptors.
use super::{failure, EFAULT};
use crate::{linux_events as api, time::Itimerspec, EINVAL};
use core::ffi::c_int;
fn result(r: Result<i32, u32>) -> i32 {
    r.unwrap_or_else(|e| failure(e as i32) as i32)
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
    if size <= 0 {
        failure(EINVAL as i32) as i32
    } else {
        epoll_create1(0)
    }
}
#[repr(C, packed)]
pub struct Event {
    events: u32,
    data: u64,
}
#[no_mangle]
pub unsafe extern "C" fn epoll_ctl(ep: c_int, op: c_int, fd: c_int, e: *const Event) -> c_int {
    let event = if e.is_null() || op as u32 == api::EPOLL_CTL_DEL {
        None
    } else {
        let e = unsafe { e.read_unaligned() };
        Some(api::EpollEvent {
            events: e.events,
            data: e.data,
        })
    };
    result(api::epoll_ctl(ep, op as u32, fd, event).map(|_| 0))
}
#[no_mangle]
pub unsafe extern "C" fn epoll_wait(
    ep: c_int,
    out: *mut Event,
    max: c_int,
    timeout: c_int,
) -> c_int {
    if max <= 0 {
        return failure(EINVAL as i32) as i32;
    }
    if out.is_null() {
        return failure(EFAULT as i32) as i32;
    }
    let mut events = [api::EpollEvent::default(); 32];
    result(
        api::epoll_wait(ep, &mut events[..(max as usize).min(32)], timeout).map(|n| {
            for (i, e) in events[..n].iter().enumerate() {
                unsafe {
                    out.add(i).write_unaligned(Event {
                        events: e.events,
                        data: e.data,
                    });
                }
            }
            n as i32
        }),
    )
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
