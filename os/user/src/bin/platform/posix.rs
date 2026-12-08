//! Server entry adapter shared by the direct and 9P boot profiles.

use dcpu32_os_abi::IO_BUFFER_MAX;
use dcpu32_user::server::MessageQueueService;
use dcpu32_user::server::SemaphoreSetService;
use dcpu32_user::server::SharedMemoryService;
use dcpu32_user::server::NamedQueueService;
use dcpu32_user::vm;
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};
use dcpu32_user::{
    deferred_cpu_client, deferred_priority_mask, deliver_queue_signal,
    archive::BlockDevice, cancel_deferred, copy_from_caller, copy_to_caller, decode_io_defer, defer_io_reply,
    defer_reply, exec_caller, fork_caller,
    exchange_graphics_for_process, exchange_network_broker, exchange_network_namespace,
    ninep::{ArchiveMount, NetworkMount, NetworkNamespaces, Session, StandardDevices, TerminalConnection},
    notify_graphics_keyboard, notify_graphics_reset,
    receive_process_event_until, reply, reply_with_credentials, reply_with_signal, server::{signal_for_reply, Server},
    time::{clock_gettime, monotonic_micros, realtime_micros, CLOCK_REALTIME},
    terminal_access, terminal_control, terminal_foreground, terminal_readiness, terminal_session, terminal_signal,
    Message, ServerEvent, EINVAL, ENODEV,
};

#[path = "entropy.rs"]
mod entropy;

const NETWORK_GROUPS: usize = dcpu32_os_abi::NETWORK_NAMESPACES;
static NETWORK_GENERATIONS: [AtomicU32; NETWORK_GROUPS] = [const { AtomicU32::new(0) }; NETWORK_GROUPS];
static mut NETWORK_FRAMES: [[u8; 1536]; NETWORK_GROUPS] = [[0; 1536]; NETWORK_GROUPS];

fn socket_exchange(group: usize, frame: &mut [u8], request: usize) -> Result<usize, u32> {
    if group == 0 { return exchange_network_broker(frame, request); }
    exchange_network_namespace(frame, request, group, NETWORK_GENERATIONS[group].load(Relaxed))
}

fn renew_network(group: usize) {
    NETWORK_GENERATIONS[group].fetch_add(1, Relaxed);
}

fn release_network(group: usize) {
    let mut frame = [dcpu32_os_abi::NETWORK_RELEASE_FRAME];
    let _ = exchange_network_namespace(&mut frame, 1, group, NETWORK_GENERATIONS[group].load(Relaxed));
}

fn exchange_files(group: usize, frame: &mut [u8], request: usize) -> Result<usize, u32> {
    dcpu32_user::exchange_network_files(frame, request, group, NETWORK_GENERATIONS[group].load(Relaxed))
}

