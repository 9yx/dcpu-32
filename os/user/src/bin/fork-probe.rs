#![no_std]
#![no_main]

use core::ptr::addr_of_mut;
use dcpu32_os_abi::{WCONTINUED, WNOHANG, WUNTRACED};
use dcpu32_user::signal::{
    kill, raise, sigaction, signal_bit, sigpending, sigprocmask, SigAction, SA_NOCLDSTOP,
    SA_NOCLDWAIT, SIGCHLD, SIGCONT, SIGHUP, SIGKILL, SIGSTOP, SIGUSR1,
    SIGUSR2, SIG_BLOCK, SIG_SETMASK, SIG_UNBLOCK,
};
use dcpu32_user::{
    close, exit, ffi, fork, getpgid, getpgrp, getpid, getppid, getsid, open, pipe, read, setpgid,
    seteuid, setsid, setuid, waitpid, write, EAGAIN, EBADF, EPERM, ESRCH, O_RDONLY,
};

#[path = "probes/message_queues.rs"]
mod message_queues;
#[path = "probes/semaphore_sets.rs"]
mod semaphore_sets;
#[path = "probes/named_queues.rs"]
mod named_queues;

dcpu32_user::entry!(run);

static mut PRIVATE: u32 = 0;
static mut DELIVERIES: u32 = 0;
static mut CHILD_NOTICES: u32 = 0;
static mut HANDLER_CHILD: i32 = -1;
static mut FORK_ORDER: u32 = 0;

extern "C" fn count_signal(number: i32) {
    assert_eq!(number, SIGUSR1);
    let visits = addr_of_mut!(DELIVERIES);
    let count = unsafe { visits.read_volatile() };
    unsafe { visits.write_volatile(count + 1) };
    if count == 0 {
        let bit = signal_bit(number).unwrap();
        assert_eq!(sigprocmask(SIG_SETMASK, None), Ok(bit));
        raise(number).unwrap();
        assert_eq!(sigpending(), Ok(bit));
    }
}

extern "C" fn fork_in_handler(number: i32) {
    assert_eq!(number, SIGUSR2);
    let pid = ffi::_Fork();
    unsafe { addr_of_mut!(HANDLER_CHILD).write_volatile(pid) };
}

fn check_signals() {
    const EINVAL: u32 = 22;
    let bit = signal_bit(SIGUSR1).unwrap();
    assert!(sigaction(SIGUSR1, Some(SigAction::handler(count_signal, 0, 0))).unwrap().is_default());
    assert_eq!(sigprocmask(SIG_BLOCK, Some(bit)), Ok(0));
    raise(SIGUSR1).unwrap();
    raise(SIGUSR1).unwrap();
    assert_eq!(sigpending(), Ok(bit));
    assert_eq!(unsafe { addr_of_mut!(DELIVERIES).read_volatile() }, 0);
    let child = fork().unwrap();
    if child == 0 {
        assert_eq!(sigprocmask(SIG_SETMASK, None), Ok(bit));
        assert_eq!(sigpending(), Ok(0));
        exit(33);
    }
    assert_eq!(waitpid(child, 0), Ok((child, 33 << 8)));
    assert_eq!(sigprocmask(SIG_UNBLOCK, Some(bit)), Ok(bit));
    assert_eq!(unsafe { addr_of_mut!(DELIVERIES).read_volatile() }, 2);
    assert_eq!(sigpending(), Ok(0));
    assert_eq!(sigprocmask(SIG_SETMASK, None), Ok(0));
    assert_eq!(sigaction(SIGKILL, Some(SigAction::IGNORE)).err(), Some(EINVAL));

    sigaction(SIGUSR2, Some(SigAction::handler(fork_in_handler, 0, 0))).unwrap();
    raise(SIGUSR2).unwrap();
    let child = unsafe { addr_of_mut!(HANDLER_CHILD).read_volatile() };
    assert!(child >= 0);
    assert_eq!(sigprocmask(SIG_SETMASK, None), Ok(0));
    if child == 0 {
        assert_eq!(getppid(), Ok(1));
        raise(SIGKILL).unwrap();
        exit(99);
    }
    assert_eq!(waitpid(child, 0), Ok((child, SIGKILL)));
}

