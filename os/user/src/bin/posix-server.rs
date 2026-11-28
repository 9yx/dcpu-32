#![no_std]
#![no_main]

use dcpu32_user::{receive, reply, server::dispatch};

dcpu32_user::entry!(run);

fn put(byte: u8) {
    // Boot grants this process a writable, non-executable UART device page.
    unsafe { (0xffff_2004 as *mut u32).write_volatile(u32::from(byte)) };
}

fn run() -> i32 {
    while let Some((caller, request)) = receive() {
        if !reply(caller, dispatch(caller, request, put)) {
            return 1;
        }
    }
    for &byte in b"console: stopped\n" {
        put(byte);
    }
    0
}
