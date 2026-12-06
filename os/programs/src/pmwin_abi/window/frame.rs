use dcpu32_win_user::pmwin::{
    ClassInfo, FrameControls, FrameInsets, FrameMetrics, RectL, Thread, WindowPos, FID_SYSMENU,
    FS_BORDER, FS_DLGBORDER, FS_NOBYTEALIGN, FS_SIZEBORDER, HWND_DESKTOP, WM_CALCFRAMERECT, WM_CREATE,
};

use super::{is_window, query_class_name, query_sys_value, query_window_ulong, window_from_id};

pub(super) const CLASS_NAME: &[u8] = b"#1";
pub(super) const CLASS: ClassInfo = ClassInfo {
    style: 0x1200_0038,
    proc: Some(procedure),
    window_data: 74,
};

extern "C" fn procedure(thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize) -> usize {
    match message {
        // FRAMECDATA needs the control factory used by WinCreateStdWindow.
        WM_CREATE => usize::from(first != 0),
        WM_CALCFRAMERECT if first != 0 => {
            let style = query_window_ulong(thread, hwnd, -2);
            let [x, y] = frame_border(style);
            let insets = FrameInsets { left: x, bottom: y, right: x, top: y.saturating_add(metric(30)) };
            let alignment = if style & FS_NOBYTEALIGN == 0 { metric(49) } else { 1 };
            let rect = unsafe { &mut *(first as *mut RectL) };
            usize::from(insets.convert(rect, second != 0, alignment))
        }
        _ => 0,
    }
}

fn metric(index: i16) -> i32 {
    query_sys_value(HWND_DESKTOP, index)
}

fn frame_border(style: u32) -> [i32; 2] {
    let extra = match style & (FS_BORDER | FS_DLGBORDER) {
        bits if bits & FS_DLGBORDER != 0 => [metric(28), metric(29)],
        FS_BORDER => [metric(26), metric(27)],
        _ => [0, 0],
    };
    [metric(4).saturating_add(extra[0]), metric(5).saturating_add(extra[1])]
}

fn class_prefix(thread: &Thread<'_>, hwnd: u32) -> [u8; 4] {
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
    let [system_menu, title, min_max, menu_bar, vertical_scroll, horizontal_scroll, content] =
        core::array::from_fn(|index| window_from_id(thread, hwnd, FID_SYSMENU + index as u16));
    let controls = FrameControls { system_menu, title, min_max, menu_bar, vertical_scroll, horizontal_scroll,
        client: content };
    let style = query_window_ulong(thread, hwnd, -2);
    let standard_frame = class_prefix(thread, hwnd) == *b"#1\0\0";
    let bordered_frame = if standard_frame || style & FS_SIZEBORDER != 0 { hwnd } else { 0 };
    let metrics = FrameMetrics {
        border: frame_border(style),
        title_height: metric(30),
        system_menu_width: control_extent(thread, system_menu, 26),
        min_max_width: control_extent(thread, min_max, metric(33)),
        menu_height: control_extent(thread, menu_bar, metric(35)),
        vertical_scroll_width: metric(22),
        horizontal_scroll_height: metric(23),
    };
    let (positions, bounds) = controls.format(frame, bordered_frame, metrics);
    let mut count = 0;
    for position in positions.into_iter().filter(|position| position.window != 0).take(usize::from(capacity)) {
        unsafe { output.add(count).write(position); }
        count += 1;
    }
    if !client.is_null() {
        unsafe { client.write(bounds); }
    }
    count as i16
}
