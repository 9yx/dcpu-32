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

fn run() -> i32 {
    let first = signal_bit(SIGUSR1).unwrap();
    let second = signal_bit(SIGUSR2).unwrap();
    sigaction(SIGUSR1, Some(SigAction::handler(check_mask, 0, SA_RESTART))).unwrap();

    let old = first | second;
    sigprocmask(SIG_SETMASK, Some(old)).unwrap();
    raise(SIGUSR1).unwrap();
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
    write(1, b"signal wait ok\n").unwrap();
    0
}
