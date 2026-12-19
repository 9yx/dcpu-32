//! EL0 IPC adapter. File and descriptor semantics live in dcpu32_user::server.
use super::{files, realtime, request};
use dcpu32_user::{
    ninep::{ArchiveMount, TerminalConnection},
    server::{MessageQueueService, SemaphoreSetService, Server},
};
use request::ipc;

static mut TERMINAL: TerminalConnection = TerminalConnection::new();
static mut FRAME: [u8; 512] = [0; 512];
static mut MOUNT: ArchiveMount =
    ArchiveMount::devices(unsafe { &mut *(&raw mut FRAME) }, files::devices)
        .with_terminal(unsafe { &mut *(&raw mut TERMINAL) });

// Called once by the boot service before receiving requests.
pub(super) unsafe fn mount() -> &'static mut Server<'static> {
    static mut QUEUES: MessageQueueService = MessageQueueService::new(realtime);
    static mut SETS: SemaphoreSetService = SemaphoreSetService::new(realtime);
    let server = unsafe { &mut *(&raw mut files::SERVER) };
    server.install_message_queues(unsafe { &mut *(&raw mut QUEUES) });
    server.install_semaphore_sets(unsafe { &mut *(&raw mut SETS) });
    server
        .mount_devices_from(unsafe { &mut *(&raw mut MOUNT) }, 2)
        .unwrap();
    server
}

pub(super) fn serve<const N: usize>(
    server: &mut Server,
    mut trace: impl FnMut(u32, u32),
    mut read_key: impl FnMut() -> ([u8; N], usize),
    mut put: impl FnMut(u8),
) -> ! {
    let mut deadline_event = false;
    loop {
        // VTIME can expire without another key. Only READ_KEY samples the board.
        while let Some((pid, reply)) = server.next_terminal_reply(&mut put, || Ok(None)) {
            ipc(3, pid, reply);
        }
        let next_pipe = if deadline_event { Server::next_pipe_deadline_reply } else { Server::next_pipe_reply };
        while let Some((pid, reply)) = next_pipe(server) {
            ipc(3, pid, reply);
        }
        while let Some((pid, reply)) = server.next_poll_reply(&mut put) {
            ipc(3, pid, reply);
        }
        let deadline = server.io_deadline();
        let mapping = server.is_mapping_write_deadline(deadline);
        let (caller, process, req) = request::receive_until(
            deadline, mapping || server.is_socket_io_deadline(deadline), server.realtime_io_deadline(),
        );
        deadline_event = caller == 0 && req[1] == request::EVENT_DEADLINE;
        if caller == 0 {
            match req[1] {
                request::EVENT_DEADLINE if mapping => server.flush_active_mapping_writes(),
                request::EVENT_DEADLINE | request::EVENT_REALTIME_DEADLINE => (),
                request::EVENT_INTERRUPT => {
                    assert!(server.cancel_io(req[0]) && request::cancel_deferred(req[0]));
                }
                request::EVENT_THREAD_EXIT => server.thread_exited(req[0], req[2]),
                0 => server.process_exited(req[0]),
                _ => (),
            }
            continue;
        }
        if req[0] == request::VERIFY_PACKAGE {
            let status = super::loader::verify_package(caller, req[1], req[2], req[3]);
            ipc(3, caller, [status.err().unwrap_or(0), 0, 0, 0]);
            continue;
        }
        trace(req[0], req[1]);
        let (input, len) = if caller == 1 && req == request::READ_KEY {
            read_key()
        } else {
            ([0; N], 0)
        };
        let mut bytes = input[..len].iter().copied();
        let Some(reply) = server.request_for_process(caller, process, req, &mut put, |_| Ok(bytes.next()))
        else {
            assert!(request::defer(caller));
            continue;
        };
        server
            .complete_shared_memory_reply(caller, process, req, reply)
            .unwrap();
        ipc(3, caller, reply);
    }
}
