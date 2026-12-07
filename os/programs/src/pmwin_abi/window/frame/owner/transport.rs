use dcpu32_user::{close, open, O_CLOEXEC, O_RDWR};
use dcpu32_win_user::pmwin::{RectL, Thread, WindowPos, WM_ADJUSTWINDOWPOS, WM_CALCVALIDRECTS, WM_OWNERPOSCHANGE, WM_WINDOWPOSCHANGED};

use crate::pmwin_abi::{await_send_record, queue_record, wire, write_record};
use crate::pmwin_abi::window::queue_descriptor;

pub(in crate::pmwin_abi) fn call(
    thread: &mut Thread<'_>, root: u32, hwnd: u32, message: u32, positions: &mut [WindowPos; 2],
) -> Option<u32> {
    if message == WM_CALCVALIDRECTS {
        let answer = exchange::<{wire::SEND_RESULT_BYTES + wire::WINDOW_POS_PAIR_BYTES}>(thread, root, hwnd, message, *positions)?;
        let (header, bytes) = answer.split_first_chunk::<{wire::SEND_RESULT_BYTES}>().unwrap();
        let [old, new] = bytes.as_chunks::<{wire::WINDOW_POS_BYTES}>().0 else { unreachable!() };
        *positions = [decode(old), decode(new)];
        Some(u32::from_le_bytes(header[4..].try_into().unwrap()))
    } else {
        let answer = exchange::<{wire::SEND_RESULT_BYTES + wire::WINDOW_POS_BYTES}>(thread, root, hwnd, message, *positions)?;
        let (header, bytes) = answer.split_first_chunk::<{wire::SEND_RESULT_BYTES}>().unwrap();
        positions[0] = decode(bytes.try_into().unwrap());
        Some(u32::from_le_bytes(header[4..].try_into().unwrap()))
    }
}

fn exchange<const N: usize>(
    thread: &mut Thread<'_>, root: u32, hwnd: u32, message: u32, positions: [WindowPos; 2],
) -> Option<[u8; N]> {
    let queue = queue_descriptor(thread)?;
    let request = position_request(queue.0, hwnd, message, root, positions);
    let fd = open(wire::SEND_PATH, O_RDWR | O_CLOEXEC).ok()?;
    let result = write_record(fd, &request).and_then(|()| await_send_record::<N>(thread, Some(queue), fd));
    let _ = close(fd);
    result.ok()
}

pub(in crate::pmwin_abi) fn position_request(
    queue: u32, hwnd: u32, message: u32, root: u32, positions: [WindowPos; 2],
) -> [u8; wire::WINDOW_POS_REQUEST_BYTES] {
    let mut request = [0; wire::WINDOW_POS_REQUEST_BYTES];
    request[..12].copy_from_slice(&wire::window_relation(wire::SEND_WINDOW_POSITIONS, hwnd, queue));
    request[12..16].copy_from_slice(&message.to_le_bytes());
    request[16..20].copy_from_slice(&root.to_le_bytes());
    for (bytes, position) in request[20..].chunks_exact_mut(wire::WINDOW_POS_BYTES).zip(positions) {
        bytes.copy_from_slice(&encode(position));
    }
    request
}

