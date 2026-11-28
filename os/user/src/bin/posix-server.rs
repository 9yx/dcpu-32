#![no_std]
#![no_main]

use dcpu32_user::{
    copy_from_caller, copy_to_caller, defer_reply, exec_caller, fork_caller, receive_event, reply,
    reply_with_signal, server::Server, signal::SIGPIPE, wait_for_uart, Message, ServerEvent, EPIPE, TMPFS_BYTES,
};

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

// This single-threaded server reuses the scratch buffer for regular reads
// and ELF staging. It also keeps per-process arguments outside the stack.
static mut SCRATCH: [u8; dcpu32_os_abi::EXEC_IMAGE_MAX] = [0; dcpu32_os_abi::EXEC_IMAGE_MAX];
static mut TMPFS: [u8; TMPFS_BYTES] = [0; TMPFS_BYTES];
static mut SERVER: Server<'static, disk::PioDisk> = Server::with_process_ops(
    disk::PioDisk, fork_caller, exec_caller, unsafe { &mut *core::ptr::addr_of_mut!(SCRATCH) },
).with_buffer_copy(copy_to_caller)
    .with_input_copy(copy_from_caller)
    .with_tmpfs(unsafe { &mut *core::ptr::addr_of_mut!(TMPFS) });

fn reply_to_client(caller: u32, words: Message) -> bool {
    if words[0] == EPIPE {
        reply_with_signal(caller, words, SIGPIPE)
    } else {
        reply(caller, words)
    }
}

fn run() -> i32 {
    let server = unsafe { &mut *core::ptr::addr_of_mut!(SERVER) };
    while let Some(event) = receive_event() {
        match event {
            ServerEvent::Call(caller, request) => {
                let sent = match server.request(caller, request, put, get) {
                    Some(words) => reply_to_client(caller, words),
                    None => defer_reply(caller),
                };
                if !sent {
                    return 1;
                }
            }
            ServerEvent::Exit(pid) => server.process_exited(pid),
        }
        while let Some((caller, words)) = server.next_pipe_reply() {
            if !reply_to_client(caller, words) {
                return 1;
            }
        }
    }
    for &byte in b"console: stopped\n" {
        put(byte);
    }
    0
}
