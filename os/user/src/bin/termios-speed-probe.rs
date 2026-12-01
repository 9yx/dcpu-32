#![no_std]
#![no_main]

use dcpu32_os_abi::{CALL_READ_BUFFER, CALL_WRITE_BUFFER, SERVER_PID};
use dcpu32_user::{
    ffi, read, tcgetattr, tcsetattr, write,
    termios::{
        self, Termios, B0, B9600, B19200, B38400, B115200, TCSADRAIN, TCSAFLUSH, TCSANOW, VMIN, VTIME,
    },
    EINVAL,
};

dcpu32_user::entry!(run);

fn rates(attrs: &Termios) -> (termios::Speed, termios::Speed) {
    (termios::cfgetispeed(attrs), termios::cfgetospeed(attrs))
}

fn legacy_client() {
    // The full-size request used before the speed feature bit was defined.
    const GET_ATTRS: u32 = 105 | (1 << 31);
    const SET_ATTRS: u32 = 106 | (1 << 31);
    let mut bytes = [0; 29];
    let pointer = bytes.as_mut_ptr() as u32;
    let reply = unsafe { dcpu32_guest::syscall(CALL_WRITE_BUFFER, SERVER_PID, [GET_ATTRS, 0, pointer, bytes.len() as u32]) };
    assert_eq!(reply.status, 0);
    assert_eq!(reply.words[0], 0);
    assert_eq!(reply.words[1], bytes.len() as u32);
    assert_eq!(&bytes[8..12], &[0; 4]);
    bytes[..4].copy_from_slice(&0u32.to_le_bytes());
    let reply = unsafe { dcpu32_guest::syscall(CALL_READ_BUFFER, SERVER_PID, [SET_ATTRS, 0, pointer, bytes.len() as u32]) };
    assert_eq!(reply.status, 0);
    assert_eq!(reply.words[0], 0);
}

fn run() -> i32 {
    let initial = tcgetattr(0).unwrap();
    assert_eq!(rates(&initial), (B38400, B38400));
    tcsetattr(0, TCSANOW, &initial).unwrap();
    write(1, b"termios baseline ok\n").unwrap();
    let mut attrs = initial;
    unsafe {
        assert_eq!(ffi::cfsetispeed(&mut attrs, B9600), 0);
        assert_eq!(ffi::cfsetospeed(&mut attrs, B115200), 0);
        assert_eq!(ffi::cfgetispeed(&attrs), B9600);
        assert_eq!(ffi::cfgetospeed(&attrs), B115200);
        assert_eq!(ffi::cfsetspeed(&mut attrs, u32::MAX), -1);
        assert_eq!(ffi::__dcpu_errno_location().read(), EINVAL as i32);
        assert_eq!(rates(&attrs), (B9600, B115200));
    }
    assert_eq!(tcgetattr(1), Ok(initial));
    tcsetattr(0, TCSADRAIN, &attrs).unwrap();
    assert_eq!(rates(&tcgetattr(1).unwrap()), (B9600, B115200));
    legacy_client();
    let mut attrs = tcgetattr(0).unwrap();
    assert_eq!(attrs.c_iflag, 0);
    assert_eq!(rates(&attrs), (B9600, B115200));
    let mut invalid = attrs;
    invalid.c_cflag |= 0x1f;
    assert_eq!(tcsetattr(0, TCSAFLUSH, &invalid), Err(EINVAL));
    assert_eq!(tcgetattr(0), Ok(attrs));
    termios::cfsetispeed(&mut attrs, B0).unwrap();
    termios::cfsetospeed(&mut attrs, B19200).unwrap();
    assert_eq!(rates(&attrs), (B0, B19200));
    tcsetattr(0, TCSANOW, &attrs).unwrap();
    assert_eq!(rates(&tcgetattr(0).unwrap()), (B19200, B19200));

    termios::cfsetspeed(&mut attrs, B0).unwrap();
    attrs.c_lflag = 0;
    attrs.c_cc[VMIN] = 1;
    attrs.c_cc[VTIME] = 0;
    tcsetattr(0, TCSANOW, &attrs).unwrap();
    assert_eq!(rates(&tcgetattr(1).unwrap()), (B0, B0));
    write(1, b"termios B0 ready\n").unwrap();
    let mut input = [0];
    assert_eq!(read(0, &mut input), Ok(1));
    assert_eq!(&input, b"q");
    write(1, b"termios speeds ok\n").unwrap();
    tcsetattr(0, TCSANOW, &initial).unwrap();
    0
}
