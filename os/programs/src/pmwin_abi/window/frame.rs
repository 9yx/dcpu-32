use dcpu32_win_user::pmwin::{
    ClassInfo, CreateStdWindow, CreateWindow, FrameControls, FrameCreateData, FrameInsets, FrameMetrics,
    RectL, Thread, WindowPos, FID_CLIENT, FID_SIZEBORDER, FID_SYSMENU, FS_BORDER, FS_DLGBORDER,
    FS_NOBYTEALIGN, FS_SIZEBORDER, WindowParams, HWND_BOTTOM, HWND_DESKTOP, HWND_TOP, WC_FRAME, WM_CALCFRAMERECT,
    STANDARD_FRAME_CONTROL_CAPACITY, WINDOW_CAPACITY, WM_ACTIVATE, WM_FOCUSCHANGE, WM_FORMATFRAME,
    WM_PAINT, WM_QUERYBORDERSIZE, WM_QUERYFRAMECTLCOUNT, WM_SETFOCUS, WM_SETSELECTION,
    DP_NORMAL, QW_PARENT, SWP_MAXIMIZE, SWP_MINIMIZE, SWP_MOVE, SWP_RESTORE, SWP_SIZE, TBM_SETHILITE,
    TF_MOVE, TrackInfo, WM_FLASHWINDOW, WM_MINMAXFRAME, WM_QUERYICON, WM_QUERYTRACKINFO, WM_SETICON, WM_SETWINDOWPARAMS,
    WM_SIZE, WM_SYSCOMMAND, WM_TIMER, WM_TRACKFRAME, WM_UPDATEFRAME, WM_WINDOWPOSCHANGED, WPM_CCHTEXT, WPM_TEXT,
};
use dcpu32_user::ninep::pm_queue::PmFramePlacement;
use dcpu32_win_user::Point;

use super::{
    create_named_window, create_window, destroy_window, is_window, query_class_name, query_sys_value,
    query_window, query_window_data, query_window_ulong, queue_descriptor, set_window_positions, set_window_ulong, set_window_ushort,
    show_window, store_title, validate_rect, window_from_id, with_title, WS_VISIBLE,
};

pub(super) mod owner;

pub(super) const CLASS_NAME: &[u8] = b"#1";
pub(super) const CLASS: ClassInfo = ClassInfo {
    style: 0x1200_0038,
    proc: Some(procedure),
    window_data: 74,
};

const FCF_TITLEBAR: u32 = 0x0001;
const FCF_SYSMENU: u32 = 0x0002;
const FCF_MENU: u32 = 0x0004;
const FCF_SIZEBORDER: u32 = 0x0008;
const FCF_MINMAX: u32 = 0x0030;
const FCF_VERTSCROLL: u32 = 0x0040;
const FCF_HORZSCROLL: u32 = 0x0080;
const FCF_DLGBORDER: u32 = 0x0100;
const FCF_BORDER: u32 = 0x0200;
const FCF_NOBYTEALIGN: u32 = 0x1000;
const FCF_NOMOVEWITHOWNER: u32 = 0x2000;
const FCF_ICON: u32 = 0x4000;
const FCF_ACCELTABLE: u32 = 0x8000;
const FCF_STANDARD: u32 = 0xcc3f;
const DEFAULT_FRAME_CONTROLS: u32 = FCF_TITLEBAR | FCF_SYSMENU | FCF_SIZEBORDER | FCF_MINMAX;

const CONTROL_CLASSES: [(u32, u16, &[u8], u32); 6] = [
    (FCF_SIZEBORDER, FID_SIZEBORDER, b"#10", 0x0a00_0000),
    (FCF_SYSMENU, FID_SYSMENU, b"#4", 0x0200_0003),
    (FCF_TITLEBAR, FID_SYSMENU + 1, b"#9", 0x0a00_0000),
    (FCF_MINMAX, FID_SYSMENU + 2, b"#4", 0x0200_0003),
    (FCF_VERTSCROLL, FID_SYSMENU + 4, b"#8", 0x0a00_0001),
    (FCF_HORZSCROLL, FID_SYSMENU + 5, b"#8", 0x0a00_0000),
];

// Keep creation flags in the standard frame's window data, accessible to other queues.
const FRAME_FLAGS_OFFSET: i16 = 70;
const FRAME_FLAGS_PRESENT: u32 = 1 << 31;
const ICON_OFFSET: i16 = 64;
const FLASH_PHASE_OFFSET: i16 = 68;
const TID_FLASHWINDOW: u16 = 0xfffd;
const FLASH_INTERVAL_MS: u32 = 500;
const AUDIBLE_FLASH_PHASES: u16 = 10;

