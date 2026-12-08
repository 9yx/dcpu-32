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

fn check_calendar_timestamp() {
    use core::{hint::black_box, ptr};
    use dcpu32_user::{ffi, time, ENOENT};

    const LATE: i64 = 2_200_000_000;
    let original = clock_gettime(CLOCK_REALTIME).unwrap();
    clock_settime(CLOCK_REALTIME, Timespec::new(LATE, 123_456_000)).unwrap();

    let errno = ffi::__dcpu_errno_location();
    unsafe { errno.write(ENOENT as i32) };
    let mut stored = -1;
    let before = time::time().unwrap();
    let ret = unsafe { ffi::time(&mut stored) };
    let after = unsafe { ffi::time(ptr::null_mut()) };
    let current = clock_gettime(CLOCK_REALTIME).unwrap();
    assert!(LATE <= before && before <= ret && ret <= after && after <= current.tv_sec);
    assert_eq!(stored, ret);
    assert_eq!(unsafe { errno.read() }, ENOENT as i32);
    let mut spec = Timespec::new(1, 2);
    assert_eq!(unsafe { ffi::timespec_get(&mut spec, 0) }, 0);
    assert_eq!(spec, Timespec::new(1, 2));
    assert_eq!(unsafe { ffi::timespec_get(&mut spec, time::TIME_UTC) }, time::TIME_UTC);
    let later = clock_gettime(CLOCK_REALTIME).unwrap();
    assert!((current.tv_sec, current.tv_nsec) <= (spec.tv_sec, spec.tv_nsec));
    assert!((spec.tv_sec, spec.tv_nsec) <= (later.tv_sec, later.tv_nsec));
    assert_eq!(spec.tv_nsec % 1000, 0);
    assert_eq!(unsafe { errno.read() }, ENOENT as i32);
    clock_settime(CLOCK_REALTIME, original).unwrap();

    for (end, start, expected) in [
        (i64::MAX, i64::MAX - 1, 1.0_f64),
        (i64::MIN, i64::MIN + 1, -1.0),
        (i64::MAX, i64::MIN, 18_446_744_073_709_551_616.0),
        (i64::MIN, i64::MAX, -18_446_744_073_709_551_616.0),
        (0, 0, 0.0),
        (2, -3, 5.0),
    ] {
        let span = ffi::difftime(black_box(end), black_box(start));
        assert_eq!(span.to_bits(), expected.to_bits());
    }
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

fn check_process_timers() {
    use dcpu32_user::signal::{sigqueue, sigtimedwait, sigwaitinfo, SIGQUEUE_MAX, SIGRTMIN, SI_TIMER};
    use dcpu32_user::time::{
        timer_create, timer_delete, timer_getoverrun, timer_gettime, timer_settime, Itimerspec, TimerNotification,
    };
    let bit = signal_bit(SIGRTMIN).unwrap();
    let old = sigprocmask(SIG_SETMASK, Some(bit)).unwrap();
    let default = Itimerspec::default();
    assert_eq!(timer_create(999, None), Err(EINVAL));

    let timer = timer_create(CLOCK_MONOTONIC, Some(TimerNotification::Signal { number: SIGRTMIN, value: 91 })).unwrap();
    for value in 0..SIGQUEUE_MAX {
        sigqueue(getpid().unwrap() as i32, SIGRTMIN, value as u32).unwrap();
    }
    let period = Timespec::new(0, 2_000_000);
    let cyclic = Itimerspec { it_interval: period, it_value: period };
    assert_eq!(timer_settime(timer, 0, cyclic), Ok(default));
    nanosleep(Timespec::new(0, 8_000_000), None).unwrap();
    for value in 0..SIGQUEUE_MAX {
        let event = sigtimedwait(bit, Timespec::default()).unwrap();
        assert_eq!(unsafe { event.si_value.sival_int }, value as i32);
    }
    let event = sigwaitinfo(bit).unwrap();
    assert_eq!((event.si_signo, event.si_code, unsafe { event.si_value.sival_int }), (SIGRTMIN, SI_TIMER, 91));
    assert!(timer_getoverrun(timer).unwrap() >= 3);
    assert_eq!(timer_gettime(timer).unwrap().it_interval, period);
    assert_eq!(timer_settime(timer, 0, default).unwrap().it_interval, period);
    assert_eq!(timer_gettime(timer), Ok(default));

    let child = fork().unwrap();
    if child == 0 {
        assert_eq!(timer_gettime(timer), Err(EINVAL));
        exit(0);
    }
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    timer_delete(timer).unwrap();
    assert_eq!(timer_delete(timer), Err(EINVAL));

    let rel = timer_create(CLOCK_REALTIME, Some(TimerNotification::None)).unwrap();
    let abs = timer_create(CLOCK_REALTIME, Some(TimerNotification::None)).unwrap();
    let epoch = clock_gettime(CLOCK_REALTIME).unwrap().tv_sec;
    timer_settime(rel, 0, Itimerspec { it_value: Timespec::new(30, 0), ..default }).unwrap();
    timer_settime(abs, TIMER_ABSTIME, Itimerspec { it_value: Timespec::new(epoch + 20, 0), ..default }).unwrap();
    clock_settime(CLOCK_REALTIME, Timespec::new(epoch + 60, 0)).unwrap();
    assert_eq!(timer_gettime(abs), Ok(default));
    assert!(timer_gettime(rel).unwrap().it_value.tv_sec >= 29);
    timer_delete(abs).unwrap();
    timer_delete(rel).unwrap();
    sigprocmask(SIG_SETMASK, Some(old)).unwrap();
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

fn check_sleep_seconds() {
    use dcpu32_user::{ffi, ENOENT};
    use dcpu32_user::time::{timer_create, timer_delete, timer_settime, Itimerspec, TimerNotification};

    let errno = ffi::__dcpu_errno_location();
    unsafe { errno.write(ENOENT as i32) };
    assert_eq!(ffi::sleep(0), 0);

    assert_eq!(alarm(3), 0);
    let before = monotonic_nanos();
    assert_eq!(ffi::sleep(1), 0);
    assert!(monotonic_nanos() - before >= 1_000_000_000);
    assert_eq!(alarm(0), 2);

    let old = sigaction(SIGUSR1, Some(SigAction::handler(record_signal, 0, SA_RESTART))).unwrap();
    let timer = timer_create(CLOCK_MONOTONIC, Some(TimerNotification::Signal { number: SIGUSR1, value: 0 })).unwrap();
    let before = monotonic_nanos();
    timer_settime(timer, 0, Itimerspec {
        it_interval: Timespec::default(),
        it_value: Timespec::new(0, 250_000_000),
    }).unwrap();
    assert_eq!(ffi::sleep(u32::MAX), u32::MAX);
    assert!(SIGNAL_SEEN.load(Relaxed));
    assert!(monotonic_nanos() - before >= 250_000_000);
    assert_eq!(unsafe { errno.read() }, ENOENT as i32);
    timer_delete(timer).unwrap();
    sigaction(SIGUSR1, Some(old)).unwrap();
    SIGNAL_SEEN.store(false, Relaxed);
}

fn check_process_times() {
    use dcpu32_user::select::Timeval;
    use dcpu32_user::signal::SIGCHLD;
    use dcpu32_user::time::{getrusage, RUSAGE_CHILDREN, RUSAGE_SELF};
    use dcpu32_user::{config::{sysconf, SC_CLK_TCK}, ffi, waitid, P_PID, WEXITED, WNOWAIT};

    fn micros(time: Timeval) -> i64 {
        assert!((0..1_000_000).contains(&time.tv_usec));
        time.tv_sec * 1_000_000 + i64::from(time.tv_usec)
    }

    assert_eq!(sysconf(SC_CLK_TCK), Ok(Some(100)));
    let usage_before = getrusage(RUSAGE_SELF).unwrap();
    let cpu_clock = i64::from(ffi::clock());
    let usage_after = getrusage(RUSAGE_SELF).unwrap();
    let before_total = micros(usage_before.ru_utime) + micros(usage_before.ru_stime);
    let after_total = micros(usage_after.ru_utime) + micros(usage_after.ru_stime);
    assert!((before_total..=after_total).contains(&cpu_clock));
    let children = getrusage(RUSAGE_CHILDREN).unwrap();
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
        let grandchild = fork().unwrap();
        if grandchild == 0 {
            let start = micros(getrusage(RUSAGE_SELF).unwrap().ru_utime);
            while micros(getrusage(RUSAGE_SELF).unwrap().ru_utime) - start < 30_000 {
                for step in 0..60_000 {
                    core::hint::black_box(step);
                }
            }
            exit(0);
        }
        assert_eq!(waitpid(grandchild, 0), Ok((grandchild, 0)));
        assert!(micros(getrusage(RUSAGE_CHILDREN).unwrap().ru_utime) >= 30_000);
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
    assert_eq!(waitid(P_PID, child as u32, WEXITED | WNOWAIT).unwrap().unwrap().status, 0);
    assert_eq!(getrusage(RUSAGE_CHILDREN), Ok(children));
    assert_eq!(waitpid(child, 0), Ok((child, 0)));

    let mut c = ProcessTimes::default();
    assert!(unsafe { ffi::times(&mut c) } >= after_sleep);
    assert!(c.children_user > before_wait.children_user);
    assert!(c.system >= before_wait.system);
    assert_eq!(unsafe { ffi::times(core::ptr::null_mut()) }, -1);
    assert_eq!(unsafe { ffi::__dcpu_errno_location().read() }, 14);

    let mut usage = children;
    assert_eq!(unsafe { ffi::getrusage(RUSAGE_CHILDREN, &mut usage) }, 0);
    assert!(micros(usage.ru_utime) - micros(children.ru_utime) >= 30_000);
    assert_eq!(micros(usage.ru_utime) / 10_000, i64::from(c.children_user));
    assert_eq!(micros(usage.ru_stime) / 10_000, i64::from(c.children_system));
    assert_eq!(unsafe { ffi::getrusage(42, &mut usage) }, -1);
    assert_eq!(unsafe { ffi::__dcpu_errno_location().read() }, EINVAL as i32);
    assert_eq!(getrusage(RUSAGE_CHILDREN), Ok(usage));
    assert_eq!(unsafe { ffi::getrusage(RUSAGE_SELF, core::ptr::null_mut()) }, -1);
    assert_eq!(unsafe { ffi::__dcpu_errno_location().read() }, 14);

    let saved = sigaction(SIGCHLD, Some(SigAction::IGNORE)).unwrap();
    let child = fork().unwrap();
    if child == 0 {
        exit(0);
    }
    assert_eq!(waitpid(child, 0), Err(10)); // ECHILD
    sigaction(SIGCHLD, Some(saved)).unwrap();
    assert_eq!(getrusage(RUSAGE_CHILDREN), Ok(usage));
}

fn check_cpu_limit() {
    use dcpu32_user::resource::{getrlimit, setrlimit, Rlimit, RLIMIT_CPU, RLIM_INFINITY};
    use dcpu32_user::signal::{SigInfo, UContext, SIGKILL, SIGXCPU, SI_KERNEL};
    use dcpu32_user::{ffi, seteuid};

    unsafe extern "C" fn notified(signal: i32, info: *mut SigInfo, _: *mut UContext) {
        let is_limit_signal = !info.is_null() && unsafe {
            (*info).si_signo == SIGXCPU && (*info).si_code == SI_KERNEL
        };
        SIGNAL_SEEN.store(signal == SIGXCPU && is_limit_signal, Relaxed);
    }

    let unlimited = Rlimit { rlim_cur: RLIM_INFINITY, rlim_max: RLIM_INFINITY };
    assert_eq!(getrlimit(RLIMIT_CPU), Ok(unlimited));
    assert_eq!(setrlimit(RLIMIT_CPU, Rlimit { rlim_cur: 2, rlim_max: 1 }), Err(EINVAL));
    let child = fork().unwrap();
    if child == 0 {
        let limit = Rlimit { rlim_cur: 1, rlim_max: 2 };
        assert_eq!(unsafe { ffi::setrlimit(RLIMIT_CPU, &limit) }, 0);
        let mut observed = unlimited;
        assert_eq!(unsafe { ffi::getrlimit(RLIMIT_CPU, &mut observed) }, 0);
        assert_eq!(observed, limit);
        seteuid(1001).unwrap();
        assert_eq!(setrlimit(RLIMIT_CPU, unlimited), Err(EPERM));
        // A wall-time sleep longer than the CPU limit must finish normally.
        nanosleep(Timespec::new(1, 50_000_000), None).unwrap();
        loop {
            core::hint::spin_loop();
        }
    }
    assert_eq!(waitpid(child, 0), Ok((child, SIGXCPU)));

    let child = fork().unwrap();
    if child == 0 {
        SIGNAL_SEEN.store(false, Relaxed);
        sigaction(SIGXCPU, Some(SigAction::with_info(notified, 0, 0))).unwrap();
        setrlimit(RLIMIT_CPU, Rlimit { rlim_cur: 0, rlim_max: 1 }).unwrap();
        assert!(SIGNAL_SEEN.load(Relaxed));
        loop {
            core::hint::spin_loop();
        }
    }
    assert_eq!(waitpid(child, 0), Ok((child, SIGKILL)));
    assert_eq!(getrlimit(RLIMIT_CPU), Ok(unlimited));
}

fn check_priority() {
    use dcpu32_user::resource::{getpriority, nice, setpriority, PRIO_PGRP, PRIO_PROCESS, PRIO_USER};
    use dcpu32_user::{ffi, EACCES, ESRCH};

    assert_eq!(getpriority(PRIO_PROCESS, 0), Ok(0));
    assert_eq!(getpriority(-1, 0), Err(EINVAL));
    assert_eq!(getpriority(PRIO_PROCESS, 1_000_000), Err(ESRCH));
    assert_eq!(nice(i32::MIN), Ok(-20));
    assert_eq!(nice(19), Ok(-1));
    unsafe {
        ffi::__dcpu_errno_location().write(0);
        assert_eq!(ffi::getpriority(PRIO_PROCESS, 0), -1);
        assert_eq!(ffi::__dcpu_errno_location().read(), 0);
    }
    let parent = getpid().unwrap();
    let child = fork().unwrap();
    if child == 0 {
        assert_eq!(getpriority(PRIO_PROCESS, 0), Ok(-1));
        setuid(1000).unwrap();
        assert_eq!(getpriority(PRIO_USER, 0), Ok(-1));
        assert_eq!(setpriority(PRIO_PGRP, 0, 10), Err(EPERM));
        assert_eq!(getpriority(PRIO_PROCESS, 0), Ok(-1));
        assert_eq!(nice(-1), Err(EPERM));
        assert_eq!(setpriority(PRIO_PROCESS, 0, -2), Err(EACCES));
        assert_eq!(setpriority(PRIO_PROCESS, parent, 10), Err(EPERM));
        assert_eq!(setpriority(PRIO_USER, 1000, i32::MAX), Ok(()));
        assert_eq!(getpriority(PRIO_USER, 1000), Ok(19));
        assert_eq!(getpriority(PRIO_PGRP, 0), Ok(-1));
        exit(0);
    }
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    assert_eq!(getpriority(PRIO_PROCESS, 0), Ok(-1));
    setpriority(PRIO_PGRP, 0, 0).unwrap();
}

fn check_cpu_shares() {
    use dcpu32_user::resource::{setpriority, PRIO_PROCESS};
    use dcpu32_user::signal::SIGKILL;
    use dcpu32_user::time::{getrusage, RUSAGE_CHILDREN};

    let (reader, writer) = pipe().unwrap();
    let children = [-20, 19].map(|nice| {
        let child = fork().unwrap();
        if child == 0 {
            close(writer).unwrap();
            setpriority(PRIO_PROCESS, 0, nice).unwrap();
            assert_eq!(read(reader, &mut [0]), Ok(1));
            loop {
                core::hint::spin_loop();
            }
        }
        child
    });
    close(reader).unwrap();
    assert_eq!(write(writer, b"xx"), Ok(2));
    close(writer).unwrap();
    nanosleep(Timespec::new(0, 200_000_000), None).unwrap();
    for child in children {
        kill(child, SIGKILL).unwrap();
    }
    let usage = || {
        let time = getrusage(RUSAGE_CHILDREN).unwrap().ru_utime;
        time.tv_sec * 1_000_000 + i64::from(time.tv_usec)
    };
    let mut previous = usage();
    let [high, low] = children.map(|child| {
        assert_eq!(waitpid(child, 0), Ok((child, SIGKILL)));
        let current = usage();
        current - core::mem::replace(&mut previous, current)
    });
    assert!(low >= 2_000 && high >= 3 * low);
}

fn check_cpu_clocks() {
    use dcpu32_user::{
        ffi, waitid, EOPNOTSUPP, ESRCH, P_PID, WEXITED, WNOWAIT,
        config::{SC_CPUTIME, SC_THREADS, sysconf},
        time::{clock_getcpuclockid, timer_create, timer_delete, CLOCK_PROCESS_CPUTIME_ID},
    };

    let own = getpid().unwrap() as i32;
    let parent_clock = clock_getcpuclockid(own).unwrap();
    assert_eq!(sysconf(SC_CPUTIME), Ok(Some(202405)));
    assert_eq!(ffi::sysconf(SC_CPUTIME), 202405);
    assert_eq!(sysconf(SC_THREADS), Ok(Some(202405)));
    assert_eq!(clock_getcpuclockid(0), Ok(parent_clock));
    assert_eq!(clock_getres(parent_clock), Ok(Timespec::new(0, 1000)));
    assert_eq!(clock_settime(parent_clock, Timespec::new(0, 0)), Err(EPERM));
    assert_eq!(clock_settime(CLOCK_PROCESS_CPUTIME_ID, Timespec::new(0, 0)), Err(EPERM));
    assert_eq!(clock_nanosleep(parent_clock, 0, Timespec::new(1, 0), None), Err(EOPNOTSUPP));
    timer_delete(timer_create(parent_clock, None).unwrap()).unwrap();
    let usage = |clock| {
        let time = clock_gettime(clock).unwrap();
        time.tv_sec * 1_000_000 + i64::from(time.tv_nsec) / 1000
    };
    assert!(usage(parent_clock) <= usage(CLOCK_PROCESS_CPUTIME_ID));
    let mut output = 7;
    unsafe {
        ffi::__dcpu_errno_location().write(99);
        assert_eq!(ffi::clock_getcpuclockid(-1, &mut output), ESRCH as i32);
        assert_eq!(ffi::__dcpu_errno_location().read(), 99);
        assert_eq!(output, 7);
        assert_eq!(ffi::clock_getcpuclockid(0, &mut output), 0);
    }
    assert_eq!(output, parent_clock);

    let (reader, writer) = pipe().unwrap();
    let child = fork().unwrap();
    if child == 0 {
        close(writer).unwrap();
        setuid(1000).unwrap();
        assert_eq!(clock_getcpuclockid(own), Err(EPERM));
        assert_eq!(clock_gettime(parent_clock), Err(EPERM));
        assert_eq!(read(reader, &mut [0]), Ok(1));
        close(reader).unwrap();
        let start = usage(CLOCK_PROCESS_CPUTIME_ID);
        while usage(CLOCK_PROCESS_CPUTIME_ID) - start < 1000 {
            core::hint::spin_loop();
        }
        exit(0);
    }
    close(reader).unwrap();
    let child_clock = clock_getcpuclockid(child).unwrap();
    assert_eq!(timer_create(child_clock, None), Err(EOPNOTSUPP));
    let before = usage(child_clock);
    assert_eq!(write(writer, b"x"), Ok(1));
    close(writer).unwrap();
    let event = waitid(P_PID, child as u32, WEXITED | WNOWAIT).unwrap().unwrap();
    assert_eq!(event.status, 0);
    assert!(usage(child_clock) >= before + 1000);
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    assert_eq!(clock_getcpuclockid(child), Err(ESRCH));
    assert_eq!(clock_gettime(child_clock), Err(EINVAL));
    assert_eq!(clock_settime(child_clock, Timespec::new(0, 0)), Err(EINVAL));
    assert_eq!(clock_nanosleep(child_clock, 0, Timespec::new(1, 0), None), Err(EINVAL));
}

fn check_cpu_timers() {
    use dcpu32_user::{EAGAIN, signal::{sigtimedwait, SIGRTMIN, SI_TIMER}};
    use dcpu32_user::time::{timer_create, timer_delete, timer_gettime, timer_settime, Itimerspec,
                            TimerNotification, CLOCK_PROCESS_CPUTIME_ID};

    let bit = signal_bit(SIGRTMIN).unwrap();
    let old = sigprocmask(SIG_SETMASK, Some(bit)).unwrap();
    let timer = timer_create(CLOCK_PROCESS_CPUTIME_ID, Some(TimerNotification::Signal {
        number: SIGRTMIN, value: 17,
    })).unwrap();
    let zero = Itimerspec::default();
    let relative = Itimerspec { it_value: Timespec::new(0, 75_000_000), ..zero };
    assert_eq!(timer_settime(timer, 0, relative), Ok(zero));
    nanosleep(Timespec::new(0, 100_000_000), None).unwrap();
    assert!(matches!(sigtimedwait(bit, Timespec::default()), Err(EAGAIN)));
    let left = timer_gettime(timer).unwrap().it_value;
    assert_eq!(left.tv_sec, 0);
    assert!((1..=75_000_000).contains(&left.tv_nsec));

    let expired = Itimerspec { it_value: Timespec::new(0, 1000), ..zero };
    timer_settime(timer, TIMER_ABSTIME, expired).unwrap();
    let event = sigtimedwait(bit, Timespec::default()).unwrap();
    assert_eq!((event.si_code, unsafe { event.si_value.sival_int }), (SI_TIMER, 17));
    assert_eq!(timer_gettime(timer), Ok(zero));
    timer_delete(timer).unwrap();
    sigprocmask(SIG_SETMASK, Some(old)).unwrap();
}

fn check_utc_calendar() {
    use core::{ffi::CStr, mem::MaybeUninit};
    use dcpu32_user::calendar::{days_from_civil, SECONDS_PER_DAY};
    use dcpu32_user::ffi::{self, gmtime, gmtime_r, Tm};
    use dcpu32_user::{ENOENT, EOVERFLOW};

    let errno = ffi::__dcpu_errno_location();
    unsafe { errno.write(ENOENT as i32) };
    assert_eq!(core::mem::size_of::<Tm>(), 44);
    assert_eq!(core::mem::offset_of!(Tm, tm_zone), 40);
    let mut buffer = MaybeUninit::<Tm>::uninit();
    let output = buffer.as_mut_ptr();
    for (time, date, clock, weekday, year_day) in [
        (-2_203_891_200, (0, 2, 1), (0, 0, 0), 4, 59), // 1900-03-01
        (-1, (69, 11, 31), (23, 59, 59), 3, 364),
        (0, (70, 0, 1), (0, 0, 0), 4, 0),
        (951_782_400, (100, 1, 29), (0, 0, 0), 2, 59), // 2000-02-29
        (2_147_483_648, (138, 0, 19), (3, 14, 8), 2, 18),
    ] {
        assert_eq!(unsafe { gmtime_r(&time, output) }, output);
        let value = unsafe { &*output };
        assert_eq!((value.tm_year, value.tm_mon, value.tm_mday), date);
        assert_eq!((value.tm_hour, value.tm_min, value.tm_sec), clock);
        assert_eq!((value.tm_wday, value.tm_yday), (weekday, year_day));
        assert_eq!((value.tm_isdst, value.tm_gmtoff), (0, 0));
        assert_eq!(unsafe { CStr::from_ptr(value.tm_zone) }.to_bytes(), b"UTC");
    }
    let static_output = unsafe { gmtime(&0) };
    assert!(!static_output.is_null());
    assert_eq!(unsafe { (*static_output).tm_year }, 70);
    assert_eq!(unsafe { gmtime(&-1) }, static_output);
    assert_eq!(unsafe { (*static_output).tm_year }, 69);
    assert_eq!(unsafe { errno.read() }, ENOENT as i32);

    assert!(unsafe { gmtime_r(&i64::MAX, output) }.is_null());
    assert_eq!(unsafe { errno.read() }, EOVERFLOW as i32);
    assert_eq!(unsafe { (*output).tm_year }, 138);

    let year = i64::from(i32::MAX) + 1900;
    let last = days_from_civil(year + 1, 1, 1) * SECONDS_PER_DAY - 1;
    assert_eq!(unsafe { gmtime_r(&last, output) }, output);
    assert_eq!(unsafe { (*output).tm_year }, i32::MAX);
    assert!(unsafe { gmtime_r(&(last + 1), output) }.is_null());
    assert_eq!(unsafe { errno.read() }, EOVERFLOW as i32);
    assert!(unsafe { gmtime(&i64::MIN) }.is_null());
    assert_eq!(unsafe { errno.read() }, EOVERFLOW as i32);
}

fn check_local_calendar() {
    use core::{ffi::CStr, mem::MaybeUninit};
    use dcpu32_user::ffi::{
        self, gmtime, localtime, localtime_r, setenv, tzset, unsetenv, Tm, TZ_HAS_DAYLIGHT,
        TZ_NAMES, TZ_STANDARD_WEST,
    };
    use dcpu32_user::{ENOENT, EOVERFLOW};

    let errno = ffi::__dcpu_errno_location();
    unsafe {
        assert_eq!(setenv(c"TZ".as_ptr(), c"EST5EDT,M3.2.0,M11.1.0".as_ptr(), 1), 0);
        errno.write(ENOENT as i32);
        tzset();
        assert_eq!((*(&raw const TZ_STANDARD_WEST), *(&raw const TZ_HAS_DAYLIGHT)), (18_000, 1));
        assert_eq!(CStr::from_ptr(TZ_NAMES[0]).to_bytes(), b"EST");
        assert_eq!(CStr::from_ptr(TZ_NAMES[1]).to_bytes(), b"EDT");

        let mut winter = MaybeUninit::<Tm>::uninit();
        let mut summer = MaybeUninit::<Tm>::uninit();
        assert_eq!(localtime_r(&1_710_053_999, winter.as_mut_ptr()), winter.as_mut_ptr());
        assert_eq!(localtime_r(&1_710_054_000, summer.as_mut_ptr()), summer.as_mut_ptr());
        let winter = winter.assume_init_ref();
        let summer = summer.assume_init_ref();
        assert_eq!((winter.tm_hour, winter.tm_min, winter.tm_sec), (1, 59, 59));
        assert_eq!((summer.tm_hour, summer.tm_min, summer.tm_sec), (3, 0, 0));
        assert_eq!((winter.tm_gmtoff, winter.tm_isdst), (-18_000, 0));
        assert_eq!((summer.tm_gmtoff, summer.tm_isdst), (-14_400, 1));
        assert_eq!(CStr::from_ptr(winter.tm_zone).to_bytes(), b"EST");
        assert_eq!(CStr::from_ptr(summer.tm_zone).to_bytes(), b"EDT");
        assert_eq!(errno.read(), ENOENT as i32);

        let utc = gmtime(&0);
        let local = localtime(&0);
        assert_eq!(local, utc);
        assert!(!local.is_null());
        assert_eq!(((*local).tm_year, (*local).tm_mon, (*local).tm_mday, (*local).tm_hour),
            (69, 11, 31, 19));

        assert!(localtime(&i64::MAX).is_null());
        assert_eq!(errno.read(), EOVERFLOW as i32);
        assert_eq!(setenv(c"TZ".as_ptr(), c"CST6".as_ptr(), 1), 0);
        assert!(localtime(&i64::MIN).is_null());
        assert_eq!(errno.read(), EOVERFLOW as i32);
        assert_eq!((*(&raw const TZ_STANDARD_WEST), *(&raw const TZ_HAS_DAYLIGHT)), (21_600, 0));
        assert_eq!(CStr::from_ptr(TZ_NAMES[0]).to_bytes(), b"CST");

        assert_eq!(setenv(c"TZ".as_ptr(), c"<+03>-3".as_ptr(), 1), 0);
        let mut converted = MaybeUninit::<Tm>::uninit();
        assert_eq!(localtime_r(&0, converted.as_mut_ptr()), converted.as_mut_ptr());
        let converted = converted.assume_init_ref();
        assert_eq!(converted.tm_hour, 3);
        assert_eq!(CStr::from_ptr(converted.tm_zone).to_bytes(), b"+03");
        assert_eq!(CStr::from_ptr(TZ_NAMES[0]).to_bytes(), b"CST");
        assert_eq!((*(&raw const TZ_STANDARD_WEST), *(&raw const TZ_HAS_DAYLIGHT)), (21_600, 0));
        assert_eq!((*localtime(&0)).tm_hour, 3);
        assert_eq!((*(&raw const TZ_STANDARD_WEST), *(&raw const TZ_HAS_DAYLIGHT)), (-10_800, 0));
        assert_eq!(CStr::from_ptr(TZ_NAMES[0]).to_bytes(), b"+03");

        assert_eq!(unsetenv(c"TZ".as_ptr()), 0);
        assert_eq!((*localtime(&0)).tm_hour, 0);
        assert_eq!((*(&raw const TZ_STANDARD_WEST), *(&raw const TZ_HAS_DAYLIGHT)), (0, 0));
        assert_eq!(CStr::from_ptr(TZ_NAMES[0]).to_bytes(), b"UTC");
    }
}

fn check_mktime() {
    use core::{ffi::CStr, mem::MaybeUninit, ptr::addr_of_mut};
    use dcpu32_user::ffi::{self, mktime, setenv, unsetenv, Tm};
    use dcpu32_user::{ENOENT, EOVERFLOW};

    // Leave the unused fields uninitialized, as a C caller can.
    fn input(fields: [i32; 6], dst: i32) -> MaybeUninit<Tm> {
        let mut tm = MaybeUninit::<Tm>::uninit();
        let out = tm.as_mut_ptr();
        let [year, month, day, hour, minute, second] = fields;
        unsafe {
            addr_of_mut!((*out).tm_year).write(year);
            addr_of_mut!((*out).tm_mon).write(month);
            addr_of_mut!((*out).tm_mday).write(day);
            addr_of_mut!((*out).tm_hour).write(hour);
            addr_of_mut!((*out).tm_min).write(minute);
            addr_of_mut!((*out).tm_sec).write(second);
            addr_of_mut!((*out).tm_isdst).write(dst);
            addr_of_mut!((*out).tm_wday).write(-1);
        }
        tm
    }

    let errno = ffi::__dcpu_errno_location();
    unsafe {
        assert_eq!(setenv(c"TZ".as_ptr(), c"UTC0".as_ptr(), 1), 0);
        errno.write(ENOENT as i32);
        let mut tm = input([99, 14, 0, 1, -120, 3600], 1);
        assert_eq!(mktime(tm.as_mut_ptr()), 951_782_400);
        let tm = tm.assume_init_ref();
        assert_eq!((tm.tm_year, tm.tm_mon, tm.tm_mday, tm.tm_wday, tm.tm_yday), (100, 1, 29, 2, 59));
        assert_eq!((tm.tm_hour, tm.tm_min, tm.tm_sec, tm.tm_isdst), (0, 0, 0, 0));
        assert_eq!(CStr::from_ptr(tm.tm_zone).to_bytes(), b"UTC");

        let mut before_epoch = input([70, 0, 1, 0, 0, -1], -1);
        assert_eq!(mktime(before_epoch.as_mut_ptr()), -1);
        assert_eq!(before_epoch.assume_init_ref().tm_wday, 3);
        assert_eq!(errno.read(), ENOENT as i32);
        for fields in [[i32::MAX, 12, 1, 0, 0, 0], [i32::MIN, 0, 0, 0, 0, 0]] {
            let mut overflow = input(fields, -1);
            let out = overflow.as_mut_ptr();
            assert_eq!(mktime(out), -1);
            assert_eq!(errno.read(), EOVERFLOW as i32);
            assert_eq!(addr_of_mut!((*out).tm_wday).read(), -1);
        }

        assert_eq!(setenv(c"TZ".as_ptr(), c"EST5EDT,M3.2.0,M11.1.0".as_ptr(), 1), 0);
        for (request, dst, seconds, hour, effective_dst, offset) in [
            ([124, 10, 3, 1, 30, 0],  0, 1_730_615_400, 1, 0, -18_000),
            ([124, 10, 3, 1, 30, 0],  2, 1_730_611_800, 1, 1, -14_400),
            ([124, 10, 3, 1, 30, 0], -1, 1_730_611_800, 1, 1, -14_400),
            ([124,  2, 10, 2, 30, 0], -1, 1_710_055_800, 3, 1, -14_400),
            ([124,  2, 10, 2, 30, 0],  1, 1_710_052_200, 1, 0, -18_000),
        ] {
            let mut tm = input(request, dst);
            assert_eq!(mktime(tm.as_mut_ptr()), seconds);
            let tm = tm.assume_init_ref();
            assert_eq!((tm.tm_hour, tm.tm_min, tm.tm_isdst, tm.tm_gmtoff), (hour, 30, effective_dst, offset));
            let abbreviation = if effective_dst == 0 { b"EST" } else { b"EDT" };
            assert_eq!(CStr::from_ptr(tm.tm_zone).to_bytes(), abbreviation);
        }
        assert_eq!(unsetenv(c"TZ".as_ptr()), 0);
    }
}

fn check_strftime() {
    use core::{mem::MaybeUninit, ptr::addr_of_mut};
    use dcpu32_user::ffi::{self, gmtime, localtime, setenv, strftime, unsetenv, Tm};
    use dcpu32_user::{ENOENT, ERANGE};

    let errno = ffi::__dcpu_errno_location();
    unsafe {
        assert_eq!(setenv(c"TZ".as_ptr(), c"UTC0".as_ptr(), 1), 0);
        errno.write(ENOENT as i32);
        let mut partial = MaybeUninit::<Tm>::uninit();
        let partial = partial.as_mut_ptr();
        addr_of_mut!((*partial).tm_year).write(70);
        let mut output = [0xa5u8; 100];
        let out = output.as_mut_ptr().cast();
        let format = b"\xff%Y\0".as_ptr().cast();
        assert_eq!(strftime(out, 6, format, partial), 5);
        assert_eq!(&output[..7], b"\xff1970\0\xa5");
        assert_eq!(strftime(out, 5, format, partial), 0);
        assert_eq!(errno.read(), ERANGE as i32);
        assert_eq!(output[6], 0xa5);
        errno.write(ENOENT as i32);
        assert_eq!(strftime(out, 1, c"".as_ptr(), partial), 0);
        assert_eq!(output[0], 0);
        assert_eq!(errno.read(), ENOENT as i32);
        output[0] = 0xa5;
        assert_eq!(strftime(out, 0, c"".as_ptr(), partial), 0);
        assert_eq!(output[0], 0xa5);
        assert_eq!(errno.read(), ERANGE as i32);

        let tm = gmtime(&1_609_459_200);
        let format = c"%F %G-W%V-%u %U %W %s %z %Z %+13F";
        let expected = b"2021-01-01 2020-W53-5 00 00 1609459200 +0000 UTC +002021-01-01";
        let length = strftime(out, output.len(), format.as_ptr(), tm);
        assert_eq!(length, expected.len());
        assert_eq!(&output[..length], expected);
        assert_eq!(output[length], 0);

        assert_eq!(setenv(c"TZ".as_ptr(), c"EST5EDT,M3.2.0,M11.1.0".as_ptr(), 1), 0);
        let tm = localtime(&1_710_054_000);
        let format = c"%c %r %Ob %z %Z %s";
        let expected = b"Sun Mar 10 03:00:00 2024 03:00:00 AM Mar -0400 EDT 1710054000";
        let length = strftime(out, output.len(), format.as_ptr(), tm);
        assert_eq!(length, expected.len());
        assert_eq!(&output[..length], expected);
        assert_eq!(output[length], 0);

        addr_of_mut!((*partial).tm_isdst).write(-1);
        assert_eq!(strftime(out, output.len(), c"[%z%Z]".as_ptr(), partial), 2);
        assert_eq!(&output[..3], b"[]\0");
        assert_eq!(unsetenv(c"TZ".as_ptr()), 0);
    }
}

fn check_wcsftime() {
    use dcpu32_user::{ffi::{__dcpu_errno_location, gmtime, setenv, unsetenv, wcsftime}, ENOENT, ERANGE};

    const LITERAL: i32 = 0x1025;
    let mut pattern = b"_%F %z %%\0".map(i32::from);
    pattern[0] = LITERAL;
    let mut expected = b"_2021-01-01 +0000 %".map(i32::from);
    expected[0] = LITERAL;
    let mut output = [-1; 21];
    unsafe {
        assert_eq!(setenv(c"TZ".as_ptr(), c"UTC0".as_ptr(), 1), 0);
        let tm = gmtime(&1_609_459_200);
        let errno = __dcpu_errno_location();
        errno.write(ENOENT as i32);
        assert_eq!(wcsftime(output.as_mut_ptr(), 20, pattern.as_ptr(), tm), expected.len());
        assert_eq!(&output[..expected.len()], &expected);
        assert_eq!(output[19..], [0, -1]);
        assert_eq!(errno.read(), ENOENT as i32);

        assert_eq!(wcsftime(output.as_mut_ptr(), 19, pattern.as_ptr(), tm), 0);
        assert_eq!(errno.read(), ERANGE as i32);
        assert_eq!(output[20], -1);
        assert_eq!(wcsftime(core::ptr::null_mut(), 0, pattern.as_ptr(), tm), 0);
        assert_eq!(errno.read(), ERANGE as i32);

        let expanded = b"%+13F\0".map(i32::from);
        assert_eq!(wcsftime(output.as_mut_ptr(), output.len(), expanded.as_ptr(), tm), 13);
        assert_eq!(output[..14], b"+002021-01-01\0".map(i32::from));

        errno.write(ENOENT as i32);
        assert_eq!(wcsftime(output.as_mut_ptr(), 1, [0].as_ptr(), tm), 0);
        assert_eq!(output[0], 0);
        assert_eq!(errno.read(), ENOENT as i32);
        assert_eq!(unsetenv(c"TZ".as_ptr()), 0);
    }
}

fn check_strptime() {
    use core::{ffi::CStr, mem::MaybeUninit, ptr::addr_of_mut};
    use dcpu32_user::ffi::{self, mktime, setenv, strptime, unsetenv, Tm};
    use dcpu32_user::ENOENT;

    unsafe {
        let tm = MaybeUninit::<Tm>::zeroed().assume_init();
        let mut tm = Tm { tm_isdst: -1, ..tm };
        let errno = ffi::__dcpu_errno_location();
        assert_eq!(setenv(c"TZ".as_ptr(), c"UTC0".as_ptr(), 1), 0);
        errno.write(ENOENT as i32);
        let input = c"tUEsDaY,\x0b29 fEbRuArY 2000 12:01:02 am;tail";
        let pattern = c"%A, %d %B %Y %r";
        let end = strptime(input.as_ptr(), pattern.as_ptr(), &mut tm);
        assert!(!end.is_null());
        assert_eq!(CStr::from_ptr(end).to_bytes(), b";tail");
        assert_eq!((tm.tm_year, tm.tm_mon, tm.tm_mday, tm.tm_wday, tm.tm_yday), (100, 1, 29, 2, 59));
        assert_eq!((tm.tm_hour, tm.tm_min, tm.tm_sec, tm.tm_isdst), (0, 1, 2, -1));
        assert_eq!(mktime(&mut tm), 951_782_462);
        assert_eq!(errno.read(), ENOENT as i32);

        assert!(!strptime(c"04 20 060".as_ptr(), c"%y %C %j".as_ptr(), &mut tm).is_null());
        assert_eq!((tm.tm_year, tm.tm_mon, tm.tm_mday, tm.tm_yday), (104, 1, 29, 59));
        assert!(!strptime(c"2104".as_ptr(), c"%C%y".as_ptr(), &mut tm).is_null());
        assert_eq!(tm.tm_year, 204);
        for (text, year) in [(c"69", 69), (c"68", 168)] {
            assert!(!strptime(text.as_ptr(), c"%y".as_ptr(), &mut tm).is_null());
            assert_eq!(tm.tm_year, year);
        }
        let end = strptime(c"+002024-03-10!".as_ptr(), c"%+13F".as_ptr(), &mut tm);
        assert!(!end.is_null());
        assert_eq!(CStr::from_ptr(end).to_bytes(), b"!");
        assert_eq!((tm.tm_year, tm.tm_mon, tm.tm_mday, tm.tm_wday, tm.tm_yday), (124, 2, 10, 0, 69));

        assert_eq!(setenv(c"TZ".as_ptr(), c"EST5EDT,M3.2.0,M11.1.0".as_ptr(), 1), 0);
        assert!(!strptime(c"edt -0400".as_ptr(), c"%Z %z".as_ptr(), &mut tm).is_null());
        assert_eq!((tm.tm_isdst, tm.tm_gmtoff), (1, -14_400));
        assert_eq!(CStr::from_ptr(tm.tm_zone).to_bytes(), b"EDT");
        assert!(!strptime(c"-1".as_ptr(), c"%s".as_ptr(), &mut tm).is_null());
        assert_eq!((tm.tm_year, tm.tm_mon, tm.tm_mday, tm.tm_sec, tm.tm_isdst), (69, 11, 31, 59, 0));
        assert_eq!(CStr::from_ptr(tm.tm_zone).to_bytes(), b"UTC");

        let mut partial = MaybeUninit::<Tm>::uninit();
        let out = partial.as_mut_ptr();
        addr_of_mut!((*out).tm_isdst).write(-1);
        assert!(strptime(c"2024-99-08".as_ptr(), c"%F".as_ptr(), out).is_null());
        assert!(!strptime(c"11".as_ptr(), c"%m".as_ptr(), out).is_null());
        assert_eq!(addr_of_mut!((*out).tm_mon).read(), 10);
        assert_eq!(addr_of_mut!((*out).tm_isdst).read(), -1);
        assert_eq!(unsetenv(c"TZ".as_ptr()), 0);
    }
}

fn check_localized_calendar_names_and_digits() {
    use core::{ffi::CStr, mem::MaybeUninit};
    use dcpu32_user::{
        encoding::conversion::LocaleCodeset,
        ffi::{setenv, setlocale, strftime, strptime, unsetenv, Tm, LC_TIME},
        locale_data::{posix_time_fields, write_time_record},
        mkdir, open_mode, rmdir, unlink, O_CREAT, O_EXCL, O_WRONLY,
    };

    let dir = b"/tmp/calendar-case";
    let path = b"/tmp/calendar-case/LC_TIME";
    mkdir(dir, 0o700).unwrap();
    let mut fields = posix_time_fields();
    fields[20] = c"Ⱥ";
    fields[21] = c"ⱥland";
    fields[68] = c"〇;一;二";
    fields[69] = c"+:1:2020/01/01:+*:Ⱥ:%EC %Ey";
    let mut record = [0; 1024];
    let bytes = write_time_record(&fields, LocaleCodeset::UTF8, &mut record).unwrap();
    let fd = open_mode(path, O_WRONLY | O_CREAT | O_EXCL, 0o600).unwrap();
    assert_eq!(write(fd, bytes), Ok(bytes.len()));
    close(fd).unwrap();

    unsafe {
        assert_eq!(setenv(c"LOCPATH".as_ptr(), c"/tmp".as_ptr(), 1), 0);
        assert!(!setlocale(LC_TIME, c"calendar-case".as_ptr()).is_null());
        let mut tm = MaybeUninit::<Tm>::zeroed().assume_init();
        for (text, month, tail) in [
            (c"ⱥ!", 0, c"!"),
            (c"ȺLAND!", 1, c"!"),
            (c"ⱥland\xff", 1, c"\xff"),
        ] {
            let end = strptime(text.as_ptr(), c"%B".as_ptr(), &mut tm);
            assert!(!end.is_null(), "strptime failed for {text:?}");
            assert_eq!(CStr::from_ptr(end), tail);
            assert_eq!(tm.tm_mon, month);
        }
        let end = strptime(c"ⱥ 1!".as_ptr(), c"%EC %Ey".as_ptr(), &mut tm);
        assert!(!end.is_null());
        assert_eq!(CStr::from_ptr(end), c"!");
        assert_eq!(tm.tm_year, 120);

        tm.tm_mday = 2;
        let mut day = [0; 16];
        assert_eq!(strftime(day.as_mut_ptr(), day.len(), c"%Od!".as_ptr(), &tm), 7);
        assert_eq!(CStr::from_ptr(day.as_ptr()), c"〇二!");
        for format in [c"%Od", c"%Oe"] {
            for text in [CStr::from_ptr(day.as_ptr()), c"二!", c" 二!", c"02!"] {
                tm.tm_mday = 0;
                let end = strptime(text.as_ptr(), format.as_ptr(), &mut tm);
                assert!(!end.is_null(), "strptime failed for {text:?} with {format:?}");
                assert_eq!(CStr::from_ptr(end), c"!");
                assert_eq!(tm.tm_mday, 2);
            }
        }
        assert!(!setlocale(LC_TIME, c"C".as_ptr()).is_null());
        assert_eq!(unsetenv(c"LOCPATH".as_ptr()), 0);
    }

    unlink(path).unwrap();
    rmdir(dir).unwrap();
}

fn check_localized_calendar_input() {
    use core::{ffi::CStr, mem::MaybeUninit};
    use dcpu32_user::{
        encoding::conversion::LocaleCodeset,
        ffi::{getdate, isspace, setenv, setlocale, strptime, unsetenv, Tm, LC_CTYPE},
        locale_data::classes::{complete_mask, write_class_record, Class},
        mkdir, open_mode, rmdir, unlink, O_CREAT, O_EXCL, O_WRONLY,
    };

    let dir = b"/tmp/calendar-ctype";
    let path = b"/tmp/calendar-ctype/LC_CTYPE";
    let mask = b"/tmp/calendar-mask";
    let legacy_mask = b"/tmp/calendar-mask-cp1251";
    mkdir(dir, 0o700).unwrap();
    let mut record = [0; 128];
    let codeset = LocaleCodeset::named(b"CP1251").unwrap();
    let classes = b"\t\n\x0b\x0c\r ".iter().map(|&byte| (char::from(byte), Class::Space.bit())).chain([
        ('\u{a0}', Class::Space.bit()),
        ('Б', complete_mask('Б', Class::Upper.bit(), 0).unwrap()),
        ('а', complete_mask('а', Class::Lower.bit(), 0).unwrap()),
    ]);
    let bytes = write_class_record(codeset, b"", classes,
        [[('Б', 'а')].into_iter(), [('а', 'Б')].into_iter()],
        core::iter::empty::<(&[u8], core::iter::Empty<char>)>(), &mut record).unwrap();
    for (name, data) in [
        (path.as_slice(), bytes),
        (mask.as_slice(), "Ⱥ\u{2003}%Y\u{2003}%m-%d\n".as_bytes()),
        (legacy_mask.as_slice(), b"\xc1 %Y %m-%d\n"),
    ] {
        let fd = open_mode(name, O_WRONLY | O_CREAT | O_EXCL, 0o600).unwrap();
        assert_eq!(write(fd, data), Ok(data.len()));
        close(fd).unwrap();
    }

    unsafe {
        assert_eq!(setenv(c"LOCPATH".as_ptr(), c"/tmp".as_ptr(), 1), 0);
        assert!(!setlocale(LC_CTYPE, c"calendar-ctype".as_ptr()).is_null());
        assert_ne!(isspace(0xa0), 0);
        let mut tm = MaybeUninit::<Tm>::zeroed().assume_init();
        for (text, format) in [
            (c"2024\xa0\xa001!", c"%Y%n%m"),
            (c"2024 01!", c"%Y\xa0%m"),
        ] {
            let end = strptime(text.as_ptr(), format.as_ptr(), &mut tm);
            assert!(!end.is_null(), "strptime failed for {text:?}");
            assert_eq!(CStr::from_ptr(end), c"!");
            assert_eq!((tm.tm_year, tm.tm_mon), (124, 0));
        }

        assert_eq!(setenv(c"TZ".as_ptr(), c"UTC0".as_ptr(), 1), 0);
        assert_eq!(setenv(c"DATEMSK".as_ptr(), c"/tmp/calendar-mask-cp1251".as_ptr(), 1), 0);
        let parsed = getdate(c"\xe0 2024 01-02".as_ptr());
        assert!(!parsed.is_null(), "getdate must use the installed case mapping");
        assert_eq!(((*parsed).tm_year, (*parsed).tm_mon, (*parsed).tm_mday), (124, 0, 2));
        assert!(getdate(c"\xe1 2024 01-02".as_ptr()).is_null());

        assert!(!setlocale(LC_CTYPE, c"C.UTF-8".as_ptr()).is_null());
        assert!(strptime(c"\u{2003}2024".as_ptr(), c"%n%Y".as_ptr(), &mut tm).is_null());
        assert!(strptime(c"ⱥ 2024".as_ptr(), c"Ⱥ %Y".as_ptr(), &mut tm).is_null());
        assert_eq!(setenv(c"DATEMSK".as_ptr(), c"/tmp/calendar-mask".as_ptr(), 1), 0);
        let text = c"\u{2003}ⱥ\u{2003}2024\u{2003}01-02\u{2003}";
        let parsed = getdate(text.as_ptr());
        assert!(!parsed.is_null());
        assert_eq!(((*parsed).tm_year, (*parsed).tm_mon, (*parsed).tm_mday), (124, 0, 2));
        for variable in [c"DATEMSK", c"LOCPATH", c"TZ"] {
            assert_eq!(unsetenv(variable.as_ptr()), 0);
        }
        assert!(!setlocale(LC_CTYPE, c"C".as_ptr()).is_null());
    }
    unlink(path).unwrap();
    unlink(mask).unwrap();
    unlink(legacy_mask).unwrap();
    rmdir(dir).unwrap();
}

fn check_calendar_text() {
    use core::{ffi::CStr, ptr, slice};
    use dcpu32_user::ffi::{__dcpu_errno_location, asctime, asctime_r, ctime, ctime_r, gmtime, setenv, unsetenv};
    use dcpu32_user::EOVERFLOW;

    unsafe {
        let tm = gmtime(&1_710_054_000);
        let text = asctime(tm);
        assert!(!text.is_null());
        assert_eq!(slice::from_raw_parts(text.cast::<u8>(), 26), b"Sun Mar 10 07:00:00 2024\n\0");
        assert_eq!(setenv(c"TZ".as_ptr(), c"EST5EDT,M3.2.0,M11.1.0".as_ptr(), 1), 0);
        let mut utc = [b'!'; 27];
        let mut zoned = [b'!'; 27];
        let utc_ptr = utc.as_mut_ptr().cast();
        let zoned_ptr = zoned.as_mut_ptr().cast();
        assert_eq!(asctime_r(tm, utc_ptr), utc_ptr);
        assert_eq!(ctime_r(&1_710_054_000, zoned_ptr), zoned_ptr);
        assert_eq!(&utc, b"Sun Mar 10 07:00:00 2024\n\0!");
        assert_eq!(&zoned, b"Sun Mar 10 03:00:00 2024\n\0!");
        assert_eq!((*tm).tm_hour, 7);
        assert_eq!(CStr::from_ptr(text).to_bytes(), b"Sun Mar 10 07:00:00 2024\n");
        assert!(ctime_r(&i64::MAX, zoned_ptr).is_null());
        assert_eq!(*__dcpu_errno_location(), EOVERFLOW as i32);
        assert_eq!(&zoned, b"Sun Mar 10 03:00:00 2024\n\0!");
        let local = ctime(&1_710_054_000);
        assert_eq!(local, text);
        assert_eq!(CStr::from_ptr(local).to_bytes(), b"Sun Mar 10 03:00:00 2024\n");
        assert_eq!((*tm).tm_hour, 3);

        (*tm).tm_year = 8100;
        assert!(asctime(tm).is_null());
        assert!(asctime_r(tm, utc_ptr).is_null());
        assert_eq!(*__dcpu_errno_location(), EOVERFLOW as i32);
        assert_eq!(&utc, b"Sun Mar 10 07:00:00 2024\n\0!");
        assert_eq!(CStr::from_ptr(local).to_bytes(), b"Sun Mar 10 03:00:00 2024\n");
        assert!(asctime(ptr::null()).is_null());
        assert_eq!(unsetenv(c"TZ".as_ptr()), 0);
    }
}

fn check_getdate() {
    use core::ffi::CStr;
    use dcpu32_user::ffi::{getdate, setenv, unsetenv, GETDATE_ERR};
    use dcpu32_user::{mkfifo, open_mode, unlink, O_CREAT, O_EXCL, O_WRONLY};

    const MASK: &[u8] = b"/tmp/datemsk";
    let original = clock_gettime(CLOCK_REALTIME).unwrap();
    clock_settime(CLOCK_REALTIME, Timespec::new(1_700_000_000, 0)).unwrap();
    unsafe {
        let status = &raw const GETDATE_ERR;
        assert_eq!(unsetenv(c"DATEMSK".as_ptr()), 0);
        assert!(getdate(c"Wednesday".as_ptr()).is_null());
        assert_eq!(status.read(), 1);
        assert_eq!(setenv(c"DATEMSK".as_ptr(), c"/tmp/datemsk".as_ptr(), 1), 0);
        assert!(getdate(c"Wednesday".as_ptr()).is_null());
        assert_eq!(status.read(), 2);

        mkfifo(MASK, 0o600).unwrap();
        assert!(getdate(c"Wednesday".as_ptr()).is_null());
        assert_eq!(status.read(), 4);
        unlink(MASK).unwrap();

        let fd = open_mode(MASK, O_WRONLY | O_CREAT | O_EXCL, 0o600).unwrap();
        let masks = b"%m/%d/%y\n%d/%m/%y\nAt %T\n%A\n%B %a\n%B\n%Y-%m-%d %R %Z\nzone %Z";
        assert_eq!(write(fd, masks), Ok(masks.len()));
        close(fd).unwrap();
        assert_eq!(setenv(c"TZ".as_ptr(), c"UTC0".as_ptr(), 1), 0);
        for (input, date, time) in [
            (c"03/04/24", (124, 2, 4), (22, 13, 20)),
            (c"  wEdNeSdAy ", (123, 10, 15), (22, 13, 20)),
            (c"january", (124, 0, 1), (22, 13, 20)),
            (c"January FRIDAY", (124, 0, 5), (22, 13, 20)),
            (c"aT\t9:30:00", (123, 10, 15), (9, 30, 0)),
        ] {
            let result = getdate(input.as_ptr());
            assert!(!result.is_null());
            let tm = &*result;
            assert_eq!((tm.tm_year, tm.tm_mon, tm.tm_mday), date);
            assert_eq!((tm.tm_hour, tm.tm_min, tm.tm_sec), time);
        }
        for (input, error) in [
            (c"unmatched", 7),
            (c"02/31/24", 8),
            (c"13/01/24", 8),
        ] {
            assert!(getdate(input.as_ptr()).is_null());
            assert_eq!(status.read(), error);
        }

        assert_eq!(setenv(c"TZ".as_ptr(), c"EST5EDT,M3.2.0,M11.1.0".as_ptr(), 1), 0);
        let tm = getdate(c"2024-07-01 09:30 edt".as_ptr());
        assert!(!tm.is_null());
        assert_eq!(((*tm).tm_isdst, (*tm).tm_gmtoff), (1, -14_400));
        assert_eq!(CStr::from_ptr((*tm).tm_zone).to_bytes(), b"EDT");
        for input in [c"2024-07-01 09:30 EST", c"2024-07-01 09:30 PST"] {
            assert!(getdate(input.as_ptr()).is_null());
            assert_eq!(status.read(), 8);
        }

        assert_eq!(setenv(c"TZ".as_ptr(), c"EST5EST4,M3.2.0,M11.1.0".as_ptr(), 1), 0);
        let tm = getdate(c"2024-07-01 09:30 EST".as_ptr());
        assert!(!tm.is_null());
        assert_eq!(((*tm).tm_isdst, (*tm).tm_gmtoff), (1, -14_400));

        assert_eq!(setenv(c"TZ".as_ptr(), c":getdate-transition".as_ptr(), 1), 0);
        let tm = getdate(c"zone NEW".as_ptr());
        assert!(!tm.is_null());
        assert_eq!(((*tm).tm_hour, (*tm).tm_min, (*tm).tm_sec), (22, 13, 20));
        let tm = getdate(c"2020-09-13 12:45 NEW".as_ptr());
        assert!(!tm.is_null());
        assert_eq!(CStr::from_ptr((*tm).tm_zone), c"NEW");
        assert_eq!((*tm).tm_gmtoff, 0);
        let tm = getdate(c"2020-09-13 12:45 old".as_ptr());
        assert!(!tm.is_null());
        assert_eq!(CStr::from_ptr((*tm).tm_zone), c"OLD");
        assert_eq!((*tm).tm_gmtoff, 3600);
        assert!(getdate(c"2019-01-02 12:00 NEW".as_ptr()).is_null());
        assert_eq!(status.read(), 8);
        assert!(getdate(c"2021-01-02 12:00 OLD".as_ptr()).is_null());
        assert_eq!(status.read(), 8);

        assert_eq!(unsetenv(c"DATEMSK".as_ptr()), 0);
        assert_eq!(unsetenv(c"TZ".as_ptr()), 0);
        unlink(MASK).unwrap();
    }
    clock_settime(CLOCK_REALTIME, original).unwrap();
}

fn check_locale() {
    use core::{ffi::{c_char, CStr}, ptr};
    use dcpu32_user::ffi::{
        self, duplocale, freelocale, getlocalename_l, gmtime, localeconv, newlocale, setenv, setlocale,
        strftime_l, unsetenv, uselocale, Lconv, LC_ALL, LC_ALL_MASK, LC_GLOBAL_LOCALE, LC_NUMERIC,
        LC_TIME, LC_TIME_MASK,
    };
    use dcpu32_user::ENOENT;

    unsafe {
        assert_eq!(CStr::from_ptr(setlocale(LC_ALL, ptr::null())).to_bytes(), b"C");
        assert_eq!(CStr::from_ptr(setlocale(LC_TIME, c"POSIX".as_ptr())).to_bytes(), b"C");
        assert!(setlocale(-1, ptr::null()).is_null());

        assert_eq!(setenv(c"LANG".as_ptr(), c"unsupported".as_ptr(), 1), 0);
        assert!(setlocale(LC_NUMERIC, c"".as_ptr()).is_null());
        assert_eq!(setenv(c"LC_TIME".as_ptr(), c"POSIX".as_ptr(), 1), 0);
        assert!(!setlocale(LC_TIME, c"".as_ptr()).is_null());
        assert!(setlocale(LC_ALL, c"".as_ptr()).is_null());
        assert_eq!(CStr::from_ptr(setlocale(LC_ALL, ptr::null())).to_bytes(), b"C");
        assert_eq!(setenv(c"LC_ALL".as_ptr(), c"C".as_ptr(), 1), 0);
        assert!(!setlocale(LC_ALL, c"".as_ptr()).is_null());

        let first = newlocale(LC_ALL_MASK, c"".as_ptr(), ptr::null_mut());
        assert!(!first.is_null());
        let copy = duplocale(LC_GLOBAL_LOCALE);
        assert!(!copy.is_null());
        assert_ne!(first, copy);
        assert_eq!(newlocale(LC_TIME_MASK, c"C".as_ptr(), copy), copy);
        assert!(newlocale(LC_TIME_MASK, c"unsupported".as_ptr(), copy).is_null());
        assert_eq!(ffi::__dcpu_errno_location().read(), ENOENT as i32);
        assert_eq!(CStr::from_ptr(getlocalename_l(LC_ALL, copy)).to_bytes(), b"C");
        assert_eq!(CStr::from_ptr(getlocalename_l(LC_TIME, LC_GLOBAL_LOCALE)).to_bytes(), b"C");

        assert_eq!(uselocale(first), LC_GLOBAL_LOCALE);
        assert_eq!(uselocale(ptr::null_mut()), first);
        assert_eq!(uselocale(copy), first);
        freelocale(first);
        let conv = &*localeconv();
        assert_eq!(core::mem::size_of::<Lconv>(), 56);
        assert_eq!(CStr::from_ptr(conv.decimal_point).to_bytes(), b".");
        assert_eq!(CStr::from_ptr(conv.thousands_sep).to_bytes(), b"");
        assert_eq!(conv.frac_digits, c_char::MAX);
        assert_eq!(conv.int_n_sign_posn, c_char::MAX);
        let tm = gmtime(&0);
        let mut output = [0; 11];
        assert_eq!(strftime_l(output.as_mut_ptr(), output.len(), c"%F".as_ptr(), tm, copy), 10);
        assert_eq!(CStr::from_ptr(output.as_ptr()).to_bytes(), b"1970-01-01");
        assert_eq!(uselocale(LC_GLOBAL_LOCALE), copy);
        freelocale(copy);
        assert_eq!(uselocale(ptr::null_mut()), LC_GLOBAL_LOCALE);
        for name in [c"LC_ALL", c"LC_TIME", c"LANG"] {
            assert_eq!(unsetenv(name.as_ptr()), 0);
        }
    }
}

fn check_langinfo() {
    use core::{ffi::CStr, mem::MaybeUninit, ptr};
    use dcpu32_user::ffi::{
        self, freelocale, gmtime, localeconv, newlocale, nl_langinfo, nl_langinfo_l, strftime_l,
        strptime, Tm, ABDAY_1, ABMON_12, AM_STR, CODESET, DAY_7, D_T_FMT, LC_ALL_MASK, MON_1,
        NOEXPR, PM_STR, RADIXCHAR, YESEXPR,
    };
    use dcpu32_user::ENOENT;

    unsafe {
        let locale = newlocale(LC_ALL_MASK, c"C".as_ptr(), ptr::null_mut());
        assert!(!locale.is_null());
        let errno = ffi::__dcpu_errno_location();
        errno.write(ENOENT as i32);
        for (item, expected) in [
            (CODESET, b"ISO-8859-1".as_slice()),
            (DAY_7, b"Saturday"),
            (ABDAY_1, b"Sun"),
            (MON_1, b"January"),
            (ABMON_12, b"Dec"),
            (AM_STR, b"AM"),
            (PM_STR, b"PM"),
            (YESEXPR, b"^[yY]"),
            (NOEXPR, b"^[nN]"),
            (RADIXCHAR, b"."),
            (RADIXCHAR - 1, b""), // ALT_DIGITS
            (RADIXCHAR + 1, b""), // THOUSEP
            (-1, b""),
        ] {
            assert_eq!(CStr::from_ptr(nl_langinfo(item)).to_bytes(), expected);
            assert_eq!(CStr::from_ptr(nl_langinfo_l(item, locale)).to_bytes(), expected);
        }
        assert_eq!(CStr::from_ptr(nl_langinfo(RADIXCHAR)), CStr::from_ptr((*localeconv()).decimal_point));
        let format = nl_langinfo_l(D_T_FMT, locale);
        assert_eq!(CStr::from_ptr(format).to_bytes(), b"%a %b %e %T %Y");
        let mut output = [0; 25];
        let time = gmtime(&0);
        assert_eq!(strftime_l(output.as_mut_ptr(), output.len(), format, time, locale), 24);
        assert_eq!(CStr::from_ptr(output.as_ptr()).to_bytes(), b"Thu Jan  1 00:00:00 1970");
        let mut parsed = MaybeUninit::<Tm>::zeroed().assume_init();
        assert_eq!(strptime(output.as_ptr(), format, &mut parsed), output.as_mut_ptr().add(24));
        assert_eq!((parsed.tm_year, parsed.tm_mon, parsed.tm_mday, parsed.tm_wday), (70, 0, 1, 4));
        assert_eq!(errno.read(), ENOENT as i32);
        freelocale(locale);
    }
}

fn check_message_queue_timeouts() {
    use dcpu32_user::{mqueue as mq, ETIMEDOUT, O_CREAT, O_EXCL, O_RDWR};

    fn realtime() -> (i64, i32) {
        let now = clock_gettime(CLOCK_REALTIME).unwrap();
        (now.tv_sec, now.tv_nsec)
    }

    fn deadline() -> Timespec {
        let (seconds, nanos) = realtime();
        let nanos = nanos + 20_000_000;
        Timespec::new(seconds + i64::from(nanos / 1_000_000_000), nanos % 1_000_000_000)
    }

    let name = b"/clock-mq";
    let queue = mq::mq_open(name, O_CREAT | O_EXCL | O_RDWR, 0o600,
        Some(mq::Limits { messages: 1, message_bytes: 8 })).unwrap();
    let mut output = [0; 8];
    let receive_until = deadline();
    assert_eq!(mq::mq_timedreceive(queue, &mut output, receive_until), Err(ETIMEDOUT));
    assert!(realtime() >= (receive_until.tv_sec, receive_until.tv_nsec));

    mq::mq_send(queue, b"keep", 1).unwrap();
    let send_until = deadline();
    assert_eq!(mq::mq_timedsend(queue, b"discard", 3, send_until), Err(ETIMEDOUT));
    assert!(realtime() >= (send_until.tv_sec, send_until.tv_nsec));
    assert_eq!(mq::mq_receive(queue, &mut output), Ok((1, 4)));
    assert_eq!(&output[..4], b"keep");
    mq::mq_close(queue).unwrap();
    mq::mq_unlink(name).unwrap();
}

fn run() -> i32 {
    check_utc_calendar();
    check_local_calendar();
    check_mktime();
    check_calendar_timestamp();
    check_strftime();
    check_wcsftime();
    check_strptime();
    check_localized_calendar_names_and_digits();
    check_localized_calendar_input();
    check_calendar_text();
    check_getdate();
    check_locale();
    check_langinfo();
    check_process_times();
    check_cpu_clocks();
    check_cpu_timers();
    check_realtime();
    check_message_queue_timeouts();
    check_alarm();
    check_sleep_seconds();
    check_process_timers();
    check_cpu_limit();
    check_priority();
    check_cpu_shares();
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
