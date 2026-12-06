use super::{await_send, send_window, window, wire, write_record};
use dcpu32_user::{close, open, O_CLOEXEC, O_RDWR};
use dcpu32_win_user::pmwin::{Thread, WindowProc, HMQ_CURRENT, HWND_DESKTOP, QW_NEXT, QW_TOP, WINDOW_CAPACITY};

pub(super) extern "C" fn set(thread: &mut Thread<'_>, anchor: u32, proc: Option<WindowProc>) -> usize {
    if thread.valid_anchor(anchor) && window::queue_descriptor(thread).is_some() {
        thread.set_queue_proc(proc);
    }
    0
}

pub(super) extern "C" fn window_proc(thread: &mut Thread<'_>, hmq: u32, id: u32, first: usize, second: usize) -> usize {
    let Some((queue, _)) = window::queue_descriptor(thread) else { return 0; };
    if hmq != queue && hmq != HMQ_CURRENT { return 0; }
    thread.queue_proc(default_proc).map_or(0, |proc| proc(thread, queue, id, first, second))
}

pub(super) extern "C" fn send(thread: &mut Thread<'_>, hmq: u32, id: u16, first: u32, second: u32) -> usize {
    let Some(queue) = window::queue_descriptor(thread) else { return 0; };
    if hmq == queue.0 || hmq == HMQ_CURRENT {
        return window_proc(thread, queue.0, u32::from(id), first as usize, second as usize);
    }
    send_remote(thread, queue, hmq, id, first, second, false)
}

fn send_remote(
    thread: &mut Thread<'_>, queue: (u32, i32), target: u32, id: u16, first: u32, second: u32, default: bool,
) -> usize {
    let Ok(call) = open(wire::SEND_PATH, O_RDWR | O_CLOEXEC) else { return 0; };
    let request = wire::send_queue_message(queue.0, target, id, first, second, default);
    let result = write_record(call, &request).and_then(|()| await_send(thread, Some(queue), call));
    let _ = close(call);
    result.unwrap_or_default() as usize
}

pub(super) fn receive(thread: &mut Thread<'_>, queue: u32, message: u32, first: u32, second: u32) -> usize {
    let proc = if message & !u32::from(u16::MAX) == wire::SEND_DEFAULT_QUEUE_PROC {
        Some(default_proc as WindowProc)
    } else {
        thread.queue_proc(default_proc)
    };
    let id = u32::from(message as u16);
    proc.map_or(0, |proc| thread.call_sent_proc(proc, queue, id, first as usize, second as usize))
}

pub(super) extern "C" fn default_proc(
    thread: &mut Thread<'_>, target: u32, id: u32, first: usize, second: usize,
) -> usize {
    let Ok(id) = u16::try_from(id) else { return 0; };
    if !matches!(id, 0x0020 | 0x0021 | 0x002b | 0x002d | wire::WM_SHUTDOWN_COMPLETE | 0x1000..=u16::MAX) {
        return 0;
    }
    let Some(queue) = window::queue_descriptor(thread) else { return 0; };
    if target != queue.0 && target != HMQ_CURRENT {
        let (Ok(first), Ok(second)) = (u32::try_from(first), u32::try_from(second)) else { return 0; };
        return send_remote(thread, queue, target, id, first, second, true);
    }
    let mut windows = [0; WINDOW_CAPACITY];
    let mut hwnd = window::query_window(thread, HWND_DESKTOP, QW_TOP, 0);
    for window in &mut windows {
        if hwnd == 0 { break; }
        *window = hwnd;
        hwnd = window::query_window(thread, hwnd, QW_NEXT, 0);
    }
    for hwnd in windows.into_iter().take_while(|&hwnd| hwnd != 0) {
        if window::queue_descriptor(thread) != Some(queue) { break; }
        if thread.window_proc(hwnd).is_some() {
            send_window(thread, hwnd, id, first, second);
        }
    }
    0
}