pub(in crate::pmwin_abi) extern "C" fn procedure(
    thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize,
) -> usize {
    match message {
        dcpu32_win_user::pmwin::WM_SETACCELTABLE => {
            super::accelerator::set_frame_table(hwnd, first as u32);
            0
        }
        dcpu32_win_user::pmwin::WM_QUERYACCELTABLE => super::accelerator::frame_table(hwnd) as usize,
        dcpu32_win_user::pmwin::WM_TRANSLATEACCEL if first != 0 => {
            let message = unsafe { &mut *(first as *mut dcpu32_win_user::pmwin::Message) };
            usize::from(super::accelerator::translate_message(super::accelerator::frame_table(hwnd), hwnd, message))
        }
        dcpu32_win_user::pmwin::WM_COMMAND | super::scrollbar::WM_HSCROLL | super::scrollbar::WM_VSCROLL => {
            let client = window_from_id(thread, hwnd, FID_CLIENT);
            if client == 0 { return 0; }
            super::super::send_window(thread, client, message as u16, first, second)
        }
        dcpu32_win_user::pmwin::WM_HELP => super::help::frame(thread, hwnd, first, second),
        dcpu32_win_user::pmwin::WM_INITMENU | dcpu32_win_user::pmwin::WM_MENUSELECT |
        dcpu32_win_user::pmwin::WM_MENUEND | dcpu32_win_user::pmwin::WM_DRAWITEM |
        dcpu32_win_user::pmwin::WM_MEASUREITEM => {
            let client = window_from_id(thread, hwnd, FID_CLIENT);
            if client == 0 { return super::def_window_proc(thread, hwnd, message, first, second); }
            super::super::send_window(thread, client, message as u16, first, second)
        }
        dcpu32_win_user::pmwin::WM_CHAR => {
            let menu = window_from_id(thread, hwnd, FID_SYSMENU + 3);
            if menu != 0 && super::menu::tracking::activate_key(thread, menu, first, second) {
                return 1;
            }
            super::def_window_proc(thread, hwnd, message, first, second)
        }
        WM_FOCUSCHANGE => {
            super::frame_focus_change(thread, hwnd, first, second as u32);
            0
        }
        WM_MINMAXFRAME => {
            let client = window_from_id(thread, hwnd, FID_CLIENT);
            super::call_local_window(thread, client, message, first, second)
        }
        WM_QUERYTRACKINFO => {
            let Some(info) = (unsafe { (second as *mut TrackInfo).as_mut() }) else { return 0; };
            let Some(defaults) = default_track_info(thread, hwnd, u32::from(first as u16)) else { return 0; };
            *info = defaults;
            1
        }
        WM_TRACKFRAME if first as u32 & TF_MOVE != 0 => {
            let mut info = TrackInfo::default();
            if super::call_local_window(thread, hwnd, WM_QUERYTRACKINFO, first, core::ptr::from_mut(&mut info) as usize) == 0 {
                return 0;
            }
            usize::from(apply_track(thread, hwnd, &mut info))
        }
        WM_SYSCOMMAND if matches!(first as u16, super::titlebar::SC_MAXIMIZE | 0x8003
            | super::titlebar::SC_RESTORE | 0x8008) =>
        {
            let flags = if matches!(first as u16, super::titlebar::SC_MAXIMIZE | 0x8003) {
                SWP_MAXIMIZE
            } else { SWP_RESTORE };
            super::set_window_pos(thread, &WindowPos { window: hwnd, flags, ..WindowPos::default() });
            0
        }
        WM_ACTIVATE | WM_SETFOCUS | WM_SETSELECTION => {
            if message == WM_ACTIVATE {
                let title = window_from_id(thread, hwnd, FID_SYSMENU + 1);
                if title != 0 { super::super::send_window(thread, title, TBM_SETHILITE as u16, first, 0); }
                let border = window_from_id(thread, hwnd, FID_SIZEBORDER);
                if border != 0 {
                    super::super::send_window(thread, border, super::size_border::SET_HIGHLIGHT as u16, first, 0);
                }
            }
            let client = window_from_id(thread, hwnd, FID_CLIENT);
            if client != 0 { super::super::send_window(thread, client, message as u16, first, second); }
            0
        }
        WM_WINDOWPOSCHANGED => {
            if minimized(thread, hwnd) || super::icon_text::caption(hwnd) != 0 {
                super::icon_text::sync(thread, hwnd);
            }
            0
        }
        WM_SIZE if frame_flags(thread, hwnd).is_some() => {
            reformat_frame(thread, hwnd);
            0
        }
        WM_QUERYFRAMECTLCOUNT if thread.window_proc(hwnd).is_some() => STANDARD_FRAME_CONTROL_CAPACITY,
        dcpu32_win_user::pmwin::WM_QUERYFRAMEINFO => owner::frame_info(thread, hwnd) as usize,
        dcpu32_win_user::pmwin::WM_ADJUSTFRAMEPOS => {
            if first != 0 && thread.accepts_frame_positions(second as u32) {
                let position = unsafe { (first as *const WindowPos).read() };
                if position.window == hwnd { owner::adjust_owned_windows(thread, position, second as u32); }
            }
            0
        }
        dcpu32_win_user::pmwin::WM_OWNERPOSCHANGE if first != 0 && second != 0 => {
            let owner = unsafe { (second as *const WindowPos).read() };
            let position = unsafe { &mut *(first as *mut WindowPos) };
            if position.window == hwnd { owner::adjust_owned_position(thread, position, owner); }
            0
        }
        WM_FORMATFRAME if first != 0 && second != 0 => format_frame_message(thread, hwnd, first, second),
        WM_UPDATEFRAME => {
            if !reformat_frame(thread, hwnd) { return 0; }
            super::update_window(thread, hwnd);
            1
        }
        WM_QUERYBORDERSIZE if first != 0 && thread.window_proc(hwnd).is_some() => {
            let [x, y] = frame_border(query_window_ulong(thread, hwnd, -2), frame_flags(thread, hwnd));
            unsafe { (first as *mut Point).write(Point::new(x, y)); }
            1
        }
        WM_FLASHWINDOW => usize::from(set_flashing(thread, hwnd, first as u16 != 0)),
        WM_SETICON => {
            let handle = first as u32;
            if handle != 0 && super::pointer::query(handle).is_none() { return 0; }
            if set_window_ulong(thread, hwnd, ICON_OFFSET, handle) == 0 { return 0; }
            if minimized(thread, hwnd) { super::invalidate_rect(thread, hwnd, None, 0); }
            1
        }
        WM_QUERYICON => {
            let handle = query_window_ulong(thread, hwnd, ICON_OFFSET);
            if super::pointer::query(handle).is_some() { handle as usize } else { 0 }
        }
        WM_TIMER if first as u16 == TID_FLASHWINDOW => {
            if let Some(phase) = flash_phase(thread, hwnd).filter(|phase| *phase != 0) {
                let phase = if phase == AUDIBLE_FLASH_PHASES + 2 { AUDIBLE_FLASH_PHASES + 1 } else { phase + 1 };
                paint_flash_phase(thread, hwnd, phase);
            }
            0
        }
        WM_PAINT => {
            let iconic = minimized(thread, hwnd);
            let title = window_from_id(thread, hwnd, FID_SYSMENU + 1);
            let separate_caption = iconic && super::icon_text::visible_caption(thread, hwnd) != 0;
            let inverted = !separate_caption && (iconic || title == 0)
                && flash_phase(thread, hwnd).is_some_and(|phase| phase % 2 != 0);
            let inline_title = (iconic && !separate_caption).then_some(if title == 0 { hwnd } else { title });
            paint_control(thread, hwnd, inline_title, inverted, iconic, -14)
        }
        dcpu32_win_user::pmwin::WM_BUTTON1DOWN => {
            super::set_active_window(thread, HWND_DESKTOP, hwnd);
            0
        }
        id if id == u32::from(dcpu32_user::ninep::pm_queue::WM_MOUSEMOVE)
            || id == dcpu32_win_user::pmwin::WM_CONTROLPOINTER =>
        {
            super::def_window_proc(thread, hwnd, message, first, second)
        }
        WM_CALCFRAMERECT if first != 0 => {
            let style = query_window_ulong(thread, hwnd, -2);
            let flags = frame_flags(thread, hwnd);
            let [x, y] = frame_border(style, flags);
            let title_height = if window_from_id(thread, hwnd, FID_SYSMENU + 1) != 0 { metric(30) } else { 0 };
            let horizontal = if window_from_id(thread, hwnd, FID_SYSMENU + 5) != 0 {
                metric(23).saturating_sub(1)
            } else { 0 };
            let vertical = if window_from_id(thread, hwnd, FID_SYSMENU + 4) != 0 {
                metric(22).saturating_sub(1)
            } else { 0 };
            let insets = FrameInsets {
                left: x, bottom: y.saturating_add(horizontal), right: x.saturating_add(vertical),
                top: y.saturating_add(title_height),
            };
            let align = style & FS_NOBYTEALIGN == 0 && flags.is_none_or(|value| value & FCF_NOBYTEALIGN == 0);
            let alignment = if align { metric(49) } else { 1 };
            let rect = unsafe { &mut *(first as *mut RectL) };
            usize::from(insets.convert(rect, second != 0, alignment))
        }
        _ => 0,
    }
}