fn check_kill() {
    use dcpu32_user::{signal::killpg, EINVAL};

    let (ready, announce) = pipe().unwrap();
    let (release, resume) = pipe().unwrap();
    let bit = signal_bit(SIGUSR1).unwrap();
    let child = fork().unwrap();
    if child == 0 {
        close(ready).unwrap();
        close(resume).unwrap();
        seteuid(1000).unwrap();
        assert_eq!(kill(1, 0), Ok(())); // The sender's real UID still matches.
        seteuid(0).unwrap();
        setuid(1000).unwrap();
        assert_eq!(kill(1, 0), Err(EPERM));
        assert_eq!(kill(0, 0), Ok(()));
        assert_eq!(kill(-1, 0), Ok(()));
        setpgid(0, 0).unwrap();
        sigprocmask(SIG_BLOCK, Some(bit | signal_bit(SIGUSR2).unwrap())).unwrap();
        let member = fork().unwrap();
        assert_eq!(write(announce, b"x"), Ok(1));
        assert_eq!(read(release, &mut [0; 1]), Ok(1));
        assert_eq!(sigpending(), Ok(bit));
        if member == 0 {
            exit(35);
        }
        assert_eq!(waitpid(member, 0), Ok((member, 35 << 8)));
        exit(34);
    }
    close(announce).unwrap();
    close(release).unwrap();
    for _ in 0..2 {
        assert_eq!(read(ready, &mut [0; 1]), Ok(1));
    }
    assert_eq!(getpgid(child), Ok(child));
    assert_eq!(kill(child, 0), Ok(()));
    assert_eq!(kill(child, -1), Err(22));
    assert_eq!(kill(2, 0), Err(ESRCH));
    assert_eq!(killpg(child, 0), Ok(()));
    assert_eq!(killpg(child, -1), Err(EINVAL));
    for invalid in [i32::MIN, -child, 0, 1] {
        assert_eq!(ffi::killpg(invalid, SIGUSR2), -1);
        assert_eq!(unsafe { ffi::__dcpu_errno_location().read() }, EINVAL as i32);
    }
    assert_eq!(ffi::killpg(child, SIGUSR1), 0);
    assert_eq!(sigpending(), Ok(0));
    assert_eq!(write(resume, b"xx"), Ok(2));
    assert_eq!(waitpid(child, 0), Ok((child, 34 << 8)));
    assert_eq!(kill(child, 0), Err(ESRCH));
    assert_eq!(killpg(child, 0), Err(ESRCH));
    close(ready).unwrap();
    close(resume).unwrap();
}

fn check_stop_continue() {
    let stopped = (SIGSTOP << 8) | 0x7f;
    let bit = signal_bit(SIGCONT).unwrap();
    let (input, output) = pipe().unwrap();
    let child = fork().unwrap();
    if child == 0 {
        close(output).unwrap();
        let stop_bit = signal_bit(SIGSTOP).unwrap();
        assert_eq!(sigaction(SIGSTOP, Some(SigAction::IGNORE)).err(), Some(22));
        assert_eq!(sigprocmask(SIG_BLOCK, Some(bit | stop_bit)), Ok(0));
        assert_eq!(sigprocmask(SIG_SETMASK, None), Ok(bit));
        raise(SIGSTOP).unwrap();
        assert_eq!(sigpending(), Ok(bit));
        sigprocmask(SIG_UNBLOCK, Some(bit)).unwrap();
        assert_eq!(sigpending(), Ok(0));
        assert_eq!(read(input, &mut [0]), Ok(1));
        sigaction(SIGCONT, Some(SigAction::IGNORE)).unwrap();
        // Continue is still effective with an ignored disposition.
        raise(SIGSTOP).unwrap();
        raise(SIGSTOP).unwrap();
        exit(91);
    }
    close(input).unwrap();
    assert_eq!(waitpid(child, WUNTRACED), Ok((child, stopped)));
    kill(child, SIGSTOP).unwrap();
    assert_eq!(waitpid(child, WUNTRACED | WNOHANG), Ok((0, 0)));
    kill(child, SIGCONT).unwrap();
    assert_eq!(waitpid(child, WCONTINUED), Ok((child, 0xffff)));
    assert_eq!(waitpid(child, WCONTINUED | WNOHANG), Ok((0, 0)));
    assert_eq!(write(output, b"x"), Ok(1));
    assert_eq!(waitpid(child, WUNTRACED), Ok((child, stopped)));
    kill(child, SIGCONT).unwrap();
    assert_eq!(waitpid(child, WUNTRACED), Ok((child, stopped)));
    kill(child, SIGKILL).unwrap();
    assert_eq!(waitpid(child, 0), Ok((child, SIGKILL)));
    close(output).unwrap();
}

