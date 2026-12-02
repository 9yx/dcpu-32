//! POSIX scheduling over the microkernel's system-scope SCHED_OTHER policy.
use super::{pid_result, PthreadAttr};
use crate::{stat::Timespec, EINVAL, ENOSYS, EOPNOTSUPP, ESRCH};
use core::ffi::c_int;
use dcpu32_os_abi::process::{
    SCHEDULING_INFO, SCHED_FIFO, SCHED_OTHER, SCHED_PROCESS_GET, SCHED_PROCESS_SET, SCHED_RR,
    SCHED_THREAD_GET, SCHED_THREAD_SET,
};

const EXPLICIT_SCHED: u32 = 1 << 1;

#[repr(C)]
pub struct SchedParam {
    sched_priority: c_int,
}

fn policy_result(policy: c_int) -> Result<(), u32> {
    match policy {
        SCHED_OTHER => Ok(()),
        SCHED_FIFO | SCHED_RR => Err(EOPNOTSUPP),
        _ => Err(EINVAL),
    }
}

fn saved_attributes(attr: &PthreadAttr) -> Result<(), u32> {
    if attr.flags == u32::MAX { Err(EINVAL) } else { Ok(()) }
}

fn param_for_priority(priority: c_int) -> Result<(), u32> {
    if priority == 0 { Ok(()) } else { Err(EINVAL) }
}

fn scheduling_info(id: u32, op: u32, policy: c_int, priority: c_int) -> Result<[u32; 4], u32> {
    let reply = crate::transport::invoke(SCHEDULING_INFO, id, [op, policy as u32, priority as u32, 0]);
    match (reply.status, reply.words[0]) {
        (0, _) => Ok(reply.words),
        (_, 0) => Err(ENOSYS),
        (_, error) => Err(error),
    }
}

fn process_info(pid: c_int) -> Result<[u32; 4], u32> {
    if pid < 0 { return Err(ESRCH); }
    scheduling_info(pid as u32, SCHED_PROCESS_GET, SCHED_OTHER, 0)
}

#[no_mangle]
pub extern "C" fn sched_get_priority_min(policy: c_int) -> c_int {
    pid_result(policy_result(policy).map(|()| 0).map_err(|_| EINVAL))
}

#[no_mangle]
pub extern "C" fn sched_get_priority_max(policy: c_int) -> c_int {
    sched_get_priority_min(policy)
}

#[no_mangle]
pub extern "C" fn sched_getscheduler(pid: c_int) -> c_int {
    pid_result(process_info(pid).map(|words| words[0] as c_int))
}

#[no_mangle]
pub unsafe extern "C" fn sched_getparam(pid: c_int, param: *mut SchedParam) -> c_int {
    if param.is_null() { return pid_result(Err(EINVAL)); }
    pid_result(process_info(pid).map(|words| {
        unsafe { param.write(SchedParam { sched_priority: words[1] as c_int }) };
        0
    }))
}

#[no_mangle]
pub unsafe extern "C" fn sched_rr_get_interval(pid: c_int, interval: *mut Timespec) -> c_int {
    if interval.is_null() { return pid_result(Err(EINVAL)); }
    pid_result(process_info(pid).map(|words| {
        unsafe { interval.write(Timespec::new(0, words[2] as i32 * 1000)) };
        0
    }))
}

#[no_mangle]
pub unsafe extern "C" fn sched_setscheduler(pid: c_int, policy: c_int, param: *const SchedParam) -> c_int {
    if param.is_null() { return pid_result(Err(EINVAL)); }
    if pid < 0 { return pid_result(Err(ESRCH)); }
    let priority = unsafe { (*param).sched_priority };
    pid_result(scheduling_info(pid as u32, SCHED_PROCESS_SET, policy, priority).map(|words| words[0] as c_int))
}

#[no_mangle]
pub unsafe extern "C" fn sched_setparam(pid: c_int, param: *const SchedParam) -> c_int {
    unsafe { sched_setscheduler(pid, SCHED_OTHER, param) }
}

