#![no_std]
#![no_main]

use core::{ffi::CStr, panic::PanicInfo, ptr::addr_of_mut};
use dcpu32_guest::{Args, StartBlock};
use dcpu32_user::resource::{getrlimit, Rlimit, RLIMIT_CPU, RLIMIT_NOFILE};
use dcpu32_user::signal::{
    sigaction, signal_bit, sigpending, sigprocmask, SigAction, SIGUSR1, SIGUSR2, SIG_SETMASK,
};
use dcpu32_user::{
    execve, exit, fcntl, fexecve, ffi, fork, fstat, getcwd, getegid, geteuid, getgid, getgroups,
    getpid, getuid, read, setegid, seteuid, waitpid, write, EBADF, EPERM, FD_CLOEXEC, FD_CLOFORK,
    F_GETFD, F_SETFD,
};

static mut NEW_IMAGE_DATA: u32 = 0;

#[no_mangle]
unsafe extern "C" fn _start(block: *const StartBlock) -> ! {
    assert_eq!(unsafe { ffi::__dcpu_errno_location().read() }, 0);
    assert!(!block.is_null());
    let block = unsafe { &*block };
    let args = unsafe { Args::from_start(block) }.unwrap();
    assert_eq!(getrlimit(RLIMIT_NOFILE), Ok(Rlimit { rlim_cur: 8, rlim_max: 24 }));
    assert_eq!(getrlimit(RLIMIT_CPU), Ok(Rlimit { rlim_cur: 20, rlim_max: 30 }));
    assert_eq!(unsafe { block.argv.add(args.len()).read() }, core::ptr::null());
    let stage = unsafe { CStr::from_ptr(block.envp.read()) }.to_bytes();
    let pid_index = if stage == b"STAGE=one" { 2 } else { 1 };
    let pid_env = unsafe { CStr::from_ptr(block.envp.add(pid_index).read()) }.to_bytes();
    let pid_text = core::str::from_utf8(pid_env.strip_prefix(b"PID=").unwrap()).unwrap();
    assert_eq!(getpid(), Ok(u32::from_str_radix(pid_text, 16).unwrap()));
    let mut statuses = [dcpu32_user::process::ProcessStatus::EMPTY; dcpu32_user::process::MAX_TASKS];
    let status_count = dcpu32_user::process::snapshot(&mut statuses).unwrap();
    let pid = getpid().unwrap();
    let status = statuses[..status_count].iter().find(|row| row.pid == pid).unwrap();
    assert_eq!((status.uid, status.euid, status.gid, status.egid),
               (getuid().unwrap(), geteuid().unwrap(), getgid().unwrap(), getegid().unwrap()));
    assert!(status.command.starts_with(args.get(0).unwrap()));
    unsafe { ffi::environ = block.envp.cast_mut().cast() };
    let name = c"STAGE".as_ptr();
    let value = unsafe { ffi::getenv(name) };
    assert!(!value.is_null());
    assert_eq!(unsafe { CStr::from_ptr(value) }.to_bytes(), &stage[6..]);
    if stage == b"STAGE=normal" {
        assert_eq!((getuid(), geteuid(), getgid(), getegid()), (Ok(1001), Ok(1001), Ok(42), Ok(42)));
        assert_eq!(unsafe { ffi::secure_getenv(name) }, value);
        assert_eq!(write(1, b"exec argv and envp ok\n"), Ok(22));
        exit(37);
    }
    let (uid, gid) = match stage {
        b"STAGE=one" => (2001, 2002),
        b"STAGE=two" => (3001, 3002),
        _ => panic!(),
    };
    assert!(sigaction(SIGUSR2, None).unwrap().is_ignored());
    assert_eq!((getuid(), geteuid(), getgid(), getegid()), (Ok(1001), Ok(uid), Ok(42), Ok(gid)));
    let mut groups = [0; 2];
    assert_eq!(getgroups(&mut groups), Ok(2));
    assert_eq!(groups, [44, 45]);
    seteuid(1001).unwrap();
    setegid(42).unwrap();
    if stage == b"STAGE=one" {
        // The child has no cached reply. Its first lookup must use the
        // startup state inherited from this image, despite matching live IDs.
        let child = fork().unwrap();
        if child == 0 {
            assert!(unsafe { ffi::secure_getenv(name) }.is_null());
            exit(0);
        }
        assert_eq!(waitpid(child, 0), Ok((child, 0)));
    }
    unsafe { ffi::__dcpu_errno_location().write(77) };
    assert!(unsafe { ffi::secure_getenv(name) }.is_null());
    assert_eq!(unsafe { ffi::__dcpu_errno_location().read() }, 77);
    seteuid(uid).unwrap();
    assert_eq!(seteuid(0), Err(EPERM));
    setegid(gid).unwrap();
    assert_eq!(getcwd(&mut [0; 10]).unwrap(), b"/programs");
    assert_eq!(fcntl(3, F_GETFD, 0), Ok(FD_CLOFORK as i32));
    let marker = addr_of_mut!(NEW_IMAGE_DATA);
    assert_eq!(unsafe { marker.read_volatile() }, 0);
    unsafe { marker.write_volatile(81) };

    let mut byte = [0];
    assert_eq!(read(4, &mut byte), Err(EBADF));
    if stage == b"STAGE=one" {
        let bit = signal_bit(SIGUSR1).unwrap();
        assert!(sigaction(SIGUSR1, None).unwrap().is_default());
        assert_eq!(sigpending(), Ok(bit));
        assert_eq!(sigprocmask(SIG_SETMASK, None), Ok(bit));
        sigaction(SIGUSR1, Some(SigAction::IGNORE)).unwrap();
        sigprocmask(SIG_SETMASK, Some(0)).unwrap();
        assert_eq!(args.len(), 3);
        assert_eq!(args.get(0), Some(&b"program name"[..]));
        assert_eq!(args.get(1), Some(&b""[..]));
        assert_eq!(args.get(2), Some(&b"first"[..]));
        assert_eq!(unsafe { CStr::from_ptr(block.envp.add(1).read()) }.to_bytes(), b"BYTE=\xff");
        assert!(unsafe { block.envp.add(3).read() }.is_null());
        assert_eq!(read(3, &mut byte), Ok(1));
        assert_eq!(&byte, b"B");
        assert_eq!(fstat(5).unwrap().st_nlink, 0);
        assert_eq!(fcntl(5, F_SETFD, FD_CLOEXEC), Ok(0));
        let _ = fexecve(5, &[b"second", &[b'z'; 3072]], &[b"STAGE=two", pid_env]);
        exit(122);
    }

    assert_eq!(stage, b"STAGE=two");
    assert!((1..=60).contains(&dcpu32_user::time::alarm(0)));
    assert!(sigaction(SIGUSR1, None).unwrap().is_ignored());
    assert_eq!(sigpending(), Ok(0));
    assert_eq!(seteuid(2001), Err(EPERM));
    assert_eq!(setegid(2002), Err(EPERM));
    assert!(unsafe { block.envp.add(2).read() }.is_null());
    assert_eq!(args.len(), 2);
    assert_eq!(args.get(0), Some(&b"second"[..]));
    assert_eq!(args.get(1), Some(&[b'z'; 3072][..]));
    assert_eq!(fstat(5), Err(EBADF));
    assert_eq!(read(3, &mut byte), Ok(1));
    assert_eq!(&byte, b"C");
    seteuid(1001).unwrap();
    setegid(42).unwrap();
    let _ = execve(b"./normal-program", &[b"normal"], &[b"STAGE=normal", pid_env]);
    exit(123);
}

#[panic_handler]
fn panic(_: &PanicInfo<'_>) -> ! {
    exit(127);
}