fn check_orphaned_job() {
    let parent = fork().unwrap();
    if parent == 0 {
        let job = fork().unwrap();
        if job == 0 {
            setpgid(0, 0).unwrap();
            let signals = signal_bit(SIGHUP).unwrap() | signal_bit(SIGCONT).unwrap();
            sigprocmask(SIG_BLOCK, Some(signals)).unwrap();
            raise(SIGSTOP).unwrap();
            assert_eq!(getppid(), Ok(1));
            assert_eq!(sigpending(), Ok(signals));
            sigprocmask(SIG_UNBLOCK, Some(signals)).unwrap();
            exit(99);
        }
        assert_eq!(waitpid(job, WUNTRACED), Ok((job, SIGSTOP << 8 | 0x7f)));
        exit(32);
    }
    assert_eq!(waitpid(parent, 0), Ok((parent, 32 << 8)));
    let (adopted, status) = waitpid(-1, 0).unwrap();
    assert!(adopted > 1);
    assert_eq!(status, SIGHUP);
}

extern "C" fn child_notice(number: i32) {
    assert_eq!(number, SIGCHLD);
    let visits = addr_of_mut!(CHILD_NOTICES);
    unsafe { visits.write_volatile(visits.read_volatile() + 1) };
}

fn check_child_signals() {
    const ECHILD: u32 = 10;
    let notices = addr_of_mut!(CHILD_NOTICES);
    sigaction(SIGCHLD, Some(SigAction::handler(child_notice, 0, SA_NOCLDSTOP))).unwrap();
    let child = fork().unwrap();
    if child == 0 {
        raise(SIGSTOP).unwrap();
        exit(23);
    }
    assert_eq!(waitpid(child, WUNTRACED), Ok((child, (SIGSTOP << 8) | 0x7f)));
    assert_eq!(unsafe { notices.read_volatile() }, 0);
    kill(child, SIGCONT).unwrap();
    assert_eq!(waitpid(child, 0), Ok((child, 23 << 8)));
    assert_eq!(unsafe { notices.read_volatile() }, 1);

    for action in [SigAction::handler(child_notice, 0, SA_NOCLDWAIT), SigAction::IGNORE] {
        sigaction(SIGCHLD, Some(action)).unwrap();
        let child = fork().unwrap();
        if child == 0 {
            exit(24);
        }
        assert_eq!(waitpid(child, 0), Err(ECHILD));
        assert_eq!(kill(child, 0), Err(ESRCH));
        assert_eq!(unsafe { notices.read_volatile() }, 1);
    }
    sigaction(SIGCHLD, Some(SigAction::DEFAULT)).unwrap();
}

