#![no_std]
#![no_main]

use core::ptr::addr_of_mut;
use dcpu32_user::signal::{
    kill, sigaction, signal_bit, sigpending, sigprocmask, SigAction, SA_RESTART, SIGKILL,
    SIGPIPE, SIGUSR1, SIG_BLOCK, SIG_UNBLOCK,
};
use dcpu32_user::{
    close, dup, dup2, dup3, exit, fcntl, fork, lseek, pipe, pipe2, read, waitpid, write, EAGAIN,
    EBADF, EINTR, EPIPE, FD_CLOEXEC, FD_CLOFORK, F_DUPFD, F_DUPFD_CLOEXEC, F_DUPFD_CLOFORK, F_GETFD,
    F_GETFL, F_SETFD, F_SETFL, O_CLOEXEC, O_CLOFORK, O_NONBLOCK, O_WRONLY, PIPE_BUF, SEEK_CUR,
    WNOHANG,
};

dcpu32_user::entry!(run);

const BLOCKS: usize = 10;
static mut BROKEN_PIPE: u32 = 0;
static mut SIGNAL_ACK: i32 = -1;

extern "C" fn broken_pipe(signal: i32) {
    assert_eq!(signal, SIGPIPE);
    let count = addr_of_mut!(BROKEN_PIPE);
    unsafe { count.write_volatile(count.read_volatile() + 1) };
}

fn run() -> i32 {
    read_and_eof_after_fault();
    atomic_writes_and_backpressure();
    endpoint_lifetime();
    nonblocking_io();
    descriptor_inheritance();
    interrupted_read(0);
    interrupted_read(SA_RESTART);
    interrupted_write(0, 4096, 17, Err(EINTR));
    interrupted_write(SA_RESTART, 4096, 17, Ok(17));
    interrupted_write(SA_RESTART, 4096 - PIPE_BUF, 2 * PIPE_BUF, Ok(PIPE_BUF));
    killed_reader();
    let message = b"pipe read, backpressure and atomic writes ok\n";
    i32::from(write(1, message) != Ok(message.len()))
}

extern "C" fn notify_signal(signal: i32) {
    assert_eq!(signal, SIGUSR1);
    let ack = unsafe { addr_of_mut!(SIGNAL_ACK).read_volatile() };
    assert_eq!(write(ack, b"H"), Ok(1));
}

fn arm_signal(ack: i32, flags: u32) {
    unsafe { addr_of_mut!(SIGNAL_ACK).write_volatile(ack) };
    sigaction(SIGUSR1, Some(SigAction::handler(notify_signal, 0, flags))).unwrap();
    assert_eq!(write(ack, b"R"), Ok(1));
}

fn signal_blocked_child(child: i32, events: i32, signal: i32, turns: usize) {
    let mut mark = [0];
    assert_eq!(read(events, &mut mark), Ok(1));
    assert_eq!(mark, *b"R");
    // Let the child reach its pipe request, including multipart write setup.
    for _ in 0..turns {
        assert_eq!(waitpid(child, WNOHANG), Ok((0, 0)));
    }
    kill(child, signal).unwrap();
    if signal != SIGKILL {
        assert_eq!(read(events, &mut mark), Ok(1));
        assert_eq!(mark, *b"H");
    }
}

fn interrupted_read(flags: u32) {
    let (input, output) = pipe().unwrap();
    let (events, ack) = pipe().unwrap();
    let child = fork().unwrap();
    let mut byte = [0];
    if child == 0 {
        close(events).unwrap();
        close(output).unwrap();
        arm_signal(ack, flags);
        let result = read(input, &mut byte);
        if flags == SA_RESTART {
            assert_eq!(result, Ok(1));
            assert_eq!(byte, *b"Q");
        } else {
            assert_eq!(result, Err(EINTR));
        }
        exit(0);
    }
    close(ack).unwrap();
    signal_blocked_child(child, events, SIGUSR1, 12);
    assert_eq!(write(output, b"Q"), Ok(1));
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    close(output).unwrap();
    let expected = usize::from(flags == 0);
    assert_eq!(read(input, &mut byte), Ok(expected));
    if expected != 0 {
        assert_eq!(byte, *b"Q");
    }
    close(input).unwrap();
    close(events).unwrap();
}

