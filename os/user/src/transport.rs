use crate::{Message, EINVAL, EIO};
use dcpu32_os_abi::process::{task_mask_from_words, task_mask_words, TaskMask};
use dcpu32_os_abi::signal::{CANCEL_DEFERRED, EVENT_INTERRUPT};
use dcpu32_os_abi::{
    ARCHIVE_PID, GRAPHICS_PID, NETWORK_ENDPOINT, CALL_EXCHANGE_BUFFER, CALL_READ_BUFFER, CALL_WRITE_BUFFER, COPY_FROM_CALLER,
    COPY_TO_CALLER, DEFER_CANCELLABLE, DEFER_CANCEL_RETURN, DEFER_INTERRUPTIBLE, DEFER_REPLY,
    EXEC_CALLER, FORK_CALLER, GETPGID, GETPPID, GETSID, RECEIVE_EVENT, SERVER_PID, SETPGID, SETSID,
    EVENT_DEADLINE, EVENT_FILE_MAPPING_RELEASE, EVENT_FILE_MAPPING_WRITE, EVENT_KEYBOARD, EVENT_TTY_RECHECK, EVENT_UART,
    IO_BUFFER_MAX, MASKED_EXCHANGE_BUFFER, MASKED_POSIX_CALL, RECEIVE_DEADLINE, RECEIVE_DEADLINE_FIRST, RECEIVE_KEYBOARD, RECEIVE_UART,
    TTY_ACCESS, TTY_FOREGROUND, TTY_INTERRUPT, TTY_READERS, WAITPID,
    EVENT_REALTIME_DEADLINE, RECEIVE_REALTIME_DEADLINE,
};

// User pointers used by memory operations stay with the kernel.
pub(crate) fn invoke(op: u32, endpoint: u32, words: Message) -> dcpu32_guest::Reply {
    unsafe { dcpu32_guest::syscall(op, endpoint, words) }
}

pub(crate) fn word_call(word: &core::sync::atomic::AtomicU32, operation: u32, words: Message) -> Result<(), u32> {
    let reply = invoke(operation, word.as_ptr() as u32, words);
    match (reply.status, reply.words[0]) {
        (0, _) => Ok(()),
        (_, 0) => Err(EIO),
        (_, errno) => Err(errno),
    }
}

pub(crate) fn call_words(words: Message) -> Result<Message, u32> {
    call_result(invoke(1, SERVER_PID, words))
}

pub(crate) fn masked_call_words(words: Message, mask: u32) -> Result<Message, u32> {
    call_result(invoke(MASKED_POSIX_CALL, mask, words))
}

pub(crate) fn call_result(reply: dcpu32_guest::Reply) -> Result<Message, u32> {
    if matches!((reply.status, reply.words[0]), (-1, dcpu32_os_abi::process::CANCEL_PENDING)) {
        return crate::pthread::cancellation::checkpoint(Err(reply.words[0]));
    }
    posix_result(reply)
}

// Callers that own user-space resources can finish restoring their state
// before acting on a cancellation reply.
fn posix_result(reply: dcpu32_guest::Reply) -> Result<Message, u32> {
    match (reply.status, reply.words[0]) {
        (_, errno) if errno != 0 => Err(errno),
        (0, _) => Ok(reply.words),
        _ => Err(EIO),
    }
}

pub(crate) fn call_posix_deferred(grant: u32, words: Message) -> Result<Message, u32> {
    posix_result(invoke(grant, SERVER_PID, words))
}

pub(crate) unsafe fn call_buffer(op: u32, fd: i32, buffer: *mut u8, len: usize) -> Result<usize, u32> {
    unsafe { call_buffer_words(op, fd, buffer, len) }.map(|words| words[1] as usize)
}

pub(crate) unsafe fn call_buffer_words(
    op: u32, fd: i32, buffer: *mut u8, len: usize,
) -> Result<Message, u32> {
    let reply = invoke(
        CALL_WRITE_BUFFER,
        SERVER_PID,
        [op, fd as u32, buffer as u32, len as u32],
    );
    call_result(reply)
}