fn check_waitid() {
    use dcpu32_user::signal::{SigInfo, CLD_CONTINUED, CLD_EXITED, CLD_KILLED, CLD_STOPPED};
    use dcpu32_user::{ffi, waitid, WaitInfo, EINVAL, P_ALL, P_PGID, P_PID, WEXITED, WNOWAIT, WSTOPPED};

    const ECHILD: u32 = 10;
    const UID: u32 = 1011;
    const STATUS: i32 = -300;

    let (input, output) = pipe().unwrap();
    let child = fork().unwrap();
    if child == 0 {
        close(output).unwrap();
        setuid(UID).unwrap();
        raise(SIGSTOP).unwrap();
        assert_eq!(read(input, &mut [0; 1]), Ok(1));
        exit(STATUS);
    }
    close(input).unwrap();
    let id = child as u32;
    setpgid(child, child).unwrap();
    assert_eq!(waitid(P_PID, id, WNOHANG), Err(EINVAL));
    assert_eq!(waitid(P_PGID, 0, WEXITED), Err(EINVAL));
    let stopped = WaitInfo { pid: child, code: CLD_STOPPED, status: SIGSTOP, uid: UID };
    assert_eq!(waitid(P_PID, id, WSTOPPED | WNOWAIT), Ok(Some(stopped)));
    assert_eq!(waitid(P_PGID, id, WSTOPPED | WNOWAIT), Ok(Some(stopped)));
    assert_eq!(waitid(P_PID, id, WEXITED | WNOHANG), Ok(None));
    assert_eq!(waitpid(child, WUNTRACED), Ok((child, (SIGSTOP << 8) | 0x7f)));
    assert_eq!(waitid(P_PID, id, WSTOPPED | WNOHANG), Ok(None));

    let mut info = SigInfo { si_signo: -1, si_pid: -1, ..SigInfo::EMPTY };
    assert_eq!(unsafe { ffi::waitid(P_PID, id, &mut info, (WEXITED | WNOHANG) as i32) }, 0);
    assert_eq!((info.si_signo, info.si_pid), (0, 0));

    kill(child, SIGCONT).unwrap();
    let continued = WaitInfo { pid: child, code: CLD_CONTINUED, status: SIGCONT, uid: UID };
    assert_eq!(waitid(P_PID, id, WCONTINUED), Ok(Some(continued)));
    assert_eq!(write(output, b"x"), Ok(1));
    close(output).unwrap();
    let exited = WaitInfo { pid: child, code: CLD_EXITED, status: STATUS, uid: UID };
    assert_eq!(waitid(P_ALL, u32::MAX, WEXITED | WNOWAIT), Ok(Some(exited)));
    assert_eq!(unsafe { ffi::waitid(P_PID, id, &mut info, (WEXITED | WNOWAIT) as i32) }, 0);
    assert_eq!((info.si_signo, info.si_code, info.si_status), (SIGCHLD, CLD_EXITED as i32, STATUS));
    assert_eq!((info.si_pid, info.si_uid), (child, UID));
    assert_eq!(waitpid(child, 0), Ok((child, (STATUS & 0xff) << 8)));
    assert_eq!(waitid(P_PID, id, WEXITED), Err(ECHILD));

    let killed = fork().unwrap();
    if killed == 0 {
        raise(SIGSTOP).unwrap();
        exit(99);
    }
    kill(killed, SIGKILL).unwrap();
    assert_eq!(waitid(P_PID, killed as u32, WEXITED).unwrap().map(|event| (event.pid, event.code, event.status)),
        Some((killed, CLD_KILLED, SIGKILL)));
    assert_eq!(waitpid(killed, 0), Err(ECHILD));
}

fn check_groups() {
    const ECHILD: u32 = 10;
    assert_eq!((getpgrp(), getsid(0), getppid()), (Ok(1), Ok(1), Ok(0)));
    assert_eq!(setsid(), Err(EPERM));
    let (input, output) = pipe().unwrap();
    let group = fork().unwrap();
    if group == 0 {
        close(output).unwrap();
        assert_eq!(read(input, &mut [0; 1]), Ok(1));
        assert_eq!(getppid(), Ok(1));
        assert_eq!(getpgrp(), Ok(getpid().unwrap() as i32));
        assert_eq!(getsid(0), Ok(1));
        assert_eq!(setsid(), Err(EPERM));
        exit(31);
    }
    close(input).unwrap();
    assert_eq!(setpgid(group, 0), Ok(()));
    assert_eq!(getpgid(group), Ok(group));
    assert_eq!(waitpid(0, WNOHANG), Err(ECHILD));
    assert_eq!(waitpid(-group, WNOHANG), Ok((0, 0)));
    assert_eq!(write(output, b"x"), Ok(1));
    close(output).unwrap();
    assert_eq!(waitpid(-group, 0), Ok((group, 31 << 8)));
    assert_eq!(getpgid(group), Err(ESRCH));

    let session = fork().unwrap();
    if session == 0 {
        let pid = getpid().unwrap() as i32;
        assert_eq!(setsid(), Ok(pid));
        assert_eq!((getpgid(0), getsid(0)), (Ok(pid), Ok(pid)));
        assert_eq!(setpgid(0, 1), Err(EPERM));
        exit(32);
    }
    assert_eq!(waitpid(session, 0), Ok((session, 32 << 8)));
}