pub(super) fn flash_phase(thread: &Thread<'_>, frame: u32) -> Option<u16> {
    let phase = query_window_data(thread, frame, FLASH_PHASE_OFFSET, 2)? as u16;
    (phase <= AUDIBLE_FLASH_PHASES + 2).then_some(phase)
}

fn set_flashing(thread: &Thread<'_>, frame: u32, start: bool) -> bool {
    let Some(phase) = flash_phase(thread, frame) else { return false; };
    if start == (phase != 0) { return true; }
    let Some((_, fd)) = queue_descriptor(thread) else { return false; };
    use dcpu32_user::ninep::pm_queue as wire;
    let stop = wire::window_request(TID_FLASHWINDOW, 0, wire::STOP_TIMER, frame);
    if start {
        if super::super::queue_reply(fd, &wire::start_timer(frame, TID_FLASHWINDOW, FLASH_INTERVAL_MS))
            != Some(u32::from(TID_FLASHWINDOW))
        {
            return false;
        }
        if paint_flash_phase(thread, frame, 1) { return true; }
        let _ = super::super::write_record(fd, &stop);
        return false;
    }
    if !matches!(super::super::write_record(fd, &stop), Ok(()) | Err(dcpu32_user::ENOENT)) {
        return false;
    }
    paint_flash_phase(thread, frame, 0)
}

fn paint_flash_phase(thread: &Thread<'_>, frame: u32, phase: u16) -> bool {
    if set_window_ushort(thread, frame, FLASH_PHASE_OFFSET, phase) == 0 { return false; }
    let title = if minimized(thread, frame) { super::icon_text::visible_caption(thread, frame) }
        else { window_from_id(thread, frame, FID_SYSMENU + 1) };
    super::invalidate_rect(thread, if title == 0 { frame } else { title }, None, 0);
    if phase % 2 != 0 && phase < AUDIBLE_FLASH_PHASES {
        super::alarm(HWND_DESKTOP, 1);
    }
    true
}

fn minimized(thread: &Thread<'_>, hwnd: u32) -> bool {
    thread.window_position(hwnd).is_some_and(|position| position.flags & SWP_MINIMIZE != 0)
}

pub(super) fn track_move(thread: &mut Thread<'_>, hwnd: u32, flags: u32) -> bool {
    let Some(mut info) = default_track_info(thread, hwnd, flags) else { return false; };
    apply_track(thread, hwnd, &mut info)
}

