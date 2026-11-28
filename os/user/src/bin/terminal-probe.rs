#![no_std]
#![no_main]

use dcpu32_user::{read, write};

dcpu32_user::entry!(run);

fn run() -> i32 {
    let mut bytes = [0; 2];
    // Input edits to "ab\n", followed by a line terminated by EOF and
    // a separate empty EOF. A short read must preserve the first delimiter.
    if read(0, &mut bytes) != Ok(2) || &bytes != b"ab" {
        return 1;
    }
    if read(0, &mut bytes) != Ok(1) || bytes[0] != b'\n' {
        return 2;
    }
    if read(0, &mut bytes) != Ok(1) || bytes[0] != b'q' {
        return 3;
    }
    if read(0, &mut bytes) != Ok(0) {
        return 4;
    }
    // EOF applies to one read. It does not close stdin.
    if read(0, &mut bytes) != Ok(2) || &bytes != b"z\n" {
        return 5;
    }
    i32::from(write(1, b"terminal ok\n") != Ok(12))
}
