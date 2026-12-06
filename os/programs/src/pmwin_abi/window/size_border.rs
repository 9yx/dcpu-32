use dcpu32_user::ninep::pm_queue::{CS_HITTEST, HT_ERROR, HT_TRANSPARENT, WM_HITTEST, WM_MOUSEMOVE};
use dcpu32_win_user::{pmwin::{
    ClassInfo, Thread, HWND_DESKTOP, QW_OWNER, SPTR_ARROW, SPTR_SIZENESW, SPTR_SIZENS,
    SPTR_SIZENWSE, SPTR_SIZEWE, TF_BOTTOM, TF_LEFT, TF_MOVE, TF_RIGHT, TF_TOP, WM_CREATE,
    WM_PAINT, WM_TRACKFRAME,
}, Point};

use super::{frame, invalidate_rect, is_window_enabled, pointer, query_sys_value, query_window,
    query_window_ulong, WINDOWS, WS_MAXIMIZED, WS_MINIMIZED};
use super::super::send_window;

const WM_BUTTON1DOWN: u32 = 0x71;
const TRACK: u32 = 0x01c0;
const SET_SIZE: u32 = 0x01c1;
pub(super) const QUERY_SIZE: u32 = 0x01c2;
pub(super) const SET_HIGHLIGHT: u32 = 0x01c3;
const QUERY_HIGHLIGHT: u32 = 0x01c4;
const HORIZONTAL: u32 = TF_LEFT | TF_RIGHT;
const VERTICAL: u32 = TF_TOP | TF_BOTTOM;

pub(super) const CLASS: ClassInfo = ClassInfo { proc: Some(procedure), style: 0x0a00_0004 | CS_HITTEST, window_data: 0 };

#[derive(Clone, Copy)]
pub(super) struct SizeBorder {
    size: Point,
    highlighted: bool,
}

fn with_border<T>(hwnd: u32, action: impl FnOnce(&mut SizeBorder) -> T) -> Option<T> {
    WINDOWS.with_table(|table| {
        let window = table.procedures.iter_mut().flatten().find(|window| window.hwnd == hwnd)?;
        Some(action(window.size_border.as_mut()?))
    }).flatten()
}

fn hit_test(thread: &Thread<'_>, hwnd: u32, packed: usize) -> i32 {
    let Some(size) = with_border(hwnd, |border| border.size) else { return HT_ERROR; };
    let Some(bounds) = thread.window_position(hwnd) else { return HT_ERROR; };
    let x = i32::from(packed as i16);
    let y = i32::from((packed >> 16) as i16);
    if !(0..bounds.width).contains(&x) || !(0..bounds.height).contains(&y) { return HT_TRANSPARENT; }
    if (size.x..bounds.width - size.x).contains(&x) && (size.y..bounds.height - size.y).contains(&y) {
        return HT_TRANSPARENT;
    }
    if is_window_enabled(thread, hwnd) == 0 { return HT_ERROR; }
    let owner = query_window(thread, hwnd, QW_OWNER, 0);
    if owner != 0 && query_window_ulong(thread, owner, -2) & (WS_MAXIMIZED | WS_MINIMIZED) != 0 {
        return 0;
    }
    let corner_width = size.x + ((bounds.width - 2 * size.x).max(0) / 3).min(16);
    let corner_height = size.y + ((bounds.height - 2 * size.y).max(0) / 3).min(16);
    let horizontal = if x < corner_width { TF_LEFT }
        else if x >= bounds.width - corner_width { TF_RIGHT } else { 0 };
    let vertical = if y < corner_height { TF_BOTTOM }
        else if y >= bounds.height - corner_height { TF_TOP } else { 0 };
    (horizontal | vertical) as i32
}

fn start_track(thread: &mut Thread<'_>, hwnd: u32, edges: u32) -> usize {
    if edges == 0 || edges & !TF_MOVE != 0 || is_window_enabled(thread, hwnd) == 0 { return 0; }
    let owner = query_window(thread, hwnd, QW_OWNER, 0);
    if owner == 0 || owner == hwnd || query_window_ulong(thread, owner, -2) & (WS_MAXIMIZED | WS_MINIMIZED) != 0 {
        return 0;
    }
    send_window(thread, owner, WM_TRACKFRAME as u16, edges as usize, 0)
}

pub(in crate::pmwin_abi) extern "C" fn procedure(
    thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize,
) -> usize {
    match message {
        WM_CREATE => {
            let owner = query_window(thread, hwnd, QW_OWNER, 0);
            let [x, y] = if owner == 0 {
                [query_sys_value(HWND_DESKTOP, 4), query_sys_value(HWND_DESKTOP, 5)]
            } else { frame::sizing_border_dimensions(thread, owner) };
            usize::from(!WINDOWS.with_table(|table| {
                let Some(window) = table.procedures.iter_mut().flatten().find(|window| window.hwnd == hwnd)
                else { return false; };
                window.size_border = Some(SizeBorder { size: Point::new(x.max(0), y.max(0)), highlighted: false });
                true
            }).unwrap_or(false))
        }
        WM_PAINT => {
            let highlighted = with_border(hwnd, |border| border.highlighted).unwrap_or_default();
            frame::paint_control(thread, hwnd, None, false, false, if highlighted { -15 } else { -14 })
        }
        id if id == u32::from(WM_HITTEST) => hit_test(thread, hwnd, first) as usize,
        id if id == u32::from(WM_MOUSEMOVE) => {
            let hit = if second as u16 != 0 { i32::from(second as u16) } else { hit_test(thread, hwnd, first) };
            let pointer = match hit as u32 & TF_MOVE {
                edges if hit <= 0 || edges == 0 => SPTR_ARROW,
                edges if edges & HORIZONTAL == 0 => SPTR_SIZENS,
                edges if edges & VERTICAL == 0 => SPTR_SIZEWE,
                edges if edges == TF_LEFT | TF_TOP || edges == TF_RIGHT | TF_BOTTOM => SPTR_SIZENWSE,
                _ => SPTR_SIZENESW,
            };
            pointer::set_desktop(HWND_DESKTOP, pointer::query_system(HWND_DESKTOP, pointer, 0));
            0
        }
        WM_BUTTON1DOWN => {
            let hit = if second as u16 != 0 { i32::from(second as u16) } else { hit_test(thread, hwnd, first) };
            if hit <= 0 { return 0; }
            start_track(thread, hwnd, hit as u32)
        }
        TRACK => start_track(thread, hwnd, u32::from(second as u16)),
        QUERY_SIZE => {
            let (Some(size), Some(out)) = (with_border(hwnd, |border| border.size),
                unsafe { (first as *mut Point).as_mut() }) else { return 0; };
            *out = size;
            1
        }
        SET_SIZE => {
            let updated = with_border(hwnd, |border| {
                border.size = Point::new(i32::from(first as i16).max(0), i32::from(second as i16).max(0));
            }).is_some();
            if updated { invalidate_rect(thread, hwnd, None, 0); }
            usize::from(updated)
        }
        SET_HIGHLIGHT => {
            let highlighted = first as u16 != 0;
            let Some(changed) = with_border(hwnd, |border| core::mem::replace(&mut border.highlighted, highlighted) != highlighted)
            else { return 0; };
            if changed { invalidate_rect(thread, hwnd, None, 0); }
            1
        }
        QUERY_HIGHLIGHT => usize::from(with_border(hwnd, |border| border.highlighted) == Some(true)),
        _ => super::def_window_proc(thread, hwnd, message, first, second),
    }
}
