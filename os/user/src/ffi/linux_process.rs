use super::pid_result;
use crate::{linux_process, stat::Timespec, EINVAL, EOPNOTSUPP};
use core::ffi::{c_int, c_void};

#[no_mangle]
pub extern "C" fn gettid() -> i32 {
    let reply = crate::transport::invoke(dcpu32_os_abi::process::CURRENT_LOCAL_TID, 0, [0; 4]);
    pid_result(if reply.status == 0 { Ok(reply.words[0] as i32) } else { Err(reply.words[0]) })
}

#[no_mangle]
pub extern "C" fn futex(
    word: *const u32,
    op: u32,
    value: u32,
    timeout: *const Timespec,
    _: *mut u32,
    _: u32,
) -> c_int {
    pid_result(linux_process::futex(word, op, value, timeout))
}

#[no_mangle]
pub extern "C" fn pidfd_open(pid: c_int, flags: u32) -> c_int {
    pid_result(linux_process::pidfd_open(pid, flags))
}

#[no_mangle]
pub unsafe extern "C" fn pidfd_send_signal(
    fd: c_int,
    signal: c_int,
    info: *const crate::signal::SigInfo,
    flags: u32,
) -> c_int {
    super::status_result(linux_process::pidfd_signal_raw(fd, signal, info, flags))
}

type Routine = unsafe extern "C" fn(*mut c_void) -> c_int;
extern "C" {
    fn __dcpu_clone_child(top: usize, entry: Routine, argument: *mut c_void) -> !;
}

#[repr(C)]
struct Launch {
    entry: Routine,
    argument: *mut c_void,
}

extern "C" fn shared_process(pointer: u32) -> ! {
    let launch = unsafe { (pointer as *const Launch).read() };
    crate::exit(unsafe { (launch.entry)(launch.argument) })
}

extern "C" fn worker(pointer: u32) -> ! {
    let launch = unsafe { (pointer as *const Launch).read() };
    let status = unsafe { (launch.entry)(launch.argument) };
    // A clone thread returns directly to the kernel without invoking pthread destructors.
    let result = crate::transport::call_words([crate::protocol::THREAD_EXIT, status as u32, 0, 0]);
    match result {
        Ok([0, dcpu32_os_abi::process::EXIT_LAST_THREAD, 0, 0]) => crate::exit(status),
        _ => crate::exit(127),
    }
}

#[no_mangle]
pub unsafe extern "C" fn clone(
    start: Option<Routine>,
    stack: *mut c_void,
    flags: u32,
    argument: *mut c_void,
) -> c_int {
    const VM: u32 = linux_process::CLONE_VM;
    const FS: u32 = 0x200;
    const FILES: u32 = 0x400;
    const SIGHAND: u32 = linux_process::CLONE_SIGHAND;
    const THREAD: u32 = 0x10000;
    let Some(entry) = start else {
        return pid_result(Err(EINVAL));
    };
    let top = stack.addr() & !15;
    if top < 64
        || flags & SIGHAND != 0 && flags & VM == 0
        || flags & THREAD != 0 && flags & SIGHAND == 0
    {
        return pid_result(Err(EINVAL));
    }
    if flags & (linux_process::CLONE_NEWPID | linux_process::CLONE_NEWUSER) != 0 && flags & THREAD != 0 {
        return pid_result(Err(EINVAL));
    }
    let namespaces = flags & (linux_process::CLONE_NEWUSER | linux_process::CLONE_NEWPID | linux_process::CLONE_NEWNET | linux_process::CLONE_NEWUTS | linux_process::CLONE_NEWNS);
    if namespaces & (linux_process::CLONE_NEWNS | linux_process::CLONE_NEWUSER) != 0 && flags & FS != 0 {
        return pid_result(Err(EINVAL));
    }
    let flags = flags & !namespaces;
    if flags & !(FS|FILES) == dcpu32_os_abi::signal::SIGCHLD as u32 {
        return pid_result(
            match crate::allocator::with_heap_lock(|| crate::client::fork_with_flags(namespaces | (flags & (FS|FILES)))) {
                Ok(0) => unsafe { __dcpu_clone_child(top, entry, argument) },
                result => result,
            },
        );
    }
    let shared_child = flags & !(FS | FILES | SIGHAND) == (VM | dcpu32_os_abi::signal::SIGCHLD as u32);
    if !shared_child && flags & !(FS | FILES) != (VM | SIGHAND | THREAD) {
        return pid_result(Err(EOPNOTSUPP));
    }
    let record = (top - core::mem::size_of::<Launch>()) & !15;
    unsafe {
        (record as *mut Launch).write(Launch { entry, argument });
        if shared_child {
            return pid_result(crate::transport::call_words([
                crate::protocol::FORK, namespaces | VM | (flags & (FS | FILES | SIGHAND)),
                shared_process as *const () as usize as u32, record as u32,
            ]).map(|reply| reply[1] as i32));
        }
        let options = u32::from(flags & FILES == 0)
            | (u32::from(namespaces & linux_process::CLONE_NEWUTS != 0) << 1)
            | (u32::from(flags & FS == 0) << 2)
            | (u32::from(namespaces & linux_process::CLONE_NEWNS != 0) << 3)
            | (u32::from(namespaces & linux_process::CLONE_NEWNET != 0) << 4);
        let header = crate::protocol::CLONE_THREAD_START | (options << 16);
        pid_result(
            crate::transport::call_words([
                header,
                worker as *const () as usize as u32,
                record as u32,
                record as u32,
            ])
            .map(|reply| reply[1] as i32),
        )
    }
}

#[no_mangle]
pub extern "C" fn unshare(flags: u32) -> c_int {
    super::status_result(linux_process::unshare(flags))
}
#[no_mangle]
pub extern "C" fn setns(fd: c_int, flags: u32) -> c_int {
    super::status_result(linux_process::setns(fd, flags))
}
#[no_mangle]
pub extern "C" fn sethostname(address: *const u8, length: usize) -> c_int {
    if length > 64 {
        return super::status_result(Err(EINVAL));
    }
    let r = crate::transport::invoke(
        dcpu32_os_abi::CALL_READ_BUFFER,
        dcpu32_os_abi::SERVER_PID,
        [
            crate::protocol::UTS_SETHOSTNAME,
            0,
            address as u32,
            length as u32,
        ],
    );
    super::status_result(crate::transport::call_result(r).map(|_|()))
}
