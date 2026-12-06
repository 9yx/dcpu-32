use core::{ffi::CStr, ptr};

use dcpu32_user::{allocator::Buffer, ninep::{HGC_HEIGHT, HGC_WIDTH}};
use dcpu32_win_user::{pmwin::{
    ClassInfo, CreateWindow, FrameCreateData, Paint, RectL, Thread, TrackInfo, WindowPos, DID_ERROR,
    DP_NORMAL, DT_CENTER, DT_MNEMONIC, DT_VCENTER, DT_WORDBREAK, FID_SYSMENU, HWND_DESKTOP, HWND_TOP,
    HLPM_WINDOW, QW_OWNER, QW_PARENT, SWP_MOVE, TF_ALLINBOUNDARY, TF_MOVE, WM_CHAR, WM_COMMAND, WM_HELP, WM_PAINT,
    WM_SYSCOMMAND,
}, Point};

use super::{alloc::boxed::Box, dialog, pointer, with_dialog, WS_VISIBLE};

const MB_HELP: u32 = 0x2000;
const MB_MOVEABLE: u32 = 0x4000;
const MB_SYSTEMMODAL: u32 = 0x1000;
const MBID_CANCEL: u16 = 2;
const MBID_HELP: u16 = 8;
const WM_CLOSE: u32 = 0x0029;
const SC_MOVE: u16 = 0x8001;
const SC_CLOSE: u16 = 0x8004;
const FCF_TITLEBAR: u32 = 0x0001;
const FCF_SYSMENU: u32 = 0x0002;
const FCF_DLGBORDER: u32 = 0x0100;
const BUTTON_WIDTH: i32 = 84;
const BUTTON_GAP: i32 = 8;
const MARGIN: i32 = 16;
const LINE_HEIGHT: i32 = 16;

const BUTTONS: [&[u16]; 9] = [&[1], &[1, 2], &[4, 2], &[3, 4, 5], &[6, 7], &[6, 7, 2], &[2], &[9], &[9, 2]];
const LABELS: [&CStr; 9] = [c"~OK", c"~Cancel", c"~Abort", c"~Retry", c"~Ignore", c"~Yes", c"~No", c"~Help", c"~Enter"];

pub(super) struct State {
    text: Buffer<u8>,
    buttons: [(u16, u32); 4],
    help_id: u32,
    icon: i16,
    moveable: bool,
}

pub(in crate::pmwin_abi) unsafe extern "C" fn show(
    thread: &mut Thread<'_>, parent: u32, owner: u32, text: *const u8, caption: *const u8,
    id: u32, style: u32,
) -> u32 {
    let invalid = |thread: &Thread<'_>| {
        thread.record_error(0x0008_1019, &[c"WinMessageBox received an invalid style or text pointer."]);
        u32::from(DID_ERROR)
    };
    let Some(buttons) = BUTTONS.get((style & 0x0f) as usize) else { return invalid(thread); };
    let icon = match style & 0xf0 {
        0 => 0, 0x10 => 12, 0x20 => 14, 0x30 => 11, 0x40 => 13,
        _ => return invalid(thread),
    };
    if style & !0x73ff != 0 || text.is_null() || id > u32::from(u16::MAX) {
        return invalid(thread);
    }
    let text = unsafe { CStr::from_ptr(text.cast()) }.to_bytes();
    let caption = if caption.is_null() { c"Error".as_ptr().cast() } else { caption };
    let Some((queue, _)) = super::queue_descriptor(thread) else { return u32::from(DID_ERROR); };
    let parent = if parent == 0 { HWND_DESKTOP } else { parent };
    let frame = create_box(thread, parent, owner, text, caption, id, style, buttons, icon);
    if frame == 0 { return u32::from(DID_ERROR); }

    let system = style & MB_SYSTEMMODAL != 0;
    let previous = if system { super::query_sys_modal(thread, HWND_DESKTOP, 0) } else { 0 };
    let previous_focus = if system { super::query_focus(thread, HWND_DESKTOP, 0) } else { 0 };
    let started = !system || super::set_sys_modal(thread, HWND_DESKTOP, frame) != 0;
    let result = if started { dialog::process(thread, frame) } else { DID_ERROR };
    if system && started && super::query_sys_modal(thread, HWND_DESKTOP, 0) == frame {
        super::set_sys_modal(thread, HWND_DESKTOP, previous);
        if previous_focus != 0 { super::set_focus(thread, HWND_DESKTOP, previous_focus); }
    }
    super::destroy_window(thread, frame);
    if super::queue_descriptor(thread).is_some_and(|(current, _)| current == queue)
        && !matches!(owner, 0 | HWND_DESKTOP | dcpu32_win_user::pmwin::DESKTOP_WINDOW)
    {
        super::set_active_window(thread, HWND_DESKTOP, owner);
    }
    u32::from(result)
}

