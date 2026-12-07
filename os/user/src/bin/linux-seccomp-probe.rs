#![no_std]
#![no_main]
use dcpu32_os_abi::{process_control as ctl, seccomp::*, CLOCK_SET_REALTIME_US};
use dcpu32_user::{exit, ffi, fork, setuid, time, waitpid, write, EACCES};

dcpu32_user::entry!(run);

#[repr(C)]
struct Instruction {
    code: u16,
    jt: u8,
    jf: u8,
    k: u32,
}
#[repr(C)]
struct Program {
    len: u16,
    instructions: *const Instruction,
}

unsafe extern "C" fn filtered_worker(arg: *mut core::ffi::c_void) -> *mut core::ffi::c_void {
    let mut gate = [0];
    assert_eq!(dcpu32_user::read(arg as i32, &mut gate), Ok(1));
    assert_eq!(unsafe { ffi::prctl(ctl::GET_SECCOMP as i32) }, 2);
    let now = time::clock_gettime(time::CLOCK_REALTIME).unwrap();
    assert_eq!(time::clock_settime(time::CLOCK_REALTIME, now), Err(EACCES));
    core::ptr::null_mut()
}

unsafe extern "C" fn killed_worker(program: *mut core::ffi::c_void) -> *mut core::ffi::c_void {
    use dcpu32_user::linux_process::{unshare, CLONE_FILES};
    unshare(CLONE_FILES).unwrap();
    assert_eq!(ffi::seccomp(SET_MODE_FILTER, 0, program), 0);
    let now = time::clock_gettime(time::CLOCK_REALTIME).unwrap();
    let _ = time::clock_settime(time::CLOCK_REALTIME, now);
    1usize as *mut _
}

static TRAPS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

unsafe extern "C" fn caught(number: i32, info: *mut dcpu32_user::signal::SigInfo, _: *mut dcpu32_user::signal::UContext) {
    let info = unsafe { &*info };
    if number == dcpu32_user::signal::SIGSYS && info.si_signo == number
        && info.si_code == 1 && info.si_errno == 73 && !info.si_addr.is_null()
        && info.si_pid as u32 == CLOCK_SET_REALTIME_US && info.si_uid == AUDIT_ARCH_DCPU32
    {
        TRAPS.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
    }
}

