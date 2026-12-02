#![no_std]
#![no_main]

use core::sync::atomic::{AtomicU32, Ordering::Relaxed};
use dcpu32_user::{
    close, exit, fork, getpid, pipe, read, waitpid, write, EINTR,
    signal::{kill, pause, raise, sigaction, signal_bit, sigpending, sigprocmask, sigsuspend, sigwait,
             SigAction, SA_RESTART, SIGCHLD, SIGCONT, SIG_SETMASK, SIGUSR1, SIGUSR2},
    time::{nanosleep, Timespec},
};

dcpu32_user::entry!(run);
const EINVAL: u32 = 22;

static HANDLER_MASK: AtomicU32 = AtomicU32::new(u32::MAX);
static OTHER_SIGNAL: AtomicU32 = AtomicU32::new(0);
static INFO: [AtomicU32; 6] = [const { AtomicU32::new(0) }; 6];
static QUEUED_HANDLERS: AtomicU32 = AtomicU32::new(0);

extern "C" fn note_other_signal(number: i32) {
    OTHER_SIGNAL.store(number as u32, Relaxed);
}

extern "C" fn check_mask(_: i32) {
    HANDLER_MASK.store(sigprocmask(SIG_SETMASK, None).unwrap(), Relaxed);
}

unsafe extern "C" fn record_info(
    number: i32, info: *mut dcpu32_user::signal::SigInfo, context: *mut dcpu32_user::signal::UContext,
) {
    let (info, context) = unsafe { (&*info, &mut *context) };
    assert_eq!(info.si_signo, number);
    assert_eq!(info.si_errno, 0);
    assert!(context.uc_mcontext.pc != 0 && context.uc_mcontext.regs[15] != 0);
    assert_eq!(context.uc_stack.ss_flags, dcpu32_user::signal::SS_DISABLE);
    let report = [
        number as u32, info.si_code as u32, info.si_pid as u32, info.si_uid,
        info.si_status as u32, context.uc_sigmask,
    ];
    for (field, value) in INFO.iter().zip(report) {
        field.store(value, Relaxed);
    }
    context.uc_mcontext.pc = 0;
}

fn check_siginfo() {
    use dcpu32_user::signal::{CLD_EXITED, SA_SIGINFO, SIGALRM, SI_KERNEL, SI_USER};
    use dcpu32_user::{ffi, setuid, waitid, WaitInfo, P_PID, WEXITED, WNOWAIT};

    let first = signal_bit(SIGUSR1).unwrap();
    let second = signal_bit(SIGUSR2).unwrap();
    let parent = getpid().unwrap();
    sigprocmask(SIG_SETMASK, Some(first | second)).unwrap();
    raise(SIGUSR1).unwrap();
    let action = SigAction::with_info(record_info, 0, SA_RESTART);
    assert_eq!(unsafe { ffi::sigaction(SIGUSR1, &action, core::ptr::null_mut()) }, 0);
    assert_eq!(sigaction(SIGUSR1, None).unwrap().flags, SA_SIGINFO | SA_RESTART);
    assert_eq!(sigsuspend(second), Err(EINTR));
    assert_eq!(core::array::from_fn(|i| INFO[i].load(Relaxed)),
        [SIGUSR1 as u32, SI_USER as u32, parent, 0, 0, first | second]);

    sigaction(SIGCHLD, Some(action)).unwrap();
    let (reader, writer) = pipe().unwrap();
    let child = fork().unwrap();
    if child == 0 {
        close(writer).unwrap();
        setuid(1013).unwrap();
        assert_eq!(read(reader, &mut [0]), Ok(1));
        sigprocmask(SIG_SETMASK, Some(0)).unwrap();
        assert_eq!(core::array::from_fn(|i| INFO[i].load(Relaxed)),
            [SIGUSR1 as u32, SI_USER as u32, parent, 0, 0, 0]);
        raise(SIGUSR1).unwrap();
        assert_eq!(core::array::from_fn(|i| INFO[i].load(Relaxed)),
            [SIGUSR1 as u32, SI_USER as u32, getpid().unwrap(), 1013, 0, 0]);
        exit(-305);
    }
    close(reader).unwrap();
    kill(child, SIGUSR1).unwrap();
    assert_eq!(write(writer, b"x"), Ok(1));
    close(writer).unwrap();
    assert_eq!(waitid(P_PID, child as u32, WEXITED | WNOWAIT),
        Ok(Some(WaitInfo { pid: child, code: CLD_EXITED, status: -305, uid: 1013 })));
    assert_eq!(core::array::from_fn(|i| INFO[i].load(Relaxed)),
        [SIGCHLD as u32, CLD_EXITED, child as u32, 1013, (-305i32) as u32, first | second]);
    assert_eq!(waitpid(child, 0), Ok((child, (-305 & 255) << 8)));

    sigaction(SIGALRM, Some(action)).unwrap();
    assert_eq!(dcpu32_user::time::alarm(1), 0);
    assert_eq!(pause(), Err(EINTR));
    assert_eq!(core::array::from_fn(|i| INFO[i].load(Relaxed)),
        [SIGALRM as u32, SI_KERNEL as u32, 0, 0, 0, first | second]);
}

