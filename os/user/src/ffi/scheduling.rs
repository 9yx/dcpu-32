//! POSIX scheduling over the microkernel.
use super::{pid_result, PthreadAttr};
use crate::{
    process::{process_scheduling, scheduling, scheduling_info, scheduling_parameters,
              set_scheduling_parameters, set_scheduling_with, SchedParam},
    pthread::StartOptions,
    stat::Timespec, EINVAL, EOPNOTSUPP,
};
use core::ffi::c_int;
use dcpu32_os_abi::process::{
    SCHED_FIFO, SCHED_OTHER, SCHED_RR, SCHED_RT_MAX, SCHED_SPORADIC,
    SCHED_THREAD_GET, SCHED_THREAD_PRIORITY, SCHED_THREAD_SET, START_SCHEDULING_SHIFT,
    START_SCHEDULING_SPORADIC, SporadicThreadStart,
};

const EXPLICIT_SCHED: u32 = 1 << 1;

const POLICY_SHIFT: u32 = 2;
const POLICY_MASK: u32 = 3 << POLICY_SHIFT;

fn saved_attributes(attr: &PthreadAttr) -> Result<(), u32> {
    if attr.flags == u32::MAX { Err(EINVAL) } else { Ok(()) }
}

fn policy(attr: &PthreadAttr) -> c_int {
    ((attr.flags & POLICY_MASK) >> POLICY_SHIFT) as c_int
}

fn check_priority(policy: c_int, priority: c_int) -> Result<(), u32> {
    match (policy, priority) {
        (SCHED_OTHER, 0) | (SCHED_FIFO | SCHED_RR | SCHED_SPORADIC, 1..=SCHED_RT_MAX) => Ok(()),
        _ => Err(EINVAL),
    }
}

pub(super) fn start_options(attr: &PthreadAttr) -> Result<StartOptions, u32> {
    let mut sporadic = None;
    let code = if attr.flags & EXPLICIT_SCHED == 0 {
        0
    } else {
        let policy = policy(attr);
        let priority = attr.scheduling.sched_priority;
        check_priority(policy, priority)?;
        match policy {
            SCHED_OTHER => 1,
            SCHED_FIFO => 1 + priority as u32,
            SCHED_SPORADIC => {
                sporadic = Some(SporadicThreadStart { priority, params: attr.scheduling.sporadic_wire()? });
                START_SCHEDULING_SPORADIC
            }
            _ => 1 + SCHED_RT_MAX as u32 + priority as u32,
        }
    };
    Ok(StartOptions { flags: (code << START_SCHEDULING_SHIFT) | (attr.flags & 1), sporadic })
}

#[no_mangle]
pub extern "C" fn sched_get_priority_min(policy: c_int) -> c_int {
    pid_result(match policy { SCHED_OTHER => Ok(0), SCHED_FIFO | SCHED_RR | SCHED_SPORADIC => Ok(1), _ => Err(EINVAL) })
}

#[no_mangle]
pub extern "C" fn sched_get_priority_max(policy: c_int) -> c_int {
    pid_result(match policy { SCHED_OTHER => Ok(0), SCHED_FIFO | SCHED_RR | SCHED_SPORADIC => Ok(SCHED_RT_MAX), _ => Err(EINVAL) })
}

#[no_mangle]
pub extern "C" fn sched_getscheduler(pid: c_int) -> c_int {
    pid_result(process_scheduling(pid).map(|words| words[0] as c_int))
}

#[no_mangle]
pub unsafe extern "C" fn sched_getparam(pid: c_int, param: *mut SchedParam) -> c_int {
    if param.is_null() { return pid_result(Err(EINVAL)); }
    pid_result(scheduling(pid).map(|(_, params)| {
        unsafe { param.write(params) };
        0
    }))
}

#[no_mangle]
pub unsafe extern "C" fn sched_rr_get_interval(pid: c_int, interval: *mut Timespec) -> c_int {
    if interval.is_null() { return pid_result(Err(EINVAL)); }
    pid_result(process_scheduling(pid).map(|words| {
        unsafe { interval.write(Timespec::new(0, words[2] as i32 * 1000)) };
        0
    }))
}

#[no_mangle]
pub unsafe extern "C" fn sched_setscheduler(pid: c_int, policy: c_int, param: *const SchedParam) -> c_int {
    if param.is_null() { return pid_result(Err(EINVAL)); }
    pid_result(set_scheduling_with(pid, Some(policy), |policy| unsafe {
        SchedParam::read_for_policy(param, policy)
    }))
}

#[no_mangle]
pub unsafe extern "C" fn sched_setparam(pid: c_int, param: *const SchedParam) -> c_int {
    if param.is_null() { return pid_result(Err(EINVAL)); }
    pid_result(set_scheduling_with(pid, None, |policy| unsafe {
        SchedParam::read_for_policy(param, policy)
    }).map(|_| 0))
}

#[no_mangle]
pub unsafe extern "C" fn pthread_getschedparam(thread: u32, policy: *mut c_int, param: *mut SchedParam) -> c_int {
    if policy.is_null() || param.is_null() { return EINVAL as c_int; }
    match scheduling_parameters(thread, SCHED_THREAD_GET) {
        Ok((current, params)) => {
            unsafe {
                policy.write(current);
                param.write(params);
            }
            0
        }
        Err(error) => error as c_int,
    }
}

#[no_mangle]
pub unsafe extern "C" fn pthread_setschedparam(thread: u32, policy: c_int, param: *const SchedParam) -> c_int {
    if param.is_null() { return EINVAL as c_int; }
    let params = unsafe { SchedParam::read_for_policy(param, policy) };
    let result = set_scheduling_parameters(thread, SCHED_THREAD_SET, policy, params);
    result.err().unwrap_or(0) as c_int
}

#[no_mangle]
pub extern "C" fn pthread_setschedprio(thread: u32, priority: c_int) -> c_int {
    scheduling_info(thread, SCHED_THREAD_PRIORITY, 0, priority, 0).err().unwrap_or(0) as c_int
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
        unsafe { param.write(attr.scheduling) };
    }).err().unwrap_or(0) as c_int
}

#[no_mangle]
pub unsafe extern "C" fn pthread_attr_setschedparam(attr: *mut PthreadAttr, param: *const SchedParam) -> c_int {
    let attr = unsafe { &mut *attr };
    let result = saved_attributes(attr).and_then(|()| {
        let policy = policy(attr);
        let params = unsafe { SchedParam::read_for_policy(param, policy) };
        check_priority(policy, params.sched_priority)?;
        if policy == SCHED_SPORADIC {
            params.sporadic_wire()?;
        }
        attr.scheduling = params;
        Ok(())
    });
    result.err().unwrap_or(0) as c_int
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
    if !matches!(policy, SCHED_OTHER | SCHED_FIFO | SCHED_RR | SCHED_SPORADIC) { return EINVAL as c_int; }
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
