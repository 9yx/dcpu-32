use core::{ffi::CStr, ptr, slice};

use dcpu32_win_user::{pmwin::{
    dialog_point, ClassInfo, CreateWindow, DialogClass, DialogItem, DialogTemplate, FrameCreateData,
    Thread, WindowParams, WindowProc, FID_SYSMENU, HWND_BOTTOM, HWND_DESKTOP, HWND_TOP,
    QW_OWNER, WINDOW_CAPACITY, WM_CHAR, WM_COMMAND, WM_INITDLG, WM_PAINT, WM_QUERYWINDOWPARAMS,
    WM_SETWINDOWPARAMS, WM_SUBSTITUTESTRING,
}, Point};

use super::{
    call_local_window, create_window, destroy_window, frame, is_window_enabled, query_window,
    query_window_ushort, read_resource_module, set_focus, show_window, store_title,
    subclass_window, text_buffer, text_resource, window_from_id, CLASS_NAME_LIMIT, WM_CREATE,
    WS_VISIBLE,
};

const WS_TABSTOP: u32 = 0x0001_0000;
const QWS_ID: i16 = -1;
const WM_BUTTON1UP: u32 = 0x0072;

pub(super) const STATIC_CLASS: ClassInfo = ClassInfo { proc: Some(static_proc), style: 0, window_data: 0 };
pub(super) const BUTTON_CLASS: ClassInfo = ClassInfo { proc: Some(button_proc), style: 0, window_data: 0 };

pub(in crate::pmwin_abi) unsafe extern "C" fn create(
    thread: &mut Thread<'_>, parent: u32, owner: u32, procedure: Option<WindowProc>,
    bytes: *const u8, size: usize, parameters: usize,
) -> u32 {
    if bytes.is_null() || size > isize::MAX as usize { return 0; }
    let bytes = unsafe { slice::from_raw_parts(bytes, size) };
    let Ok(dialog) = DialogTemplate::parse(bytes) else { return 0; };
    instantiate(thread, parent, owner, procedure, dialog, parameters)
}

pub(in crate::pmwin_abi) extern "C" fn load(
    thread: &mut Thread<'_>, parent: u32, owner: u32, procedure: Option<WindowProc>,
    fd: i32, id: u16, parameters: usize,
) -> u32 {
    let Some(module) = read_resource_module(fd) else { return 0; };
    let Ok(Some(dialog)) = DialogTemplate::from_module(&module, id) else { return 0; };
    instantiate(thread, parent, owner, procedure, dialog, parameters)
}

fn instantiate(
    thread: &mut Thread<'_>, parent: u32, owner: u32, procedure: Option<WindowProc>,
    dialog: DialogTemplate<'_>, parameters: usize,
) -> u32 {
    let mut items = dialog.items();
    if items.len() > WINDOW_CAPACITY { return 0; }
    let Some(root) = items.next() else { return 0; };
    let hwnd = create_item(thread, root, parent, owner, 0);
    if hwnd == 0 { return 0; }
    if populate(thread, hwnd, root, items, dialog.focus_index, procedure, parameters) {
        hwnd
    } else {
        destroy_window(thread, hwnd);
        0
    }
}

fn populate<'a>(
    thread: &mut Thread<'_>, hwnd: u32, root: DialogItem<'_>, items: impl ExactSizeIterator<Item = DialogItem<'a>>,
    focus_index: Option<u16>, procedure: Option<WindowProc>, parameters: usize,
) -> bool {
    if let Some(procedure) = procedure {
        if subclass_window(hwnd, Some(procedure)).is_none() { return false; }
    }

    if root.text.contains(&b'%') {
        let title = window_from_id(thread, hwnd, FID_SYSMENU + 1);
        if title != 0 {
            let Some(text) = item_text(thread, hwnd, root.text) else { return false; };
            if unsafe { super::set_window_text(thread, title, text.as_ptr()) } == 0 { return false; }
        }
    }

    let mut parents = [(0, 0); WINDOW_CAPACITY];
    parents[0] = (hwnd, root.children);
    let mut depth = 1;
    let mut first_tab = 0;
    let mut focused = 0;
    for (index, item) in items.enumerate() {
        while depth > 0 && parents[depth - 1].1 == 0 { depth -= 1; }
        if depth == 0 { return false; }
        let parent = &mut parents[depth - 1];
        parent.1 -= 1;
        let child = create_item(thread, item, parent.0, parent.0, hwnd);
        if child == 0 { return false; }
        if item.style & WS_TABSTOP != 0 && first_tab == 0 { first_tab = child; }
        if focus_index.is_some_and(|target| usize::from(target) == index + 1) { focused = child; }
        if item.children != 0 {
            parents[depth] = (child, item.children);
            depth += 1;
        }
    }
    let focus = if focused == 0 { first_tab } else { focused };
    let set_default_focus = call_local_window(thread, hwnd, WM_INITDLG, focus as usize, parameters) == 0;
    if thread.window_proc(hwnd).is_none() { return false; }
    if root.style & WS_VISIBLE != 0 {
        if show_window(thread, hwnd, 1) == 0 { return false; }
        if set_default_focus && focus != 0 && is_window_enabled(thread, focus) != 0 {
            set_focus(thread, HWND_DESKTOP, focus);
        }
    }
    thread.window_proc(hwnd).is_some()
}