use core::mem::MaybeUninit;
static mut NET_FILE_FRAMES: [[u8; 1536]; NETWORK_GROUPS] = [[0; 1536]; NETWORK_GROUPS];
static mut SOCKET_MOUNTS: MaybeUninit<[NetworkMount<'static>; NETWORK_GROUPS]> = MaybeUninit::uninit();
static mut FILE_MOUNTS: MaybeUninit<[ArchiveMount<'static>; NETWORK_GROUPS]> = MaybeUninit::uninit();
static mut NETWORK: MaybeUninit<NetworkNamespaces<'static>> = MaybeUninit::uninit();

// Only the POSIX server entry point calls this, once. Initialize one mount
// at a time in its final location rather than copying all mounts on the stack.
unsafe fn network_clients() -> (&'static mut NetworkNamespaces<'static>, &'static mut [ArchiveMount<'static>; NETWORK_GROUPS]) {
    unsafe {
        let sockets = &mut *core::ptr::addr_of_mut!(SOCKET_MOUNTS);
        let files = &mut *core::ptr::addr_of_mut!(FILE_MOUNTS);
        let socket_frames = &mut *core::ptr::addr_of_mut!(NETWORK_FRAMES);
        let file_frames = &mut *core::ptr::addr_of_mut!(NET_FILE_FRAMES);
        for (i, (socket, file)) in socket_frames.iter_mut().zip(file_frames).enumerate() {
            sockets.as_mut_ptr().cast::<NetworkMount>().add(i).write(NetworkMount::namespace(socket, socket_exchange, i));
            files.as_mut_ptr().cast::<ArchiveMount>().add(i).write(ArchiveMount::network(file, exchange_files, i));
        }
        let network = (&mut *core::ptr::addr_of_mut!(NETWORK)).write(
            NetworkNamespaces::new(sockets.assume_init_mut(), renew_network, release_network)
        );
        (network, files.assume_init_mut())
    }
}

static mut DEVICE_FRAME: [u8; IO_BUFFER_MAX] = [0; IO_BUFFER_MAX];
static mut PTY_EXPORT: dcpu32_user::ninep::PtyExport = dcpu32_user::ninep::PtyExport::new()
    .with_clock(|| dcpu32_user::time::clock_gettime(dcpu32_user::time::CLOCK_REALTIME));
static mut DEVICE_SESSION: Session<StandardDevices> =
    Session::with_device_capacity(
        StandardDevices::with_entropy(entropy::fill)
            .with_sysmem(dcpu32_user::SharedRam::allocate)
            .with_typed_ram(dcpu32_user::ninep::TYPED_RAM_BYTES, dcpu32_user::SharedRam::allocate_contiguous)
            .with_clock(|| clock_gettime(CLOCK_REALTIME))
            .with_ptys(unsafe { &mut *core::ptr::addr_of_mut!(PTY_EXPORT) }),
        IO_BUFFER_MAX as u32,
    ).with_local_page_grants();
static mut TERMINAL_CONNECTION: TerminalConnection = TerminalConnection::new();
static mut MESSAGE_QUEUES: MessageQueueService = MessageQueueService::new(|| clock_gettime(CLOCK_REALTIME));
static mut SEMAPHORE_SETS: SemaphoreSetService = SemaphoreSetService::new(|| clock_gettime(CLOCK_REALTIME));
static mut NAMED_QUEUES: NamedQueueService = NamedQueueService::new(realtime_micros)
    .with_signal(deliver_queue_signal).with_priority(deferred_priority_mask)
    .with_deferred_cpu_client(deferred_cpu_client);
static mut SHARED_MEMORY: SharedMemoryService = SharedMemoryService::new(
    || clock_gettime(CLOCK_REALTIME),
    |length| unsafe {
        vm::mmap(core::ptr::null_mut(), length as usize, vm::PROT_READ | vm::PROT_WRITE,
            vm::MAP_SHARED | vm::MAP_ANONYMOUS, -1, 0)
    }.map(|address| address as u32),
    |storage, length| unsafe { vm::munmap(storage as *mut u8, length as usize) },
    |caller, mapping| vm::alias_anonymous_caller(
        caller, mapping.storage, mapping.length, mapping.address, mapping.writable,
    ),
    vm::detach_anonymous_caller,
);
static mut DEVICE_MOUNT: ArchiveMount<'static> = ArchiveMount::devices(
    unsafe { &mut *core::ptr::addr_of_mut!(DEVICE_FRAME) },
    exchange_devices,
).with_terminal(unsafe { &mut *core::ptr::addr_of_mut!(TERMINAL_CONNECTION) });
static mut USE_GRAPHICS_ENDPOINT: bool = false;
// Only the POSIX service dispatches here. The kernel supplies this PID
// separately from the application's request words.
static DEVICE_PROCESS: AtomicU32 = AtomicU32::new(0);

fn exchange_devices(frame: &mut [u8], request: usize) -> Result<usize, u32> {
    // These globals belong to the single POSIX service task. The client
    // request and local server reply occupy separate buffers.
    let process = DEVICE_PROCESS.load(Relaxed);
    if unsafe { USE_GRAPHICS_ENDPOINT } {
        return exchange_graphics_for_process(frame, request, process);
    }
    let session = unsafe { &mut *core::ptr::addr_of_mut!(DEVICE_SESSION) };
    let mut reply = [0; IO_BUFFER_MAX];
    let count = session.handle_for_process(&frame[..request], &mut reply, process).map_err(|_| EINVAL)?;
    frame[..count].copy_from_slice(&reply[..count]);
    Ok(count)
}