fn create_box(
    thread: &mut Thread<'_>, parent: u32, owner: u32, text: &[u8], caption: *const u8, id: u32,
    style: u32, buttons: &[u16], icon: i16,
) -> u32 {
    let Some((_, queue)) = super::queue_descriptor(thread) else { return 0; };
    let help = (style & MB_HELP != 0).then_some(MBID_HELP);
    let count = buttons.len() + usize::from(help.is_some());
    let row = count as i32 * (BUTTON_WIDTH + BUTTON_GAP) - BUTTON_GAP;
    let parent_size = thread.window_position(parent)
        .map_or((HGC_WIDTH as i32, HGC_HEIGHT as i32), |pos| (pos.width, pos.height));
    let width = (row + 2 * MARGIN).max(368).min(parent_size.0);
    if width < row + 2 * BUTTON_GAP || parent_size.1 < 96 { return 0; }
    let icon_width = if icon == 0 { 0 } else { 42 };
    let line_chars = ((width - 2 * MARGIN - icon_width) / 8).max(1) as usize;
    let max_lines = ((parent_size.1 - 76) / LINE_HEIGHT).max(1) as usize;
    let mut lines = 0;
    let mut size = 0;
    for line in text.split_inclusive(|&byte| byte == b'\n') {
        lines += line.len().max(1).div_ceil(line_chars);
        size += line.len();
        if lines >= max_lines { break; }
    }
    let height = (76 + lines.clamp(1, max_lines) as i32 * LINE_HEIGHT).max(112).min(parent_size.1);
    let mut body = Buffer::new();
    if body.extend(&text[..size.min(max_lines * line_chars)]).is_err() { return 0; }

    let moveable = style & MB_MOVEABLE != 0;
    let frame_data = FrameCreateData { size: core::mem::size_of::<FrameCreateData>() as u16,
        flags: FCF_TITLEBAR | FCF_DLGBORDER | if moveable { FCF_SYSMENU } else { 0 },
        module: 0, resource_id: id as u16 };
    let frame_create = CreateWindow {
        presentation: ptr::null(), control: ptr::from_ref(&frame_data).cast(), id: u32::from(id as u16),
        behind: HWND_TOP, owner, height, width, x: (parent_size.0 - width) / 2, y: (parent_size.1 - height) / 2,
        parent, style: 0, text: caption, class: 0xffff_0001usize as *const u8,
    };
    let frame = unsafe { super::create_window(thread, &frame_create) };
    if frame == 0 { return 0; }
    let rollback = |thread: &mut Thread<'_>| { super::destroy_window(thread, frame); 0 };
    let Some(default_proc) = super::subclass_window(frame, Some(box_proc)) else { return rollback(thread); };
    if !super::register_dialog(frame, default_proc) || !super::frame::position_controls(thread, frame) {
        return rollback(thread);
    }
    let class = ClassInfo { proc: Some(button_proc), style: 0, window_data: 0 };
    let mut handles = [(0, 0); 4];
    for (index, id) in buttons.iter().copied().chain(help).enumerate() {
        let button = CreateWindow {
            presentation: ptr::null(), control: ptr::null(), id: u32::from(id), behind: HWND_TOP,
            owner: frame, parent: frame, x: (width - row) / 2 + index as i32 * (BUTTON_WIDTH + BUTTON_GAP),
            y: 12, height: 24, width: BUTTON_WIDTH, style: WS_VISIBLE | 0x0001_0000,
            text: LABELS[usize::from(id - 1)].as_ptr().cast(), class: ptr::null(),
        };
        let hwnd = super::create_named_window(thread, queue, &button, b"#3", class);
        if hwnd == 0 { return rollback(thread); }
        handles[index] = (id, hwnd);
    }
    let default = ((style >> 8) & 3) as usize;
    let focus = handles[if default < count { default } else { 0 }].1;
    if with_dialog(frame, |state| {
        state.initial_focus = focus;
        state.message_box = Some(State { text: body, buttons: handles, icon, help_id: id, moveable });
    }).is_none() {
        return rollback(thread);
    }
    if moveable {
        let title = super::window_from_id(thread, frame, FID_SYSMENU + 1);
        if super::subclass_window(title, Some(movable_title_proc)).is_none() { return rollback(thread); }
    }
    frame
}

extern "C" fn movable_title_proc(thread: &mut Thread<'_>, hwnd: u32, msg: u32, first: usize, second: usize) -> usize {
    match msg {
        0x0071 => {
            let frame = super::query_window(thread, hwnd, QW_PARENT, 0);
            move_box(thread, frame);
            0
        }
        WM_PAINT => super::frame::paint_control(thread, hwnd, Some(hwnd), false, false),
        _ => super::def_window_proc(thread, hwnd, msg, first, second),
    }
}

