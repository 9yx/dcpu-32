#![no_std]
#![no_main]

use core::sync::atomic::{AtomicBool, Ordering::Relaxed};
use dcpu32_user::{
    close, exit, fork, getpid, open, pipe, pipe2, read, tcgetattr, tcsetattr, waitpid, write, EAGAIN, EINTR, O_NONBLOCK, O_RDONLY, PIPE_BUF,
    poll::{poll, PollFd, POLLERR, POLLHUP, POLLIN, POLLNVAL, POLLOUT, POLLRDNORM},
    signal::{kill, sigaction, SigAction, SA_RESTART, SIGUSR1},
    termios::{ECHO, ISIG, TCSANOW},
    time::{monotonic_micros, nanosleep, Timespec},
};

dcpu32_user::entry!(run);
static SIGNAL_SEEN: AtomicBool = AtomicBool::new(false);

extern "C" fn signal_received(_: i32) {
    SIGNAL_SEEN.store(true, Relaxed);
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
