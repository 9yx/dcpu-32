#![no_std]
#![no_main]

use dcpu32_user::{fork_caller, receive, reply, server::Server, wait_for_uart};

#[path = "posix-server/disk.rs"]
mod disk;

dcpu32_user::entry!(run);

fn put(byte: u8) {
    // Boot grants this process a writable, non-executable UART device page.
    unsafe { (0xffff_2004 as *mut u32).write_volatile(u32::from(byte)) };
}

fn get(block: bool) -> Result<Option<u8>, u32> {
    let data = 0xffff_2000 as *const u32;
    let enable = 0xffff_200c as *mut u32;
    let ack = 0xffff_2010 as *mut u32;
    loop {
        let word = unsafe { data.read_volatile() };
        if word != u32::MAX {
            return Ok(Some(word as u8));
        }
        if !block {
            return Ok(None);
        }
        // The kernel unmasks the board line only while this driver is waiting.
        unsafe {
            ack.write_volatile(1);
            enable.write_volatile(1);
        }
        let notified = wait_for_uart();
        unsafe { enable.write_volatile(0) };
        notified?;
    }
}

fn run() -> i32 {
    let mut server = Server::with_disk(disk::PioDisk, fork_caller);
    while let Some((caller, request)) = receive() {
        if !reply(caller, server.dispatch(caller, request, put, get)) {
            return 1;
        }
    }
    for &byte in b"console: stopped\n" {
        put(byte);
    }
    0
}