fn default_track_info(thread: &mut Thread<'_>, hwnd: u32, flags: u32) -> Option<TrackInfo> {
    let position = super::current_window_position(thread, hwnd)?;
    let parent = query_window(thread, hwnd, QW_PARENT, 0);
    let bounds = thread.window_position(parent).map_or_else(
        || RectL::new(0, 0, metric(20), metric(21)),
        |pos| RectL::new(0, 0, pos.width, pos.height),
    );
    let size = Point::new(position.width, position.height);
    let moving = flags & TF_MOVE == TF_MOVE;
    if !moving && position.flags & (SWP_MINIMIZE | SWP_MAXIMIZE) != 0 { return None; }
    let (minimum, maximum) = if moving {
        (size, size)
    } else {
        let mut client = RectL::new(0, 0, 1, 1);
        super::call_local_window(thread, hwnd, WM_CALCFRAMERECT, core::ptr::from_mut(&mut client) as usize, 0);
        let width = client.right.saturating_sub(client.left).clamp(1, size.x.max(1));
        let height = client.top.saturating_sub(client.bottom).clamp(1, size.y.max(1));
        (Point::new(width, height), Point::new(bounds.right.max(size.x), bounds.top.max(size.y)))
    };
    Some(TrackInfo {
        flags,
        track: RectL::new(position.x, position.y, position.x.saturating_add(size.x), position.y.saturating_add(size.y)),
        boundary: bounds, border: Point::new(1, 1),
        minimum, maximum,
        ..TrackInfo::default()
    })
}

fn apply_track(thread: &mut Thread<'_>, hwnd: u32, info: &mut TrackInfo) -> bool {
    let parent = query_window(thread, hwnd, QW_PARENT, 0);
    if parent == 0 || super::track::track_rect(thread, parent, None, Some(info)) == 0 { return false; }
    if info.flags & dcpu32_win_user::pmwin::TF_VALIDATETRACKRECT != 0 { return true; }
    let flags = if info.flags & TF_MOVE == TF_MOVE { SWP_MOVE } else { SWP_MOVE | SWP_SIZE };
    super::set_window_pos(thread, &WindowPos {
        flags, x: info.track.left, y: info.track.bottom, window: hwnd,
        width: info.track.right.saturating_sub(info.track.left),
        height: info.track.top.saturating_sub(info.track.bottom), ..WindowPos::default()
    }) != 0
}

fn frame_flags(thread: &Thread<'_>, hwnd: u32) -> Option<u32> {
    let value = query_window_ulong(thread, hwnd, FRAME_FLAGS_OFFSET);
    (value & FRAME_FLAGS_PRESENT != 0).then_some(value & !FRAME_FLAGS_PRESENT)
}

fn metric(index: i16) -> i32 {
    query_sys_value(HWND_DESKTOP, index)
}

fn frame_border(style: u32, flags: Option<u32>) -> [i32; 2] {
    let creation = flags.unwrap_or_default();
    let extra = if style & FS_DLGBORDER != 0 || creation & FCF_DLGBORDER != 0 {
        [metric(28), metric(29)]
    } else if style & FS_BORDER != 0 || creation & FCF_BORDER != 0 {
        [metric(26), metric(27)]
    } else {
        [0, 0]
    };
    if style & FS_SIZEBORDER != 0 || flags.is_none_or(|value| value & FCF_SIZEBORDER != 0) {
        [metric(4).saturating_add(extra[0]), metric(5).saturating_add(extra[1])]
    } else {
        extra
    }
}

pub(super) fn sizing_border_dimensions(thread: &Thread<'_>, frame: u32) -> [i32; 2] {
    let style = query_window_ulong(thread, frame, -2) | FS_SIZEBORDER;
    frame_border(style, frame_flags(thread, frame))
}

pub(in crate::pmwin_abi) extern "C" fn get_max_position(
    thread: &Thread<'_>, hwnd: u32, output: Option<&mut WindowPos>,
) -> u32 {
    use dcpu32_user::ninep::pm_queue as wire;
    let Some(output) = output else { return 0; };
    if class_prefix(thread, hwnd) != *b"#1\0\0" { return 0; }
    let request = wire::window_request(0, 0, wire::QUERY_PARENT_SIZE, hwnd);
    let Some(size) = super::window_query::<8>(thread, &request) else { return 0; };
    let [width, height] = size.as_chunks::<4>().0 else { unreachable!() };
    let Some(style) = query_window_data(thread, hwnd, -2, 4) else { return 0; };
    let [x, y] = frame_border(style, frame_flags(thread, hwnd)).map(|border| border.max(0));
    let (Some(width), Some(height)) = (
        x.checked_mul(2).and_then(|border| i32::from_le_bytes(*width).checked_add(border)),
        y.checked_mul(2).and_then(|border| i32::from_le_bytes(*height).checked_add(border)),
    ) else { return 0; };
    output.x = -x;
    output.y = -y;
    output.width = width;
    output.height = height;
    output.flags |= SWP_MOVE | SWP_SIZE;
    1
}