pub(crate) fn call_vector(
    grant: u32, operation: u32, fd: i32, table: u32, count: u32,
) -> Result<Message, u32> {
    call_result(invoke(grant, SERVER_PID, [operation, fd as u32, table, count]))
}

pub(crate) fn call_read_buffer(op: u32, arg: u32, bytes: &[u8]) -> Result<usize, u32> {
    call_read_buffer_words(op, arg, bytes).map(|words| words[1] as usize)
}

pub(crate) fn call_read_buffer_words(op: u32, arg: u32, bytes: &[u8]) -> Result<Message, u32> {
    let reply = invoke(
        CALL_READ_BUFFER, SERVER_PID, [op, arg, bytes.as_ptr() as u32, bytes.len() as u32],
    );
    call_result(reply)
}

pub(crate) fn call_exchange_buffer(op: u32, buffer: &mut [u8], request: usize) -> Result<usize, u32> {
    let reply = invoke(
        CALL_EXCHANGE_BUFFER, SERVER_PID,
        [op, request as u32, buffer.as_mut_ptr() as u32, buffer.len() as u32],
    );
    call_result(reply).map(|words| words[1] as usize)
}

/// The kernel copies the request and result through distinct one-use grants.
pub(crate) unsafe fn split_exchange(
    operation: u32, request: &[u8], output: *mut u8, capacity: u32, mask: Option<u32>,
) -> Result<usize, u32> {
    if request.len() > IO_BUFFER_MAX || capacity as usize > IO_BUFFER_MAX {
        return Err(EINVAL);
    }
    let sizes = dcpu32_os_abi::SPLIT_EXCHANGE | (capacity << 16) | request.len() as u32;
    let (trap, arg) = mask.map_or((CALL_EXCHANGE_BUFFER, SERVER_PID), |mask| (MASKED_EXCHANGE_BUFFER, mask));
    let reply = invoke(trap, arg, [operation, sizes, request.as_ptr() as u32, output as u32]);
    call_result(reply).map(|words| words[1] as usize)
}

pub(crate) fn masked_exchange(
    op: u32, buffer: &mut [u8], request: usize, mask: u32,
) -> Result<usize, u32> {
    let reply = invoke(
        MASKED_EXCHANGE_BUFFER, mask,
        [op, request as u32, buffer.as_mut_ptr() as u32, buffer.len() as u32],
    );
    call_result(reply).map(|words| words[1] as usize)
}

/// Submit the request prefix and replace it with a reply in the same buffer.
/// The boot image grants this call to the POSIX service.
pub fn exchange_archive(buffer: &mut [u8], request: usize) -> Result<usize, u32> {
    exchange(ARCHIVE_PID, buffer, request, 0, dcpu32_os_abi::ARCHIVE_FRAME_MAX)
}

/// Exchange a network 9P frame under the identity of the active POSIX caller.
pub fn exchange_network(buffer: &mut [u8], request: usize) -> Result<usize, u32> {
    exchange(NETWORK_ENDPOINT, buffer, request, 0, IO_BUFFER_MAX)
}

/// Use POSIX-owned network fids across requests, process exits, and inherited descriptors.
pub fn exchange_network_namespace(buffer: &mut [u8], request: usize, group: usize, generation: u32) -> Result<usize, u32> {
    if !(1..dcpu32_os_abi::NETWORK_NAMESPACES).contains(&group) { return Err(EINVAL); }
    exchange(NETWORK_ENDPOINT, buffer, request, dcpu32_os_abi::network_namespace_origin(group, generation), IO_BUFFER_MAX)
}

pub fn exchange_network_files(buffer: &mut [u8], request: usize, group: usize, generation: u32) -> Result<usize, u32> {
    if group >= dcpu32_os_abi::NETWORK_NAMESPACES { return Err(EINVAL); }
    exchange(NETWORK_ENDPOINT, buffer, request, dcpu32_os_abi::network_file_origin(group, generation), IO_BUFFER_MAX)
}

pub fn exchange_network_broker(buffer: &mut [u8], request: usize) -> Result<usize, u32> {
    exchange(NETWORK_ENDPOINT, buffer, request, dcpu32_os_abi::NETWORK_BROKER, IO_BUFFER_MAX)
}

