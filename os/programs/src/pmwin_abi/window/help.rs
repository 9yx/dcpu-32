use dcpu32_win_user::{pmwin::{
    RectL, Thread, FID_CLIENT, HLPM_FRAME, HLPM_WINDOW, HWND_DESKTOP, HWND_OBJECT, QW_PARENT, WM_HELP,
}, Point};

use super::{is_child, map_window_points, query_focus, query_window, query_window_rect, query_window_ushort,
    queue_descriptor, session_window, window_from_id};

pub(super) fn window_id(thread: &Thread<'_>, window: u32) -> u32 {
    u32::from(query_window_ushort(thread, window, -1))
}

pub(in crate::pmwin_abi) fn call(
    thread: &mut Thread<'_>, mode: i32, topic: u32, subtopic: u32, window: u32, area: Option<RectL>,
) -> bool {
    let area = match area {
        Some(area) => area,
        None => {
            let mut bounds = RectL::EMPTY;
            if query_window_rect(thread, window, Some(&mut bounds)) == 0 { return false; }
            bounds
        }
    };
    let mut corners = [Point::new(area.left, area.bottom), Point::new(area.right, area.top)];
    if unsafe { map_window_points(thread, window, HWND_DESKTOP, corners.as_mut_ptr(), 2) } == 0 {
        return false;
    }
    let [bottom, top] = corners;
    let mut position = RectL::new(bottom.x, bottom.y, top.x, top.y);
    thread.call_help_hooks(mode, topic, subtopic, Some(&mut position))
}

pub(in crate::pmwin_abi) extern "C" fn call_registered(
    thread: &mut Thread<'_>, mode: i32, topic: u32, subtopic: u32, position: Option<&mut RectL>,
) -> u32 {
    u32::from(queue_descriptor(thread).is_some() && thread.call_help_hooks(mode, topic, subtopic, position))
}

pub(super) fn default_window(thread: &mut Thread<'_>, hwnd: u32, first: usize, second: usize) -> usize {
    let parent = session_window(query_window(thread, hwnd, QW_PARENT, 0));
    if parent <= HWND_OBJECT { return 0; }
    if window_id(thread, hwnd) == u32::from(FID_CLIENT) && window_from_id(thread, parent, FID_CLIENT) == hwnd {
        let topic = window_id(thread, parent);
        let subtopic = window_id(thread, hwnd);
        return usize::from(call(thread, HLPM_FRAME, topic, subtopic, hwnd, None));
    }
    super::super::send_window(thread, parent, WM_HELP as u16, first, second)
}

pub(super) fn frame(thread: &mut Thread<'_>, hwnd: u32, first: usize, second: usize) -> usize {
    let focus = query_focus(thread, HWND_DESKTOP, 0);
    if focus == hwnd || focus == 0 || is_child(thread, focus, hwnd) == 0 {
        let topic = window_id(thread, hwnd);
        return usize::from(call(thread, HLPM_FRAME, topic, u32::MAX, hwnd, None));
    }
    let client = window_from_id(thread, hwnd, FID_CLIENT);
    if focus == client {
        return super::super::send_window(thread, client, WM_HELP as u16, first, second);
    }
    let parent = query_window(thread, focus, QW_PARENT, 0);
    let (mode, window) = if parent == client { (HLPM_FRAME, hwnd) } else { (HLPM_WINDOW, parent) };
    let topic = window_id(thread, window);
    let subtopic = window_id(thread, focus);
    usize::from(call(thread, mode, topic, subtopic, focus, None))
}