fn create_item(thread: &mut Thread<'_>, item: DialogItem<'_>, parent: u32, owner: u32, dialog: u32) -> u32 {
    if item.presentation.is_some() { return 0; }
    let mut name = [0; CLASS_NAME_LIMIT + 1];
    let class = match item.class {
        DialogClass::System(class) => (0xffff_0000 | usize::from(class)) as *const u8,
        DialogClass::Named(class) => {
            if class.len() > CLASS_NAME_LIMIT || class.contains(&0) { return 0; }
            name[..class.len()].copy_from_slice(class);
            name.as_ptr()
        }
    };
    let [x, y, width, height] = item.position.map(i32::from);
    if width < 0 || height < 0 { return 0; }
    let origin = dialog_point(Point::new(x, y), true);
    let size = dialog_point(Point::new(width, height), true);
    if i16::try_from(origin.x).is_err() || i16::try_from(size.x).is_err() { return 0; }
    let Some(text) = item_text(thread, dialog, item.text) else { return 0; };
    if dialog != 0 && thread.window_proc(dialog).is_none() { return 0; }

    let frame_data;
    let control = if matches!(item.class, DialogClass::System(1)) {
        let flags = match item.control_data {
            Some(data) => {
                let Some(bytes) = data.first_chunk::<4>() else { return 0; };
                u32::from_le_bytes(*bytes)
            }
            None => 0,
        };
        frame_data = FrameCreateData { size: core::mem::size_of::<FrameCreateData>() as u16,
            flags, module: 0, resource_id: item.id };
        ptr::from_ref(&frame_data).cast()
    } else {
        item.control_data.map_or(ptr::null(), |data| data.as_ptr().cast())
    };
    let create = CreateWindow {
        presentation: ptr::null(), control, id: u32::from(item.id),
        behind: if dialog == 0 { HWND_TOP } else { HWND_BOTTOM }, owner,
        height: size.y, width: size.x, y: origin.y, x: origin.x, parent,
        style: if dialog == 0 { item.style & !WS_VISIBLE } else { item.style },
        text: text.as_ptr(), class,
    };
    unsafe { create_window(thread, &create) }
}

fn item_text(thread: &mut Thread<'_>, dialog: u32, source: &[u8]) -> Option<dcpu32_user::allocator::Buffer<u8>> {
    let mut text = dcpu32_user::allocator::Buffer::new();
    if dialog == 0 || !source.contains(&b'%') {
        text.extend(source).ok()?;
        text.extend(&[0]).ok()?;
        return Some(text);
    }
    let source = source.split(|&byte| byte == 0).next().unwrap_or_default();
    let mut output = text_buffer(i16::MAX as usize).ok()?;
    let used = dcpu32_win_user::pmwin::substitute_strings(source, &mut output, |digit, remaining| {
        let reply = call_local_window(thread, dialog, WM_SUBSTITUTESTRING, usize::from(digit), 0);
        unsafe { text_resource::copy_replacement(reply, remaining) }
    });
    output.truncate(used + 1);
    Some(output)
}

extern "C" fn static_proc(thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize) -> usize {
    match message {
        WM_CREATE => {
            let Some(create) = (unsafe { (second as *const CreateWindow).as_ref() }) else { return 1; };
            let text = if create.text.is_null() { &[][..] }
                else { unsafe { CStr::from_ptr(create.text.cast()) }.to_bytes() };
            usize::from(!store_title(hwnd, text))
        }
        WM_PAINT => frame::paint_control(thread, hwnd, Some(hwnd), false, false),
        WM_SETWINDOWPARAMS | WM_QUERYWINDOWPARAMS => {
            let Some(params) = (unsafe { (first as *mut WindowParams).as_mut() }) else { return 0; };
            usize::from(frame::control_text_params(thread, hwnd, message, params).unwrap_or(false))
        }
        _ => super::def_window_proc(thread, hwnd, message, first, second),
    }
}

extern "C" fn button_proc(thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize) -> usize {
    let space_release = message == WM_CHAR && first & 0x0040 != 0 && second as u16 == u16::from(b' ');
    if (message == WM_BUTTON1UP || space_release) && is_window_enabled(thread, hwnd) != 0 {
        let owner = query_window(thread, hwnd, QW_OWNER, 0);
        let id = query_window_ushort(thread, hwnd, QWS_ID);
        let source = 1 | (u32::from(message == WM_BUTTON1UP) << 16);
        super::super::post_window(thread, owner, WM_COMMAND as u16, u32::from(id), source) as usize
    } else {
        static_proc(thread, hwnd, message, first, second)
    }
}