fn move_box(thread: &mut Thread<'_>, hwnd: u32) {
    let Some(position) = thread.window_position(hwnd) else { return; };
    let parent = super::query_window(thread, hwnd, QW_PARENT, 0);
    let bounds = thread.window_position(parent).map_or(
        RectL::new(0, 0, HGC_WIDTH as i32, HGC_HEIGHT as i32),
        |p| RectL::new(0, 0, p.width, p.height),
    );
    let mut info = TrackInfo {
        flags: TF_MOVE | TF_ALLINBOUNDARY,
        track: RectL::new(position.x, position.y, position.x + position.width, position.y + position.height),
        boundary: bounds, border: Point::new(1, 1),
        minimum: Point::new(position.width, position.height),
        maximum: Point::new(position.width, position.height),
        ..TrackInfo::default()
    };
    if super::track::track_rect(thread, parent, None, Some(&mut info)) != 0 {
        super::set_window_pos(thread, &WindowPos { flags: SWP_MOVE, x: info.track.left,
            y: info.track.bottom, window: hwnd, ..WindowPos::default() });
    }
}

extern "C" fn box_proc(thread: &mut Thread<'_>, hwnd: u32, msg: u32, first: usize, second: usize) -> usize {
    match msg {
        WM_PAINT => paint_box(thread, hwnd),
        WM_COMMAND => choose(thread, hwnd, first as u16),
        WM_HELP => request_context_help(thread, hwnd),
        WM_CLOSE => close_box(thread, hwnd),
        WM_SYSCOMMAND if first as u16 == SC_CLOSE => close_box(thread, hwnd),
        WM_SYSCOMMAND if first as u16 == SC_MOVE => {
            if with_dialog(hwnd, |state| state.message_box.as_ref().is_some_and(|box_| box_.moveable)) == Some(true) {
                move_box(thread, hwnd);
            }
            0
        }
        WM_CHAR => handle_key(thread, hwnd, first, second),
        _ => dialog::def_proc(thread, hwnd, msg, first, second),
    }
}

fn close_box(thread: &mut Thread<'_>, hwnd: u32) -> usize {
    if with_dialog(hwnd, |state| state.message_box.as_ref().is_some_and(|box_| box_.moveable)) == Some(true) {
        dialog::dismiss(thread, hwnd, MBID_CANCEL) as usize
    } else {
        choose(thread, hwnd, MBID_CANCEL)
    }
}

fn choose(thread: &mut Thread<'_>, hwnd: u32, id: u16) -> usize {
    if id == 0 { return 0; }
    let Some((help_id, control)) = with_dialog(hwnd, |state| {
        let box_ = state.message_box.as_ref()?;
        let (_, control) = box_.buttons.iter().find(|&&(button, _)| button == id)?;
        Some((box_.help_id, *control))
    }).flatten() else { return 0; };
    if id == MBID_HELP {
        request_help(thread, hwnd, help_id, id, control)
    } else {
        dialog::dismiss(thread, hwnd, id) as usize
    }
}

fn request_context_help(thread: &mut Thread<'_>, hwnd: u32) -> usize {
    let focus = super::query_focus(thread, HWND_DESKTOP, 0);
    let Some((topic, id, control)) = with_dialog(hwnd, |state| {
        let box_ = state.message_box.as_ref()?;
        let &(_, help) = box_.buttons.iter().find(|&&(id, _)| id == MBID_HELP)?;
        let (id, control) = box_.buttons.iter().copied().find(|&(_, window)| window != 0 && window == focus)
            .unwrap_or((MBID_HELP, help));
        Some((box_.help_id, id, control))
    }).flatten() else { return 0; };
    request_help(thread, hwnd, topic, id, control)
}

fn request_help(thread: &mut Thread<'_>, hwnd: u32, topic: u32, id: u16, control: u32) -> usize {
    if !super::help::call(thread, HLPM_WINDOW, topic, u32::from(id), control, None) {
        let owner = super::query_window(thread, hwnd, QW_OWNER, 0);
        super::super::send_window(thread, owner, WM_HELP as u16, topic as usize, 0);
    }
    1
}

