use core::ffi::{c_int, c_ulong};
use dcpu32_os_abi::process_control as ctl;

#[no_mangle]
pub unsafe extern "C" fn prctl(operation: c_int, mut args: ...) -> c_int {
    if operation as u32 == ctl::SET_SECCOMP {
        let mode = unsafe { args.next_arg::<c_ulong>() };
        if mode != 2 {
            return super::failure(crate::EINVAL as i32) as c_int;
        }
        return seccomp(dcpu32_os_abi::seccomp::SET_MODE_FILTER, 0, unsafe {
            args.next_arg()
        });
    }
    if operation as u32 == ctl::GET_SECCOMP {
        return super::pid_result(
            crate::process::control(ctl::GET_SECCOMP, [0; 4]).map(|v| v as i32),
        );
    }
    if !matches!(
        operation as u32,
        ctl::SET_NO_NEW_PRIVS | ctl::GET_NO_NEW_PRIVS
    ) {
        return super::failure(crate::EINVAL as i32) as c_int;
    }
    let words = core::array::from_fn(|_| unsafe { args.next_arg::<c_ulong>() as u32 });
    super::pid_result(crate::process::control(operation as u32, words).map(|v| v as i32))
}

#[no_mangle]
pub extern "C" fn seccomp(operation: u32, flags: u32, data: *mut core::ffi::c_void) -> c_int {
    let reply = crate::transport::invoke(
        dcpu32_os_abi::seccomp::CALL,
        operation,
        [flags, data as u32, 0, 0],
    );
    if reply.status == 0 {
        reply.words[0] as c_int
    } else {
        super::failure(reply.words[0] as i32) as c_int
    }
}
