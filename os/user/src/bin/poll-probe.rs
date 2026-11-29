#![no_std]
#![no_main]

use core::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use dcpu32_user::{
    close, exit, fork, getpid, open, pipe, pipe2, read, tcgetattr, tcsetattr, waitpid, write, EAGAIN, EBADF, EINTR, O_NONBLOCK, O_RDONLY, PIPE_BUF,
    poll::{poll, ppoll, PollFd, POLLERR, POLLHUP, POLLIN, POLLNVAL, POLLOUT, POLLRDNORM},
    signal::{kill, raise, sigaction, signal_bit, sigprocmask, SigAction,
             SA_RESTART, SIG_SETMASK, SIGUSR1, SIGUSR2},
    select::{pselect, select, FdSet, Timeval, FD_SETSIZE},
    termios::{ECHO, ISIG, TCSANOW},
    time::{monotonic_micros, nanosleep, Timespec},
};

dcpu32_user::entry!(run);
static SIGNAL_SEEN: AtomicBool = AtomicBool::new(false);

extern "C" fn signal_received(_: i32) {
    SIGNAL_SEEN.store(true, Relaxed);
}

static HANDLER_MASK: AtomicU32 = AtomicU32::new(u32::MAX);

extern "C" fn record_mask(_: i32) {
    HANDLER_MASK.store(sigprocmask(SIG_SETMASK, None).unwrap(), Relaxed);
}

fn check_ppoll() {
    const EINVAL: u32 = 22;
    let first = signal_bit(SIGUSR1).unwrap();
    let second = signal_bit(SIGUSR2).unwrap();
    let original = sigprocmask(SIG_SETMASK, Some(first)).unwrap();
    sigaction(SIGUSR1, Some(SigAction::handler(record_mask, 0, 0))).unwrap();

    // A previously pending signal competes with an already writable descriptor.
    raise(SIGUSR1).unwrap();
    let mut fds = [PollFd::new(1, POLLOUT)];
    assert_eq!(ppoll(&mut fds, Some(Timespec::new(0, 0)), Some(second)), Err(EINTR));
    assert_eq!(HANDLER_MASK.load(Relaxed), first | second);
    assert_eq!(sigprocmask(SIG_SETMASK, None), Ok(first));

    assert_eq!(ppoll(&mut fds, None, Some(second)), Ok(1));
    assert_eq!(fds[0].revents, POLLOUT);
    assert_eq!(sigprocmask(SIG_SETMASK, None), Ok(first));
    assert_eq!(ppoll(&mut fds, Some(Timespec::new(0, 1_000_000_000)), Some(second)), Err(EINVAL));
    assert_eq!(ppoll(&mut fds, Some(Timespec::new(-1, 0)), Some(second)), Err(EINVAL));

    let start = monotonic_micros().unwrap();
    assert_eq!(ppoll(&mut [], Some(Timespec::new(0, 1)), Some(second)), Ok(0));
    assert!(monotonic_micros().unwrap() > start);
    assert_eq!(sigprocmask(SIG_SETMASK, None), Ok(first));

    let parent = getpid().unwrap() as i32;
    sigaction(SIGUSR1, Some(SigAction::handler(record_mask, 0, SA_RESTART))).unwrap();
    for masked_during_wait in [false, true] {
        let before = if masked_during_wait { 0 } else { first };
        sigprocmask(SIG_SETMASK, Some(before)).unwrap();
        HANDLER_MASK.store(u32::MAX, Relaxed);
        let child = fork().unwrap();
        if child == 0 {
            nanosleep(Timespec::new(0, 20_000_000), None).unwrap();
            kill(parent, SIGUSR1).unwrap();
            exit(0);
        }
        let timeout = Some(Timespec::new(0, 150_000_000));
        if masked_during_wait {
            // A signal blocked by the temporary mask remains pending until restoration.
            assert_eq!(ppoll(&mut [], timeout, Some(first | second)), Ok(0));
            assert_eq!(HANDLER_MASK.load(Relaxed), first);
        } else {
            assert_eq!(ppoll(&mut [], timeout, Some(second)), Err(EINTR));
            assert_eq!(HANDLER_MASK.load(Relaxed), first | second);
        }
        assert_eq!(sigprocmask(SIG_SETMASK, None), Ok(before));
        assert_eq!(waitpid(child, 0), Ok((child, 0)));
    }
    sigprocmask(SIG_SETMASK, Some(original)).unwrap();
}