fn put(byte: u8) {
    // Boot grants this process a writable, non-executable UART device page.
    unsafe { (0xffff_2004 as *mut u32).write_volatile(u32::from(byte)) };
}

fn read_uart() -> Result<Option<u8>, u32> {
    let word = unsafe { (0xffff_2000 as *const u32).read_volatile() };
    Ok((word != u32::MAX).then_some(word as u8))
}

fn set_terminal_output_line(
    line: dcpu32_user::termios::TerminalOutputLine,
    asserted: bool,
) -> Result<(), u32> {
    use dcpu32_user::termios::TerminalOutputLine;
    let bit = match line {
        TerminalOutputLine::Break => {
            unsafe { (0xffff_2014 as *mut u32).write_volatile(u32::from(asserted)) };
            return Ok(());
        }
        TerminalOutputLine::Dtr => 1,
        TerminalOutputLine::Rts => 2,
    };
    let register = 0xffff_2018 as *mut u32;
    unsafe {
        let old = register.read_volatile();
        register.write_volatile(if asserted { old | bit } else { old & !bit });
    }
    Ok(())
}

const UART_ENABLE: *mut u32 = 0xffff_200c as *mut u32;
const UART_STATUS: *const u32 = 0xffff_2008 as *const u32;
const UART_ACK: *mut u32 = 0xffff_2010 as *mut u32;

fn reset_graphics(process: u32) {
    if unsafe { USE_GRAPHICS_ENDPOINT } {
        let _ = notify_graphics_reset(process);
    }
}

fn prepare_exec(caller: u32, image: &[u8], args: &[u8]) -> Result<(), u32> {
    exec_caller(caller, image, args)?;
    // The new image starts only after the POSIX reply commits it.
    reset_graphics(caller);
    Ok(())
}

pub const IMAGE_SCRATCH_BYTES: usize = 512 * 1024;

fn stage_exec(size: usize, load: &mut dyn FnMut(&mut [u8]) -> Result<(), u32>) -> Result<(), u32> {
    use dcpu32_user::vm::{mmap, munmap, MAP_ANONYMOUS, MAP_PRIVATE, PROT_READ, PROT_WRITE};

    let staging = unsafe {
        mmap(core::ptr::null_mut(), size, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0)
    }?;
    // The mapping is private to the service and the loader runs synchronously.
    let result = load(unsafe { core::slice::from_raw_parts_mut(staging, size) });
    result.and(unsafe { munmap(staging, size) })
}

