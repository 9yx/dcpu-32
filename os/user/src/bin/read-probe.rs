#![no_std]
#![no_main]

use dcpu32_user::{read, tcgetattr, tcsetattr, termios::TCSANOW, write, EBADF};

dcpu32_user::entry!(run);

fn run() -> i32 {
    let Ok(mut attrs) = tcgetattr(0) else {
        return 4;
    };
    attrs.c_lflag = 0;
    attrs.c_iflag = 0;
    if tcsetattr(0, TCSANOW, &attrs) != Ok(()) {
        return 5;
    }
    let mut buffer = [0xaa; 12];
    if read(1, &mut buffer) != Err(EBADF) || read(0, &mut []) != Ok(0) {
        return 1;
    }
    // Short reads leave the suffix of the caller's buffer untouched.
    if read(0, &mut buffer) != Ok(2) || buffer[..3] != [0xff, 0, 0xaa] {
        return 2;
    }
    if write(1, &buffer[..2]) != Ok(2) {
        return 3;
    }
    0
}