#[no_mangle]
pub unsafe extern "C" fn pthread_getschedparam(thread: u32, policy: *mut c_int, param: *mut SchedParam) -> c_int {
    if policy.is_null() || param.is_null() { return EINVAL as c_int; }
    match scheduling_info(thread, SCHED_THREAD_GET, SCHED_OTHER, 0) {
        Ok(words) => {
            unsafe {
                policy.write(words[0] as c_int);
                param.write(SchedParam { sched_priority: words[1] as c_int });
            }
            0
        }
        Err(error) => error as c_int,
    }
}

#[no_mangle]
pub unsafe extern "C" fn pthread_setschedparam(thread: u32, policy: c_int, param: *const SchedParam) -> c_int {
    if param.is_null() { return EINVAL as c_int; }
    let result = policy_result(policy).and_then(|()| {
        scheduling_info(thread, SCHED_THREAD_SET, policy, unsafe { (*param).sched_priority })
    });
    result.err().unwrap_or(0) as c_int
}

#[no_mangle]
pub extern "C" fn pthread_setschedprio(thread: u32, priority: c_int) -> c_int {
    scheduling_info(thread, SCHED_THREAD_SET, SCHED_OTHER, priority).err().unwrap_or(0) as c_int
}

#[no_mangle]
pub unsafe extern "C" fn pthread_attr_getinheritsched(attr: *const PthreadAttr, inherit: *mut c_int) -> c_int {
    let attr = unsafe { &*attr };
    saved_attributes(attr).map(|()| {
        unsafe { inherit.write(c_int::from(attr.flags & EXPLICIT_SCHED != 0)) };
    }).err().unwrap_or(0) as c_int
}

#[no_mangle]
pub unsafe extern "C" fn pthread_attr_setinheritsched(attr: *mut PthreadAttr, inherit: c_int) -> c_int {
    let attr = unsafe { &mut *attr };
    if !(0..=1).contains(&inherit) { return EINVAL as c_int; }
    saved_attributes(attr).map(|()| {
        attr.flags = (attr.flags & !EXPLICIT_SCHED) | ((inherit as u32) << 1);
    }).err().unwrap_or(0) as c_int
}

#[no_mangle]
pub unsafe extern "C" fn pthread_attr_getschedparam(attr: *const PthreadAttr, param: *mut SchedParam) -> c_int {
    saved_attributes(unsafe { &*attr }).map(|()| {
        unsafe { param.write(SchedParam { sched_priority: 0 }) };
    }).err().unwrap_or(0) as c_int
}

#[no_mangle]
pub unsafe extern "C" fn pthread_attr_setschedparam(attr: *mut PthreadAttr, param: *const SchedParam) -> c_int {
    saved_attributes(unsafe { &*attr }).and_then(|()| {
        param_for_priority(unsafe { (*param).sched_priority })
    }).err().unwrap_or(0) as c_int
}

#[no_mangle]
pub unsafe extern "C" fn pthread_attr_getschedpolicy(attr: *const PthreadAttr, policy: *mut c_int) -> c_int {
    saved_attributes(unsafe { &*attr }).map(|()| {
        unsafe { policy.write(SCHED_OTHER) };
    }).err().unwrap_or(0) as c_int
}

#[no_mangle]
pub unsafe extern "C" fn pthread_attr_setschedpolicy(attr: *mut PthreadAttr, policy: c_int) -> c_int {
    saved_attributes(unsafe { &*attr }).and_then(|()| policy_result(policy)).err().unwrap_or(0) as c_int
}

#[no_mangle]
pub unsafe extern "C" fn pthread_attr_getscope(attr: *const PthreadAttr, scope: *mut c_int) -> c_int {
    saved_attributes(unsafe { &*attr }).map(|()| {
        unsafe { scope.write(0) };
    }).err().unwrap_or(0) as c_int
}

#[no_mangle]
pub unsafe extern "C" fn pthread_attr_setscope(attr: *mut PthreadAttr, scope: c_int) -> c_int {
    saved_attributes(unsafe { &*attr }).and_then(|()| match scope {
        0 => Ok(()),
        1 => Err(EOPNOTSUPP),
        _ => Err(EINVAL),
    }).err().unwrap_or(0) as c_int
}