extern "C" fn record<const DIGIT: u32>() {
    let order = addr_of_mut!(FORK_ORDER);
    unsafe { order.write_volatile(order.read_volatile() * 10 + DIGIT) };
}

extern "C" fn parent_after_failure() {
    record::<2>();
    unsafe { ffi::__dcpu_errno_location().write(EBADF as i32) };
}

fn check_atfork() {
    // Keep registrations in a subprocess so later probes start clean.
    let process = fork().unwrap();
    if process != 0 {
        assert_eq!(waitpid(process, 0), Ok((process, 0)));
        return;
    }

    let order = addr_of_mut!(FORK_ORDER);
    let errno = ffi::__dcpu_errno_location();
    unsafe {
        errno.write(EBADF as i32);
        assert_eq!(ffi::pthread_atfork(None, None, None), 0);
        assert_eq!(ffi::pthread_atfork(Some(record::<1>), Some(record::<3>), Some(record::<5>)), 0);
        assert_eq!(ffi::pthread_atfork(Some(record::<2>), Some(record::<4>), Some(record::<6>)), 0);
        assert_eq!(errno.read(), EBADF as i32);
    }

    let raw = ffi::_Fork();
    assert!(raw >= 0);
    assert_eq!(unsafe { order.read_volatile() }, 0);
    if raw == 0 {
        exit(0);
    }
    assert_eq!(waitpid(raw, 0), Ok((raw, 0)));

    let child = ffi::fork();
    assert!(child >= 0);
    if child == 0 {
        assert_eq!(unsafe { order.read_volatile() }, 2156);
        exit(0);
    }
    assert_eq!(unsafe { order.read_volatile() }, 2134);
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    exit(0)
}

fn check_process_limit() {
    use dcpu32_user::config::{sysconf, SC_CHILD_MAX};

    setuid(2718).unwrap();
    let limit = sysconf(SC_CHILD_MAX).unwrap().unwrap() as usize;
    assert_eq!(limit, 25);
    let (input, output) = pipe().unwrap();
    let mut children = [0; 24];
    for pid in &mut children {
        let child = fork().unwrap();
        if child == 0 {
            close(output).unwrap();
            assert_eq!(dcpu32_user::getuid(), Ok(2718));
            assert_eq!(read(input, &mut [0]), Ok(1));
            exit(0);
        }
        *pid = child;
    }
    assert_eq!(fork(), Err(EAGAIN));
    unsafe {
        let order = addr_of_mut!(FORK_ORDER);
        assert_eq!(ffi::pthread_atfork(Some(record::<1>), Some(parent_after_failure), Some(record::<3>)), 0);
        assert_eq!(ffi::fork(), -1);
        assert_eq!(ffi::__dcpu_errno_location().read(), EAGAIN as i32);
        assert_eq!(order.read_volatile(), 12);
    }
    close(input).unwrap();
    assert_eq!(write(output, &[1; 24]), Ok(24));
    close(output).unwrap();
    for child in children {
        assert_eq!(waitpid(child, 0), Ok((child, 0)));
    }
    let recycled = fork().unwrap();
    if recycled == 0 {
        exit(0);
    }
    assert_eq!(waitpid(recycled, 0), Ok((recycled, 0)));
}