fn notifications(instructions: &mut [Instruction], program: &mut Program) {
    use dcpu32_user::{close, ENOSYS};
    let supervisor = fork().unwrap();
    if supervisor == 0 {
        instructions[2].k = RET_USER_NOTIF;
        program.instructions = instructions.as_ptr();
        let pointer = core::ptr::from_mut(program).cast();
        let mut sizes = [0u16; 3];
        assert_eq!(
            ffi::seccomp(GET_NOTIF_SIZES, 0, sizes.as_mut_ptr().cast()),
            0
        );
        assert_eq!(sizes, [80, 24, 64]);
        let fd = ffi::seccomp(
            SET_MODE_FILTER,
            FILTER_FLAG_NEW_LISTENER | FILTER_FLAG_LOG,
            pointer,
        );
        assert!(fd >= 0);
        for round in 0..4 {
            let client = fork().unwrap();
            if client == 0 {
                close(fd).unwrap();
                let now = time::clock_gettime(time::CLOCK_REALTIME).unwrap();
                let expected = match round {
                    0 => Err(EACCES),
                    1 | 2 => Ok(()),
                    _ => Err(ENOSYS),
                };
                assert_eq!(time::clock_settime(time::CLOCK_REALTIME, now), expected);
                if round == 2 || round == 0 {
                    let mut ticks = [0; 8];
                    assert_eq!(dcpu32_user::read(20, &mut ticks), Ok(8));
                    assert_eq!(u64::from_le_bytes(ticks), 29);
                    assert_eq!(
                        dcpu32_user::fcntl(20, dcpu32_user::F_GETFD, 0),
                        Ok(dcpu32_user::FD_CLOEXEC as i32)
                    );
                }
                exit(0);
            }
            if round == 2 {
                use dcpu32_user::poll::{poll, PollFd, POLLIN};
                let mut watch = [PollFd::new(fd, POLLIN)];
                assert_eq!(poll(&mut watch, 10000), Ok(1));
                assert_eq!(watch[0].revents & POLLIN, POLLIN);
            }
            let mut record = [0u64; 10];
            assert_eq!(
                unsafe { ffi::ioctl(fd, IOCTL_RECV as _, record.as_mut_ptr()) },
                0
            );
            assert_eq!(record[1], client as u64);
            assert_eq!(
                record[2],
                u64::from(CLOCK_SET_REALTIME_US) | u64::from(AUDIT_ARCH_DCPU32) << 32
            );
            assert_eq!(
                unsafe { ffi::ioctl(fd, IOCTL_ID_VALID as _, record.as_ptr()) },
                0
            );
            if round == 2 || round == 0 {
                let src = dcpu32_user::linux_events::eventfd(29, 0).unwrap();
                let flags = ADDFD_SETFD | if round == 2 { ADDFD_SEND } else { 0 };
                let add = [
                    record[0],
                    u64::from(flags) | ((src as u64) << 32),
                    20 | (u64::from(dcpu32_user::O_CLOEXEC) << 32),
                ];
                assert_eq!(
                    unsafe { ffi::ioctl(fd, IOCTL_ADDFD as _, add.as_ptr()) },
                    20
                );
                close(src).unwrap();
            }
            if round == 3 {
                close(fd).unwrap();
            } else if round != 2 {
                let tail = if round == 0 {
                    u64::from((-(EACCES as i32)) as u32)
                } else {
                    u64::from(NOTIF_CONTINUE) << 32
                };
                let response = [record[0], 0, tail];
                assert_eq!(
                    unsafe { ffi::ioctl(fd, IOCTL_SEND as _, response.as_ptr()) },
                    0
                );
                assert_eq!(
                    unsafe { ffi::ioctl(fd, IOCTL_ID_VALID as _, record.as_ptr()) },
                    -1
                );
            }
            assert_eq!(waitpid(client, 0), Ok((client, 0)));
        }
        let now = time::clock_gettime(time::CLOCK_REALTIME).unwrap();
        assert_eq!(time::clock_settime(time::CLOCK_REALTIME, now), Err(ENOSYS));
        exit(0);
    }
    assert_eq!(waitpid(supervisor, 0), Ok((supervisor, 0)));
}

