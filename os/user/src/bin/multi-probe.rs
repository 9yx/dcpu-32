#![no_std]
#![no_main]

use dcpu32_user::{close, getpid, write, EBADF};

dcpu32_user::entry!(run);

fn run() -> i32 {
    let Ok(pid @ (1 | 3)) = getpid() else {
        return 1;
    };
    // Both processes must be able to close the same initially open number.
    if close(1) != Ok(()) || write(1, b"unexpected") != Err(EBADF) {
        return 2;
    }
    if pid == 3 {
        // Only the server has a PIO mapping. The trace identifies this fault
        // after the second client has exercised its own descriptor table.
        unsafe { (0xffff_3000 as *mut u32).write_volatile(1) };
        let _ = write(2, b"disk accessible\n");
        return 3;
    }
    let message = b"first client retains stderr after closing stdout\n";
    i32::from(write(2, message) != Ok(message.len()))
}
