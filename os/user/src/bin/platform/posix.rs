//! Server entry adapter shared by the direct and 9P boot profiles.

use dcpu32_user::{
    archive::BlockDevice, cancel_deferred, copy_from_caller, copy_to_caller, defer_reply, exec_caller, fork_caller,
    receive_event_with_uart, reply, reply_with_signal, reply_with_uids, server::Server, signal::SIGPIPE,
    Message, ServerEvent, EPIPE,
};

fn put(byte: u8) {
    // Boot grants this process a writable, non-executable UART device page.
    unsafe { (0xffff_2004 as *mut u32).write_volatile(u32::from(byte)) };
}

fn get() -> Result<Option<u8>, u32> {
    let word = unsafe { (0xffff_2000 as *const u32).read_volatile() };
    Ok((word != u32::MAX).then_some(word as u8))
}

fn receive(watch_uart: bool) -> Option<ServerEvent> {
    let enable = 0xffff_200c as *mut u32;
    if watch_uart {
        // RX is a level source. A byte queued before enable still raises it.
        unsafe {
            (0xffff_2010 as *mut u32).write_volatile(1);
            enable.write_volatile(1);
        }
    }
    let event = receive_event_with_uart(watch_uart);
    if watch_uart {
        unsafe { enable.write_volatile(0) };
    }
    event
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
    while let Some(event) = receive(server.waits_for_terminal()) {
        match event {
            ServerEvent::Call(caller, request) => {
                let sent = match server.request(caller, request, put, |_| get()) {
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
                if !server.cancel_io(pid) || !cancel_deferred(pid) {
                    return 1;
                }
            }
            ServerEvent::Uart => (),
        }
        while server.waits_for_terminal() {
            let Some((caller, words)) = server.next_terminal_reply(put, get) else {
                break;
            };
            if !reply_to_client(caller, words) {
                return 1;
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