fn check_timed_signal_wait() {
    use dcpu32_user::signal::{sigtimedwait, sigwaitinfo, SigInfo, CLD_EXITED, SIGALRM, SI_USER};
    use dcpu32_user::time::{alarm, monotonic_micros};
    use dcpu32_user::{ffi, setuid, EAGAIN};

    let first = signal_bit(SIGUSR1).unwrap();
    let child_signal = signal_bit(SIGCHLD).unwrap();
    sigprocmask(SIG_SETMASK, Some(first | child_signal)).unwrap();
    let zero = Timespec::new(0, 0);
    let invalid = Timespec::new(0, -1);
    assert_eq!(sigtimedwait(first, zero).err(), Some(EAGAIN));
    assert_eq!(sigtimedwait(first, invalid).err(), Some(EINVAL));
    raise(SIGUSR1).unwrap();
    let info = sigtimedwait(first, invalid).unwrap();
    assert_eq!((info.si_signo, info.si_code, info.si_pid, info.si_uid),
        (SIGUSR1, SI_USER, getpid().unwrap() as i32, 0));
    let before = monotonic_micros().unwrap();
    assert_eq!(sigtimedwait(first, Timespec::new(0, 50_001)).err(), Some(EAGAIN));
    assert!(monotonic_micros().unwrap() >= before + 51);

    let parent = getpid().unwrap() as i32;
    let child = fork().unwrap();
    if child == 0 {
        nanosleep(Timespec::new(0, 50_000_000), None).unwrap();
        kill(parent, SIGUSR1).unwrap();
        setuid(1024).unwrap();
        exit(-305);
    }
    let mut info = SigInfo::EMPTY;
    let limit = Timespec::new(3, 0);
    assert_eq!(unsafe { ffi::sigtimedwait(&first, &mut info, &limit) }, SIGUSR1);
    assert_eq!((info.si_signo, info.si_code, info.si_pid, info.si_uid), (SIGUSR1, SI_USER, child, 0));
    let child_info = sigwaitinfo(child_signal).unwrap();
    assert_eq!((child_info.si_signo, child_info.si_code, child_info.si_pid, child_info.si_uid, child_info.si_status),
        (SIGCHLD, CLD_EXITED as i32, child, 1024, -305));
    assert_eq!(waitpid(child, 0), Ok((child, (-305 & 255) << 8)));

    sigaction(SIGALRM, Some(SigAction::handler(note_other_signal, 0, SA_RESTART))).unwrap();
    OTHER_SIGNAL.store(0, Relaxed);
    assert_eq!(alarm(1), 0);
    assert_eq!(sigtimedwait(first, limit).err(), Some(EINTR));
    assert_eq!(OTHER_SIGNAL.load(Relaxed), SIGALRM as u32);
    assert_eq!(sigtimedwait(first, zero).err(), Some(EAGAIN));
}

unsafe extern "C" fn queued_handler(number: i32, info: *mut dcpu32_user::signal::SigInfo, _: *mut dcpu32_user::signal::UContext) {
    let info = unsafe { &*info };
    assert_eq!(number, dcpu32_user::signal::SIGRTMIN);
    assert_eq!(info.si_code, dcpu32_user::signal::SI_QUEUE);
    assert_eq!(info.si_pid, getpid().unwrap() as i32);
    let position = QUEUED_HANDLERS.fetch_add(1, Relaxed);
    assert_eq!(unsafe { info.si_value.sival_int }, 100i32 + position as i32);
}