fn interrupted_write(flags: u32, filled: usize, size: usize, expected: Result<usize, u32>) {
    let (input, output) = pipe().unwrap();
    let (events, ack) = pipe().unwrap();
    let mut data = [b'A'; 4096];
    assert_eq!(write(output, &data[..filled]), Ok(filled));
    let child = fork().unwrap();
    if child == 0 {
        close(input).unwrap();
        close(events).unwrap();
        arm_signal(ack, flags);
        assert_eq!(write(output, &[b'B'; 2 * PIPE_BUF][..size]), expected);
        exit(0);
    }
    close(output).unwrap();
    close(ack).unwrap();
    signal_blocked_child(child, events, SIGUSR1, 12 + 4 * size.div_ceil(8));
    assert_eq!(read(input, &mut data[..filled]), Ok(filled));
    assert!(data[..filled].iter().all(|&byte| byte == b'A'));
    let sent = expected.unwrap_or(0);
    if sent != 0 {
        assert_eq!(read(input, &mut data[..sent]), Ok(sent));
        assert!(data[..sent].iter().all(|&byte| byte == b'B'));
    }
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    assert_eq!(read(input, &mut data[..1]), Ok(0));
    close(input).unwrap();
    close(events).unwrap();
}

fn killed_reader() {
    let (input, output) = pipe().unwrap();
    let (events, ack) = pipe().unwrap();
    let child = fork().unwrap();
    if child == 0 {
        close(output).unwrap();
        close(events).unwrap();
        assert_eq!(write(ack, b"R"), Ok(1));
        let _ = read(input, &mut [0]);
        exit(99);
    }
    close(ack).unwrap();
    signal_blocked_child(child, events, SIGKILL, 12);
    assert_eq!(waitpid(child, 0), Ok((child, SIGKILL)));
    assert_eq!(write(output, b"Q"), Ok(1));
    let mut byte = [0];
    assert_eq!(read(input, &mut byte), Ok(1));
    assert_eq!(byte, *b"Q");
    close(output).unwrap();
    close(input).unwrap();
    close(events).unwrap();
}

fn nonblocking_io() {
    assert_eq!(pipe2(O_WRONLY), Err(22));
    let (input, output) = pipe2(O_NONBLOCK).unwrap();
    assert_eq!((input, output), (3, 4));
    let mut buffer = [0; 4096];
    assert_eq!(read(input, &mut buffer), Err(EAGAIN));
    assert_eq!(read(input, &mut []), Ok(0));
    assert_eq!(write(output, &[b'x'; 4095]), Ok(4095));
    assert_eq!(write(output, &[b'y'; PIPE_BUF]), Err(EAGAIN));
    assert_eq!(write(output, &[b'z'; PIPE_BUF + 1]), Ok(1));
    assert_eq!(write(output, b"x"), Err(EAGAIN));
    assert_eq!(read(input, &mut buffer), Ok(4096));
    assert!(buffer[..4095].iter().all(|&byte| byte == b'x'));
    assert_eq!(buffer[4095], b'z');
    assert_eq!(read(input, &mut buffer), Err(EAGAIN));
    close(output).unwrap();
    assert_eq!(read(input, &mut buffer), Ok(0));
    close(input).unwrap();
}

