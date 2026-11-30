#![no_std]
#![no_main]

use dcpu32_user::{
    close, exit, fcntl, fork, pipe, read, readv, tcdrain, tcflow, tcflush, tcgetattr,
    tcsetattr, waitpid, write, writev,
    poll::{poll, PollFd, POLLIN, POLLOUT},
    termios::{
        Termios, ECHO, ECHOCTL, ECHOK, ECHONL, ICANON, ICRNL, IEXTEN, IGNCR, INLCR, ISIG, ISTRIP, IXANY, IXOFF, IXON,
        OCRNL, ONLCR, OPOST, TCIFLUSH, TCIOFF, TCIOFLUSH, TCION, TCOFLUSH, TCOOFF, TCOON,
        TCSADRAIN, TCSANOW, VKILL, VLNEXT, VMIN, VSTART, VSTOP, VTIME, VWERASE,
    },
    time::{monotonic_micros, nanosleep, Timespec},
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
    extended_editing();
    literal_next();
    control_echo();
    flow_modes();
    input_flow();
    canonical_reads();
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

fn extended_editing() {
    let mut attrs = Termios::INITIAL;
    attrs.c_lflag = ICANON | IEXTEN;
    attrs.c_cc[VWERASE] = b'#';
    tcsetattr(0, TCSANOW, &attrs).unwrap();
    assert_eq!(tcgetattr(0), Ok(attrs));
    write(1, b"extended editing\n").unwrap();
    let mut input = [0; 16];
    let count = read(0, &mut input).unwrap();
    assert_eq!(&input[..count], b"a b\x7f\x15\x04!\n");

    attrs.c_lflag &= !IEXTEN;
    tcsetattr(0, TCSANOW, &attrs).unwrap();
    write(1, b"plain editing\n").unwrap();
    let count = read(0, &mut input).unwrap();
    assert_eq!(&input[..count], b"ab#!\n");
}

fn literal_next() {
    let mut attrs = Termios::INITIAL;
    attrs.c_lflag = ICANON | IEXTEN | ISIG;
    attrs.c_iflag |= IXON;
    attrs.c_cc[VLNEXT] = b'~';
    tcsetattr(0, TCSANOW, &attrs).unwrap();
    assert_eq!(tcgetattr(0), Ok(attrs));
    write(1, b"literal next\n").unwrap();
    let mut input = [0; 16];
    let count = read(0, &mut input).unwrap();
    assert_eq!(&input[..count], b"a\x03\x13\x04\r\nb\n");
}

fn control_echo() {
    let mut attrs = Termios::INITIAL;
    tcsetattr(0, TCSANOW, &attrs).unwrap();
    assert_eq!(tcgetattr(0), Ok(attrs));
    write(1, b"visible control echo\n").unwrap();
    let mut input = [0; 16];
    let count = read(0, &mut input).unwrap();
    assert_eq!(&input[..count], b"ab\n\x7f\n");

    attrs.c_lflag &= !ECHOCTL;
    tcsetattr(0, TCSADRAIN, &attrs).unwrap();
    assert_eq!(tcgetattr(0), Ok(attrs));
    write(1, b"raw control echo\n").unwrap();
    let count = read(0, &mut input).unwrap();
    assert_eq!(&input[..count], b"q\x1b\n");
}

fn flow_modes() {
    let mut attrs = Termios::INITIAL;
    attrs.c_lflag = 0;
    attrs.c_iflag = IXON;
    attrs.c_cc[VSTART] = b'>';
    attrs.c_cc[VSTOP] = b'<';
    tcsetattr(0, TCSANOW, &attrs).unwrap();
    assert_eq!(tcgetattr(0), Ok(attrs));
    tcflow(1, TCIOFF).unwrap();
    tcflow(1, TCION).unwrap();
    write(1, b"flow input\n").unwrap();

    let mut input = [0; 8];
    assert_eq!(read(0, &mut input), Ok(1));
    assert_eq!(input[0], b'a');
    assert_eq!(poll(&mut [PollFd::new(1, POLLOUT)], 0), Ok(0));
    fcntl(1, F_SETFL, O_NONBLOCK).unwrap();
    assert_eq!(write(1, b"blocked"), Err(EAGAIN));
    assert_eq!(writev(1, &[b"blocked"]), Err(EAGAIN));
    fcntl(1, F_SETFL, 0).unwrap();
    tcflow(1, TCION).unwrap();
    assert_eq!(writev(1, &[b"vector ", b"resumed\n"]), Ok(15));
    assert_eq!(poll(&mut [PollFd::new(1, POLLOUT)], 0), Ok(1));

    attrs.c_iflag |= IXANY;
    tcsetattr(0, TCSANOW, &attrs).unwrap();
    write(1, b"ixany\n").unwrap();
    assert_eq!(read(0, &mut input), Ok(1));
    assert_eq!(input[0], b'b');
    write(1, b"ixany resumed\n").unwrap();

    attrs.c_lflag = ICANON | ECHO;
    tcsetattr(0, TCSANOW, &attrs).unwrap();
    write(1, b"held echo\n").unwrap();
    tcflow(1, TCOOFF).unwrap();
    assert_eq!(read(0, &mut input), Ok(5));
    assert_eq!(&input[..5], b"echo\n");
    assert_eq!(poll(&mut [PollFd::new(1, POLLOUT)], 0), Ok(0));

    let (reader, writer) = pipe().unwrap();
    let child = fork().unwrap();
    if child == 0 {
        close(reader).unwrap();
        tcdrain(1).unwrap();
        write(writer, b"d").unwrap();
        exit(0);
    }
    close(writer).unwrap();
    assert_eq!(poll(&mut [PollFd::new(reader, POLLIN)], 30), Ok(0));
    tcflush(1, TCOFLUSH).unwrap();
    assert_eq!(read(reader, &mut input), Ok(1));
    assert_eq!(input[0], b'd');
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    close(reader).unwrap();

    tcflow(1, TCOON).unwrap();
    tcsetattr(0, TCSANOW, &Termios::INITIAL).unwrap();
}

fn input_flow() {
    let mut attrs = Termios::INITIAL;
    attrs.c_lflag = 0;
    attrs.c_iflag = IXOFF;
    attrs.c_cc[VSTART] = b'>';
    attrs.c_cc[VSTOP] = b'<';
    tcsetattr(0, TCSANOW, &attrs).unwrap();
    assert_eq!(tcgetattr(0), Ok(attrs));
    write(1, b"ixoff raw\n").unwrap();
    tcflow(1, TCOOFF).unwrap();
    let interval = Timespec::new(0, 500_000_000);
    nanosleep(interval, None).unwrap();
    let mut input = [0; 512];
    assert_eq!(read(0, &mut input), Ok(512));
    assert!(input.iter().all(|&byte| byte == b'x'));
    assert_eq!(read(0, &mut input), Ok(256));
    assert!(input[..256].iter().all(|&byte| byte == b'x'));
    tcflow(1, TCOON).unwrap();
    write(1, b"input drained\n").unwrap();

    attrs.c_lflag = ICANON;
    tcsetattr(0, TCSANOW, &attrs).unwrap();
    write(1, b"ixoff canonical\n").unwrap();
    nanosleep(interval, None).unwrap();
    assert_eq!(read(0, &mut input), Ok(256));
    assert!(input[..255].iter().all(|&byte| byte == b'y'));
    assert_eq!(input[255], b'\n');
    tcsetattr(0, TCSANOW, &Termios::INITIAL).unwrap();
}

fn canonical_reads() {
    let attrs = Termios { c_lflag: ICANON, ..Termios::INITIAL };
    tcsetattr(0, TCSANOW, &attrs).unwrap();
    let mut head = [0; 7];
    let mut tail = [0xa5; 24];
    fcntl(0, F_SETFL, O_NONBLOCK).unwrap();
    assert_eq!(readv(0, &mut [&mut head, &mut tail]), Err(EAGAIN));
    fcntl(0, F_SETFL, 0).unwrap();
    write(1, b"canonical records\n").unwrap();

    assert_eq!(readv(0, &mut [&mut head, &mut tail]), Ok(21));
    assert_eq!(&head, b"vector ");
    assert_eq!(&tail[..14], b"terminal line\n");
    assert_eq!(&tail[14..], &[0xa5; 10]);
    assert_eq!(read(0, &mut tail[..9]), Ok(9));
    assert_eq!(&tail[..9], b"abcdefghi");
    assert_eq!(read(0, &mut tail), Ok(7));
    assert_eq!(&tail[..7], b"jklmno\n");
    assert_eq!(readv(0, &mut [&mut head, &mut tail]), Ok(0));
    assert_eq!(read(0, &mut tail), Ok(3));
    assert_eq!(&tail[..3], b"ok\n");
}
