//! Server entry adapter shared by the direct and 9P boot profiles.

use dcpu32_os_abi::IO_BUFFER_MAX;
use dcpu32_user::{
    archive::BlockDevice, cancel_deferred, copy_from_caller, copy_to_caller, defer_interruptible_reply, defer_reply, exec_caller, fork_caller,
    exchange_graphics, ninep::{ArchiveMount, Session, StandardDevices, TerminalConnection},
    receive_event_until, reply, reply_with_credentials, reply_with_signal, server::{signal_for_reply, Server},
    time::{clock_gettime, monotonic_micros, CLOCK_REALTIME},
    terminal_access, terminal_foreground, terminal_readiness, terminal_session, terminal_signal,
    Message, ServerEvent, EINVAL, ENODEV,
};

static mut DEVICE_FRAME: [u8; IO_BUFFER_MAX] = [0; IO_BUFFER_MAX];
static mut DEVICE_SESSION: Session<StandardDevices> =
    Session::new(StandardDevices, IO_BUFFER_MAX as u32);
static mut TERMINAL_CONNECTION: TerminalConnection = TerminalConnection::new();
static mut DEVICE_MOUNT: ArchiveMount<'static> = ArchiveMount::devices(
    unsafe { &mut *core::ptr::addr_of_mut!(DEVICE_FRAME) },
    exchange_devices,
).with_terminal(unsafe { &mut *core::ptr::addr_of_mut!(TERMINAL_CONNECTION) });
static mut USE_GRAPHICS_ENDPOINT: bool = false;

fn exchange_devices(frame: &mut [u8], request: usize) -> Result<usize, u32> {
    // These globals belong to the single POSIX service task. The client
    // request and local server reply occupy separate buffers.
    if unsafe { USE_GRAPHICS_ENDPOINT } {
        return exchange_graphics(frame, request);
    }
    let session = unsafe { &mut *core::ptr::addr_of_mut!(DEVICE_SESSION) };
    let mut reply = [0; IO_BUFFER_MAX];
    let count = session.handle(&frame[..request], &mut reply).map_err(|_| EINVAL)?;
    frame[..count].copy_from_slice(&reply[..count]);
    Ok(count)
}

fn put(byte: u8) {
    // Boot grants this process a writable, non-executable UART device page.
    unsafe { (0xffff_2004 as *mut u32).write_volatile(u32::from(byte)) };
}

fn get() -> Result<Option<u8>, u32> {
    let word = unsafe { (0xffff_2000 as *const u32).read_volatile() };
    Ok((word != u32::MAX).then_some(word as u8))
}

const UART_ENABLE: *mut u32 = 0xffff_200c as *mut u32;
const UART_ACK: *mut u32 = 0xffff_2010 as *mut u32;

pub const fn service<'a, D: BlockDevice>(
    disk: D,
    scratch: &'a mut [u8],
    tmpfs: &'a mut [u8],
) -> Server<'a, D> {
    Server::with_process_ops(disk, fork_caller, exec_caller, scratch)
        .with_buffer_copy(copy_to_caller)
        .with_input_copy(copy_from_caller)
        .with_terminal_foreground(terminal_foreground)
        .with_terminal_session(terminal_session)
        .with_terminal_signal(terminal_signal)
        .with_terminal_access(terminal_access, terminal_readiness)
        .with_tmpfs(tmpfs)
        .with_clock(|| clock_gettime(CLOCK_REALTIME))
        .with_poll_clock(monotonic_micros)
}

fn reply_to_client(caller: u32, words: Message) -> bool {
    if let Some(signal) = signal_for_reply(words) {
        reply_with_signal(caller, words, signal)
    } else {
        reply(caller, words)
    }
}

pub fn run<D: BlockDevice>(server: &mut Server<'static, D>, graphics_boot: bool) -> i32 {
    let devices = unsafe { &mut *core::ptr::addr_of_mut!(DEVICE_MOUNT) };
    if graphics_boot {
        unsafe { USE_GRAPHICS_ENDPOINT = true };
        if devices.connect() == Err(ENODEV) {
            unsafe { USE_GRAPHICS_ENDPOINT = false };
        }
    }
    if server.mount_devices(devices).is_err() {
        return 1;
    }
    let mut enabled = false;
    loop {
        let watch_uart = server.watches_terminal();
        if watch_uart != enabled {
            enabled = watch_uart;
            // The kernel masks the board IRQ whenever this service is runnable.
            unsafe { UART_ENABLE.write_volatile(u32::from(enabled)) };
        }
        let Some(event) = receive_event_until(watch_uart, server.io_deadline()) else { break; };
        if watch_uart {
            if server.poll_terminal(get).is_err() {
                return 1;
            }
            if !server.take_terminal_signal().is_none_or(terminal_signal) {
                return 1;
            }
        }
        match event {
            ServerEvent::Call(caller, request) => {
                let sent = match server.request(caller, request, put, |_| get()) {
                    Some(words) => match server.reply_credentials(caller, request, words) {
                        Some(ids) => reply_with_credentials(caller, ids),
                        None => reply_to_client(caller, words),
                    },
                    None if server.has_interruptible_wait(caller) => defer_interruptible_reply(caller),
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
            ServerEvent::Uart => unsafe { UART_ACK.write_volatile(1) },
            ServerEvent::TerminalRecheck | ServerEvent::Deadline => (),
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
        while let Some((caller, words)) = server.next_terminal_output_reply(put) {
            if !reply_to_client(caller, words) {
                return 1;
            }
        }
        while let Some((caller, words)) = server.next_pipe_reply() {
            if !reply_to_client(caller, words) {
                return 1;
            }
        }
        while let Some((caller, words)) = server.next_poll_reply(put) {
            if !reply_to_client(caller, words) {
                return 1;
            }
        }
    }
    if enabled {
        unsafe { UART_ENABLE.write_volatile(0) };
    }
    for &byte in b"console: stopped\n" {
        put(byte);
    }
    0
}