pub(super) fn prepare_frame_position(
    thread: &mut Thread<'_>, hwnd: u32, change: &mut WindowPos, previous: WindowPos,
) -> Option<PmFramePlacement> {
    let action = change.flags & super::FRAME_STATE_FLAGS;
    if class_prefix(thread, hwnd) != *b"#1\0\0" { return None; }
    let previous_mode = previous.flags & super::FRAME_STATE_FLAGS;
    let frame = match action {
        SWP_MAXIMIZE | SWP_MINIMIZE if action != previous_mode => {
            let mut normal = if previous_mode == SWP_RESTORE {
                [previous.x, previous.y, previous.width, previous.height]
            } else {
                let xy = query_window_data(thread, hwnd, 12, 4)?;
                let size = query_window_data(thread, hwnd, 16, 4)?;
                [xy as i16, (xy >> 16) as i16, size as i16, (size >> 16) as i16].map(i32::from)
            };
            if change.flags & SWP_MOVE != 0 { normal[..2].copy_from_slice(&[change.x, change.y]); }
            if change.flags & SWP_SIZE != 0 { normal[2..].copy_from_slice(&[change.width, change.height]); }
            let [x, y, width, height] = normal.map(i16::try_from);
            let (Ok(x), Ok(y), Ok(width), Ok(height)) = (x, y, width, height) else { return None; };
            if width < 0 || height < 0 { return None; }
            if action == SWP_MINIMIZE {
                use dcpu32_user::ninep::pm_queue as wire;
                let request = wire::window_request(0, 0, wire::PREVIEW_ICON_POSITION, hwnd);
                let bounds = super::window_query::<16>(thread, &request)?;
                let [left, bottom, cx, cy] = bounds.as_chunks::<4>().0 else { unreachable!() };
                [change.x, change.y, change.width, change.height] = [*left, *bottom, *cx, *cy].map(i32::from_le_bytes);
                change.flags |= SWP_MOVE | SWP_SIZE;
                PmFramePlacement::Minimize([x, y, width, height])
            } else {
                if get_max_position(thread, hwnd, Some(change)) == 0 { return None; }
                PmFramePlacement::Maximize([x, y, width, height])
            }
        }
        SWP_RESTORE if previous_mode != SWP_RESTORE => {
            if change.flags & SWP_MOVE == 0 {
                let xy = query_window_data(thread, hwnd, 12, 4)?;
                change.x = i32::from(xy as i16);
                change.y = i32::from((xy >> 16) as i16);
            }
            if change.flags & SWP_SIZE == 0 {
                let size = query_window_data(thread, hwnd, 16, 4)?;
                change.width = i32::from(size as i16);
                change.height = i32::from((size >> 16) as i16);
            }
            change.flags |= SWP_MOVE | SWP_SIZE;
            PmFramePlacement::Restore
        }
        SWP_MAXIMIZE | SWP_MINIMIZE | SWP_RESTORE => return Some(PmFramePlacement::Unchanged),
        _ => return None,
    };
    if super::call_local_window(thread, hwnd, WM_MINMAXFRAME, core::ptr::from_mut(change) as usize, 0) != 0 {
        change.flags = 0;
        return Some(PmFramePlacement::Unchanged);
    }
    if matches!(frame, PmFramePlacement::Minimize(_)) {
        change.flags &= !(SWP_MOVE | SWP_SIZE);
    }
    Some(frame)
}

pub(super) fn class_prefix(thread: &Thread<'_>, hwnd: u32) -> [u8; 4] {
    let mut name = [0; 4];
    if hwnd != 0 {
        unsafe { query_class_name(thread, hwnd, name.len() as i16, name.as_mut_ptr()); }
    }
    name
}

fn control_extent(thread: &Thread<'_>, hwnd: u32, standard: i32) -> i32 {
    match class_prefix(thread, hwnd) {
        [0, ..] => 0,
        [b'#', b'0'..=b'9', ..] => standard,
        // The default extent used when a private window occupies a standard control ID.
        _ => 32_000,
    }
}

/// # Safety
/// The frame is readable. Non-null outputs are writable for their declared lengths.
pub(crate) unsafe extern "C" fn format_frame(
    thread: &Thread<'_>, hwnd: u32, frame: *const RectL, output: *mut WindowPos,
    capacity: u16, client: *mut RectL,
) -> i16 {
    if frame.is_null() || (capacity != 0 && output.is_null()) || is_window(thread, 0, hwnd) == 0 {
        return 0;
    }
    let frame = unsafe { frame.read() };
    let (positions, bounds) = layout(thread, hwnd, frame, None);
    let count = unsafe { write_positions(positions, output, usize::from(capacity)) };
    if !client.is_null() {
        unsafe { client.write(bounds); }
    }
    count as i16
}

unsafe fn write_positions(
    positions: [WindowPos; STANDARD_FRAME_CONTROL_CAPACITY], output: *mut WindowPos, capacity: usize,
) -> usize {
    let present = positions.into_iter().filter(|position| position.window != 0).take(capacity);
    let mut count = 0;
    for (index, position) in present.enumerate() {
        unsafe { output.add(index).write(position); }
        count += 1;
    }
    count
}

fn format_frame_message(thread: &mut Thread<'_>, hwnd: u32, first: usize, second: usize) -> usize {
    if thread.window_proc(hwnd).is_none() { return 0; }
    let client = window_from_id(thread, hwnd, FID_CLIENT);
    if let Some(client_proc) = thread.window_proc(client) {
        let count = client_proc(thread, client, WM_FORMATFRAME, first, second) as u16;
        if count != 0 { return usize::from(count); }
    }
    let Some(proc) = thread.window_proc(hwnd) else { return 0; };
    let mut size = Point::default();
    let queried = proc(thread, hwnd, WM_QUERYBORDERSIZE, core::ptr::from_mut(&mut size) as usize, 0);
    let border = (queried != 0).then_some([size.x, size.y]);
    if thread.window_proc(hwnd).is_none() { return 0; }
    let rect = unsafe { (second as *const RectL).read() };
    let (positions, _) = layout(thread, hwnd, rect, border);
    unsafe { write_positions(positions, first as *mut WindowPos, STANDARD_FRAME_CONTROL_CAPACITY) }
}

