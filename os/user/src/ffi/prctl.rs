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
    use dcpu32_os_abi::seccomp as abi;
    if operation == abi::SET_MODE_FILTER && flags & abi::FILTER_FLAG_NEW_LISTENER != 0 {
        return super::pid_result(
            crate::transport::call_words([crate::protocol::SECCOMP_LISTEN, flags, data as u32, 0])
                .map(|w| w[1] as i32),
        );
    }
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

#[no_mangle]
pub unsafe extern "C" fn ioctl(fd: c_int, request: c_ulong, mut args: ...) -> c_int {
    use crate::protocol::{SECCOMP_ADDFD, SECCOMP_ID_VALID, SECCOMP_RECV, SECCOMP_RESPOND};
    use dcpu32_os_abi::{seccomp as abi, CALL_EXCHANGE_BUFFER, CALL_READ_BUFFER, SERVER_PID};
    if fd < 0 || fd > u16::MAX as i32 {
        return super::failure(crate::EBADF as i32) as c_int;
    }
    let (trap, op, arg, len) = match request as u32 {
        abi::IOCTL_RECV => (
            CALL_EXCHANGE_BUFFER,
            SECCOMP_RECV | ((fd as u32) << 16),
            abi::NOTIF_BYTES as u32,
            abi::NOTIF_BYTES,
        ),
        abi::IOCTL_SEND => (
            CALL_READ_BUFFER,
            SECCOMP_RESPOND,
            fd as u32,
            abi::RESPONSE_BYTES,
        ),
        abi::IOCTL_ADDFD => (CALL_READ_BUFFER, SECCOMP_ADDFD, fd as u32, 24),
        abi::IOCTL_ID_VALID => (CALL_READ_BUFFER, SECCOMP_ID_VALID, fd as u32, 8),
        _ => return super::pid_result(crate::fcntl(fd, crate::F_GETFD, 0).and(Err(crate::ENOTTY))),
    };
    let address = unsafe { args.next_arg::<*mut core::ffi::c_void>() } as u32;
    super::pid_result(
        crate::transport::call_result(crate::transport::invoke(
            trap,
            SERVER_PID,
            [op, arg, address, len as u32],
        ))
        .map(|w| w[1] as i32),
    )
}
