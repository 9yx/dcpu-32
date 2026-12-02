#![no_std]
#![no_main]

use core::{ffi::CStr, panic::PanicInfo, ptr};
use dcpu32_guest::{Args, StartBlock};
use dcpu32_user::{
    self as os,
    signal::{sigaction, signal_bit, sigprocmask, SigAction, SIGUSR1, SIGUSR2, SIG_SETMASK},
    spawn::{
        ffi, posix_spawn, posix_spawnp, Attributes, FileActions, POSIX_SPAWN_RESETIDS,
        POSIX_SPAWN_SETPGROUP, POSIX_SPAWN_SETSID, POSIX_SPAWN_SETSIGDEF, POSIX_SPAWN_SETSIGMASK,
    },
    EBADF, EMFILE, FD_CLOEXEC, F_GETFD, O_CLOEXEC, O_CLOFORK, O_CREAT, O_DIRECTORY,
    O_RDONLY, O_TRUNC, O_WRONLY,
};

const EINVAL: u32 = 22;
const ARGS: &[&[u8]] = &[b"spawn-probe", b"rust child"];
const ENV: &[&[u8]] = &[b"PATH=/unusable"];
const EXE: &[u8] = b"/bin/spawn-probe";

extern "C" fn caught(_: i32) {
    os::exit(122)
}

extern "C" fn unexpected_fork_handler() {
    os::exit(123)
}

fn rust_child() {
    assert_eq!(os::getcwd(&mut [0; 16]).unwrap(), b"/tmp");
    assert_eq!(os::getpgrp().unwrap() as u32, os::getpid().unwrap());
    assert_eq!(os::geteuid(), os::getuid());
    assert_eq!(os::getegid(), os::getgid());
    assert_eq!(sigprocmask(SIG_SETMASK, None), Ok(signal_bit(SIGUSR2).unwrap()));
    assert!(sigaction(SIGUSR1, None).unwrap().is_default());
    assert!(sigaction(SIGUSR2, None).unwrap().is_default());
    assert_eq!(os::fcntl(3, F_GETFD, 0), Ok(0));
    assert_eq!(os::fcntl(5, F_GETFD, 0), Err(EBADF));
    assert_eq!(os::fcntl(6, F_GETFD, 0), Err(EBADF));
    assert_eq!(os::fcntl(7, F_GETFD, 0), Err(EBADF));
    assert_eq!(os::write(9, b"redirected\n"), Ok(11));
}

#[no_mangle]
unsafe extern "C" fn _start(block: *const StartBlock) -> ! {
    if let Some(block) = unsafe { block.as_ref() } {
        let args = unsafe { Args::from_start(block) }.unwrap();
        assert_eq!(unsafe { CStr::from_ptr(block.envp.read()) }.to_bytes(), b"PATH=/unusable");
        match args.get(1) {
            Some(b"rust child") => rust_child(),
            Some(b"c child") => {
                assert_eq!(os::getcwd(&mut [0; 16]).unwrap(), b"/tmp");
                assert_eq!(os::getsid(0).unwrap() as u32, os::getpid().unwrap());
            }
            Some(b"full table") => {
                assert_eq!(os::dup(4), Err(EMFILE));
            }
            _ => panic!(),
        }
    } else {
        parent();
    }
    os::exit(0)
}

#[track_caller]
fn check_status(child: i32, status: i32) {
    assert!(child > 0);
    assert_eq!(os::waitpid(child, 0), Ok((child, status << 8)));
}