pub(super) fn reformat_frame(thread: &mut Thread<'_>, hwnd: u32) -> bool {
    if minimized(thread, hwnd) { return true; }
    let Some(proc) = thread.window_proc(hwnd) else { return false; };
    let capacity = usize::from(proc(thread, hwnd, WM_QUERYFRAMECTLCOUNT, 0, 0) as u16);
    if capacity > WINDOW_CAPACITY { return false; }
    let Some(frame) = thread.window_position(hwnd) else { return false; };
    let Some(proc) = thread.window_proc(hwnd) else { return false; };
    let slots = capacity.max(STANDARD_FRAME_CONTROL_CAPACITY);
    let mut positions = super::alloc::vec::Vec::new();
    if positions.try_reserve_exact(slots).is_err() { return false; }
    positions.resize(slots, WindowPos::default());
    let mut rect = RectL::new(0, 0, frame.width, frame.height);
    let count = usize::from(proc(thread, hwnd, WM_FORMATFRAME, positions.as_mut_ptr() as usize,
        core::ptr::from_mut(&mut rect) as usize) as u16);
    count <= capacity && thread.window_proc(hwnd).is_some() && set_window_positions(thread, &positions[..count]) == 1
}

fn layout(
    thread: &Thread<'_>, hwnd: u32, frame: RectL, border: Option<[i32; 2]>,
) -> ([WindowPos; STANDARD_FRAME_CONTROL_CAPACITY], RectL) {
    let [system_menu, title, min_max, menu_bar, vertical_scroll, horizontal_scroll, content] =
        core::array::from_fn(|index| window_from_id(thread, hwnd, FID_SYSMENU + index as u16));
    let controls = FrameControls { system_menu, title, min_max, menu_bar, vertical_scroll, horizontal_scroll,
        client: content };
    let standard_frame = class_prefix(thread, hwnd) == *b"#1\0\0";
    let flags = if standard_frame { frame_flags(thread, hwnd) } else { None };
    let border = border.unwrap_or_else(|| frame_border(query_window_ulong(thread, hwnd, -2), flags));
    let border_window = window_from_id(thread, hwnd, FID_SIZEBORDER);
    let min_max_width = if flags.is_some_and(|value| (value & FCF_MINMAX).count_ones() == 1) {
        metric(33) / 2
    } else { metric(33) };
    let menu_width = frame.right.saturating_sub(frame.left).saturating_sub(border[0].saturating_mul(2));
    let menu_height = metric(35);
    let metrics = FrameMetrics {
        border,
        title_height: metric(30),
        system_menu_width: control_extent(thread, system_menu, 26),
        min_max_width: control_extent(thread, min_max, min_max_width),
        menu_height: super::menu::paint::bar_height(menu_bar, menu_width, menu_height)
            .unwrap_or_else(|| control_extent(thread, menu_bar, menu_height)),
        vertical_scroll_width: metric(22),
        horizontal_scroll_height: metric(23),
    };
    controls.format(frame, border_window, metrics)
}

pub(super) fn position_controls(thread: &mut Thread<'_>, hwnd: u32) -> bool {
    let Some(frame) = thread.window_position(hwnd) else { return false; };
    let (positions, _) = layout(thread, hwnd, RectL::new(0, 0, frame.width, frame.height), None);
    let mut children = [WindowPos::default(); STANDARD_FRAME_CONTROL_CAPACITY];
    let mut count = 0;
    for position in positions.into_iter().filter(|position| position.window != 0) {
        children[count] = position;
        count += 1;
    }
    set_window_positions(thread, &children[..count]) == 1
}

pub(super) fn paint_control(
    thread: &mut Thread<'_>, hwnd: u32, title: Option<u32>, inverted: bool, iconic: bool, background: i32,
) -> usize {
    let icon = if iconic {
        super::pointer::query(query_window_ulong(thread, hwnd, ICON_OFFSET))
    } else {
        None
    };
    if !super::paint_opaque(thread, hwnd, |_, ps, mut area| {
        super::super::fill_rect(Some(ps), Some(&area), background);
        if iconic {
            if let Some(icon) = icon {
                icon.draw_in(ps, dcpu32_gpi::Rect::new(8, 12, 24, 28), DP_NORMAL);
            } else {
                super::super::fill_rect(Some(ps), Some(&RectL::new(8, 12, 24, 28)), -1);
                super::super::fill_rect(Some(ps), Some(&RectL::new(9, 13, 23, 24)), -2);
            }
        }
        if let Some(title) = title {
            if matches!(background, -22 | -23) { let _ = ps.set_foreground(-16); }
            let baseline = if iconic { dcpu32_gpi::Point::new(2, 1) } else { dcpu32_gpi::Point::new(4, 4) };
            with_title(title, |text| {
                #[cfg(feature = "fontations")]
                if ps.uses_device_system_text() {
                    if let Some(system) = crate::opentype::SystemText::load() {
                        let _ = system.paint(ps, &dcpu32_gpi::font::FormattedText {
                            text,
                            start: baseline,
                            clip: super::super::device_rect(area),
                            colors: None,
                            erase: None,
                            halftone: false,
                            underline: None,
                            strikeout: false,
                        });
                        return;
                    }
                }
                let _ = ps.char_string_at(baseline, None, text);
            });
        }
        if inverted {
            if iconic { area.top = area.top.min(10); }
            if area.top > area.bottom { super::super::invert_rect(Some(ps), Some(&area)); }
        }
    }) {
        validate_rect(thread, hwnd, None, 0);
    }
    0
}

