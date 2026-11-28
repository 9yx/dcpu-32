#![no_std]
#![no_main]

use core::sync::atomic::{AtomicBool, Ordering::Relaxed};
use dcpu32_user::signal::{kill, sigaction, SigAction, SA_RESTART, SIGUSR1};
use dcpu32_user::time::{
    clock_getres, clock_gettime, clock_nanosleep, nanosleep, Timespec, CLOCK_MONOTONIC, TIMER_ABSTIME,
};
use dcpu32_user::{close, exit, fork, getpid, pipe, read, waitpid, write, EINTR};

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

fn run() -> i32 {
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
