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
    write(1, b"Linux seccomp ok\n").unwrap();
    0
}