extern "C" fn control_proc(thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize) -> usize {
    if message == WM_PAINT { paint_control(thread, hwnd, None, false, false, -14) }
    else { super::def_window_proc(thread, hwnd, message, first, second) }
}

pub(super) fn title_params(
    thread: &Thread<'_>, hwnd: u32, message: u32, params: &mut WindowParams,
) -> Option<bool> {
    let proc = thread.window_proc(hwnd)?;
    let title = if core::ptr::fn_addr_eq(proc, procedure as dcpu32_win_user::pmwin::WindowProc) {
        window_from_id(thread, hwnd, FID_SYSMENU + 1)
    } else {
        return None;
    };
    if title == 0 { return Some(false); }
    control_text_params(thread, title, message, params)
}

pub(super) fn control_text_params(
    thread: &Thread<'_>, title: u32, message: u32, params: &mut WindowParams,
) -> Option<bool> {
    if message == WM_SETWINDOWPARAMS {
        let bytes = if params.text.is_null() {
            &[][..]
        } else {
            unsafe { core::ffi::CStr::from_ptr(params.text.cast()) }.to_bytes()
        };
        return Some(store_title(title, bytes) && super::invalidate_rect(thread, title, None, 0) != 0);
    }
    with_title(title, |bytes| {
        let capacity = usize::from(params.text_length);
        if params.status & WPM_TEXT != 0 && capacity != 0 && !params.text.is_null() {
            let count = bytes.len().min(capacity - 1);
            unsafe {
                core::ptr::copy_nonoverlapping(bytes.as_ptr(), params.text, count);
                params.text.add(count).write(0);
            }
            params.text_length = count as u16;
        } else if params.status & WPM_CCHTEXT != 0 {
            params.text_length = bytes.len() as u16;
        }
        true
    })
}

fn set_frame_flags(thread: &Thread<'_>, hwnd: u32, flags: u32) -> bool {
    let value = flags | FRAME_FLAGS_PRESENT;
    set_window_ulong(thread, hwnd, FRAME_FLAGS_OFFSET, value);
    query_window_data(thread, hwnd, FRAME_FLAGS_OFFSET, 4) == Some(value)
}

fn attach_frame_resources(thread: &mut Thread<'_>, hwnd: u32, flags: u32, resources: (u32, u16)) {
    if flags & (FCF_ICON | FCF_ACCELTABLE) == 0 || resources.0 == 0 { return; }
    let Ok(fd) = i32::try_from(resources.0) else { return; };
    let Some(file) = super::read_resource_module(fd) else { return; };
    let mut icon = 0;
    let mut accelerator = 0;
    if flags & FCF_ICON != 0 {
        icon = super::pointer::load_resource(HWND_DESKTOP, &file, resources.1);
        if icon != 0 && procedure(thread, hwnd, WM_SETICON, icon as usize, 0) == 0 {
            super::pointer::destroy(icon);
            icon = 0;
        }
    }
    if flags & FCF_ACCELTABLE != 0 {
        accelerator = super::accelerator::load_resource(&file, resources.1);
    }
    let stored = super::WINDOWS.with_table(|table| {
        let Some(window) = table.procedures.iter_mut().flatten().find(|entry| entry.hwnd == hwnd) else {
            return false;
        };
        let old_icon = if icon != 0 { core::mem::replace(&mut window.resource_icon, icon) } else { 0 };
        let old_accelerator = if accelerator != 0 {
            window.accelerator = accelerator;
            core::mem::replace(&mut window.resource_accelerator, accelerator)
        } else {
            0
        };
        table.release_frame_resources(old_icon, old_accelerator);
        true
    }).unwrap_or(false);
    if !stored {
        if icon != 0 { super::pointer::destroy(icon); }
        if accelerator != 0 { super::accelerator::destroy(accelerator); }
    }
}

fn discard_controls(thread: &mut Thread<'_>, handles: &[u32]) {
    for &child in handles.iter().filter(|&&child| child != 0) {
        destroy_window(thread, child);
    }
}

fn add_controls(
    thread: &mut Thread<'_>, queue: i32, hwnd: u32, flags: u32, title: &[u8], resources: (u32, u16),
) -> Option<[u32; CONTROL_CLASSES.len() + 1]> {
    let mut created = [0; CONTROL_CLASSES.len() + 1];
    if flags & FCF_MENU != 0 {
        let fd = i32::try_from(resources.0).ok()?;
        let menu = super::menu::load_with_id(thread, hwnd, fd, resources.1, FID_SYSMENU + 3);
        if menu == 0 { return None; }
        created[CONTROL_CLASSES.len()] = menu;
    }
    for (index, (flag, id, class, style)) in CONTROL_CLASSES.into_iter().enumerate() {
        if flags & flag == 0 { continue; }
        let create = CreateWindow {
            presentation: core::ptr::null(), control: core::ptr::null(), id: u32::from(id),
            behind: if id == FID_SIZEBORDER { HWND_BOTTOM } else { HWND_TOP },
            owner: hwnd, height: 0, width: 0, y: 0, x: 0, style,
            text: core::ptr::null(), class: core::ptr::null(), parent: hwnd,
        };
        let control = match class {
            b"#8" => super::scrollbar::CLASS,
            b"#9" => super::titlebar::CLASS,
            b"#10" => super::size_border::CLASS,
            _ => ClassInfo { style: style & 0x0e00_0000, proc: Some(control_proc), window_data: 0 },
        };
        let child = create_named_window(thread, queue, &create, class, control, None);
        created[index] = child;
        if child == 0 || (flag == FCF_TITLEBAR && !store_title(child, title)) {
            discard_controls(thread, &created);
            return None;
        }
    }
    Some(created)
}