fn run() -> i32 {
    let mut instructions = [
        Instruction {
            code: 0x20,
            jt: 0,
            jf: 0,
            k: 0,
        },
        Instruction {
            code: 0x15,
            jt: 0,
            jf: 1,
            k: CLOCK_SET_REALTIME_US,
        },
        Instruction {
            code: 0x06,
            jt: 0,
            jf: 0,
            k: RET_ERRNO | EACCES,
        },
        Instruction {
            code: 0x06,
            jt: 0,
            jf: 0,
            k: RET_ALLOW,
        },
    ];
    let mut program = Program {
        len: instructions.len() as u16,
        instructions: instructions.as_ptr(),
    };
    let child = fork().unwrap();
    if child == 0 {
        setuid(1000).unwrap();
        let (reader, writer) = dcpu32_user::pipe().unwrap();
        let thread = unsafe { dcpu32_user::pthread::create(filtered_worker, reader as _, false) }.unwrap();
        let pointer = core::ptr::from_mut(&mut program).cast();
        assert_eq!(ffi::seccomp(SET_MODE_FILTER, 0, pointer), -1);
        assert_eq!(
            unsafe { ffi::prctl(ctl::SET_NO_NEW_PRIVS as i32, 1u32, 0u32, 0u32, 0u32) },
            0
        );
        assert_eq!(
            unsafe { ffi::prctl(ctl::SET_NO_NEW_PRIVS as i32, 0u32, 0u32, 0u32, 0u32) },
            -1
        );
        assert_eq!(ffi::seccomp(SET_MODE_FILTER, FILTER_FLAG_TSYNC, pointer), 0);
        assert_eq!(unsafe { ffi::prctl(ctl::GET_SECCOMP as i32) }, 2);
        let now = time::clock_gettime(time::CLOCK_REALTIME).unwrap();
        assert_eq!(time::clock_settime(time::CLOCK_REALTIME, now), Err(EACCES));
        write(writer, &[1]).unwrap();
        assert_eq!(dcpu32_user::pthread::thread_join(thread), Ok(0));
        let next = fork().unwrap();
        if next == 0 {
            assert_eq!(
                unsafe { ffi::prctl(ctl::GET_NO_NEW_PRIVS as i32, 0u32, 0u32, 0u32, 0u32) },
                1
            );
            assert_eq!(time::clock_settime(time::CLOCK_REALTIME, now), Err(EACCES));
            exit(0);
        }
        assert_eq!(waitpid(next, 0), Ok((next, 0)));
        exit(0);
    }
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    assert_eq!(unsafe { ffi::prctl(ctl::GET_SECCOMP as i32) }, 0);
    let child = fork().unwrap();
    if child == 0 {
        instructions[2].k = RET_KILL_PROCESS;
        program.instructions = instructions.as_ptr();
        let (reader, writer) = dcpu32_user::pipe().unwrap();
        let thread = unsafe { dcpu32_user::pthread::create(filtered_worker, reader as _, false) }.unwrap();
        let pointer = core::ptr::from_mut(&mut program).cast();
        assert_eq!(ffi::seccomp(SET_MODE_FILTER, FILTER_FLAG_TSYNC, pointer), 0);
        write(writer, &[1]).unwrap();
        let _ = dcpu32_user::pthread::thread_join(thread);
        exit(1);
    }
    assert_eq!(waitpid(child, 0), Ok((child, dcpu32_os_abi::signal::SIGSYS)));
    let mut action = RET_KILL_THREAD;
    assert_eq!(ffi::seccomp(GET_ACTION_AVAIL, 0, core::ptr::from_mut(&mut action).cast()), 0);
    instructions[2].k = RET_KILL_THREAD;
    program.instructions = instructions.as_ptr();
    let child = fork().unwrap();
    if child == 0 {
        // The parent thread must survive and the killed worker's private
        // descriptor table must release its reference to the pipe writer.
        let (reader, writer) = dcpu32_user::pipe().unwrap();
        dcpu32_user::fcntl(reader, dcpu32_user::F_SETFL, dcpu32_user::O_NONBLOCK).unwrap();
        let pointer = core::ptr::from_mut(&mut program).cast();
        let worker = unsafe { dcpu32_user::pthread::create(killed_worker, pointer, false) }.unwrap();
        assert_eq!(dcpu32_user::pthread::thread_join(worker), Ok(0));
        dcpu32_user::close(writer).unwrap();
        assert_eq!(dcpu32_user::read(reader, &mut [0]), Ok(0));
        let now = time::clock_gettime(time::CLOCK_REALTIME).unwrap();
        assert_eq!(ffi::seccomp(SET_MODE_FILTER, 0, pointer), 0);
        let _ = time::clock_settime(time::CLOCK_REALTIME, now);
        exit(1);
    }
    assert_eq!(waitpid(child, 0), Ok((child, dcpu32_os_abi::signal::SIGSYS)));
    for action in [RET_TRACE, RET_TRAP | 73] {
        let child = fork().unwrap();
        if child == 0 {
            use dcpu32_user::signal::{sigaction, SigAction, SIGSYS};
            sigaction(SIGSYS, Some(SigAction::with_info(caught, 0, 0))).unwrap();
            instructions[2].k = action;
            program.instructions = instructions.as_ptr();
            assert_eq!(ffi::seccomp(SET_MODE_FILTER, 0, core::ptr::from_mut(&mut program).cast()), 0);
            let now = time::clock_gettime(time::CLOCK_REALTIME).unwrap();
            assert_eq!(time::clock_settime(time::CLOCK_REALTIME, now), Err(dcpu32_user::ENOSYS));
            assert_eq!(TRAPS.load(core::sync::atomic::Ordering::Relaxed), u32::from(action != RET_TRACE));
            exit(0);
        }
        assert_eq!(waitpid(child, 0), Ok((child, 0)));
    }
    let child = fork().unwrap();
    if child == 0 {
        instructions[2].k = RET_LOG;
        program.instructions = instructions.as_ptr();
        assert_eq!(ffi::seccomp(SET_MODE_FILTER, 0, core::ptr::from_mut(&mut program).cast()), 0);
        let now = time::clock_gettime(time::CLOCK_REALTIME).unwrap();
        time::clock_settime(time::CLOCK_REALTIME, now).unwrap();
        exit(0);
    }
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    notifications(&mut instructions, &mut program);
    write(1, b"Linux seccomp ok\n").unwrap();
    0
}