pub fn exchange_graphics(buffer: &mut [u8], request: usize) -> Result<usize, u32> {
    exchange_graphics_for_process(buffer, request, 0)
}

// Process IDs are at most i32::MAX. The high bit ends the lifetime of a program image.
pub const GRAPHICS_PROCESS_RESET: u32 = 1 << 31;

pub fn exchange_graphics_for_process(buffer: &mut [u8], request: usize, process: u32) -> Result<usize, u32> {
    exchange(GRAPHICS_PID, buffer, request, process, IO_BUFFER_MAX)
}

pub fn notify_graphics_reset(process: u32) -> Result<(), u32> {
    let mut event = [0];
    exchange(GRAPHICS_PID, &mut event, 1, GRAPHICS_PROCESS_RESET | process, IO_BUFFER_MAX).map(|_| ())
}

pub fn notify_graphics_keyboard() -> Result<(), u32> {
    let mut event = [0];
    exchange(GRAPHICS_PID, &mut event, 1, 0, IO_BUFFER_MAX).map(|_| ())
}

fn exchange(endpoint: u32, buffer: &mut [u8], request: usize, origin: u32, limit: usize) -> Result<usize, u32> {
    if request == 0 || request > buffer.len() || buffer.len() > limit {
        return Err(EINVAL);
    }
    let reply = invoke(
        CALL_EXCHANGE_BUFFER, endpoint,
        [request as u32, origin, buffer.as_mut_ptr() as u32, buffer.len() as u32],
    );
    let size = call_result(reply)?[1] as usize;
    if size == 0 || size > buffer.len() {
        return Err(EIO);
    }
    Ok(size)
}

/// This buffer remains borrowed until the kernel returns from the copy.
pub fn copy_to_caller(caller: u32, bytes: &[u8]) -> Result<(), u32> {
    let reply = invoke(COPY_TO_CALLER, caller, [bytes.as_ptr() as u32, bytes.len() as u32, 0, 0]);
    if reply.status == 0 {
        Ok(())
    } else {
        Err(reply.words[0])
    }
}

pub fn copy_from_caller(caller: u32, bytes: &mut [u8]) -> Result<(), u32> {
    let reply = invoke(COPY_FROM_CALLER, caller, [bytes.as_mut_ptr() as u32, bytes.len() as u32, 0, 0]);
    if reply.status == 0 {
        Ok(())
    } else {
        Err(reply.words[0])
    }
}

pub(crate) fn call(words: Message) -> Result<u32, u32> {
    call_words(words).map(|reply| reply[1])
}

pub fn wait_for_uart() -> Result<(), u32> {
    if invoke(4, 0, [0; 4]).status == 0 {
        Ok(())
    } else {
        Err(EIO)
    }
}
pub fn receive() -> Option<(u32, Message)> {
    let reply = invoke(2, 0, [0; 4]);
    (reply.status == 0).then_some((reply.endpoint, reply.words))
}

pub enum ServerEvent {
    SeccompNotification,
    Call(u32, Message),
    Exit(u32),
    ThreadExit(u32, u32),
    SeccompLog { tid: u32, syscall: u32, dropped: u32 },
    FileMappingRelease(u64),
    VolatileMappingRelease { bank: u32, leases: u64 },
    FileMappingWrite,
    Interrupt(u32),
    Uart,
    Keyboard,
    TerminalRecheck,
    Deadline,
    RealtimeDeadline,
    RealtimeStep,
}

pub fn receive_event() -> Option<ServerEvent> {
    receive_event_with_uart(false)
}

/// Wait for IPC or a level interrupt when a terminal reader needs input.
pub fn receive_event_with_uart(watch_uart: bool) -> Option<ServerEvent> {
    receive_event_until(watch_uart, None)
}

/// Also wake at the absolute microsecond deadline when one is supplied.
pub fn receive_event_until(watch_uart: bool, deadline: Option<u64>) -> Option<ServerEvent> {
    receive_event_with_deadline(watch_uart, deadline, false)
}

/// Let an expired deadline take precedence over queued client calls.
pub fn receive_event_with_deadline(
    watch_uart: bool, deadline: Option<u64>, deadline_first: bool,
) -> Option<ServerEvent> {
    receive_device_event(watch_uart, false, deadline, deadline_first)
}