/// Read a native FRAMECDATA only after checking the length field.
unsafe fn control_data(data: *const FrameCreateData) -> Option<FrameCreateData> {
    if data.is_null()
        || (unsafe { core::ptr::addr_of!((*data).size).read() } as usize) < core::mem::size_of::<FrameCreateData>()
    {
        return None;
    }
    Some(unsafe { data.read() })
}

unsafe fn title_text<'a>(title: *const u8, flags: u32) -> &'a [u8] {
    if title.is_null() || flags & FCF_TITLEBAR == 0 { return &[]; }
    unsafe { core::ffi::CStr::from_ptr(title.cast()) }.to_bytes()
}

/// # Safety
/// Non-null control data must refer to a native FRAMECDATA, and the frame title
/// must be a readable C string when a title bar is requested.
pub(super) unsafe fn create_frame(thread: &mut Thread<'_>, queue: i32, create: &CreateWindow) -> u32 {
    let (flags, resources) = if create.control.is_null() {
        (DEFAULT_FRAME_CONTROLS, (0, 0))
    } else {
        let Some(data) = (unsafe { control_data(create.control.cast()) }) else { return 0; };
        (data.flags, (data.module, data.resource_id))
    };
    let title = unsafe { title_text(create.text, flags) };
    create_frame_window(thread, queue, create, flags, title, resources)
}

fn create_frame_window(
    thread: &mut Thread<'_>, queue: i32, create: &CreateWindow, flags: u32, title: &[u8], resources: (u32, u16),
) -> u32 {
    let hidden = CreateWindow { style: create.style & !WS_VISIBLE, ..*create };
    let hwnd = create_named_window(thread, queue, &hidden, CLASS_NAME, CLASS, None);
    if hwnd == 0 { return 0; }
    if !set_frame_flags(thread, hwnd, flags) || add_controls(thread, queue, hwnd, flags, title, resources).is_none() {
        destroy_window(thread, hwnd);
        return 0;
    }
    attach_frame_resources(thread, hwnd, flags, resources);
    if create.style & WS_VISIBLE != 0 && show_window(thread, hwnd, 1) != 1 {
        destroy_window(thread, hwnd);
        return 0;
    }
    hwnd
}

/// # Safety
/// The control data must be readable and a non-null title must be a readable C string.
pub(crate) unsafe extern "C" fn create_frame_controls(
    thread: &mut Thread<'_>, hwnd: u32, data: *const FrameCreateData, title: *const u8, module: u32,
) -> u32 {
    if thread.window_proc(hwnd).is_none() || !thread.window_child_allowed(hwnd) { return 0; }
    let Some((_, queue)) = queue_descriptor(thread) else { return 0; };
    let Some(data) = (unsafe { control_data(data) }) else { return 0; };
    let flags = data.flags;
    let module = if data.module == 0 { module } else { data.module };
    let title = unsafe { title_text(title, flags) };
    let Some(controls) = add_controls(thread, queue, hwnd, flags, title, (module, data.resource_id)) else { return 0; };
    if class_prefix(thread, hwnd) == *b"#1\0\0" {
        let previous = frame_flags(thread, hwnd).unwrap_or_default();
        if !set_frame_flags(thread, hwnd, previous | flags) {
            set_frame_flags(thread, hwnd, previous);
            discard_controls(thread, &controls);
            return 0;
        }
        attach_frame_resources(thread, hwnd, flags, (module, data.resource_id));
    }
    1
}

/// # Safety
/// Non-null input pointers are readable and client, when supplied, is writable.
pub(crate) unsafe extern "C" fn create_std_window(thread: &mut Thread<'_>, create: &CreateStdWindow) -> u32 {
    if !create.client.is_null() {
        unsafe { create.client.write(0); }
    }
    let flags = unsafe { create.flags.as_ref() }.copied().unwrap_or(FCF_STANDARD);
    let Some((_, queue)) = queue_descriptor(thread) else { return 0; };
    if !super::can_create_child(thread, create.parent) { return 0; }
    let title = unsafe { title_text(create.title, flags) };
    let mut frame = CreateWindow {
        presentation: core::ptr::null(), control: core::ptr::null(), id: u32::from(create.id), behind: HWND_TOP,
        owner: 0, height: 0, width: 0, y: 0, x: 0, style: create.style & !WS_VISIBLE, text: create.title,
        class: WC_FRAME as usize as *const u8, parent: create.parent,
    };
    let hwnd = create_frame_window(thread, queue, &frame, flags, title, (create.module, create.id));
    if hwnd == 0 { return 0; }
    let rollback = |thread: &mut Thread<'_>| {
        destroy_window(thread, hwnd);
        0
    };

    frame.parent = hwnd;
    let client = if create.client_class.is_null() {
        0
    } else {
        frame.id = u32::from(FID_CLIENT);
        frame.owner = 0;
        frame.style = create.client_style;
        frame.text = core::ptr::null();
        frame.class = create.client_class;
        let client = unsafe { create_window(thread, &frame) };
        if client == 0 { return rollback(thread); }
        client
    };
    let menu = window_from_id(thread, hwnd, FID_SYSMENU + 3);
    super::menu::measure_owner_items(thread, menu);
    if !position_controls(thread, hwnd) || (create.style & WS_VISIBLE != 0 && show_window(thread, hwnd, 1) != 1) {
        return rollback(thread);
    }
    if !create.client.is_null() {
        unsafe { create.client.write(client); }
    }
    hwnd
}
