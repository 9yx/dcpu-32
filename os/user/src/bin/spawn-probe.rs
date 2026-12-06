#![no_std]
#![no_main]

use core::{ffi::CStr, panic::PanicInfo, ptr};
use dcpu32_guest::{Args, StartBlock};
use dcpu32_user::{
    self as os,
    process::{self, SchedParam, SCHED_FIFO, SCHED_OTHER, SCHED_RR, SCHED_SPORADIC},
    resource::{getrlimit, setrlimit, Rlimit, RLIMIT_NOFILE},
    signal::{sigaction, signal_bit, sigprocmask, SigAction, SIGUSR1, SIGUSR2, SIG_SETMASK},
    spawn::{
        ffi, posix_spawn, posix_spawnp, Attributes, FileActions, POSIX_SPAWN_RESETIDS,
        POSIX_SPAWN_SETSCHEDULER, POSIX_SPAWN_SETSCHEDPARAM, POSIX_SPAWN_SETPGROUP, POSIX_SPAWN_SETSID, POSIX_SPAWN_SETSIGDEF, POSIX_SPAWN_SETSIGMASK,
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
            Some(b"inherited fifo") => expect_schedule(SCHED_FIFO, 7),
            Some(b"changed priority") => expect_schedule(SCHED_FIFO, 11),
            Some(b"explicit rr") => expect_schedule(SCHED_RR, 15),
            Some(b"explicit sporadic") => {
                assert_eq!(process::scheduling(0), Ok((SCHED_SPORADIC, sporadic_params())));
            }
            Some(b"descriptor actions") => {
                assert_eq!(os::getcwd(&mut [0; 16]).unwrap(), b"/");
                assert_eq!(os::fcntl(19, F_GETFD, 0), Err(EBADF));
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
    assert_eq!(os::config::sysconf(os::config::SC_SPAWN), Ok(Some(202405)));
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
        ..Attributes::default()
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

    descriptor_actions();
    unsafe { c_spawn() };
    scheduling_spawn();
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

fn descriptor_actions() {
    let args = &[b"spawn-probe".as_slice(), b"descriptor actions".as_slice()];
    let original = getrlimit(RLIMIT_NOFILE).unwrap();
    setrlimit(RLIMIT_NOFILE, Rlimit { rlim_cur: 20, ..original }).unwrap();

    let mut actions = FileActions::new();
    assert_eq!(actions.add_open(20, b"/tmp", O_RDONLY, 0), Err(EBADF));
    assert_eq!(actions.add_dup2(20, 4), Err(EBADF));
    assert_eq!(actions.add_dup2(4, 20), Err(EBADF));
    assert_eq!(actions.add_fchdir(-1), Err(EBADF));
    actions.add_close(19).unwrap();
    check_status(posix_spawn(EXE, Some(&actions), None, args, ENV).unwrap(), 0);

    for fd in [20, i32::MAX] {
        let mut close = FileActions::new();
        assert_eq!(unsafe { ffi::posix_spawn_file_actions_addclose(&mut close, fd) }, 0);
        check_status(posix_spawn(EXE, Some(&close), None, args, ENV).unwrap(), 127);
        let mut chdir = FileActions::new();
        assert_eq!(unsafe { ffi::posix_spawn_file_actions_addfchdir(&mut chdir, fd) }, 0);
        check_status(posix_spawn(EXE, Some(&chdir), None, args, ENV).unwrap(), 127);
    }

    setrlimit(RLIMIT_NOFILE, original).unwrap();
}

fn expect_schedule(policy: i32, priority: i32) {
    assert_eq!(process::scheduling(0), Ok((policy, SchedParam::with_priority(priority))));
}

fn scheduling_spawn() {
    let params = SchedParam::with_priority;
    let mut attrs = Attributes {
        flags: POSIX_SPAWN_SETSCHEDULER,
        sched_policy: SCHED_RR,
        sched_param: params(15),
        ..Attributes::default()
    };
    let explicit = &[b"spawn-probe".as_slice(), b"explicit rr".as_slice()];
    check_status(posix_spawn(EXE, None, Some(&attrs), explicit, ENV).unwrap(), 127);

    os::seteuid(0).unwrap();
    // Check an invalid policy/parameter combination while we have permission.
    attrs.sched_param = params(0);
    check_status(posix_spawn(EXE, None, Some(&attrs), explicit, ENV).unwrap(), 127);
    attrs.sched_param = params(15);
    check_status(posix_spawn(EXE, None, Some(&attrs), explicit, ENV).unwrap(), 0);

    assert_eq!(process::set_scheduling(0, Some(SCHED_FIFO), params(7)), Ok(SCHED_OTHER));
    check_status(posix_spawn(EXE, None, None, &[b"spawn-probe", b"inherited fifo"], ENV).unwrap(), 0);
    attrs.flags = POSIX_SPAWN_SETSCHEDPARAM;
    attrs.sched_param = params(11);
    check_status(posix_spawn(EXE, None, Some(&attrs), &[b"spawn-probe", b"changed priority"], ENV).unwrap(), 0);
    attrs.flags |= POSIX_SPAWN_SETSCHEDULER;
    attrs.sched_param = params(15);
    check_status(posix_spawn(EXE, None, Some(&attrs), explicit, ENV).unwrap(), 0);
    expect_schedule(SCHED_FIFO, 7);
    assert_eq!(process::set_scheduling(0, Some(SCHED_OTHER), params(0)), Ok(SCHED_FIFO));
    sporadic_c_api();
    os::seteuid(1001).unwrap();
}

fn sporadic_params() -> SchedParam {
    use os::stat::Timespec;
    SchedParam {
        sched_priority: 10,
        sched_ss_low_priority: 2,
        sched_ss_repl_period: Timespec::new(0, 20_000_000),
        sched_ss_init_budget: Timespec::new(0, 2_000_000),
        sched_ss_max_repl: 2,
    }
}

fn sporadic_c_api() {
    extern "C" {
        fn sched_get_priority_min(policy: i32) -> i32;
        fn sched_get_priority_max(policy: i32) -> i32;
        fn sched_getparam(pid: i32, params: *mut SchedParam) -> i32;
        fn sched_setparam(pid: i32, params: *const SchedParam) -> i32;
        fn sched_setscheduler(pid: i32, policy: i32, params: *const SchedParam) -> i32;
        fn pthread_getschedparam(thread: u32, policy: *mut i32, params: *mut SchedParam) -> i32;
        fn pthread_setschedparam(thread: u32, policy: i32, params: *const SchedParam) -> i32;
        fn pthread_setschedprio(thread: u32, priority: i32) -> i32;
    }

    let params = sporadic_params();
    let mut actual = SchedParam::default();
    let mut policy = -1;
    let mut attrs = core::mem::MaybeUninit::uninit();
    unsafe {
        // Existing FIFO callers may leave every new field uninitialized.
        let mut fifo = core::mem::MaybeUninit::<SchedParam>::uninit();
        core::ptr::addr_of_mut!((*fifo.as_mut_ptr()).sched_priority).write(7);
        assert_eq!(sched_setscheduler(0, SCHED_FIFO, fifo.as_ptr()), SCHED_OTHER);
        assert_eq!(sched_getparam(0, &mut actual), 0);
        assert_eq!(actual, SchedParam::with_priority(7));

        assert_eq!(sched_get_priority_min(SCHED_SPORADIC), 1);
        assert_eq!(sched_get_priority_max(SCHED_SPORADIC), 32);
        assert_eq!(sched_setscheduler(0, SCHED_SPORADIC, &params), SCHED_FIFO);
        assert_eq!(sched_getparam(0, &mut actual), 0);
        assert_eq!(actual, params);
        let mut changed = params;
        changed.sched_ss_max_repl = 3;
        assert_eq!(sched_setparam(0, &changed), 0);
        let thread = os::ffi::pthread_self();
        assert_eq!(pthread_getschedparam(thread, &mut policy, &mut actual), 0);
        assert_eq!((policy, actual), (SCHED_SPORADIC, changed));
        assert_eq!(pthread_setschedprio(thread, 11), 0);
        changed.sched_priority = 11;
        assert_eq!(pthread_getschedparam(thread, &mut policy, &mut actual), 0);
        assert_eq!(actual, changed);
        assert_eq!(pthread_setschedparam(thread, SCHED_OTHER, &SchedParam::default()), 0);
        assert_eq!(pthread_setschedparam(thread, SCHED_SPORADIC, &params), 0);
        assert_eq!(pthread_getschedparam(thread, &mut policy, &mut actual), 0);
        assert_eq!((policy, actual), (SCHED_SPORADIC, params));
        assert_eq!(sched_setscheduler(0, SCHED_OTHER, &SchedParam::default()), SCHED_SPORADIC);

        assert_eq!(ffi::posix_spawnattr_init(attrs.as_mut_ptr()), 0);
        assert_eq!(ffi::posix_spawnattr_setschedpolicy(attrs.as_mut_ptr(), SCHED_SPORADIC), 0);
        assert_eq!(ffi::posix_spawnattr_setschedparam(attrs.as_mut_ptr(), &params), 0);
        assert_eq!(ffi::posix_spawnattr_getschedparam(attrs.as_ptr(), &mut actual), 0);
        assert_eq!(actual, params);
        assert_eq!(ffi::posix_spawnattr_setflags(attrs.as_mut_ptr(), POSIX_SPAWN_SETSCHEDULER as i16), 0);
        let argv = [c"spawn-probe".as_ptr(), c"explicit sporadic".as_ptr(), ptr::null()];
        let envp = [c"PATH=/unusable".as_ptr(), ptr::null()];
        let mut child = 0;
        assert_eq!(ffi::posix_spawn(&mut child, c"/bin/spawn-probe".as_ptr(), ptr::null(),
                   attrs.as_ptr(), argv.as_ptr(), envp.as_ptr()), 0);
        check_status(child, 0);
        assert_eq!(ffi::posix_spawnattr_destroy(attrs.as_mut_ptr()), 0);
    }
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
        let mut policy = -1;
        let mut param = SchedParam::with_priority(-1);
        assert_eq!(ffi::posix_spawnattr_setschedpolicy(attrs.as_mut_ptr(), -1), EINVAL as i32);
        assert_eq!(ffi::posix_spawnattr_setschedpolicy(attrs.as_mut_ptr(), SCHED_OTHER), 0);
        assert_eq!(ffi::posix_spawnattr_getschedpolicy(attrs.as_ptr(), &mut policy), 0);
        assert_eq!(policy, SCHED_OTHER);
        assert_eq!(ffi::posix_spawnattr_setschedparam(attrs.as_mut_ptr(), &param), EINVAL as i32);
        param.sched_priority = 0;
        assert_eq!(ffi::posix_spawnattr_setschedparam(attrs.as_mut_ptr(), &param), 0);
        param.sched_priority = -1;
        assert_eq!(ffi::posix_spawnattr_getschedparam(attrs.as_ptr(), &mut param), 0);
        assert_eq!(param.sched_priority, 0);
        let flags = (POSIX_SPAWN_SETSID | POSIX_SPAWN_SETSCHEDULER) as i16;
        assert_eq!(ffi::posix_spawnattr_setflags(attrs.as_mut_ptr(), flags), 0);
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