pub fn receive_device_event(
    watch_uart: bool, watch_keyboard: bool, deadline: Option<u64>, deadline_first: bool,
) -> Option<ServerEvent> {
    receive_device_event_until(watch_uart, watch_keyboard, deadline, deadline_first, None)
}

pub fn receive_device_event_until(
    watch_uart: bool, watch_keyboard: bool, deadline: Option<u64>, deadline_first: bool,
    realtime: Option<u64>,
) -> Option<ServerEvent> {
    receive_event_identity(watch_uart, watch_keyboard, deadline, deadline_first, realtime, false)
        .map(|(event, _)| event)
}

/// Return an event and the sender's process ID, or zero for a kernel event.
pub fn receive_process_event_until(
    watch_uart: bool, watch_keyboard: bool, deadline: Option<u64>, deadline_first: bool,
    realtime: Option<u64>,
) -> Option<(ServerEvent, u32)> {
    receive_event_identity(watch_uart, watch_keyboard, deadline, deadline_first, realtime, true)
}

fn receive_event_identity(
    watch_uart: bool, watch_keyboard: bool, deadline: Option<u64>, deadline_first: bool,
    realtime: Option<u64>, process_identity: bool,
) -> Option<(ServerEvent, u32)> {
    let mut interest = u32::from(watch_uart) * RECEIVE_UART | u32::from(watch_keyboard) * RECEIVE_KEYBOARD;
    if process_identity {
        interest |= dcpu32_os_abi::RECEIVE_REALTIME_STEP;
    }
    if deadline.is_some() {
        interest |= RECEIVE_DEADLINE;
        if deadline_first {
            interest |= RECEIVE_DEADLINE_FIRST;
        }
    }
    let deadline = deadline.unwrap_or(0);
    if realtime.is_some() {
        interest |= RECEIVE_REALTIME_DEADLINE;
    }
    let realtime = realtime.unwrap_or(0);
    let args = [
        interest, deadline as u32, (deadline >> 32) as u32, realtime as u32,
    ];
    let endpoint = (realtime >> 32) as u32;
    let reply = if process_identity {
        let reply = invoke(dcpu32_os_abi::process::RECEIVE_PROCESS_EVENT, endpoint, args);
        if reply.status == -1 && reply.words[0] == 0 {
            invoke(RECEIVE_EVENT, endpoint, args)
        } else {
            reply
        }
    } else {
        invoke(RECEIVE_EVENT, endpoint, args)
    };
    if reply.status < 0 {
        return None;
    }
    let process = if reply.status == 0 { reply.endpoint } else { reply.status as u32 };
    let event = match (reply.endpoint, reply.words[1]) {
        (0, dcpu32_os_abi::EVENT_SECCOMP_NOTIFY) => ServerEvent::SeccompNotification,
        (0, dcpu32_os_abi::EVENT_SECCOMP_LOG) => ServerEvent::SeccompLog {
            tid: reply.words[0], syscall: reply.words[2], dropped: reply.words[3],
        },
        (0, dcpu32_os_abi::EVENT_THREAD_EXIT) => ServerEvent::ThreadExit(reply.words[0], reply.words[2]),
        (0, EVENT_INTERRUPT) => ServerEvent::Interrupt(reply.words[0]),
        (0, EVENT_UART) => ServerEvent::Uart,
        (0, EVENT_KEYBOARD) => ServerEvent::Keyboard,
        (0, EVENT_TTY_RECHECK) => ServerEvent::TerminalRecheck,
        (0, EVENT_DEADLINE) => ServerEvent::Deadline,
        (0, dcpu32_os_abi::EVENT_REALTIME_STEP) => ServerEvent::RealtimeStep,
        (0, EVENT_REALTIME_DEADLINE) => ServerEvent::RealtimeDeadline,
        (0, EVENT_FILE_MAPPING_WRITE) => ServerEvent::FileMappingWrite,
        (0, EVENT_FILE_MAPPING_RELEASE) => {
            let leases = u64::from(reply.words[0]) | (u64::from(reply.words[2]) << 32);
            match reply.words[3] {
                0 => ServerEvent::FileMappingRelease(leases),
                bank => ServerEvent::VolatileMappingRelease { bank, leases },
            }
        }
        (0, _) => ServerEvent::Exit(reply.words[0]),
        (pid, _) => ServerEvent::Call(pid, reply.words),
    };
    Some((event, process))
}

