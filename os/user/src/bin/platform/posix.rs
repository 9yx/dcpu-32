//! Server entry adapter shared by the direct and 9P boot profiles.

use dcpu32_user::{
    archive::BlockDevice, cancel_deferred, copy_from_caller, copy_to_caller, defer_reply, exec_caller, fork_caller,
    receive_event, reply, reply_with_signal, reply_with_uids, server::Server, signal::SIGPIPE, wait_for_uart,
    Message, ServerEvent, EPIPE,
};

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

pub const fn service<'a, D: BlockDevice>(
    disk: D,
    scratch: &'a mut [u8],
    tmpfs: &'a mut [u8],
) -> Server<'a, D> {
    Server::with_process_ops(disk, fork_caller, exec_caller, scratch)
        .with_buffer_copy(copy_to_caller)
        .with_input_copy(copy_from_caller)
        .with_tmpfs(tmpfs)
}

fn reply_to_client(caller: u32, words: Message) -> bool {
    if words[0] == EPIPE {
        reply_with_signal(caller, words, SIGPIPE)
    } else {
        reply(caller, words)
    }
}

pub fn run<D: BlockDevice>(server: &mut Server<'_, D>) -> i32 {
    while let Some(event) = receive_event() {
        match event {
            ServerEvent::Call(caller, request) => {
                let sent = match server.request(caller, request, put, get) {
                    Some(words) => match server.reply_user_ids(caller, request, words) {
                        Some(ids) => reply_with_uids(caller, ids),
                        None => reply_to_client(caller, words),
                    },
                    None => defer_reply(caller),
                };
                if !sent {
                    return 1;
                }
            }
            ServerEvent::Exit(pid) => server.process_exited(pid),
            ServerEvent::Interrupt(pid) => {
                if !server.cancel_pipe(pid) || !cancel_deferred(pid) {
                    return 1;
                }
            }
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
