#![no_std]
#![no_main]

use core::sync::atomic::{AtomicBool, Ordering::Relaxed};
use dcpu32_user::signal::{
    kill, sigaction, signal_bit, sigprocmask, sigwait, SigAction,
    SA_RESTART, SIGALRM, SIG_SETMASK, SIGUSR1,
};
use dcpu32_user::time::{
    alarm, clock_getres, clock_gettime, clock_nanosleep, clock_settime, nanosleep, times, ProcessTimes, Timespec,
    CLOCK_MONOTONIC, CLOCK_REALTIME, TIMER_ABSTIME,
};
use dcpu32_user::{close, exit, fork, getpid, pipe, read, setuid, waitpid, write, EINTR, EPERM};

dcpu32_user::entry!(run);

const EINVAL: u32 = 22;
static SIGNAL_SEEN: AtomicBool = AtomicBool::new(false);

extern "C" fn record_signal(_: i32) {
    SIGNAL_SEEN.store(true, Relaxed);
}

fn monotonic_nanos() -> i64 {
    let time = clock_gettime(CLOCK_MONOTONIC).unwrap();
    time.tv_sec * 1_000_000_000 + i64::from(time.tv_nsec)
}

fn check_realtime() {
    const UNIX_SECONDS: i64 = 1_700_000_000;
    assert_eq!(clock_getres(CLOCK_REALTIME), Ok(Timespec::new(0, 1000)));
    let boot = clock_gettime(CLOCK_REALTIME).unwrap();
    assert!((UNIX_SECONDS..UNIX_SECONDS + 15).contains(&boot.tv_sec));
    assert_eq!(clock_settime(CLOCK_MONOTONIC, boot), Err(EINVAL));

    let (reader, writer) = pipe().unwrap();
    let child = fork().unwrap();
    let target = Timespec::new(UNIX_SECONDS + 3600, 0);
    if child == 0 {
        close(reader).unwrap();
        assert_eq!(write(writer, b"x"), Ok(1));
        clock_nanosleep(CLOCK_REALTIME, TIMER_ABSTIME, target, None).unwrap();
        assert!(clock_gettime(CLOCK_REALTIME).unwrap().tv_sec >= target.tv_sec);
        setuid(1000).unwrap();
        assert_eq!(clock_settime(CLOCK_REALTIME, boot), Err(EPERM));
        exit(0);
    }
    close(writer).unwrap();
    assert_eq!(read(reader, &mut [0]), Ok(1));
    close(reader).unwrap();
    nanosleep(Timespec::new(0, 5_000_000), None).unwrap();
    clock_settime(CLOCK_REALTIME, target).unwrap();
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
}

fn check_alarm() {
    let bit = signal_bit(SIGALRM).unwrap();
    let old = sigprocmask(SIG_SETMASK, Some(bit)).unwrap();
    let before = monotonic_nanos();
    assert_eq!(alarm(5), 0);
    assert_eq!(alarm(1), 5);
    let child = fork().unwrap();
    if child == 0 {
        assert_eq!(alarm(0), 0);
        exit(0);
    }
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    assert_eq!(sigwait(bit), Ok(SIGALRM));
    assert!(monotonic_nanos() - before >= 1_000_000_000);
    assert_eq!(alarm(0), 0);
    sigprocmask(SIG_SETMASK, Some(old)).unwrap();

    sigaction(SIGALRM, Some(SigAction::handler(record_signal, 0, 0))).unwrap();
    SIGNAL_SEEN.store(false, Relaxed);
    let (reader, writer) = pipe().unwrap();
    assert_eq!(alarm(1), 0);
    assert_eq!(read(reader, &mut [0]), Err(EINTR));
    assert!(SIGNAL_SEEN.load(Relaxed));
    close(reader).unwrap();
    close(writer).unwrap();
    SIGNAL_SEEN.store(false, Relaxed);
}

