use dcpu32_win_user::pmwin::{
    ClassInfo, CreateStdWindow, CreateWindow, FrameControls, FrameInsets, FrameMetrics, RectL, Thread,
    WindowPos, FID_CLIENT, FID_SYSMENU, FS_BORDER, FS_DLGBORDER, FS_NOBYTEALIGN, FS_SIZEBORDER,
    WindowParams, HWND_DESKTOP, HWND_TOP, WC_FRAME, WM_CALCFRAMERECT, WM_CREATE,
    WM_PAINT, WM_SETWINDOWPARAMS, WM_SIZE, WPM_CCHTEXT, WPM_TEXT,
};

use super::{
    create_named_window, create_window, destroy_window, is_window, query_class_name, query_sys_value,
    query_window_data, query_window_ulong, queue_descriptor, set_window_positions, set_window_ulong,
    show_window, store_title, validate_rect, window_from_id, with_title, WS_VISIBLE,
};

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
const FCF_STANDARD: u32 = 0xcc3f;

// Keep creation flags in the standard frame's window data, accessible to other queues.
const FRAME_FLAGS_OFFSET: i16 = 70;
const FRAME_FLAGS_PRESENT: u32 = 1 << 31;

extern "C" fn procedure(thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize) -> usize {
    match message {
        // FRAMECDATA needs the control factory used by WinCreateStdWindow.
        WM_CREATE => usize::from(first != 0),
        WM_SIZE if frame_flags(thread, hwnd).is_some() => {
            position_controls(thread, hwnd);
            0
        }
        WM_PAINT => paint_control(thread, hwnd, false),
        WM_CALCFRAMERECT if first != 0 => {
            let style = query_window_ulong(thread, hwnd, -2);
            let flags = frame_flags(thread, hwnd);
            let [x, y] = frame_border(style, flags);
            let title_height = if flags.is_none_or(|value| value & FCF_TITLEBAR != 0) { metric(30) } else { 0 };
            let horizontal = if flags.is_some_and(|value| value & FCF_HORZSCROLL != 0) {
                metric(23).saturating_sub(1)
            } else { 0 };
            let vertical = if flags.is_some_and(|value| value & FCF_VERTSCROLL != 0) {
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
    let (positions, bounds) = layout(thread, hwnd, frame);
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

fn layout(thread: &Thread<'_>, hwnd: u32, frame: RectL) -> ([WindowPos; 8], RectL) {
    let [system_menu, title, min_max, menu_bar, vertical_scroll, horizontal_scroll, content] =
        core::array::from_fn(|index| window_from_id(thread, hwnd, FID_SYSMENU + index as u16));
    let controls = FrameControls { system_menu, title, min_max, menu_bar, vertical_scroll, horizontal_scroll,
        client: content };
    let style = query_window_ulong(thread, hwnd, -2);
    let standard_frame = class_prefix(thread, hwnd) == *b"#1\0\0";
    let flags = if standard_frame { frame_flags(thread, hwnd) } else { None };
    let border = frame_border(style, flags);
    let bordered_frame = if (standard_frame && border != [0, 0]) || style & FS_SIZEBORDER != 0 { hwnd } else { 0 };
    let min_max_width = if flags.is_some_and(|value| (value & FCF_MINMAX).count_ones() == 1) {
        metric(33) / 2
    } else { metric(33) };
    let metrics = FrameMetrics {
        border,
        title_height: metric(30),
        system_menu_width: control_extent(thread, system_menu, 26),
        min_max_width: control_extent(thread, min_max, min_max_width),
        menu_height: control_extent(thread, menu_bar, metric(35)),
        vertical_scroll_width: metric(22),
        horizontal_scroll_height: metric(23),
    };
    controls.format(frame, bordered_frame, metrics)
}

fn position_controls(thread: &mut Thread<'_>, hwnd: u32) -> bool {
    let Some(frame) = thread.window_position(hwnd) else { return false; };
    let (positions, _) = layout(thread, hwnd, RectL::new(0, 0, frame.width, frame.height));
    let mut children = [WindowPos::default(); 7];
    let mut count = 0;
    for position in positions.into_iter().skip(1).filter(|position| position.window != 0) {
        children[count] = position;
        count += 1;
    }
    set_window_positions(thread, &children[..count]) == 1
}

fn paint_control(thread: &Thread<'_>, hwnd: u32, title: bool) -> usize {
    use super::alloc::boxed::Box;

    let mut slot = Box::write(Box::new_uninit(), dcpu32_gpi::device::CachedWindowPs::default());
    let mut paint = dcpu32_win_user::pmwin::Paint::cached(&mut slot);
    let mut area = RectL::EMPTY;
    if super::begin_paint(thread, hwnd, &mut paint, Some(&mut area)) != 0 {
        if let Some(ps) = paint.try_presentation_space() {
            super::super::fill_rect(Some(ps), Some(&area), -14);
            if title {
                with_title(hwnd, |text| {
                    let _ = ps.char_string_at(dcpu32_gpi::Point::new(4, 4), None, text);
                });
            }
        }
        super::end_paint(thread, &mut paint);
    } else {
        validate_rect(thread, hwnd, None, 0);
    }
    0
}

extern "C" fn control_proc(thread: &mut Thread<'_>, hwnd: u32, message: u32, _: usize, _: usize) -> usize {
    if message == WM_PAINT { paint_control(thread, hwnd, false) } else { 0 }
}

extern "C" fn title_proc(thread: &mut Thread<'_>, hwnd: u32, message: u32, _: usize, _: usize) -> usize {
    if message == WM_PAINT { paint_control(thread, hwnd, true) } else { 0 }
}

pub(super) fn title_params(
    thread: &Thread<'_>, hwnd: u32, message: u32, params: &mut WindowParams,
) -> Option<bool> {
    let proc = thread.window_proc(hwnd)?;
    let title = if core::ptr::fn_addr_eq(proc, procedure as dcpu32_win_user::pmwin::WindowProc) {
        window_from_id(thread, hwnd, FID_SYSMENU + 1)
    } else if core::ptr::fn_addr_eq(proc, title_proc as dcpu32_win_user::pmwin::WindowProc) {
        hwnd
    } else {
        return None;
    };
    if title == 0 { return Some(false); }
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

/// # Safety
/// Non-null input pointers are readable and client, when supplied, is writable.
pub(crate) unsafe extern "C" fn create_std_window(thread: &mut Thread<'_>, create: &CreateStdWindow) -> u32 {
    if !create.client.is_null() {
        unsafe { create.client.write(0); }
    }
    let flags = unsafe { create.flags.as_ref() }.copied().unwrap_or(FCF_STANDARD);
    // Application menu resources require a PM resource-backed menu class.
    if flags & FCF_MENU != 0 { return 0; }
    let Some((_, queue)) = queue_descriptor(thread) else { return 0; };
    let mut frame = CreateWindow {
        presentation: core::ptr::null(), control: core::ptr::null(), id: u32::from(create.id), behind: HWND_TOP,
        owner: 0, height: 0, width: 0, y: 0, x: 0, style: create.style & !WS_VISIBLE, text: create.title,
        class: WC_FRAME as usize as *const u8, parent: create.parent,
    };
    let hwnd = unsafe { create_window(thread, &frame) };
    if hwnd == 0 { return 0; }
    let rollback = |thread: &mut Thread<'_>| {
        destroy_window(thread, hwnd);
        0
    };
    set_window_ulong(thread, hwnd, FRAME_FLAGS_OFFSET, flags | FRAME_FLAGS_PRESENT);
    if query_window_data(thread, hwnd, FRAME_FLAGS_OFFSET, 4) != Some(flags | FRAME_FLAGS_PRESENT) {
        return rollback(thread);
    }

    frame.parent = hwnd;
    frame.owner = hwnd;
    for (flag, id, class, style) in [
        (FCF_SYSMENU, FID_SYSMENU, b"#4", 0x0200_0003),
        (FCF_TITLEBAR, FID_SYSMENU + 1, b"#9", 0x0a00_0000),
        (FCF_MINMAX, FID_SYSMENU + 2, b"#4", 0x0200_0003),
        (FCF_VERTSCROLL, FID_SYSMENU + 4, b"#8", 0x0a00_0001),
        (FCF_HORZSCROLL, FID_SYSMENU + 5, b"#8", 0x0a00_0000),
    ] {
        if flags & flag == 0 { continue; }
        frame.id = u32::from(id);
        frame.style = style;
        let proc = if flag == FCF_TITLEBAR { title_proc } else { control_proc };
        let control = ClassInfo { style: style & 0x0e00_0000, proc: Some(proc), window_data: 0 };
        let child = create_named_window(thread, queue, &frame, class, control);
        if child == 0 {
            return rollback(thread);
        }
        if flag == FCF_TITLEBAR && !create.title.is_null() {
            let title = unsafe { core::ffi::CStr::from_ptr(create.title.cast()) }.to_bytes();
            if !store_title(child, title) { return rollback(thread); }
        }
    }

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
    if !position_controls(thread, hwnd) || (create.style & WS_VISIBLE != 0 && show_window(thread, hwnd, 1) != 1) {
        return rollback(thread);
    }
    if !create.client.is_null() {
        unsafe { create.client.write(client); }
    }
    hwnd
}