pub const fn service<'a, D: BlockDevice>(
    disk: D,
    scratch: &'a mut [u8],
) -> Server<'a, D> {
    Server::with_process_ops(disk, fork_caller, prepare_exec, scratch)
        .with_exec_staging(stage_exec)
        .with_buffer_copy(copy_to_caller)
        .with_deferred_cpu_client(deferred_cpu_client)
        .with_input_copy(copy_from_caller)
        .with_vector_offset(dcpu32_user::uio::caller_vector_offset)
        .with_mapping_publish(dcpu32_user::vm::publish_caller)
        .with_shared_mapping(dcpu32_user::vm::map_shared_caller)
        .with_borrow_shared(dcpu32_user::vm::borrow_shared_caller)
        .with_typed_ram_mappings(dcpu32_user::vm::borrow_shared_keep_available,
            dcpu32_user::vm::borrow_shared_selected, dcpu32_user::vm::borrowed_page_usage,
            dcpu32_user::vm::borrowed_region_caller)
        .with_shared_leases(dcpu32_user::vm::shared_leases_caller)
        .with_write_times_ack(dcpu32_user::vm::acknowledge_write_times)
        .with_released_write_times(dcpu32_user::vm::released_write_times)
        .with_writable_mapping_leases(dcpu32_user::vm::writable_mapping_leases)
        .with_active_write_times(dcpu32_user::vm::active_write_times)
        .with_mapped_write_range(dcpu32_user::vm::mapped_write_range)
        .with_terminal_foreground(terminal_foreground)
        .with_terminal_control(terminal_control)
        .with_pty_events(|terminal, events| {
            let _ = terminal_control(0, [dcpu32_os_abi::terminal::DELIVER_EVENTS, terminal, events, 0]);
        })
        .with_terminal_session(terminal_session)
        .with_terminal_signal(terminal_signal)
        .with_terminal_access(terminal_access, terminal_readiness)
        .with_terminal_output_line(set_terminal_output_line)
        .with_terminal_uart_config(|value| unsafe { (0xffff_2028 as *mut u32).write_volatile(value) })
        .with_terminal_events(|take_modem| {
            let modem = if take_modem {
                unsafe { (0xffff_201c as *const u32).read_volatile() }
            } else {
                unsafe { (0xffff_2024 as *const u32).read_volatile() }
            };
            let received = unsafe { (0xffff_2020 as *const u32).read_volatile() };
            Ok((modem, received))
        })
        .with_clock(|| clock_gettime(CLOCK_REALTIME))
        .with_poll_clock(monotonic_micros)
        .with_exec_privilege_check(|tid, uid, gid| dcpu32_user::process::control(
            dcpu32_os_abi::process_control::CALLER_MAY_EXEC_SETID, [tid, uid, gid, 0],
        ) == Ok(1))
        .with_user_namespace_unshare(|tid, new_pid| {
            let op = dcpu32_os_abi::process::UNSHARE_CALLER_USER;
            let reply = unsafe { dcpu32_guest::syscall(op, tid, [u32::from(new_pid), 0, 0, 0]) };
            if reply.status == 0 { Ok(()) } else { Err(reply.words[0]) }
        })
        .with_user_namespace_join(|tid, target| {
            use dcpu32_os_abi::process::{SETNS_CALLER_USER, SETNS_CALLER_USER_FILE};
            use dcpu32_user::server::UserNamespaceTarget::*;
            let (op, words) = match target {
                Process { endpoint, saved_gid, include_pid } => (SETNS_CALLER_USER, [endpoint, saved_gid, u32::from(include_pid), 0]),
                File(id) => (SETNS_CALLER_USER_FILE, [id, 0, 0, 0]),
            };
            let reply = unsafe { dcpu32_guest::syscall(op, tid, words) };
            if reply.status == 0 { Ok(()) } else { Err(reply.words[0]) }
        })
        .with_pid_namespace(|tid, target| {
            use dcpu32_os_abi::process::{SETNS_CALLER_PID, SETNS_CALLER_PID_FILE, UNSHARE_CALLER_PID};
            use dcpu32_user::server::PidNamespaceSelection::*;
            let (op, words) = match target {
                Process { endpoint, saved_gid } => (SETNS_CALLER_PID, [endpoint, saved_gid, 0, 0]),
                New => (UNSHARE_CALLER_PID, [0; 4]),
                File(namespace) => (SETNS_CALLER_PID_FILE, [namespace, 0, 0, 0]),
            };
            let reply = unsafe { dcpu32_guest::syscall(op, tid, words) };
            if reply.status == 0 { Ok(()) } else { Err(reply.words[0]) }
        })
        .with_translate_ids(dcpu32_user::process::caller_translate_ids)
        .with_file_caps(|tid, uid, gid, real| dcpu32_user::process::control(
            dcpu32_os_abi::process_control::CALLER_FILE_CAPS, [tid, uid, gid, real as u32],
        ).unwrap_or(0))
        .with_identity_check(|tid, bit, groups, _| dcpu32_user::process::control(
            dcpu32_os_abi::process_control::CALLER_ID_CAPABLE, [tid, bit, groups as u32, 0],
        ) == Ok(1))
        .with_capability_check(|tid, bit, _| dcpu32_user::process::control(
            dcpu32_os_abi::process_control::CALLER_GLOBAL_CAPABLE, [tid, bit, 0, 0],
        ) == Ok(1))
}

fn reply_to_client(caller: u32, words: Message) -> bool {
    if let Some(signal) = signal_for_reply(words) {
        reply_with_signal(caller, words, signal)
    } else {
        reply(caller, words)
    }
}