fn check_queued_signals() {
    use dcpu32_user::signal::{sigqueue, sigtimedwait, sigwaitinfo, SigValue, SIGQUEUE_MAX, SIGRTMAX, SIGRTMIN, SI_QUEUE};
    use dcpu32_user::{ffi, EAGAIN, ESRCH};

    let pid = getpid().unwrap() as i32;
    let low = signal_bit(SIGRTMIN).unwrap();
    let high = signal_bit(SIGRTMAX).unwrap();
    sigprocmask(SIG_SETMASK, Some(low | high)).unwrap();
    assert_eq!(sigqueue(pid, 0, 88), Ok(()));
    assert_eq!(sigqueue(-pid, SIGRTMIN, 88), Err(ESRCH));
    let pointer = core::ptr::addr_of!(QUEUED_HANDLERS) as *mut core::ffi::c_void;
    assert_eq!(ffi::sigqueue(pid, SIGRTMAX, SigValue { sival_ptr: pointer }), 0);
    sigqueue(pid, SIGRTMIN, 0xffff_fffe).unwrap();
    sigqueue(pid, SIGRTMIN, 3).unwrap();
    kill(pid, SIGRTMIN).unwrap();
    for expected in [-2, 3] {
        let info = sigwaitinfo(low | high).unwrap();
        assert_eq!((info.si_signo, info.si_code, info.si_pid, info.si_uid, info.si_status),
            (SIGRTMIN, SI_QUEUE, pid, 0, 0));
        assert_eq!(unsafe { info.si_value.sival_int }, expected);
    }
    let info = sigwaitinfo(low | high).unwrap();
    assert_eq!(info.si_signo, SIGRTMAX);
    assert_eq!(unsafe { info.si_value.sival_ptr }, pointer);

    for value in 0..SIGQUEUE_MAX {
        sigqueue(pid, SIGRTMAX, value as u32).unwrap();
    }
    assert_eq!(sigqueue(pid, SIGRTMAX, 99), Err(EAGAIN));
    assert_eq!(sigpending(), Ok(high));
    for value in 0..SIGQUEUE_MAX {
        let info = sigtimedwait(high, Timespec::new(0, 0)).unwrap();
        assert_eq!(unsafe { info.si_value.sival_int }, value as i32);
    }
    assert_eq!(sigpending(), Ok(0));
    sigqueue(pid, SIGRTMAX, 99).unwrap();
    sigaction(SIGRTMAX, Some(SigAction::IGNORE)).unwrap();
    assert_eq!(sigpending(), Ok(0));
    sigaction(SIGRTMAX, Some(SigAction::DEFAULT)).unwrap();

    sigqueue(pid, SIGRTMIN, 41).unwrap();
    let child = fork().unwrap();
    if child == 0 {
        assert_eq!(sigpending(), Ok(0));
        sigqueue(pid, SIGRTMIN, 42).unwrap();
        exit(0);
    }
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    assert_eq!(sigwait(low), Ok(SIGRTMIN));
    let info = sigwaitinfo(low).unwrap();
    assert_eq!(info.si_pid, child);
    assert_eq!(unsafe { info.si_value.sival_int }, 42);

    sigaction(SIGRTMIN, Some(SigAction::with_info(queued_handler, 0, 0))).unwrap();
    sigqueue(pid, SIGRTMIN, 100).unwrap();
    sigqueue(pid, SIGRTMIN, 101).unwrap();
    sigprocmask(SIG_SETMASK, Some(0)).unwrap();
    assert_eq!(QUEUED_HANDLERS.load(Relaxed), 2);
    assert_eq!(sigpending(), Ok(0));
}

fn check_signal_names() {
    use dcpu32_user::{ffi, signal::{SIG2STR_MAX, SIGRTMAX, SIGRTMIN, SIGTERM}};
    let errno = ffi::__dcpu_errno_location();
    unsafe { errno.write(37) };
    for number in 1..=SIGRTMAX {
        let mut name = [b'!'; SIG2STR_MAX + 1];
        let mut decoded = -1;
        assert_eq!(unsafe { ffi::sig2str(number, name.as_mut_ptr().cast()) }, 0);
        assert_eq!(name[SIG2STR_MAX], b'!');
        assert_eq!(unsafe { ffi::str2sig(name.as_ptr().cast(), &mut decoded) }, 0);
        assert_eq!(decoded, number);
    }
    for (name, expected) in [(c"TERM", SIGTERM), (c"00015", SIGTERM),
        (c"RTMIN+000000000000001", SIGRTMIN + 1), (c"RTMAX-06", SIGRTMIN + 1)] {
        let mut decoded = -1;
        assert_eq!(unsafe { ffi::str2sig(name.as_ptr(), &mut decoded) }, 0);
        assert_eq!(decoded, expected);
    }
    for name in [c"SIGTERM", c"term", c"RTMIN+0", c"RTMAX-7", c"", c"33", c"15x", c"999999999999"] {
        let mut decoded = -1;
        assert_eq!(unsafe { ffi::str2sig(name.as_ptr(), &mut decoded) }, -1);
        assert_eq!(decoded, -1);
    }
    let mut name = [b'!'; SIG2STR_MAX];
    assert_eq!(unsafe { ffi::sig2str(SIGRTMAX + 1, name.as_mut_ptr().cast()) }, -1);
    assert_eq!(name, [b'!'; SIG2STR_MAX]);
    assert_eq!(unsafe { errno.read() }, 37);
    unsafe { errno.write(0) };
}