fn descriptor_inheritance() {
    let (input, output) = pipe2(O_NONBLOCK | O_CLOEXEC | O_CLOFORK).unwrap();
    assert_eq!(fcntl(input, F_GETFL, 0), Ok(O_NONBLOCK as i32));
    assert_eq!(fcntl(output, F_GETFL, 0), Ok((O_NONBLOCK | O_WRONLY) as i32));
    assert_eq!(fcntl(input, F_GETFD, 0), Ok((FD_CLOEXEC | FD_CLOFORK) as i32));
    let inherited_read = fcntl(input, F_DUPFD_CLOEXEC, 5).unwrap();
    let inherited_write = fcntl(output, F_DUPFD, 6).unwrap();
    let local_read = fcntl(input, F_DUPFD_CLOFORK, 7).unwrap();
    assert_eq!((inherited_read, inherited_write, local_read), (5, 6, 7));
    assert_eq!(fcntl(output, F_DUPFD, 32), Err(22));
    assert_eq!(fcntl(output, F_DUPFD, u32::MAX), Err(22));
    assert_eq!(dup3(output, 9, O_CLOEXEC | O_CLOFORK), Ok(9));
    assert_eq!(dup3(output, 9, O_NONBLOCK), Err(22));
    assert_eq!(dup3(9, 9, 0), Err(22));
    assert_eq!(dup2(9, 9), Ok(9));
    assert_eq!(fcntl(9, F_GETFD, 0), Ok((FD_CLOEXEC | FD_CLOFORK) as i32));

    let child = fork().unwrap();
    if child == 0 {
        for fd in [input, output, local_read, 9] {
            assert_eq!(fcntl(fd, F_GETFD, 0), Err(EBADF));
        }
        assert_eq!(fcntl(inherited_read, F_GETFD, 0), Ok(FD_CLOEXEC as i32));
        assert_eq!(fcntl(inherited_write, F_GETFD, 0), Ok(0));
        assert_eq!(fcntl(inherited_read, F_SETFD, 0), Ok(0));
        assert_eq!(fcntl(inherited_write, F_SETFL, 0), Ok(0));
        exit(23);
    }
    assert_eq!(waitpid(child, 0), Ok((child, 23 << 8)));
    assert_eq!(fcntl(inherited_read, F_GETFD, 0), Ok(FD_CLOEXEC as i32));
    assert_eq!(fcntl(input, F_GETFL, 0), Ok(O_NONBLOCK as i32));
    assert_eq!(fcntl(output, F_GETFL, 0), Ok(O_WRONLY as i32));
    assert_eq!(fcntl(9, F_GETFL, 0), Ok(O_WRONLY as i32));
    for fd in [input, output, inherited_read, inherited_write, local_read, 9] {
        close(fd).unwrap();
    }
}

fn read_and_eof_after_fault() {
    let (input, output) = pipe().unwrap();
    let (ack, ready) = pipe().unwrap();
    assert_eq!((input, output, ack, ready), (3, 4, 5, 6));
    let child = fork().unwrap();
    if child == 0 {
        close(input).unwrap();
        close(ready).unwrap();
        assert_eq!(write(output, b"hello world"), Ok(11));
        let mut byte = [0];
        assert_eq!(read(ack, &mut byte), Ok(1));
        assert_eq!(byte, [1]);
        // The fault closes the writer and wakes a reader waiting for EOF.
        unsafe { (0xffff_3000 as *mut u32).write_volatile(1) };
        exit(99);
    }
    close(output).unwrap();
    close(ack).unwrap();
    let mut bytes = [0; 32];
    assert_eq!(read(input, &mut bytes), Ok(11));
    assert_eq!(&bytes[..11], b"hello world");
    assert_eq!(waitpid(child, WNOHANG), Ok((0, 0)));
    assert_eq!(write(ready, &[1]), Ok(1));
    assert_eq!(read(input, &mut bytes), Ok(0));
    assert_eq!(waitpid(child, 0), Ok((child, 11)));
    close(input).unwrap();
    close(ready).unwrap();
}

