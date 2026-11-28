#![no_std]
#![no_main]

use dcpu32_user::{getpid, write, EBADF};

dcpu32_user::entry!(run);

fn run() -> i32 {
    let hello = b"microkernel: init\n";
    if getpid() != Ok(1) || write(1, hello) != Ok(hello.len()) {
        return 1;
    }
    if write(-1, b"?") != Err(EBADF) || write(2, b"EBADF ok\n") != Ok(9) {
        return 2;
    }

    0
}