fn run() -> i32 {
    check_signal_names();
    let first = signal_bit(SIGUSR1).unwrap();
    let second = signal_bit(SIGUSR2).unwrap();
    sigaction(SIGUSR1, Some(SigAction::handler(check_mask, 0, SA_RESTART))).unwrap();

    let old = first | second;
    unsafe {
        use dcpu32_user::ffi;
        use core::ptr::{null, null_mut};
        let errno = ffi::__dcpu_errno_location();
        let saved = errno.read();
        errno.write(37);
        let mut previous = u32::MAX;
        assert_eq!(ffi::pthread_sigmask(-1, &old, &mut previous), EINVAL as i32);
        assert_eq!(previous, u32::MAX);
        assert_eq!(ffi::pthread_sigmask(-1, null(), &mut previous), 0);
        assert_eq!(previous, 0);
        assert_eq!(ffi::pthread_sigmask(SIG_SETMASK as i32, &old, null_mut()), 0);
        let thread = ffi::pthread_self();
        assert_eq!(ffi::pthread_kill(thread, 0), 0);
        assert_eq!(ffi::pthread_kill(thread, -1), EINVAL as i32);
        assert_eq!(ffi::pthread_kill(thread, SIGUSR1), 0);
        assert_eq!(errno.read(), 37);
        errno.write(saved);
    }
    assert_eq!(sigpending(), Ok(first));
    assert_eq!(sigsuspend(0), Err(EINTR));
    assert_eq!(HANDLER_MASK.load(Relaxed), first);
    assert_eq!(sigprocmask(SIG_SETMASK, None), Ok(old));
    assert_eq!(sigpending(), Ok(0));

    raise(SIGUSR2).unwrap();
    raise(SIGUSR1).unwrap();
    raise(SIGUSR1).unwrap();
    HANDLER_MASK.store(u32::MAX, Relaxed);
    assert_eq!(sigwait(old), Ok(SIGUSR1));
    assert_eq!(sigpending(), Ok(second));
    assert_eq!(sigwait(old), Ok(SIGUSR2));
    assert_eq!(sigpending(), Ok(0));
    assert_eq!(sigprocmask(SIG_SETMASK, None), Ok(old));
    assert_eq!(HANDLER_MASK.load(Relaxed), u32::MAX);

    sigaction(SIGUSR2, Some(SigAction::IGNORE)).unwrap();
    sigprocmask(SIG_SETMASK, Some(second)).unwrap();
    HANDLER_MASK.store(u32::MAX, Relaxed);
    let parent = getpid().unwrap() as i32;
    let (reader, writer) = pipe().unwrap();
    let child = fork().unwrap();
    if child == 0 {
        close(writer).unwrap();
        assert_eq!(read(reader, &mut [0]), Ok(1));
        kill(parent, SIGCONT).unwrap();
        kill(parent, SIGUSR2).unwrap();
        nanosleep(Timespec::new(0, 50_000_000), None).unwrap();
        kill(parent, SIGUSR1).unwrap();
        exit(0);
    }
    close(reader).unwrap();
    assert_eq!(write(writer, b"x"), Ok(1));
    assert_eq!(pause(), Err(EINTR));
    assert_eq!(HANDLER_MASK.load(Relaxed), first | second);
    assert_eq!(sigprocmask(SIG_SETMASK, None), Ok(second));
    close(writer).unwrap();
    assert_eq!(waitpid(child, 0), Ok((child, 0)));

    let child_signal = signal_bit(SIGCHLD).unwrap();
    let mask = first | child_signal;
    sigprocmask(SIG_SETMASK, Some(mask)).unwrap();
    assert_eq!(sigwait(second), Err(EINVAL));
    assert_eq!(sigwait(1 << 31), Err(EINVAL));
    sigaction(SIGUSR2, Some(SigAction::handler(note_other_signal, 0, 0))).unwrap();
    HANDLER_MASK.store(u32::MAX, Relaxed);
    let child = fork().unwrap();
    if child == 0 {
        let delay = Timespec::new(0, 50_000_000);
        nanosleep(delay, None).unwrap();
        kill(parent, SIGUSR2).unwrap();
        nanosleep(delay, None).unwrap();
        kill(parent, SIGUSR1).unwrap();
        exit(0);
    }
    assert_eq!(sigwait(first), Ok(SIGUSR1));
    assert_eq!(OTHER_SIGNAL.load(Relaxed), SIGUSR2 as u32);
    assert_eq!(HANDLER_MASK.load(Relaxed), u32::MAX);
    assert_eq!(sigwait(child_signal), Ok(SIGCHLD));
    assert_eq!(sigpending(), Ok(0));
    assert_eq!(sigprocmask(SIG_SETMASK, None), Ok(mask));
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    check_siginfo();
    check_timed_signal_wait();
    check_queued_signals();
    write(1, b"signal wait ok\n").unwrap();
    0
}