fn handle_key(thread: &mut Thread<'_>, hwnd: u32, first: usize, second: usize) -> usize {
    if first & 0x0040 != 0 { return 0; }
    let Some((buttons, default)) = with_dialog(hwnd, |state|
        state.message_box.as_ref().map(|box_| (box_.buttons, state.initial_focus))).flatten() else { return 0; };
    let len = buttons.iter().take_while(|&&(_, window)| window != 0).count();
    let focus = super::query_focus(thread, HWND_DESKTOP, 0);
    let index = buttons[..len].iter().position(|&(_, window)| window == focus)
        .or_else(|| buttons[..len].iter().position(|&(_, window)| window == default)).unwrap_or(0);
    let key = (second >> 16) as u16;
    match key {
        0x08 | 0x1e => choose(thread, hwnd, buttons[index].0),
        0x0f => choose(thread, hwnd, MBID_CANCEL),
        0x20 => request_context_help(thread, hwnd),
        0x06 | 0x07 | 0x15 | 0x17 => {
            let step = if matches!(key, 0x07 | 0x15) { len - 1 } else { 1 };
            super::set_focus(thread, HWND_DESKTOP, buttons[(index + step) % len].1) as usize
        }
        _ if first & 1 != 0 => {
            let key = (second as u8).to_ascii_lowercase();
            buttons[..len].iter().find(|&&(id, _)| LABELS[usize::from(id - 1)].to_bytes()[1].to_ascii_lowercase() == key)
                .map_or(0, |&(id, _)| choose(thread, hwnd, id))
        }
        _ => 0,
    }
}

extern "C" fn button_proc(thread: &mut Thread<'_>, hwnd: u32, msg: u32, first: usize, second: usize) -> usize {
    if msg == WM_CHAR {
        let owner = super::query_window(thread, hwnd, QW_OWNER, 0);
        if handle_key(thread, owner, first, second) != 0 { return 1; }
    }
    if msg == WM_PAINT {
        paint_button(thread, hwnd);
        0
    } else {
        dialog::button_proc(thread, hwnd, msg, first, second)
    }
}

fn paint_button(thread: &Thread<'_>, hwnd: u32) {
    let mut storage = Box::write(Box::new_uninit(), dcpu32_gpi::device::CachedWindowPs::default());
    let mut paint = Paint::cached(&mut storage);
    let mut rect = RectL::EMPTY;
    if super::query_window_rect(thread, hwnd, Some(&mut rect)) == 0
        || super::begin_paint(thread, hwnd, &mut paint, None) == 0 { return; }
    if let Some(ps) = paint.try_presentation_space() {
        super::super::fill_rect(Some(ps), Some(&rect), -14);
        super::super::draw_border(thread, Some(ps), Some(&rect), 1, 1, -1, -14, 0);
        super::with_title(hwnd, |text| {
            unsafe { super::super::draw_text::draw_text(thread, Some(ps), text.len() as i32, text.as_ptr(),
                Some(&mut rect), -1, -14, DT_CENTER | DT_VCENTER | DT_MNEMONIC) };
        });
    }
    super::end_paint(thread, &mut paint);
}

fn paint_box(thread: &Thread<'_>, hwnd: u32) -> usize {
    let mut storage = Box::write(Box::new_uninit(), dcpu32_gpi::device::CachedWindowPs::default());
    let mut paint = Paint::cached(&mut storage);
    let mut rect = RectL::EMPTY;
    if super::query_window_rect(thread, hwnd, Some(&mut rect)) == 0
        || super::begin_paint(thread, hwnd, &mut paint, None) == 0 { return 0; }
    if let Some(ps) = paint.try_presentation_space() {
        super::super::fill_rect(Some(ps), Some(&rect), -14);
        super::super::draw_border(thread, Some(ps), Some(&rect), 2, 2, -1, -14, 0);
        let mut text = Buffer::new();
        let icon = with_dialog(hwnd, |state| {
            let box_ = state.message_box.as_ref()?;
            text.extend(&box_.text).ok()?;
            Some(box_.icon)
        }).flatten();
        if let Some(icon) = icon {
            let mut left = MARGIN;
            if let Some(icon) = pointer::query(pointer::query_system(HWND_DESKTOP, icon, 0)) {
                let top = rect.top - 32;
                icon.draw_in(ps, dcpu32_gpi::Rect::new(MARGIN, top - 32, MARGIN + 32, top), DP_NORMAL);
                left += 42;
            }
            let mut remaining = &text[..];
            let mut top = rect.top - 30;
            while !remaining.is_empty() && top - LINE_HEIGHT >= 44 {
                let mut line = RectL::new(left, top - LINE_HEIGHT, rect.right - MARGIN, top);
                let used = unsafe { super::super::draw_text::draw_text(thread, Some(ps),
                    remaining.len() as i32, remaining.as_ptr(), Some(&mut line), -1, -14, DT_WORDBREAK) };
                if used <= 0 { break; }
                remaining = &remaining[used as usize..];
                top -= LINE_HEIGHT;
            }
        }
    }
    super::end_paint(thread, &mut paint);
    0
}