/// Extract an I/O cancellation mode, preserving the operation and its arguments.
pub fn decode_io_defer(request: &mut Message) -> u32 {
    use crate::protocol::{
        CANCELLABLE_IO, FILE_LOCK, IO_WITH_PROGRESS, MQ_RECEIVE, MQ_SEND, MQ_TIMEDRECEIVE, MQ_TIMEDSEND, OPENAT, OPEN_CHUNK, PIPE_WRITE_CHUNK, POLL, READ, READ_BUFFER, READ_VECTOR,
        SOCKET_ACCEPT, SOCKET_CONNECT, SOCKET_CONNECT_WAIT, SOCKET_RECV, SOCKET_RECVFROM, SOCKET_SEND, SOCKET_SENDTO, SYSV_MSG_RECEIVE, SYSV_MSG_SEND, TCDRAIN, WRITE, WRITE_FILE_BUFFER, WRITE_VECTOR,
    };
    let flags = request[0] & (CANCELLABLE_IO | IO_WITH_PROGRESS);
    let operation = (request[0] & 0xffff) & !flags;
    let writing = matches!(operation, WRITE | WRITE_FILE_BUFFER | PIPE_WRITE_CHUNK | WRITE_VECTOR);
    let mode = match flags {
        CANCELLABLE_IO if writing || matches!(operation, READ | READ_BUFFER | READ_VECTOR | OPEN_CHUNK | OPENAT) =>
            DEFER_CANCELLABLE,
        CANCELLABLE_IO if matches!(operation, POLL | FILE_LOCK | SYSV_MSG_SEND | SYSV_MSG_RECEIVE | TCDRAIN) =>
            DEFER_CANCELLABLE | DEFER_INTERRUPTIBLE,
        CANCELLABLE_IO if matches!(operation, MQ_SEND | MQ_RECEIVE | MQ_TIMEDSEND | MQ_TIMEDRECEIVE
            | SOCKET_ACCEPT | SOCKET_CONNECT | SOCKET_CONNECT_WAIT | SOCKET_RECV | SOCKET_RECVFROM | SOCKET_SEND | SOCKET_SENDTO) =>
            DEFER_CANCELLABLE,
        IO_WITH_PROGRESS if writing => DEFER_CANCEL_RETURN,
        _ => return 0,
    };
    request[0] &= !flags;
    mode
}

pub fn defer_io_reply(caller: u32, mode: u32) -> bool {
    invoke(DEFER_REPLY, caller, [mode, 0, 0, 0]).status == 0
}

pub fn defer_reply(caller: u32) -> bool {
    invoke(DEFER_REPLY, caller, [0; 4]).status == 0
}

pub fn deliver_queue_signal(pid: u32, operation: crate::server::QueueSignal) -> Result<(), u32> {
    use crate::server::QueueSignal;
    let words = match operation {
        QueueSignal::Reserve => [0; 4],
        QueueSignal::Release => [u32::MAX, 0, 0, 0],
        QueueSignal::Deliver { number, value, sender, uid } => [number as u32, value, sender, uid],
    };
    let reply = invoke(dcpu32_os_abi::signal::SERVICE_SIGNAL, pid, words);
    if reply.status == 0 { Ok(()) } else { Err(reply.words[0]) }
}

/// Defer an operation that returns EINTR even with a restarting handler.
pub fn defer_interruptible_reply(caller: u32) -> bool {
    invoke(DEFER_REPLY, caller, [DEFER_INTERRUPTIBLE, 0, 0, 0]).status == 0
}

/// Confirm that the server discarded a deferred call.
pub fn cancel_deferred(caller: u32) -> bool {
    invoke(CANCEL_DEFERRED, caller, [0; 4]).status == 0
}

pub fn terminal_foreground(caller: u32, group: u32) -> Result<u32, u32> {
    let response = invoke(TTY_FOREGROUND, caller, [group, 0, 0, 0]);
    if response.status == 0 { Ok(response.words[0]) } else { Err(response.words[0]) }
}