fn atomic_writes_and_backpressure() {
    const TOTAL: usize = 2 * BLOCKS * PIPE_BUF;
    let (input, output) = pipe().unwrap();
    let left = fork().unwrap();
    if left == 0 {
        writer(input, output, b'L');
    }
    let right = fork().unwrap();
    if right == 0 {
        writer(input, output, b'R');
    }
    close(output).unwrap();
    assert_eq!(waitpid(left, WNOHANG), Ok((0, 0)));
    assert_eq!(waitpid(right, WNOHANG), Ok((0, 0)));
    let mut data = [0; 733];
    let mut total = 0;
    let mut left_bytes = 0;
    let mut tag = 0;
    loop {
        let count = read(input, &mut data).unwrap();
        if count == 0 {
            break;
        }
        for &byte in &data[..count] {
            if total % PIPE_BUF == 0 {
                tag = byte;
            }
            assert!(matches!(byte, b'R' | b'L'));
            assert_eq!(byte, tag);
            total += 1;
            left_bytes += usize::from(byte == b'L');
        }
    }
    assert_eq!(total, TOTAL);
    assert_eq!(left_bytes, BLOCKS * PIPE_BUF);
    assert_eq!(waitpid(left, 0), Ok((left, 17 << 8)));
    assert_eq!(waitpid(right, 0), Ok((right, 17 << 8)));
    close(input).unwrap();
}

fn writer(input: i32, output: i32, byte: u8) -> ! {
    close(input).unwrap();
    assert_eq!(dup2(output, 1), Ok(1));
    close(output).unwrap();
    const RIGHT: [u8; BLOCKS * PIPE_BUF] = [b'R'; BLOCKS * PIPE_BUF];
    if byte == b'R' {
        assert_eq!(write(1, &RIGHT), Ok(RIGHT.len()));
    } else {
        let data = [byte; PIPE_BUF];
        for _ in 0..BLOCKS {
            assert_eq!(write(1, &data), Ok(data.len()));
        }
    }
    exit(17);
}

fn endpoint_lifetime() {
    let (input, output) = pipe().unwrap();
    let other = dup(input).unwrap();
    assert_eq!(dup2(other, input), Ok(input));
    assert_eq!(lseek(input, 0, SEEK_CUR), Err(29));
    assert_eq!(read(output, &mut [0; 1]), Err(EBADF));
    assert_eq!(write(input, b"x"), Err(EBADF));
    close(input).unwrap();
    assert_eq!(write(output, b"Q"), Ok(1));
    let mut byte = [0];
    assert_eq!(read(other, &mut byte), Ok(1));
    assert_eq!(byte, [b'Q']);
    close(other).unwrap();
    assert_eq!(write(output, b""), Ok(0));
    let child = fork().unwrap();
    if child == 0 {
        let _ = write(output, b"no reader");
        exit(99);
    }
    assert_eq!(waitpid(child, 0), Ok((child, SIGPIPE)));
    sigaction(SIGPIPE, Some(SigAction::handler(broken_pipe, 0, 0))).unwrap();
    assert_eq!(write(output, b"no reader"), Err(EPIPE));
    assert_eq!(unsafe { addr_of_mut!(BROKEN_PIPE).read_volatile() }, 1);
    let bit = signal_bit(SIGPIPE).unwrap();
    assert_eq!(sigprocmask(SIG_BLOCK, Some(bit)), Ok(0));
    assert_eq!(write(output, b"x"), Err(EPIPE));
    assert_eq!(sigpending(), Ok(bit));
    assert_eq!(sigprocmask(SIG_UNBLOCK, Some(bit)), Ok(bit));
    assert_eq!(unsafe { addr_of_mut!(BROKEN_PIPE).read_volatile() }, 2);
    sigaction(SIGPIPE, Some(SigAction::IGNORE)).unwrap();
    assert_eq!(write(output, b"x"), Err(EPIPE));
    assert_eq!(sigpending(), Ok(0));
    sigaction(SIGPIPE, Some(SigAction::DEFAULT)).unwrap();
    close(output).unwrap();
}