pub(in crate::pmwin_abi) fn receive(thread: &mut Thread<'_>, hwnd: u32, queue: (u32, i32), token: u32, message: u32) {
    let request = wire::window_relation(wire::READ_WINDOW_POSITIONS, 0, token);
    let Some(bytes) = queue_record::<{wire::WINDOW_POS_PAIR_BYTES}>(queue.1, &request) else {
        let _ = write_record(queue.1, &wire::sent_reply(token, 0));
        return;
    };
    let [first, second] = bytes.as_chunks::<{wire::WINDOW_POS_BYTES}>().0 else { unreachable!() };
    let mut positions = [decode(first), decode(second)];
    let result = match message {
        wire::PREPARE_WINDOW_POSITION => {
            crate::pmwin_abi::window::position_call::reply_prepared(thread, hwnd, queue, token, positions[0]);
            return;
        }
        wire::COLLECT_WINDOW_POSITIONS => {
            crate::pmwin_abi::window::position_call::reply_saved(thread, hwnd, queue, token, positions[0]);
            return;
        }
        wire::SYNC_COMMITTED_POSITION =>
            crate::pmwin_abi::window::sync_remote_position(thread, hwnd) as usize,
        wire::PAINT_PLACED_WINDOW => crate::pmwin_abi::window::paint_if_synchronous(thread, hwnd) as usize,
        wire::APPLY_WINDOW_POSITION if thread.window_proc(hwnd).is_some() => {
            positions[0].window = hwnd;
            thread.call_sent_proc(apply_position, hwnd, 0, core::ptr::from_ref(&positions[0]) as usize, 0)
        }
        WM_CALCVALIDRECTS => {
            let [mut old, mut new] = positions.map(to_rect);
            let result = thread.dispatch_sent(hwnd, message, core::ptr::from_mut(&mut old) as usize,
                core::ptr::from_mut(&mut new) as usize);
            positions = [old, new].map(from_rect);
            result
        }
        WM_OWNERPOSCHANGE => thread.dispatch_sent(hwnd, message, core::ptr::from_mut(&mut positions[0]) as usize,
            core::ptr::from_ref(&positions[1]) as usize),
        WM_ADJUSTWINDOWPOS | WM_WINDOWPOSCHANGED => thread.dispatch_sent(hwnd, message, positions.as_mut_ptr() as usize, 0),
        _ => 0,
    };
    if queue_descriptor(thread) != Some(queue) { return; }
    if message == WM_CALCVALIDRECTS {
        let mut reply = [0; wire::WINDOW_POS_PAIR_REPLY_BYTES];
        reply[..12].copy_from_slice(&wire::window_relation(wire::REPLY_WINDOW_POSITION_PAIR, result as u32, token));
        for (bytes, position) in reply[12..].chunks_exact_mut(wire::WINDOW_POS_BYTES).zip(positions) {
            bytes.copy_from_slice(&encode(position));
        }
        let _ = write_record(queue.1, &reply);
    } else {
        let mut reply = [0; wire::WINDOW_POS_REPLY_BYTES];
        reply[..12].copy_from_slice(&wire::window_relation(wire::REPLY_WINDOW_POSITION, result as u32, token));
        reply[12..].copy_from_slice(&encode(positions[0]));
        let _ = write_record(queue.1, &reply);
    }
}

extern "C" fn apply_position(thread: &mut Thread<'_>, _: u32, _: u32, first: usize, _: usize) -> usize {
    let request = unsafe { &*(first as *const WindowPos) };
    crate::pmwin_abi::window::set_window_pos(thread, request) as usize
}

pub(in crate::pmwin_abi) fn encode(pos: WindowPos) -> [u8; wire::WINDOW_POS_BYTES] {
    let words = [
        pos.flags, pos.height as u32, pos.width as u32, pos.y as u32, pos.x as u32, pos.behind, pos.window,
        pos.reserved[0], pos.reserved[1],
    ];
    words.map(u32::to_le_bytes).as_flattened().try_into().unwrap()
}

pub(in crate::pmwin_abi) fn decode(bytes: &[u8; wire::WINDOW_POS_BYTES]) -> WindowPos {
    let words: [[u8; 4]; 9] = bytes.as_chunks::<4>().0.try_into().unwrap();
    let [flags, height, width, y, x, behind, window, first, second] = words.map(u32::from_le_bytes);
    WindowPos { flags, height: height as i32, width: width as i32, y: y as i32, x: x as i32,
        behind, window, reserved: [first, second] }
}

pub(in crate::pmwin_abi) fn from_rect(rect: RectL) -> WindowPos {
    WindowPos { x: rect.left, y: rect.bottom, width: rect.right, height: rect.top, ..WindowPos::default() }
}

pub(in crate::pmwin_abi) fn to_rect(pos: WindowPos) -> RectL {
    RectL::new(pos.x, pos.y, pos.width, pos.height)
}