pub fn terminal_control(caller: u32, words: Message) -> Result<Message, u32> {
    let response = invoke(dcpu32_os_abi::terminal::CONTROL, caller, words);
    if response.status == 0 { Ok(response.words) } else { Err(response.words[0]) }
}

pub fn terminal_session(caller: u32) -> Result<u32, u32> {
    const ENOSYS: u32 = 38;
    let response = invoke(TTY_FOREGROUND, caller, [0; 4]);
    if response.status != 0 {
        Err(response.words[0])
    } else if response.words[1] == 0 {
        Err(ENOSYS) // Older kernels omit the session reply word.
    } else {
        Ok(response.words[1])
    }
}

pub fn terminal_interrupt() -> bool {
    terminal_signal(dcpu32_os_abi::signal::SIGINT)
}

pub fn terminal_signal(signal: i32) -> bool {
    invoke(TTY_INTERRUPT, 0, [signal as u32, 0, 0, 0]).status == 0
}

/// Return the highest-priority group among deferred POSIX callers.
pub fn deferred_priority_mask(candidates: TaskMask) -> TaskMask {
    use dcpu32_os_abi::process::{SCHEDULING_INFO, SCHED_DEFERRED_PRIORITY};
    let reply = invoke(SCHEDULING_INFO, SCHED_DEFERRED_PRIORITY, task_mask_words(candidates));
    if reply.status == 0 { task_mask_from_words(reply.words) } else { 0 }
}

/// Bind scheduling to a ready deferred caller until reply, or release with zero.
pub fn deferred_cpu_client(caller: u32) -> bool {
    use dcpu32_os_abi::process::{SCHEDULING_INFO, SCHED_DEFERRED_CPU};
    let reply = invoke(SCHEDULING_INFO, SCHED_DEFERRED_CPU, [caller, 0, 0, 0]);
    // Older kernels do not support the accounting operation. Their existing
    // copy and reply checks still authorize the deferred operation.
    reply.status != 0 || reply.words[0] != 0
}

pub fn terminal_readers() -> TaskMask {
    terminal_readiness(0).0
}

pub fn terminal_readiness(waiters: TaskMask) -> (TaskMask, TaskMask) {
    let words = dcpu32_os_abi::MAX_TASKS.div_ceil(u32::BITS as usize);
    let mut allowed = [0; 4];
    let mut denied = [0; 4];
    for (bank, waiters) in task_mask_words(waiters).into_iter().take(words).enumerate() {
        let response = invoke(TTY_READERS, bank as u32, [waiters, 0, 0, 0]);
        if response.status == 0 {
            allowed[bank] = response.words[0];
            denied[bank] = response.words[1];
        }
    }
    (task_mask_from_words(allowed), task_mask_from_words(denied))
}

pub fn terminal_access(caller: u32, signal: i32) -> Result<(), u32> {
    let response = invoke(TTY_ACCESS, caller, [signal as u32, 0, 0, 0]);
    if response.status == 0 { Ok(()) } else { Err(response.words[0]) }
}

pub fn reply(caller: u32, words: Message) -> bool {
    invoke(3, caller, words).status == 0
}

/// Complete the current or a deferred call and deliver a signal to its caller.
pub fn reply_with_signal(caller: u32, mut words: Message, signal: i32) -> bool {
    words[3] = signal as u32;
    invoke(dcpu32_os_abi::signal::REPLY_SIGNAL, caller, words).status == 0
}

/// Complete an authenticated POSIX call and publish its signal permission IDs.
pub fn reply_with_uids(caller: u32, [real, effective, saved]: [u32; 3]) -> bool {
    invoke(dcpu32_os_abi::signal::REPLY_UIDS, caller, [real, effective, saved, 0]).status == 0
}

/// Publish the caller's complete process identity and finish its POSIX call.
pub fn reply_with_credentials(caller: u32, ids: dcpu32_os_abi::process::CredentialIds) -> bool {
    let bytes = ids.encode();
    invoke(dcpu32_os_abi::process::REPLY_CREDENTIALS, caller, [bytes.as_ptr() as u32, bytes.len() as u32, 0, 0]).status == 0
}

