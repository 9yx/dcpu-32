//! Linux asm-generic syscall numbers for applications built for the guest C ABI.
use super::{linux_events, linux_file, linux_process};
use core::ffi::c_long;

#[no_mangle]
pub unsafe extern "C" fn syscall(number: c_long, mut args: ...) -> c_long {
    // All supported arguments occupy exactly one ILP32 word. Consume only the
    // arguments of the requested operation, with their concrete C types.
    macro_rules! arg {
        () => {
            args.next_arg()
        };
    }
    unsafe {
        match number {
            19 => linux_events::eventfd(arg!(), arg!()),
            20 => linux_events::epoll_create1(arg!()),
            21 => linux_events::epoll_ctl(arg!(), arg!(), arg!(), arg!()),
            22 | 441 => {
                let ep = arg!();
                let events = arg!();
                let max = arg!();
                // Both forms use one word for their fourth argument.
                let timeout: usize = if number == 22 {
                    args.next_arg::<i32>() as usize
                } else {
                    args.next_arg::<*const crate::time::Timespec>() as usize
                };
                let mask: *const crate::signal::SigSet = arg!();
                let size: usize = arg!();
                if !mask.is_null() && size != core::mem::size_of::<crate::signal::SigSet>() {
                    return super::failure(crate::EINVAL as i32) as c_long;
                }
                if number == 22 {
                    linux_events::epoll_pwait(ep, events, max, timeout as i32, mask)
                } else {
                    linux_events::wait_timespec(ep, events, max, timeout as *const _, mask, true)
                }
            }
            26 => linux_events::inotify_init1(arg!()),
            27 => linux_events::inotify_add_watch(arg!(), arg!(), arg!()),
            28 => linux_events::inotify_rm_watch(arg!(), arg!()),
            29 => super::ioctl(arg!(), arg!(), args.next_arg::<*mut core::ffi::c_void>()),
            40 => super::mount(arg!(), arg!(), arg!(), arg!(), arg!()),
            41 => super::pivot_root(arg!(), arg!()),
            57 => super::close(arg!()),
            90 => super::capget(arg!(), arg!()),
            91 => super::capset(arg!(), arg!()),
            97 => linux_process::unshare(arg!()),
            98 | 422 => {
                use dcpu32_os_abi::sync::{FUTEX_PRIVATE_FLAG, FUTEX_WAIT, FUTEX_TIME32, FUTEX_TIME64};
                let word = arg!();
                let op: u32 = arg!();
                let value = arg!();
                let timeout = if op & !FUTEX_PRIVATE_FLAG == FUTEX_WAIT {
                    args.next_arg::<*const core::ffi::c_void>() as u32
                } else { 0 };
                let layout = if number == 98 { FUTEX_TIME32 } else { FUTEX_TIME64 };
                super::pid_result(crate::linux_process::futex_with_layout(word, op, value, timeout, layout))
            }
            161 => linux_process::sethostname(arg!(), arg!()),
            172 => super::getpid(),
            178 => linux_process::gettid(),
            268 => linux_process::setns(arg!(), arg!()),
            277 => super::seccomp(arg!(), arg!(), arg!()),
            278 => super::entropy::getrandom(arg!(), arg!(), arg!()) as c_long,
            279 => linux_file::memfd_create(arg!(), arg!()),
            280 => {
                let cmd: i32 = arg!();
                let attr: *mut core::ffi::c_void = arg!();
                let size: u32 = arg!();
                super::pid_result(super::bpf::call(cmd as u32, attr as u32, size as usize))
            }
            291 => linux_file::statx(arg!(), arg!(), arg!(), arg!(), arg!()),
            424 => linux_process::pidfd_send_signal(arg!(), arg!(), arg!(), arg!()),
            425 => super::io_uring::io_uring_setup(arg!(), arg!()),
            426 => super::io_uring::io_uring_enter(arg!(), arg!(), arg!(), arg!(), arg!(), arg!()),
            427 => super::io_uring::io_uring_register(arg!(), arg!(), arg!(), arg!()),
            434 => linux_process::pidfd_open(arg!(), arg!()),
            436 => linux_file::close_range(arg!(), arg!(), arg!()),
            _ => super::failure(crate::ENOSYS as i32) as c_long,
        }
    }
}