fn check_sched_yield() {
    use core::{ptr, sync::atomic::{AtomicU32, Ordering::SeqCst}};
    use dcpu32_user::{
        process::sched_yield,
        vm::{mmap, munmap, MAP_ANONYMOUS, MAP_SHARED, PAGE_SIZE, PROT_READ, PROT_WRITE},
    };

    let length = PAGE_SIZE as usize;
    let shared = unsafe {
        mmap(ptr::null_mut(), length, PROT_READ | PROT_WRITE, MAP_SHARED | MAP_ANONYMOUS, -1, 0)
    }.unwrap();
    let phase = unsafe { &*shared.cast::<AtomicU32>() };
    let child = fork().unwrap();
    if child == 0 {
        while phase.load(SeqCst) == 0 {
            sched_yield().unwrap();
        }
        phase.store(2, SeqCst);
        assert_eq!(ffi::sched_yield(), 0);
        exit(0);
    }

    assert_eq!(phase.load(SeqCst), 0);
    phase.store(1, SeqCst);
    assert_eq!(ffi::sched_yield(), 0);
    assert_eq!(phase.load(SeqCst), 2);
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    assert_eq!(sched_yield(), Ok(()));
    unsafe { munmap(shared, length) }.unwrap();
}

fn run() -> i32 {
    const ECHILD: u32 = 10;
    let private = addr_of_mut!(PRIVATE);
    unsafe { private.write_volatile(0x28) };
    let file = open(b"/fork-data", O_RDONLY).unwrap();
    assert_eq!(close(1), Ok(()));

    let errno = ffi::__dcpu_errno_location();
    assert_eq!(unsafe { errno.read() }, 0);
    unsafe { errno.write(17) };
    let mut byte = [0];
    let child = fork().unwrap();
    if child == 0 {
        assert_eq!(ffi::__dcpu_errno_location(), errno);
        assert_eq!(unsafe { errno.read() }, 17);
        unsafe { errno.write(77) };
        assert_eq!((getpgrp(), getsid(0), getppid()), (Ok(1), Ok(1), Ok(1)));
        assert_eq!(unsafe { private.read_volatile() }, 0x28);
        unsafe { private.write_volatile(0x73) };
        assert_eq!(write(1, b"closed"), Err(EBADF));
        assert_eq!(read(file, &mut byte), Ok(1));
        assert_eq!(&byte, b"A");
        assert_eq!(close(file), Ok(()));
        assert_eq!(read(0, &mut byte), Ok(1));
        assert_eq!(&byte, b"\n");
        exit(42);
    }

    assert_eq!(waitpid(0, WNOHANG), Ok((0, 0)));
    assert_eq!(waitpid(0, 0), Ok((child, 42 << 8)));
    assert_eq!(unsafe { errno.read() }, 17);
    assert_eq!(unsafe { private.read_volatile() }, 0x28);
    assert_eq!(waitpid(child, 0), Err(ECHILD));
    assert_eq!(read(file, &mut byte), Ok(1));
    assert_eq!(&byte, b"B");
    assert_eq!(close(file), Ok(()));

    unsafe { private.write_volatile(0x51) };
    let second = fork().unwrap();
    if second == 0 {
        assert_eq!(unsafe { private.read_volatile() }, 0x51);
        assert_ne!(getpid().unwrap(), child as u32);
        // The fault must be reported to the parent through waitpid.
        unsafe { (0xffff_3000 as *mut u32).write_volatile(1) };
        exit(99);
    }
    assert_ne!(child, second);
    assert_eq!(waitpid(child, WNOHANG), Err(ECHILD));
    assert_eq!(waitpid(-1, 0), Ok((second, 11)));
    assert_eq!(waitpid(-1, WNOHANG), Err(ECHILD));
    check_sched_yield();
    check_groups();
    check_signals();
    check_kill();
    check_stop_continue();
    check_orphaned_job();
    check_child_signals();
    check_waitid();
    check_atfork();
    // The message-queue probe configures schedulers before the UID quota test drops privileges.
    message_queues::check();
    semaphore_sets::check_worker_undo();
    check_process_limit();
    semaphore_sets::check();
    named_queues::check();
    let result = b"fork and waitpid ok\n";
    i32::from(write(2, result) != Ok(result.len()))
}