fn check_select(file: i32) {
    const EINVAL: u32 = 22;
    let zero = Some(Timeval { tv_sec: 0, tv_usec: 0 });
    let mut read_fds = FdSet::new();
    read_fds.insert(file);
    read_fds.insert((FD_SETSIZE - 1) as i32);
    let mut write_fds = read_fds;
    let mut error_fds = read_fds;

    assert_eq!(
        select(file + 1, Some(&mut read_fds), Some(&mut write_fds), Some(&mut error_fds), zero),
        Ok(3),
    );
    for set in [read_fds, write_fds, error_fds] {
        assert!(set.contains(file));
        assert!(!set.contains((FD_SETSIZE - 1) as i32));
    }
    read_fds.insert((FD_SETSIZE - 1) as i32);
    let saved = read_fds;
    assert_eq!(
        select(FD_SETSIZE as i32, Some(&mut read_fds), Some(&mut write_fds), None, zero),
        Err(EBADF),
    );
    assert_eq!(read_fds, saved);
    assert!(write_fds.contains(file));
    assert_eq!(select(-1, None, None, None, zero), Err(EINVAL));
    assert_eq!(select(FD_SETSIZE as i32 + 1, None, None, None, zero), Err(EINVAL));
    assert_eq!(
        select(file + 1, None, Some(&mut write_fds), None, Some(Timeval { tv_sec: 0, tv_usec: 1_000_000 })),
        Err(EINVAL),
    );
    assert!(write_fds.contains(file));

    let (reader, writer) = pipe().unwrap();
    close(writer).unwrap();
    let mut pipe_exception = FdSet::new();
    pipe_exception.insert(reader);
    let start = monotonic_micros().unwrap();
    let timeout = Some(Timeval { tv_sec: 0, tv_usec: 20_000 });
    assert_eq!(select(reader + 1, None, None, Some(&mut pipe_exception), timeout), Ok(0));
    assert!(monotonic_micros().unwrap() - start >= 20_000);
    assert_eq!(pipe_exception, FdSet::new());

    let mut pipe_read = FdSet::new();
    pipe_read.insert(reader);
    assert_eq!(select(reader + 1, Some(&mut pipe_read), None, None, zero), Ok(1));
    assert!(pipe_read.contains(reader));
    close(reader).unwrap();

    let usr1 = signal_bit(SIGUSR1).unwrap();
    let initial_mask = sigprocmask(SIG_SETMASK, Some(usr1)).unwrap();
    sigaction(SIGUSR1, Some(SigAction::handler(record_mask, 0, SA_RESTART))).unwrap();
    raise(SIGUSR1).unwrap();
    assert_eq!(pselect(file + 1, Some(&mut read_fds), None, None, None, Some(0)), Err(EINTR));
    assert_eq!(HANDLER_MASK.load(Relaxed), usr1);
    assert_eq!(sigprocmask(SIG_SETMASK, None), Ok(usr1));
    assert_eq!(read_fds, saved);
    sigprocmask(SIG_SETMASK, Some(initial_mask)).unwrap();
}