fn parent() {
    let handler = Some(unexpected_fork_handler as unsafe extern "C" fn());
    assert_eq!(unsafe { os::ffi::pthread_atfork(handler, handler, handler) }, 0);
    let mut actions = FileActions::new();
    assert_eq!(actions.add_close(-1), Err(EBADF));
    assert_eq!(actions.add_dup2(3, 32), Err(EBADF));
    assert_eq!(os::open(b"/", O_RDONLY | O_DIRECTORY | O_CLOEXEC), Ok(3));
    assert_eq!(os::open(b"/tmp", O_RDONLY | O_DIRECTORY), Ok(4));
    assert_eq!(os::open(b"/", O_RDONLY | O_DIRECTORY | O_CLOFORK), Ok(5));
    assert_eq!(os::open(b"/", O_RDONLY | O_DIRECTORY | O_CLOEXEC), Ok(6));
    let mut name = *b"spawn-output";
    actions.add_chdir(b"/bin").unwrap();
    actions.add_fchdir(4).unwrap();
    actions.add_close(5).unwrap();
    actions.add_dup2(3, 3).unwrap();
    actions.add_open(7, b"/bin/spawn-probe", O_RDONLY | O_CLOEXEC, 0).unwrap();
    actions.add_open(8, &name, O_WRONLY | O_CREAT | O_TRUNC, 0o644).unwrap();
    actions.add_dup2(8, 9).unwrap();
    actions.add_close(8).unwrap();
    name.fill(b'-');

    let bit1 = signal_bit(SIGUSR1).unwrap();
    let bit2 = signal_bit(SIGUSR2).unwrap();
    sigaction(SIGUSR1, Some(SigAction::handler(caught, 0, 0))).unwrap();
    sigaction(SIGUSR2, Some(SigAction::IGNORE)).unwrap();
    sigprocmask(SIG_SETMASK, Some(bit1)).unwrap();
    os::setegid(42).unwrap();
    os::seteuid(1001).unwrap();
    let attrs = Attributes {
        flags: POSIX_SPAWN_RESETIDS | POSIX_SPAWN_SETPGROUP | POSIX_SPAWN_SETSIGDEF | POSIX_SPAWN_SETSIGMASK,
        group: 0,
        signal_default: bit2,
        signal_mask: bit2,
    };
    check_status(posix_spawnp(b"spawn-probe", Some(b"../missing:../bin"), Some(&actions), Some(&attrs), ARGS, ENV).unwrap(), 0);
    assert_eq!(os::getcwd(&mut [0; 16]).unwrap(), b"/");
    assert_eq!((os::geteuid(), os::getegid()), (Ok(1001), Ok(42)));
    assert_eq!(os::fcntl(3, F_GETFD, 0), Ok(FD_CLOEXEC as i32));
    assert_eq!(sigprocmask(SIG_SETMASK, None), Ok(bit1));
    assert!(sigaction(SIGUSR2, None).unwrap().is_ignored());
    let output = os::open(b"/tmp/spawn-output", O_RDONLY).unwrap();
    let mut bytes = [0; 16];
    assert_eq!(os::read(output, &mut bytes), Ok(11));
    assert_eq!(&bytes[..11], b"redirected\n");
    os::close(output).unwrap();

    check_status(posix_spawn(b"/missing", None, None, ARGS, ENV).unwrap(), 127);
    check_status(posix_spawnp(b"spawn-probe", Some(b"/invalid:/bin"), Some(&actions), Some(&attrs), ARGS, ENV).unwrap(), 127);
    let mut bad_action = FileActions::new();
    bad_action.add_dup2(31, 30).unwrap();
    check_status(posix_spawn(EXE, Some(&bad_action), None, ARGS, ENV).unwrap(), 127);
    let invalid_flags = Attributes { flags: POSIX_SPAWN_SETSID | POSIX_SPAWN_SETPGROUP, ..Default::default() };
    assert_eq!(posix_spawn(EXE, None, Some(&invalid_flags), ARGS, ENV), Err(EINVAL));

    unsafe { c_spawn() };
    // Fill the descriptor table with references to one 9P file.
    for fd in 7..32 {
        assert_eq!(os::dup(4), Ok(fd));
    }
    for fd in [3, 5, 6] {
        os::fcntl(fd, os::F_SETFD, 0).unwrap();
    }
    check_status(posix_spawn(EXE, None, None, &[b"spawn-probe", b"full table"], ENV).unwrap(), 0);

    assert_eq!(os::write(1, b"spawn ok\n"), Ok(9));
}

unsafe fn c_spawn() {
    let mut actions = core::mem::MaybeUninit::uninit();
    let mut attrs = core::mem::MaybeUninit::uninit();
    let mut child = 0;
    let mut caller_env = [c"PATH=../bin".as_ptr().cast_mut(), ptr::null_mut()];
    let argv = [c"spawn-probe".as_ptr(), c"c child".as_ptr(), ptr::null()];
    let envp = [c"PATH=/unusable".as_ptr(), ptr::null()];
    unsafe {
        ffi::environ = caller_env.as_mut_ptr();
        assert_eq!(ffi::posix_spawn_file_actions_init(actions.as_mut_ptr()), 0);
        assert_eq!(ffi::posix_spawnattr_init(attrs.as_mut_ptr()), 0);
        assert_eq!(ffi::posix_spawn_file_actions_addchdir(actions.as_mut_ptr(), c"/tmp".as_ptr()), 0);
        assert_eq!(ffi::posix_spawnattr_setflags(attrs.as_mut_ptr(), POSIX_SPAWN_SETSID as i16), 0);
        assert_eq!(ffi::posix_spawnp(&mut child, c"spawn-probe".as_ptr(), actions.as_ptr(),
                                    attrs.as_ptr(), argv.as_ptr(), envp.as_ptr()), 0);
        check_status(child, 0);

        let errno = os::ffi::__dcpu_errno_location();
        *errno = 99;
        assert_eq!(ffi::posix_spawn(&mut child, c"".as_ptr(), ptr::null(), ptr::null(),
                                   argv.as_ptr(), envp.as_ptr()), os::ENOENT as i32);
        assert_eq!(*errno, 99);
        assert_eq!(ffi::posix_spawnattr_destroy(attrs.as_mut_ptr()), 0);
        assert_eq!(ffi::posix_spawn_file_actions_destroy(actions.as_mut_ptr()), 0);
        ffi::environ = ptr::null_mut();
    }
}

#[panic_handler]
fn panic(info: &PanicInfo<'_>) -> ! {
    let mut text = *b"spawn probe assertion at line 000\n";
    if let Some(location) = info.location() {
        let line = location.line();
        text[30] = b'0' + (line / 100 % 10) as u8;
        text[31] = b'0' + (line / 10 % 10) as u8;
        text[32] = b'0' + (line % 10) as u8;
    }
    let _ = os::write(2, &text);
    os::exit(121)
}
