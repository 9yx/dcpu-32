#![no_std]
#![no_main]

use dcpu32_user::{
    fcntl, read, readv, tcgetattr, tcsetattr, write,
    poll::{poll, PollFd, POLLIN},
    termios::{Termios, TCSANOW, VMIN, VTIME},
    time::monotonic_micros,
    EAGAIN, F_SETFL, O_NONBLOCK,
};

dcpu32_user::entry!(run);

fn configure(minimum: u8, timeout: u8) {
    let mut attrs = Termios::INITIAL;
    attrs.c_iflag = 0;
    attrs.c_lflag = 0;
    attrs.c_cc[VMIN] = minimum;
    attrs.c_cc[VTIME] = timeout;
    tcsetattr(0, TCSANOW, &attrs).unwrap();
    assert_eq!(tcgetattr(0), Ok(attrs));
}

fn run() -> i32 {
    let mut output = [0; 32];
    configure(0, 0);
    assert_eq!(read(0, &mut output), Ok(0));

    configure(0, 1);
    let start = monotonic_micros().unwrap();
    assert_eq!(read(0, &mut output), Ok(0));
    assert!(monotonic_micros().unwrap() - start >= 100_000);

    configure(12, 0);
    write(1, b"minimum\n").unwrap();
    assert_eq!(read(0, &mut output), Ok(12));
    assert_eq!(&output[..12], b"abcdefghijkl");

    write(1, b"vector\n").unwrap();
    let mut head = [0; 4];
    let mut tail = [0; 18];
    assert_eq!(readv(0, &mut [&mut head, &mut tail]), Ok(12));
    assert_eq!(&head, b"mnop");
    assert_eq!(&tail[..8], b"qrstuvwx");

    configure(10, 1);
    write(1, b"interbyte\n").unwrap();
    let start = monotonic_micros().unwrap();
    assert_eq!(read(0, &mut output), Ok(2));
    assert_eq!(&output[..2], b"xy");
    assert!(monotonic_micros().unwrap() - start >= 100_000);

    fcntl(0, F_SETFL, O_NONBLOCK).unwrap();
    assert_eq!(read(0, &mut output), Err(EAGAIN));
    write(1, b"nonblocking\n").unwrap();
    assert_eq!(poll(&mut [PollFd::new(0, POLLIN)], -1), Ok(1));
    let count = read(0, &mut output).unwrap();
    assert!(count > 0 && count <= 3 && output[..count] == b"end"[..count]);
    write(1, b"terminal timing ok\n").unwrap();
    0
}
