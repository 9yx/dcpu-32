//! POSIX scheduling over the microkernel.
use super::{pid_result, PthreadAttr};
use crate::{stat::Timespec, EINVAL, ENOSYS, EOPNOTSUPP, ESRCH};
use core::ffi::c_int;
use dcpu32_os_abi::process::{
    SCHEDULING_INFO, SCHED_FIFO, SCHED_OTHER, SCHED_PROCESS_GET, SCHED_PROCESS_PRIORITY, SCHED_PROCESS_SET, SCHED_RR, SCHED_RT_MAX,
    SCHED_THREAD_GET, SCHED_THREAD_PRIORITY, SCHED_THREAD_SET, START_SCHEDULING_SHIFT,
};

const EXPLICIT_SCHED: u32 = 1 << 1;

#[repr(C)]
pub struct SchedParam {
    sched_priority: c_int,
}

const POLICY_SHIFT: u32 = 2;
const POLICY_MASK: u32 = 3 << POLICY_SHIFT;
const PRIORITY_SHIFT: u32 = 4;
const PRIORITY_MASK: u32 = 0x3f << PRIORITY_SHIFT;

fn saved_attributes(attr: &PthreadAttr) -> Result<(), u32> {
    if attr.flags == u32::MAX { Err(EINVAL) } else { Ok(()) }
}

fn policy(attr: &PthreadAttr) -> c_int {
    ((attr.flags & POLICY_MASK) >> POLICY_SHIFT) as c_int
}

fn priority(attr: &PthreadAttr) -> c_int {
    ((attr.flags & PRIORITY_MASK) >> PRIORITY_SHIFT) as c_int
}

fn check_priority(policy: c_int, priority: c_int) -> Result<(), u32> {
    match (policy, priority) {
        (SCHED_OTHER, 0) | (SCHED_FIFO | SCHED_RR, 1..=SCHED_RT_MAX) => Ok(()),
        _ => Err(EINVAL),
    }
}

pub(super) fn start_flags(attr: &PthreadAttr) -> Result<u32, u32> {
    let code = if attr.flags & EXPLICIT_SCHED == 0 {
        0
    } else {
        let policy = policy(attr);
        let priority = priority(attr);
        check_priority(policy, priority)?;
        match policy {
            SCHED_OTHER => 1,
            SCHED_FIFO => 1 + priority as u32,
            _ => 1 + SCHED_RT_MAX as u32 + priority as u32,
        }
    };
    Ok((code << START_SCHEDULING_SHIFT) | (attr.flags & 1))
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
    pid_result(match policy { SCHED_OTHER => Ok(0), SCHED_FIFO | SCHED_RR => Ok(1), _ => Err(EINVAL) })
}

#[no_mangle]
pub extern "C" fn sched_get_priority_max(policy: c_int) -> c_int {
    pid_result(match policy { SCHED_OTHER => Ok(0), SCHED_FIFO | SCHED_RR => Ok(SCHED_RT_MAX), _ => Err(EINVAL) })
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
    if param.is_null() { return pid_result(Err(EINVAL)); }
    if pid < 0 { return pid_result(Err(ESRCH)); }
    let priority = unsafe { (*param).sched_priority };
    pid_result(scheduling_info(pid as u32, SCHED_PROCESS_PRIORITY, 0, priority).map(|_| 0))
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
    let result = scheduling_info(thread, SCHED_THREAD_SET, policy, unsafe { (*param).sched_priority });
    result.err().unwrap_or(0) as c_int
}

#[no_mangle]
pub extern "C" fn pthread_setschedprio(thread: u32, priority: c_int) -> c_int {
    scheduling_info(thread, SCHED_THREAD_PRIORITY, 0, priority).err().unwrap_or(0) as c_int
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
    let attr = unsafe { &*attr };
    saved_attributes(attr).map(|()| {
        unsafe { param.write(SchedParam { sched_priority: priority(attr) }) };
    }).err().unwrap_or(0) as c_int
}

#[no_mangle]
pub unsafe extern "C" fn pthread_attr_setschedparam(attr: *mut PthreadAttr, param: *const SchedParam) -> c_int {
    let attr = unsafe { &mut *attr };
    let priority = unsafe { (*param).sched_priority };
    saved_attributes(attr).and_then(|()| check_priority(policy(attr), priority)).map(|()| {
        attr.flags = (attr.flags & !PRIORITY_MASK) | ((priority as u32) << PRIORITY_SHIFT);
    }).err().unwrap_or(0) as c_int
}

#[no_mangle]
pub unsafe extern "C" fn pthread_attr_getschedpolicy(attr: *const PthreadAttr, result: *mut c_int) -> c_int {
    let attr = unsafe { &*attr };
    saved_attributes(attr).map(|()| {
        unsafe { result.write(policy(attr)) };
    }).err().unwrap_or(0) as c_int
}

#[no_mangle]
pub unsafe extern "C" fn pthread_attr_setschedpolicy(attr: *mut PthreadAttr, policy: c_int) -> c_int {
    let attr = unsafe { &mut *attr };
    if !matches!(policy, SCHED_OTHER | SCHED_FIFO | SCHED_RR) { return EINVAL as c_int; }
    saved_attributes(attr).map(|()| {
        attr.flags = (attr.flags & !POLICY_MASK) | ((policy as u32) << POLICY_SHIFT);
    }).err().unwrap_or(0) as c_int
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
