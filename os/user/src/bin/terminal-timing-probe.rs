#![no_std]
#![no_main]

use dcpu32_user::{
    close, fcntl, pipe, read, readv, tcdrain, tcflush, tcgetattr, tcsetattr, write, writev,
    poll::{poll, PollFd, POLLIN},
    termios::{
        Termios, ECHO, ECHOK, ECHONL, ICANON, ICRNL, IGNCR, INLCR, ISTRIP, OCRNL, ONLCR,
        OPOST, TCIFLUSH, TCIOFLUSH, TCOFLUSH, TCSANOW, VKILL, VMIN, VTIME,
    },
    time::monotonic_micros,
    EAGAIN, EBADF, EINVAL, ENOTTY, F_SETFL, O_NONBLOCK,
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
    assert_eq!(read(0, &mut output), Ok(1));
    assert_eq!(output[0], b'e');
    terminal_queues();
    character_modes();
    echo_modes();
    write(1, b"terminal timing ok\n").unwrap();
    0
}

fn terminal_queues() {
    let (reader, writer) = pipe().unwrap();
    assert_eq!(tcflush(reader, TCIFLUSH), Err(ENOTTY));
    assert_eq!(tcdrain(writer), Err(ENOTTY));
    close(reader).unwrap();
    close(writer).unwrap();
    assert_eq!(tcdrain(-1), Err(EBADF));
    assert_eq!(tcflush(0, u32::MAX), Err(EINVAL));

    fcntl(0, F_SETFL, 0).unwrap();
    tcflush(0, TCIFLUSH).unwrap();
    configure(4, 0);
    write(1, b"output queue\n").unwrap();
    assert_eq!(poll(&mut [PollFd::new(0, POLLIN)], -1), Ok(1));
    tcdrain(1).unwrap();
    tcflush(1, TCOFLUSH).unwrap();
    let mut input = [0; 4];
    assert_eq!(read(0, &mut input), Ok(4));
    assert_eq!(&input, b"keep");

    for (queue, marker) in [(TCIFLUSH, b"input queue\n"), (TCIOFLUSH, b"both queues\n")] {
        configure(4, 0);
        write(1, marker).unwrap();
        assert_eq!(poll(&mut [PollFd::new(0, POLLIN)], -1), Ok(1));
        tcflush(1, queue).unwrap();
        configure(0, 0);
        assert_eq!(read(0, &mut input), Ok(0));
    }
}

fn character_modes() {
    let mut attrs = tcgetattr(0).unwrap();
    attrs.c_iflag = ICRNL | IGNCR | INLCR | ISTRIP;
    attrs.c_cc[VMIN] = 3;
    tcsetattr(0, TCSANOW, &attrs).unwrap();
    assert_eq!(tcgetattr(0), Ok(attrs));
    write(1, b"input modes\n").unwrap();
    let mut input = [0; 4];
    assert_eq!(read(0, &mut input), Ok(3));
    assert_eq!(&input[..3], b"\ra\x7f");

    write(1, b"output modes\n").unwrap();
    attrs.c_iflag = ICRNL;
    attrs.c_oflag = OPOST | ONLCR | OCRNL;
    attrs.c_lflag = ICANON | ECHO;
    tcsetattr(1, TCSANOW, &attrs).unwrap();
    assert_eq!(tcgetattr(0), Ok(attrs));
    assert_eq!(write(1, b"\n\r"), Ok(2));
    assert_eq!(writev(1, &[b"vector\n", b"\r"]), Ok(8));

    let (reader, writer) = pipe().unwrap();
    assert_eq!(writev(writer, &[b"\n", b"\r"]), Ok(2));
    assert_eq!(read(reader, &mut input), Ok(2));
    assert_eq!(&input[..2], b"\n\r");
    close(reader).unwrap();
    close(writer).unwrap();

    assert_eq!(read(0, &mut input), Ok(3));
    assert_eq!(&input[..3], b"ok\n");
    attrs.c_oflag = 0;
    tcsetattr(0, TCSANOW, &attrs).unwrap();
}

fn echo_modes() {
    let mut attrs = Termios::INITIAL;
    attrs.c_oflag = OPOST | ONLCR;
    attrs.c_lflag = ICANON | ECHONL;
    tcsetattr(0, TCSANOW, &attrs).unwrap();
    assert_eq!(tcgetattr(0), Ok(attrs));
    write(1, b"newline echo\n").unwrap();
    let mut input = [0; 8];
    assert_eq!(read(0, &mut input), Ok(7));
    assert_eq!(&input[..7], b"silent\n");

    attrs.c_lflag = ICANON | ECHO | ECHOK;
    attrs.c_cc[VKILL] = b'/';
    tcsetattr(0, TCSANOW, &attrs).unwrap();
    assert_eq!(tcgetattr(0), Ok(attrs));
    write(1, b"kill echo\n").unwrap();
    assert_eq!(read(0, &mut input), Ok(5));
    assert_eq!(&input[..5], b"good\n");
    tcsetattr(0, TCSANOW, &Termios::INITIAL).unwrap();
}
