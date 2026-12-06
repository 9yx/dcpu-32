use core::ffi::CStr;
use dcpu32_win_user::pmwin::{
    ClassInfo, CreateWindow, Thread, WindowParams, QW_OWNER, QW_PARENT, TBM_QUERYHILITE,
    TBM_SETHILITE, TF_MOVE, WM_CREATE, WM_PAINT, WM_QUERYWINDOWPARAMS, WM_SETWINDOWPARAMS,
    WM_SYSCOMMAND, WM_TRACKFRAME, WPM_CBCTLDATA, WPM_CTLDATA, WPM_PRESPARAMS, WPM_TEXT,
};

use super::{frame, invalidate_rect, is_window_enabled, query_window, query_window_ulong, store_title,
    WINDOWS, WS_MAXIMIZED};
use super::super::{post_window, send_window};

pub(super) const CLASS: ClassInfo = ClassInfo { proc: Some(procedure), style: 0x0a00_0004, window_data: 0 };
// OS/2 4.99 uses these low-word system command identifiers.
pub(super) const SC_MAXIMIZE: u16 = 4;
pub(super) const SC_RESTORE: u16 = 9;
const WM_BUTTON1DOWN: u32 = 0x0071;
const WM_BUTTON1DBLCLK: u32 = 0x0073;

fn with_highlight<T>(hwnd: u32, action: impl FnOnce(&mut Option<bool>) -> T) -> Option<T> {
    WINDOWS.with_table(|table| {
        let window = table.procedures.iter_mut().flatten().find(|window| window.hwnd == hwnd)?;
        Some(action(&mut window.title_highlighted))
    }).flatten()
}

pub(in crate::pmwin_abi) extern "C" fn procedure(
    thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize,
) -> usize {
    match message {
        WM_CREATE => {
            let Some(create) = (unsafe { (second as *const CreateWindow).as_ref() }) else { return 1; };
            let text = if create.text.is_null() { &[][..] }
                else { unsafe { CStr::from_ptr(create.text.cast()) }.to_bytes() };
            usize::from(!store_title(hwnd, text) || with_highlight(hwnd, |state| *state = Some(false)).is_none())
        }
        TBM_QUERYHILITE => usize::from(with_highlight(hwnd, |state| *state) == Some(Some(true))),
        TBM_SETHILITE => {
            let Some(Some(changed)) = with_highlight(hwnd, |state| {
                let highlighted = state.as_mut()?;
                Some(core::mem::replace(highlighted, first as u16 != 0) != *highlighted)
            }) else { return 0; };
            if changed { invalidate_rect(thread, hwnd, None, 0); }
            1
        }
        WM_QUERYWINDOWPARAMS | WM_SETWINDOWPARAMS => {
            let Some(params) = (unsafe { (first as *mut WindowParams).as_mut() }) else { return 0; };
            if message == WM_SETWINDOWPARAMS {
                if params.status != WPM_TEXT { return 0; }
                let changed = frame::control_text_params(thread, hwnd, message, params).unwrap_or(false);
                let frame = query_window(thread, hwnd, QW_PARENT, 0);
                if changed && super::icon_text::caption(frame) != 0 {
                    super::icon_text::sync(thread, frame);
                }
                return usize::from(changed);
            }
            let result = frame::control_text_params(thread, hwnd, message, params).unwrap_or(false);
            if params.status & WPM_CTLDATA != 0 { return 0; }
            if params.status & WPM_CBCTLDATA != 0 { params.control_bytes = 0; }
            params.presentation_bytes = 0;
            usize::from(result && params.status & WPM_PRESPARAMS == 0)
        }
        WM_BUTTON1DOWN | WM_BUTTON1DBLCLK => {
            if is_window_enabled(thread, hwnd) == 0 { return 0; }
            let owner = query_window(thread, hwnd, QW_OWNER, 0);
            if owner == 0 || owner == hwnd { return 0; }
            if message == WM_BUTTON1DOWN {
                send_window(thread, owner, WM_TRACKFRAME as u16, TF_MOVE as usize, 0)
            } else {
                let command = if query_window_ulong(thread, owner, -2) & WS_MAXIMIZED != 0 { SC_RESTORE }
                    else { SC_MAXIMIZE };
                post_window(thread, owner, WM_SYSCOMMAND as u16, u32::from(command), 1 << 16);
                0
            }
        }
        WM_PAINT => {
            let frame = query_window(thread, hwnd, QW_PARENT, 0);
            let inverted = frame::flash_phase(thread, frame).is_some_and(|phase| phase % 2 != 0);
            let highlighted = with_highlight(hwnd, |state| *state) == Some(Some(true));
            frame::paint_control(thread, hwnd, Some(hwnd), inverted, false, if highlighted { -23 } else { -22 })
        }
        _ => super::def_window_proc(thread, hwnd, message, first, second),
    }
}