pub fn run<D: BlockDevice>(server: &mut Server<'static, D>, graphics_boot: bool) -> i32 {
    let (network, files) = unsafe { network_clients() };
    if files[0].connect().is_ok() {
        server.install_network_files(files.each_mut().map(|mount| mount as &mut dyn dcpu32_user::server::ArchivePort));
    }
    server.install_network(network);
    server.install_message_queues(unsafe { &mut *core::ptr::addr_of_mut!(MESSAGE_QUEUES) });
    server.install_semaphore_sets(unsafe { &mut *core::ptr::addr_of_mut!(SEMAPHORE_SETS) });
    server.install_shared_memory(unsafe { &mut *core::ptr::addr_of_mut!(SHARED_MEMORY) });
    server.install_named_queues(unsafe { &mut *core::ptr::addr_of_mut!(NAMED_QUEUES) });
    let devices = unsafe { &mut *core::ptr::addr_of_mut!(DEVICE_MOUNT) };
    if graphics_boot {
        unsafe { USE_GRAPHICS_ENDPOINT = true };
        if devices.connect() == Err(ENODEV) {
            unsafe { USE_GRAPHICS_ENDPOINT = false };
        }
    }
    let page_owner = if unsafe { USE_GRAPHICS_ENDPOINT } {
        dcpu32_os_abi::GRAPHICS_PID
    } else {
        dcpu32_os_abi::SERVER_PID
    };
    if server.mount_devices_from(devices, page_owner).is_err() {
        return 1;
    }
    let received = core::cell::Cell::new(false);
    let get = || {
        let byte = read_uart()?;
        if byte.is_some() {
            received.set(true);
        }
        Ok(byte)
    };
    let record_input = |server: &mut Server<'_, D>| {
        if received.replace(false) {
            if let Ok(now) = clock_gettime(CLOCK_REALTIME) {
                server.record_console_input(now);
            }
        }
    };
    let mut enabled = false;
    loop {
        server.retry_file_mapping_releases();
        let watch_uart = server.watches_terminal();
        if watch_uart != enabled {
            enabled = watch_uart;
            // The kernel masks the board IRQ whenever this service is runnable.
            unsafe { UART_ENABLE.write_volatile(u32::from(enabled)) };
        }
        let deadline = server.io_deadline();
        let wait_for_mapping_batch = server.is_mapping_write_deadline(deadline);
        let priority_deadline = wait_for_mapping_batch || server.is_socket_io_deadline(deadline);
        let Some((event, process)) = receive_process_event_until(
            watch_uart, unsafe { USE_GRAPHICS_ENDPOINT }, deadline, priority_deadline,
            server.realtime_io_deadline(),
        ) else { break; };
        use dcpu32_user::termios::{UART_FRAMING_ERROR, UART_OVERRUN, UART_PARITY_ERROR};
        let errors = unsafe { UART_STATUS.read_volatile() } & (UART_OVERRUN | UART_FRAMING_ERROR | UART_PARITY_ERROR);
        if errors != 0 {
            server.record_uart_errors(errors);
            unsafe { UART_ACK.write_volatile(errors >> 2) };
        }
        let deadline_event = matches!(event, ServerEvent::Deadline);
        if watch_uart {
            if server.poll_terminal(get).is_err() {
                return 1;
            }
            if !server.take_terminal_signal().is_none_or(terminal_signal) {
                return 1;
            }
        }
        record_input(server);
        if server.service_terminal_handshake().is_err() {
            return 1;
        }
        let thread_reply = match event {
            ServerEvent::Call(caller, request) => server.thread_request_for_process(
                caller, process, request, dcpu32_user::start_caller_thread, dcpu32_user::exit_caller_thread,
            ),
            _ => None,
        };
        match event {
            ServerEvent::Call(caller, _) if thread_reply.is_some() => {
                if let Some(Err(errno)) = thread_reply {
                    if !reply(caller, [errno, 0, 0, 0]) { return 1; }
                }
            }
            ServerEvent::Call(caller, mut request) => {
                let defer_mode = decode_io_defer(&mut request);
                DEVICE_PROCESS.store(process, Relaxed);
                let response = server.request_for_process(caller, process, request, put, |_| get());
                DEVICE_PROCESS.store(0, Relaxed);
                if server.service_terminal_handshake().is_err() {
                    return 1;
                }
                let sent = match response {
                    Some(words) => match server.reply_credentials_for_process(caller, process, request, words) {
                        Some(ids) => reply_with_credentials(caller, ids),
                        None => reply_to_client(caller, words),
                    },
                    None if server.has_interruptible_wait(caller) => {
                        defer_io_reply(caller, defer_mode | dcpu32_os_abi::DEFER_INTERRUPTIBLE)
                    }
                    None if defer_mode != 0 => defer_io_reply(caller, defer_mode),
                    None => defer_reply(caller),
                };
                if !sent {
                    return 1;
                }
                if let Some(words) = response {
                    if server.complete_shared_memory_reply(caller, process, request, words).is_err() {
                        return 1;
                    }
                }
            }
            ServerEvent::SeccompLog { tid, syscall, dropped } => {
                struct Console;
                impl core::fmt::Write for Console {
                    fn write_str(&mut self, text: &str) -> core::fmt::Result {
                        text.bytes().for_each(put);
                        Ok(())
                    }
                }
                use core::fmt::Write;
                let _ = writeln!(Console, "seccomp audit tid={tid} syscall={syscall} dropped={dropped}");
            }
            ServerEvent::ThreadExit(tid, pid) => server.thread_exited(tid, pid),
            ServerEvent::Exit(pid) => {
                server.process_exited(pid);
                reset_graphics(pid);
            }
            ServerEvent::FileMappingRelease(leases) => server.release_file_mappings(leases),
            ServerEvent::VolatileMappingRelease { bank, leases } => server.release_volatile_mappings(bank, leases),
            ServerEvent::FileMappingWrite => server.schedule_mapping_write_batch(),
            ServerEvent::Interrupt(pid) => {
                if !server.cancel_io(pid) || !cancel_deferred(pid) {
                    return 1;
                }
            }
            ServerEvent::Uart => (),
            ServerEvent::Keyboard => {
                if notify_graphics_keyboard().is_err() {
                    return 1;
                }
            }
            ServerEvent::Deadline if wait_for_mapping_batch => server.flush_active_mapping_writes(),
            ServerEvent::SeccompNotification | ServerEvent::TerminalRecheck | ServerEvent::Deadline | ServerEvent::RealtimeDeadline | ServerEvent::RealtimeStep => (),
        }
        if !server.take_terminal_signal().is_none_or(terminal_signal) {
            return 1;
        }
        let monitor = server.monitors_terminal_input();
        while server.waits_for_terminal() {
            let get_unbuffered = || if monitor { Ok(None) } else { get() };
            let Some((caller, words)) = server.next_terminal_reply(put, get_unbuffered) else {
                break;
            };
            if !reply_to_client(caller, words) {
                return 1;
            }
        }
        while let Some((caller, words)) = server.next_terminal_output_reply(put, &get) {
            if !reply_to_client(caller, words) {
                return 1;
            }
        }
        if server.service_terminal_handshake().is_err() {
            return 1;
        }
        let next_pipe = if deadline_event { Server::next_pipe_deadline_reply } else { Server::next_pipe_reply };
        while let Some((caller, words)) = next_pipe(server) {
            if !reply_to_client(caller, words) {
                return 1;
            }
        }
        if server.deliver_queue_notifications().is_err() {
            return 1;
        }
        while let Some((caller, words)) = server.next_queue_notification_reply() {
            if !reply_to_client(caller, words) {
                return 1;
            }
        }
        while let Some((caller, words)) = server.next_poll_reply(put) {
            if !reply_to_client(caller, words) {
                return 1;
            }
        }
        record_input(server);
    }
    if enabled {
        unsafe { UART_ENABLE.write_volatile(0) };
    }
    for &byte in b"console: stopped\n" {
        put(byte);
    }
    0
}
