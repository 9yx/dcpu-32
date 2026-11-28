#![no_std]
#![no_main]

use core::sync::atomic::{AtomicU32, Ordering::Relaxed};
use dcpu32_user::{
    close, exit, fork, getpid, pipe, read, waitpid, write, EINTR,
    signal::{kill, pause, raise, sigaction, signal_bit, sigpending, sigprocmask, sigsuspend,
             SigAction, SA_RESTART, SIGCONT, SIG_SETMASK, SIGUSR1, SIGUSR2},
    time::{nanosleep, Timespec},
};

dcpu32_user::entry!(run);

static HANDLER_MASK: AtomicU32 = AtomicU32::new(u32::MAX);

extern "C" fn check_mask(_: i32) {
    HANDLER_MASK.store(sigprocmask(SIG_SETMASK, None).unwrap(), Relaxed);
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
    write(1, b"signal wait ok\n").unwrap();
    0
}
