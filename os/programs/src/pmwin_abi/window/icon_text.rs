use core::ptr;

use dcpu32_gpi::device::CachedWindowPs;
use dcpu32_win_user::pmwin::{
    ClassInfo, CreateWindow, Paint, RectL, Thread, WindowPos, DT_CENTER, DT_VCENTER, HWND_DESKTOP, HWND_TOP,
    QW_OWNER, QW_PARENT, SWP_HIDE, SWP_MINIMIZE, SWP_MOVE, SWP_NOADJUST, SWP_SHOW, SWP_SIZE,
    WC_ICONTEXT, WM_PAINT,
};

use super::{
    alloc::boxed::Box, begin_paint, create_window, current_window_position, end_paint, invalidate_rect,
    is_window_visible, query_sys_value, query_window, query_window_rect, set_window_pos, show_window, window_from_id,
    with_title, WINDOWS,
};
use super::super::{draw_border, draw_text, fill_rect, invert_rect, send_window};

pub(super) const CLASS_NAME: &[u8] = b"#32765";
pub(super) const CLASS: ClassInfo = ClassInfo { proc: Some(procedure), style: 4, window_data: 0 };
// PM 4.99 uses two SWP pointers to lay out an owned icon-text window.
pub(super) const ADJUST_POSITION: u32 = 0x52;
const CAPTION_BYTES: usize = 80;
const CAPTION_ID: u32 = 3;
const WINDOW: i32 = -20;
const WINDOW_FRAME: i32 = -19;
const WINDOW_TEXT: i32 = -17;

pub(super) fn caption(frame: u32) -> u32 {
    WINDOWS.with_table(|table| {
        table.procedures.iter().flatten().find(|window| window.hwnd == frame).map_or(0, |window| window.icon_text)
    }).unwrap_or(0)
}

fn title_window(thread: &Thread<'_>, frame: u32) -> u32 {
    window_from_id(thread, frame, dcpu32_win_user::pmwin::FID_SYSMENU + 1)
}

pub(super) fn sync(thread: &mut Thread<'_>, frame: u32) {
    let Some(source) = current_window_position(thread, frame) else { return; };
    let mut window = caption(frame);
    if source.flags & (SWP_MINIMIZE | SWP_SHOW) != (SWP_MINIMIZE | SWP_SHOW)
        || title_window(thread, frame) == 0
    {
        if window != 0 { show_window(thread, window, 0); }
        return;
    }
    let parent = query_window(thread, frame, QW_PARENT, 0);
    if parent == 0 { return; }
    if window == 0 {
        window = unsafe { create_window(thread, &CreateWindow {
            presentation: ptr::null(), control: ptr::null(), id: CAPTION_ID, behind: HWND_TOP,
            owner: frame, height: 0, width: 0, y: 0, x: 0, style: 0,
            text: ptr::null(), class: WC_ICONTEXT as *const u8, parent,
        }) };
        if window == 0 { return; }
        WINDOWS.with_table(|table| {
            if let Some(entry) = table.procedures.iter_mut().flatten().find(|entry| entry.hwnd == frame) {
                entry.icon_text = window;
            }
        });
    } else if query_window(thread, window, QW_PARENT, 0) != parent {
        if super::set_parent(thread, window, parent, 1) == 0 { return; }
    }
    let mut position = WindowPos { window, ..WindowPos::default() };
    if send_window(thread, window, ADJUST_POSITION as u16,
        ptr::from_mut(&mut position) as usize, ptr::from_ref(&source) as usize) != 0
    {
        set_window_pos(thread, &position);
        invalidate_rect(thread, window, None, 0);
    }
}

fn position(thread: &Thread<'_>, hwnd: u32, source: WindowPos, out: &mut WindowPos) {
    let frame = query_window(thread, hwnd, QW_OWNER, 0);
    let parent = query_window(thread, hwnd, QW_PARENT, 0);
    let title = title_window(thread, frame);
    let length = with_title(title, |text| text.len().min(CAPTION_BYTES)).unwrap_or(0);
    let mut bounds = RectL::EMPTY;
    if super::session_window(parent) == HWND_DESKTOP {
        bounds = RectL::new(0, 0, query_sys_value(HWND_DESKTOP, 20), query_sys_value(HWND_DESKTOP, 21));
    } else {
        query_window_rect(thread, parent, Some(&mut bounds));
    }
    if frame == 0 || frame != source.window || source.flags & SWP_MINIMIZE == 0
        || length == 0 || bounds.right <= 0 || bounds.top <= 0
    {
        *out = WindowPos { flags: SWP_HIDE, window: hwnd, ..WindowPos::default() };
        return;
    }

    let cell = crate::gpi_window_dc::system_font_cell();
    let width = (length as i32 * cell.x + 2).min(bounds.right.max(0));
    let height = (cell.y + 2).min(bounds.top.max(0));
    *out = WindowPos {
        flags: SWP_MOVE | SWP_SIZE | SWP_SHOW | SWP_NOADJUST,
        x: source.x.saturating_add(source.width.saturating_sub(width) / 2)
            .clamp(0, (bounds.right - width).max(0)),
        y: source.y.saturating_sub(height).clamp(0, (bounds.top - height).max(0)),
        width, height, window: hwnd, ..WindowPos::default()
    };
}

#[inline(never)]
fn paint(thread: &Thread<'_>, hwnd: u32) {
    let frame = query_window(thread, hwnd, QW_OWNER, 0);
    let title = title_window(thread, frame);
    let mut bounds = RectL::EMPTY;
    if query_window_rect(thread, hwnd, Some(&mut bounds)) == 0 { return; }
    let mut slot = Box::write(Box::new_uninit(), CachedWindowPs::default());
    let mut painting = Paint::cached(&mut slot);
    if begin_paint(thread, hwnd, &mut painting, None) == 0 { return; }
    if let Some(ps) = painting.try_presentation_space() {
        fill_rect(Some(ps), Some(&bounds), WINDOW);
        draw_border(thread, Some(ps), Some(&bounds), 1, 1, WINDOW_FRAME, WINDOW, 0);
        let mut inner = RectL::new(1, 1, bounds.right - 1, bounds.top - 1);
        with_title(title, |bytes| unsafe {
            draw_text::draw_text(thread, Some(ps), bytes.len().min(CAPTION_BYTES) as i32, bytes.as_ptr(),
                Some(&mut inner), WINDOW_TEXT, WINDOW, DT_CENTER | DT_VCENTER);
        });
        if super::frame::flash_phase(thread, frame).is_some_and(|phase| phase % 2 != 0) {
            invert_rect(Some(ps), Some(&bounds));
        }
    }
    end_paint(thread, &mut painting);
}

pub(super) fn visible_caption(thread: &Thread<'_>, frame: u32) -> u32 {
    let window = caption(frame);
    if window != 0 && is_window_visible(thread, window) != 0 { window } else { 0 }
}

pub(in crate::pmwin_abi) extern "C" fn procedure(
    thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize,
) -> usize {
    if thread.window_proc(hwnd).is_none() { return 0; }
    match message {
        WM_PAINT => paint(thread, hwnd),
        ADJUST_POSITION if first != 0 && second != 0 => unsafe {
            let source = (second as *const WindowPos).read();
            position(thread, hwnd, source, &mut *(first as *mut WindowPos));
        },
        0x71 | 0x74 | 0x77 => (),
        _ => return super::def_window_proc(thread, hwnd, message, first, second),
    }
    1
}