fn run() -> i32 {
    let file = open(b"/data", O_RDONLY).unwrap();
    let mut list = [
        PollFd { revents: -1, ..PollFd::new(-1, POLLIN) },
        PollFd::new(300, 0),
        PollFd::new(1, POLLOUT),
        PollFd::new(file, POLLIN | POLLRDNORM | POLLOUT),
    ];
    assert_eq!(poll(&mut list, 0), Ok(3));
    assert_eq!(list.map(|item| item.revents), [0, POLLNVAL, POLLOUT, POLLIN | POLLRDNORM | POLLOUT]);
    assert_eq!((list[3].fd, list[3].events), (file, POLLIN | POLLRDNORM | POLLOUT));
    check_select(file);
    assert_eq!(read(file, &mut [0]), Ok(1));
    close(file).unwrap();

    let (reader, writer) = pipe().unwrap();
    let mut input = [PollFd::new(reader, POLLIN)];
    let started = monotonic_micros().unwrap();
    assert_eq!(poll(&mut input, 15), Ok(0));
    assert!(monotonic_micros().unwrap() - started >= 15_000);
    assert_eq!(input[0].revents, 0);

    let child = fork().unwrap();
    if child == 0 {
        close(reader).unwrap();
        nanosleep(Timespec::new(0, 30_000_000), None).unwrap();
        assert_eq!(write(writer, b"x"), Ok(1));
        close(writer).unwrap();
        exit(0);
    }
    close(writer).unwrap();
    assert_eq!(poll(&mut input, -1), Ok(1));
    assert_ne!(input[0].revents & POLLIN, 0);
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    assert_eq!(poll(&mut input, 100), Ok(1));
    assert_eq!(input[0].revents, POLLIN | POLLHUP);
    let mut byte = [0];
    assert_eq!(read(reader, &mut byte), Ok(1));
    assert_eq!(byte, [b'x']);
    input[0].events = 0;
    assert_eq!(poll(&mut input, 0), Ok(1));
    assert_eq!(input[0].revents, POLLHUP);
    close(reader).unwrap();

    let (reader, writer) = pipe2(O_NONBLOCK).unwrap();
    let mut output = [PollFd::new(writer, POLLOUT)];
    let block = [0; PIPE_BUF];
    loop {
        match write(writer, &block) {
            Ok(count) => assert_eq!(count, block.len()),
            Err(EAGAIN) => break,
            Err(errno) => panic!("pipe fill: {errno}"),
        }
    }
    assert_eq!(poll(&mut output, 0), Ok(0));
    assert_eq!(read(reader, &mut byte), Ok(1));
    assert_eq!(poll(&mut output, 0), Ok(1));
    assert_eq!(output[0].revents, POLLOUT);

    close(reader).unwrap();
    output[0].events = 0;
    assert_eq!(poll(&mut output, 0), Ok(1));
    assert_eq!(output[0].revents, POLLERR);
    close(writer).unwrap();

    let started = monotonic_micros().unwrap();
    assert_eq!(poll(&mut [], 15), Ok(0));
    assert!(monotonic_micros().unwrap() - started >= 15_000);
    sigaction(SIGUSR1, Some(SigAction::handler(signal_received, 0, SA_RESTART))).unwrap();
    let parent = getpid().unwrap() as i32;
    let child = fork().unwrap();
    if child == 0 {
        nanosleep(Timespec::new(0, 30_000_000), None).unwrap();
        kill(parent, SIGUSR1).unwrap();
        exit(0);
    }
    assert_eq!(poll(&mut [], -1), Err(EINTR));
    assert!(SIGNAL_SEEN.load(Relaxed));
    assert_eq!(waitpid(child, 0), Ok((child, 0)));

    check_ppoll();

    let mut tty = tcgetattr(0).unwrap();
    tty.c_lflag &= !(ECHO | ISIG);
    tcsetattr(0, TCSANOW, &tty).unwrap();
    write(1, b"poll tty\n").unwrap();
    let mut tty = [PollFd::new(0, POLLIN)];
    assert_eq!(poll(&mut tty, 60), Ok(0));
    write(1, b"poll line\n").unwrap();
    assert_eq!(poll(&mut tty, 1000), Ok(1));
    assert_eq!(tty[0].revents, POLLIN);
    let mut line = [0; 2];
    assert_eq!(read(0, &mut line), Ok(2));
    assert_eq!(&line, b"x\n");
    write(1, b"poll ok\n").unwrap();
    0
}