fn check_process_times() {
    use dcpu32_user::{config::{sysconf, SC_CLK_TCK}, ffi};

    assert_eq!(sysconf(SC_CLK_TCK), Ok(Some(100)));
    let (before, own) = times().unwrap();
    nanosleep(Timespec::new(0, 100_000_000), None).unwrap();
    let (after_sleep, after) = times().unwrap();
    assert!(after_sleep - before >= 10);
    assert!(after.user - own.user < 3);
    assert!(after.system - own.system < 3);

    let (reader, writer) = pipe().unwrap();
    let child = fork().unwrap();
    if child == 0 {
        let (_, fresh) = times().unwrap();
        assert!(fresh.user < 3);
        assert_eq!((fresh.children_user, fresh.children_system), (0, 0));
        close(reader).unwrap();
        while times().unwrap().1.user - fresh.user < 3 {
            for step in 0..60_000 {
                core::hint::black_box(step);
            }
        }
        assert_eq!(write(writer, b"x"), Ok(1));
        exit(0);
    }
    close(writer).unwrap();
    assert_eq!(read(reader, &mut [0]), Ok(1));
    assert_eq!(read(reader, &mut [0]), Ok(0));
    close(reader).unwrap();
    let (_, before_wait) = times().unwrap();
    assert_eq!(before_wait.children_user, after.children_user);
    assert_eq!(before_wait.children_system, after.children_system);
    assert_eq!(waitpid(child, 0), Ok((child, 0)));

    let mut c = ProcessTimes::default();
    assert!(unsafe { ffi::times(&mut c) } >= after_sleep);
    assert!(c.children_user > before_wait.children_user);
    assert!(c.system >= before_wait.system);
    assert_eq!(unsafe { ffi::times(core::ptr::null_mut()) }, -1);
    assert_eq!(unsafe { ffi::__dcpu_errno_location().read() }, 14);
}

fn run() -> i32 {
    check_process_times();
    check_realtime();
    check_alarm();
    assert_eq!(clock_getres(CLOCK_MONOTONIC), Ok(Timespec::new(0, 1000)));
    assert_eq!(nanosleep(Timespec::new(0, 1_000_000_000), None), Err(EINVAL));
    let before = monotonic_nanos();
    nanosleep(Timespec::new(0, 5_000_000), None).unwrap();
    assert!(monotonic_nanos() - before >= 5_000_000);

    let deadline = monotonic_nanos() + 3_000_000;
    let target = Timespec::new(deadline / 1_000_000_000, (deadline % 1_000_000_000) as i32);
    let mut remaining = Timespec::new(9, 9);
    clock_nanosleep(CLOCK_MONOTONIC, TIMER_ABSTIME, target, Some(&mut remaining)).unwrap();
    assert_eq!(remaining, Timespec::new(9, 9));
    assert!(monotonic_nanos() >= deadline);
    clock_nanosleep(CLOCK_MONOTONIC, TIMER_ABSTIME, target, None).unwrap();

    sigaction(SIGUSR1, Some(SigAction::handler(record_signal, 0, SA_RESTART))).unwrap();
    let parent = getpid().unwrap() as i32;
    let (reader, writer) = pipe().unwrap();
    let child = fork().unwrap();
    if child == 0 {
        close(writer).unwrap();
        assert_eq!(read(reader, &mut [0]), Ok(1));
        nanosleep(Timespec::new(0, 50_000_000), None).unwrap();
        kill(parent, SIGUSR1).unwrap();
        exit(0);
    }
    close(reader).unwrap();
    assert_eq!(write(writer, b"x"), Ok(1));
    assert_eq!(nanosleep(Timespec::new(1, 500), Some(&mut remaining)), Err(EINTR));
    assert!(SIGNAL_SEEN.load(Relaxed));
    assert_eq!(remaining.tv_sec, 0);
    assert!(remaining.tv_nsec > 0);
    assert_eq!(remaining.tv_nsec % 1000, 500);
    close(writer).unwrap();
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    write(1, b"clock ok\n").unwrap();
    0
}
