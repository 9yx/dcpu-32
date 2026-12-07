#![no_std]
#![no_main]
use dcpu32_user::{
    close, dup, exit, fork, getpid,
    linux_events::*,
    read,
    signal::{signal_bit, sigprocmask, sigqueue, SIGUSR1, SIG_BLOCK},
    time::{Itimerspec, Timespec, CLOCK_MONOTONIC},
    waitpid, write, EAGAIN, O_NONBLOCK,
};
#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    exit(run())
}
#[panic_handler]
fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    use core::fmt::{self, Write};
    struct Errout;
    impl Write for Errout {
        fn write_str(&mut self, s: &str) -> fmt::Result {
            write(2, s.as_bytes()).map(|_| ()).map_err(|_| fmt::Error)
        }
    }
    let _ = writeln!(Errout, "linux-events: {info}");
    exit(127)
}
fn cancel_on_clock_step() {
    use dcpu32_user::{time::{clock_gettime, clock_settime, nanosleep, CLOCK_REALTIME}, ECANCELED};

    let original = clock_gettime(CLOCK_REALTIME).unwrap();
    let later = Timespec::new(original.tv_sec + 60, 0);
    let far = Itimerspec { it_value: Timespec::new(later.tv_sec + 3600, 0), ..Itimerspec::default() };
    let flags = TFD_TIMER_ABSTIME | TFD_TIMER_CANCEL_ON_SET;
    let timer = timerfd_create(CLOCK_REALTIME, O_NONBLOCK).unwrap();
    let ep = epoll_create1(0).unwrap();
    epoll_ctl(ep, EPOLL_CTL_ADD, timer, Some(EpollEvent { events: EPOLLIN, data: 17 })).unwrap();
    clock_settime(CLOCK_REALTIME, later).unwrap();
    timerfd_settime(timer, flags, far).unwrap();
    let child = fork().unwrap();
    if child == 0 {
        nanosleep(Timespec::new(0, 10_000_000), None).unwrap();
        clock_settime(CLOCK_REALTIME, original).unwrap();
        exit(0);
    }
    let mut event = [EpollEvent::default()];
    assert_eq!(epoll_wait(ep, &mut event, 1000), Ok(1));
    assert_eq!(event[0], EpollEvent { events: EPOLLIN, data: 17 });
    let mut bytes = [0; 8];
    assert_eq!(read(timer, &mut bytes), Err(ECANCELED));
    assert_eq!(read(timer, &mut bytes), Err(EAGAIN));
    waitpid(child, 0).unwrap();
    clock_settime(CLOCK_REALTIME, later).unwrap();
    assert_eq!(timerfd_settime(timer, flags, far), Err(ECANCELED));
    assert!(timerfd_gettime(timer).unwrap().it_value.tv_sec > 0);
    assert_eq!(read(timer, &mut bytes), Err(EAGAIN));
    close(timer).unwrap();
    close(ep).unwrap();
    clock_settime(CLOCK_REALTIME, original).unwrap();
}

fn run() -> i32 {
    let ep = epoll_create1(0).unwrap();
    let fd = eventfd(0, O_NONBLOCK).unwrap();
    let alias = dup(fd).unwrap();
    let interest = EpollEvent {
        events: EPOLLIN | EPOLLET,
        data: 0xfedcba9876543210,
    };
    epoll_ctl(ep, EPOLL_CTL_ADD, fd, Some(interest)).unwrap();
    let mut output = [EpollEvent::default(); 4];
    let mut bytes = [0; 8];
    assert_eq!(epoll_wait(ep, &mut output, 0), Ok(0));
    close(fd).unwrap();
    let child = fork().unwrap();
    if child == 0 {
        write(alias, &3u64.to_le_bytes()).unwrap();
        exit(0);
    }
    waitpid(child, 0).unwrap();
    assert_eq!(epoll_wait(ep, &mut output, 100), Ok(1));
    assert_eq!(output[0].data, interest.data);
    assert_eq!(epoll_wait(ep, &mut output, 0), Ok(0));
    assert_eq!(read(alias, &mut bytes), Ok(8));
    assert_eq!(u64::from_le_bytes(bytes), 3);
    write(alias, &2u64.to_le_bytes()).unwrap();
    assert_eq!(epoll_wait(ep, &mut output, 0), Ok(1));
    close(alias).unwrap();
    let replacement = eventfd(1, O_NONBLOCK | EFD_SEMAPHORE).unwrap();
    assert_eq!(epoll_wait(ep, &mut output, 0), Ok(0));
    read(replacement, &mut bytes).unwrap();
    assert_eq!(u64::from_le_bytes(bytes), 1);
    assert_eq!(read(replacement, &mut bytes), Err(EAGAIN));
    let written = 7u64.to_le_bytes();
    assert_eq!(
        dcpu32_user::uio::writev(replacement, &[&written[..3], &written[3..]]),
        Ok(8)
    );
    let (a, b) = bytes.split_at_mut(5);
    assert_eq!(dcpu32_user::uio::readv(replacement, &mut [a, b]), Ok(8));
    assert_eq!(u64::from_le_bytes(bytes), 1);
    close(replacement).unwrap();

    let timer = timerfd_create(CLOCK_MONOTONIC, O_NONBLOCK).unwrap();
    epoll_ctl(
        ep,
        EPOLL_CTL_ADD,
        timer,
        Some(EpollEvent {
            events: EPOLLIN | EPOLLONESHOT,
            data: 42,
        }),
    )
    .unwrap();
    timerfd_settime(
        timer,
        0,
        Itimerspec {
            it_interval: Timespec::new(0, 1000000),
            it_value: Timespec::new(0, 1000000),
        },
    )
    .unwrap();
    assert_eq!(epoll_wait(ep, &mut output, 200), Ok(1));
    assert_eq!(output[0].data, 42);
    assert_eq!(epoll_wait(ep, &mut output, 0), Ok(0));
    assert_eq!(read(timer, &mut bytes), Ok(8));
    assert!(u64::from_le_bytes(bytes) >= 1);
    close(timer).unwrap();
    cancel_on_clock_step();
    let mask = signal_bit(SIGUSR1).unwrap();
    sigprocmask(SIG_BLOCK, Some(mask)).unwrap();
    let signals = signalfd(-1, mask, O_NONBLOCK).unwrap();
    epoll_ctl(
        ep,
        EPOLL_CTL_ADD,
        signals,
        Some(EpollEvent {
            events: EPOLLIN,
            data: 77,
        }),
    )
    .unwrap();
    let pid = getpid().unwrap();
    sigqueue(pid as i32, SIGUSR1, 321).unwrap();
    assert_eq!(epoll_wait(ep, &mut output, 100), Ok(1));
    assert_eq!(output[0].data, 77);
    let mut info = [0; 128];
    assert_eq!(read(signals, &mut info), Ok(128));
    assert_eq!(info[0], SIGUSR1 as u8);
    assert_eq!(u32::from_le_bytes(info[44..48].try_into().unwrap()), 321);
    assert_eq!(read(signals, &mut info), Err(EAGAIN));
    close(signals).unwrap();
    close(ep).unwrap();
    write(1, b"linux events ok\n").unwrap();
    0
}