pub fn exit(status: i32) -> ! {
    invoke(0, status as u32, [0; 4]);
    loop {
        core::hint::spin_loop()
    }
}

/// Complete a thread lifecycle operation for the authenticated IPC caller.
pub fn start_caller_thread(caller: u32, words: Message) -> Result<u32, u32> {
    let reply = invoke(dcpu32_os_abi::process::START_CALLER_THREAD, caller, words);
    if reply.status == 0 { Ok(reply.words[0]) } else { Err(reply.words[0]) }
}

pub fn exit_caller_thread(caller: u32, value: u32) -> Result<(), u32> {
    thread_trap(dcpu32_os_abi::process::EXIT_CALLER_THREAD, caller, [value, 0, 0, 0])
}

fn thread_trap(op: u32, caller: u32, words: Message) -> Result<(), u32> {
    let reply = invoke(op, caller, words);
    match (reply.status, reply.words[0]) {
        (0, _) => Ok(()),
        (_, 0) => Err(crate::ENOSYS),
        (_, errno) => Err(errno),
    }
}

/// Private server operation. The kernel authenticates the current IPC caller.
pub fn fork_caller(caller: u32, launch: Message) -> Result<u32, u32> {
    let reply = invoke(FORK_CALLER, caller, launch);
    if reply.status == 0 {
        Ok(reply.words[0])
    } else {
        Err(reply.words[0])
    }
}

/// Return the reaped PID and its encoded status. WNOHANG can return (0, 0).
pub fn waitpid(pid: i32, options: u32) -> Result<(i32, i32), u32> {
    crate::pthread::cancellation::checkpoint(waitpid_result(pid, options))
}

pub(crate) fn waitpid_result(pid: i32, options: u32) -> Result<(i32, i32), u32> {
    let reply = invoke(WAITPID, pid as u32, [options, 0, 0, 0]);
    if reply.status == 0 {
        Ok((reply.words[0] as i32, reply.words[1] as i32))
    } else {
        Err(reply.words[0])
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WaitInfo {
    pub pid: i32,
    pub code: u32,
    pub status: i32,
    pub uid: u32,
}

/// Return the selected child event. WNOHANG can return None.
pub fn waitid(idtype: u32, id: u32, options: u32) -> Result<Option<WaitInfo>, u32> {
    let reply = invoke(dcpu32_os_abi::WAITID, id, [options, idtype, 0, 0]);
    let [pid, code, status, uid] = reply.words;
    if reply.status != 0 {
        return crate::pthread::cancellation::checkpoint(Err(pid));
    }
    Ok((pid != 0).then_some(WaitInfo { pid: pid as i32, code, status: status as i32, uid }))
}

fn process_call(op: u32, pid: i32, group: i32) -> Result<i32, u32> {
    let reply = invoke(op, pid as u32, [group as u32, 0, 0, 0]);
    if reply.status == 0 {
        Ok(reply.words[0] as i32)
    } else {
        Err(reply.words[0])
    }
}

pub fn getppid() -> Result<i32, u32> {
    process_call(GETPPID, 0, 0)
}

pub fn getpgid(pid: i32) -> Result<i32, u32> {
    process_call(GETPGID, pid, 0)
}

pub fn getpgrp() -> Result<i32, u32> {
    getpgid(0)
}

pub fn setpgid(pid: i32, group: i32) -> Result<(), u32> {
    process_call(SETPGID, pid, group).map(|_| ())
}

pub fn getsid(pid: i32) -> Result<i32, u32> {
    process_call(GETSID, pid, 0)
}

pub fn setsid() -> Result<i32, u32> {
    process_call(SETSID, 0, 0)
}

/// Prepare the replacement from server-owned memory. The kernel copies the
/// ELF and arguments before returning, then commits on the server reply.
pub fn exec_caller(caller: u32, image: &[u8], args: &[u8]) -> Result<(), u32> {
    let reply = invoke(EXEC_CALLER, caller, [
        image.as_ptr() as u32, image.len() as u32,
        args.as_ptr() as u32, args.len() as u32,
    ]);
    if reply.status == 0 {
        Ok(())
    } else {
        Err(reply.words[0])
    }
}
