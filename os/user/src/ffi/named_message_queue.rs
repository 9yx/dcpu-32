use core::{ffi::{c_char, c_int, CStr}, ptr};
use super::{failure, status_result, PthreadAttr, EFAULT};
use crate::{
    mqueue::{self as mq, Limits, MqAttr, NotifyEvent, MESSAGE_BYTES_MAX},
    time::{SignalEvent, Timespec}, EINVAL, EMSGSIZE, O_CREAT,
};
use dcpu32_os_abi::{SIGEV_NONE, SIGEV_SIGNAL, SIGEV_THREAD};

#[no_mangle]
pub unsafe extern "C" fn mq_open(name: *const c_char, flags: c_int, mut args: ...) -> c_int {
    if name.is_null() { return failure(EFAULT) as c_int; }
    let name = unsafe { CStr::from_ptr(name) }.to_bytes();
    let (mode, limits) = if flags as u32 & O_CREAT != 0 {
        let mode = unsafe { args.next_arg::<u32>() };
        let attrs = unsafe { args.next_arg::<*const MqAttr>() };
        let limits = (!attrs.is_null()).then(|| unsafe {
            Limits {
                messages: ptr::addr_of!((*attrs).mq_maxmsg).read_unaligned() as usize,
                message_bytes: ptr::addr_of!((*attrs).mq_msgsize).read_unaligned() as usize,
            }
        });
        (mode, limits)
    } else {
        (0, None)
    };
    mq::mq_open(name, flags as u32, mode, limits).unwrap_or_else(|errno| failure(errno as c_int) as c_int)
}

#[no_mangle]
pub unsafe extern "C" fn mq_unlink(name: *const c_char) -> c_int {
    if name.is_null() { return failure(EFAULT) as c_int; }
    status_result(mq::mq_unlink(unsafe { CStr::from_ptr(name) }.to_bytes()))
}

#[no_mangle]
pub extern "C" fn mq_close(fd: c_int) -> c_int {
    status_result(mq::mq_close(fd))
}

#[no_mangle]
pub unsafe extern "C" fn mq_notify(fd: c_int, event: *const SignalEvent) -> c_int {
    let event = if event.is_null() {
        None
    } else {
        let kind = unsafe { ptr::addr_of!((*event).sigev_notify).read_unaligned() } as u32;
        match kind {
            SIGEV_NONE => Some(NotifyEvent::None),
            SIGEV_SIGNAL => Some(NotifyEvent::Signal {
                number: unsafe { ptr::addr_of!((*event).sigev_signo).read_unaligned() },
                value: unsafe { ptr::addr_of!((*event).sigev_value.sival_int).read_unaligned() } as u32,
            }),
            SIGEV_THREAD => return status_result(unsafe {
                let function = ptr::addr_of!((*event).sigev_notify_function).read_unaligned();
                let Some(function) = function else { return failure(EINVAL as c_int) as c_int; };
                let value = ptr::addr_of!((*event).sigev_value).read_unaligned();
                let attr = ptr::addr_of!((*event).sigev_notify_attributes).read_unaligned().cast::<PthreadAttr>();
                let attr = if attr.is_null() { PthreadAttr::default() } else { attr.read_unaligned() };
                mq::mq_notify_thread(fd, function, value, attr)
            }),
            _ => return failure(EINVAL as c_int) as c_int,
        }
    };
    status_result(mq::mq_notify(fd, event))
}

#[no_mangle]
pub unsafe extern "C" fn mq_getattr(fd: c_int, output: *mut MqAttr) -> c_int {
    if output.is_null() { return failure(EFAULT) as c_int; }
    status_result(mq::mq_getattr(fd).map(|attr| unsafe { output.write_unaligned(attr) }))
}

#[no_mangle]
pub unsafe extern "C" fn mq_setattr(fd: c_int, input: *const MqAttr, old: *mut MqAttr) -> c_int {
    if input.is_null() { return failure(EFAULT) as c_int; }
    let flags = unsafe { ptr::addr_of!((*input).mq_flags).read_unaligned() };
    status_result(mq::mq_setattr(fd, flags).map(|attr| {
        if !old.is_null() { unsafe { old.write_unaligned(attr) } }
    }))
}

#[no_mangle]
pub unsafe extern "C" fn mq_send(fd: c_int, data: *const c_char, length: usize, priority: u32) -> c_int {
    unsafe { send(fd, data, length, priority, None) }
}

#[no_mangle]
pub unsafe extern "C" fn mq_timedsend(fd: c_int, data: *const c_char, length: usize, priority: u32, timeout: *const Timespec) -> c_int {
    if timeout.is_null() { return failure(EFAULT) as c_int; }
    unsafe { send(fd, data, length, priority, Some(timeout.read_unaligned())) }
}

unsafe fn send(fd: c_int, data: *const c_char, length: usize, priority: u32, deadline: Option<Timespec>) -> c_int {
    if length > MESSAGE_BYTES_MAX { return failure(EMSGSIZE as c_int) as c_int; }
    if data.is_null() && length != 0 { return failure(EFAULT) as c_int; }
    let bytes = if length == 0 { &[] } else { unsafe { core::slice::from_raw_parts(data.cast(), length) } };
    status_result(mq::send(fd, bytes, priority, deadline))
}

#[no_mangle]
pub unsafe extern "C" fn mq_receive(fd: c_int, data: *mut c_char, capacity: usize, priority: *mut u32) -> isize {
    unsafe { receive(fd, data, capacity, priority, None) }
}

#[no_mangle]
pub unsafe extern "C" fn mq_timedreceive(fd: c_int, data: *mut c_char, capacity: usize, priority: *mut u32, timeout: *const Timespec) -> isize {
    if timeout.is_null() { return failure(EFAULT); }
    unsafe { receive(fd, data, capacity, priority, Some(timeout.read_unaligned())) }
}

unsafe fn receive(fd: c_int, data: *mut c_char, capacity: usize, priority: *mut u32, deadline: Option<Timespec>) -> isize {
    if data.is_null() { return failure(EFAULT); }
    mq::receive(fd, capacity, deadline, |prio, bytes| unsafe {
        ptr::copy_nonoverlapping(bytes.as_ptr(), data.cast(), bytes.len());
        if !priority.is_null() { priority.write_unaligned(prio); }
    }).map_or_else(|errno| failure(errno as c_int), |(_, count)| count as isize)
}
