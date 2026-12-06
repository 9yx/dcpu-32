use core::{ffi::CStr, ptr, slice};

use dcpu32_win_user::{pmwin::{
    dialog_point, ButtonControlData, CreateWindow, DialogClass, DialogItem, DialogTemplate, FrameCreateData,
    Thread, WindowParams, WindowProc, DESKTOP_WINDOW, DID_CANCEL, DID_ERROR, FID_SYSMENU, HWND_BOTTOM, HWND_DESKTOP, HWND_TOP,
    QW_NEXT, QW_OWNER, QW_PARENT, QW_TOP, WINDOW_CAPACITY, WM_CHAR, WM_COMMAND, WM_INITDLG,
    WM_MATCHMNEMONIC, WM_QUERYDLGCODE, WM_QUERYWINDOWPARAMS, WM_QUIT, WM_SETWINDOWPARAMS,
    WM_SUBSTITUTESTRING, WS_TABSTOP,
}, Point};

use super::{
    button, call_local_window, create_window_with_resources, destroy_window, dispatch_message, enable_window,
    entry_field, enum_dialog_item, frame, is_child, is_window_enabled, is_window_visible, query_focus, query_window,
    query_window_ulong, read_resource_module,
    register_dialog, set_focus, show_window, static_control, store_title, subclass_window, text_buffer,
    text_resource, window_from_id, with_dialog, CLASS_NAME_LIMIT, WM_CREATE,
    WS_VISIBLE,
};

const KC_CHAR: usize = 0x0001;
const KC_VIRTUALKEY: usize = 0x0002;
const KC_KEYUP: usize = 0x0040;
const VK_TAB: u16 = 0x06;
const VK_BACKTAB: u16 = 0x07;
const VK_NEWLINE: u16 = 0x08;
const VK_ESC: u16 = 0x0f;
const VK_LEFT: u16 = 0x15;
const VK_UP: u16 = 0x16;
const VK_RIGHT: u16 = 0x17;
const VK_DOWN: u16 = 0x18;
const VK_ENTER: u16 = 0x1e;
const DLGC_BUTTON: usize = 0x0002;
const DLGC_STATIC: usize = 0x0008;
const DLGC_DEFAULT: usize = 0x0010;
const DLGC_PUSHBUTTON: usize = 0x0020;

pub(super) struct DialogState {
    active: bool,
    result: Option<u16>,
    pub(super) initial_focus: u32,
    default_proc: WindowProc,
    pub(super) message_box: Option<super::message_box::State>,
}

impl DialogState {
    pub(super) fn new(default_proc: WindowProc) -> Self {
        Self { active: false, result: None, initial_focus: 0, default_proc, message_box: None }
    }
}

pub(in crate::pmwin_abi) fn running(thread: &Thread<'_>, hwnd: u32) -> bool {
    thread.window_proc(hwnd).is_some()
        && with_dialog(hwnd, |state| state.active && state.result.is_none()) == Some(true)
}

pub(in crate::pmwin_abi) extern "C" fn dismiss(thread: &mut Thread<'_>, hwnd: u32, result: u16) -> u32 {
    if thread.window_proc(hwnd).is_none() || with_dialog(hwnd, |_| ()).is_none() { return 0; }
    if show_window(thread, hwnd, 0) == 0 { return 0; }
    u32::from(with_dialog(hwnd, |state| state.result = Some(result)).is_some())
}

pub(in crate::pmwin_abi) extern "C" fn process(thread: &mut Thread<'_>, hwnd: u32) -> u16 {
    if thread.window_proc(hwnd).is_none() || super::queue_descriptor(thread).is_none() { return DID_ERROR; }
    let Some((result, focus)) = with_dialog(hwnd, |state| {
        if state.active { return None; }
        state.active = state.result.is_none();
        Some((state.result, state.initial_focus))
    }).flatten() else { return DID_ERROR; };
    if let Some(result) = result { return result; }

    let owner = query_window(thread, hwnd, QW_OWNER, 0);
    let previous_focus = query_focus(thread, HWND_DESKTOP, 0);
    let disable_owner = !matches!(owner, 0 | HWND_DESKTOP | DESKTOP_WINDOW)
        && is_window_enabled(thread, owner) != 0;
    let owner_disabled = disable_owner && enable_window(thread, owner, 0) != 0;
    let result = if !disable_owner || owner_disabled { dispatch_modal(thread, hwnd, focus) } else { DID_ERROR };
    if owner_disabled { enable_window(thread, owner, 1); }
    if focus != 0 && previous_focus != 0 { set_focus(thread, HWND_DESKTOP, previous_focus); }
    with_dialog(hwnd, |state| state.active = false);
    result
}

fn dispatch_modal(thread: &mut Thread<'_>, hwnd: u32, focus: u32) -> u16 {
    use super::super::{post_window, receive, wire};
    let anchor = thread.anchor();
    let filter = if with_dialog(hwnd, |state| state.message_box.is_some()) == Some(true) {
        dcpu32_win_user::pmwin::MSGF_MESSAGEBOX
    } else {
        dcpu32_win_user::pmwin::MSGF_DIALOGBOX
    };
    if running(thread, hwnd) && show_window(thread, hwnd, 1) == 0 { return DID_ERROR; }
    if focus != 0 && running(thread, hwnd) && is_window_enabled(thread, focus) != 0 {
        set_focus(thread, HWND_DESKTOP, focus);
    }
    while running(thread, hwnd) {
        let Some(mut message) = receive(thread, anchor, 0, 0, 0, wire::GET_WITH_SOURCE, true, Some(hwnd)) else {
            break;
        };
        if message.id != WM_QUIT
            && (thread.call_message_filters(&mut message, filter)
                || !running(thread, hwnd))
        {
            continue;
        }
        if message.id == WM_QUIT {
            dismiss(thread, hwnd, DID_CANCEL);
            post_window(thread, message.window, WM_QUIT as u16, message.param1, message.param2);
            return DID_CANCEL;
        }
        dispatch_message(thread, anchor, Some(&message));
    }
    with_dialog(hwnd, |state| state.result).flatten().unwrap_or(DID_ERROR)
}

pub(in crate::pmwin_abi) extern "C" fn dialog_box(
    thread: &mut Thread<'_>, parent: u32, owner: u32, procedure: Option<WindowProc>,
    fd: i32, id: u16, parameters: usize,
) -> u16 {
    let hwnd = load(thread, parent, owner, procedure, fd, id, parameters);
    if hwnd == 0 { return DID_ERROR; }
    let result = process(thread, hwnd);
    destroy_window(thread, hwnd);
    result
}

pub(in crate::pmwin_abi) extern "C" fn def_proc(
    thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize,
) -> usize {
    if message == WM_COMMAND {
        dismiss(thread, hwnd, first as u16);
        return 0;
    }
    if message == WM_CHAR && handle_character(thread, hwnd, first, second) { return 1; }
    let default_proc = with_dialog(hwnd, |state| state.default_proc).unwrap_or(super::def_window_proc);
    default_proc(thread, hwnd, message, first, second)
}

pub(super) fn forward_character(thread: &mut Thread<'_>, source: u32, first: usize, second: usize) -> usize {
    let mut parent = source;
    for _ in 0..WINDOW_CAPACITY {
        parent = query_window(thread, parent, QW_PARENT, 0);
        if matches!(parent, 0 | HWND_DESKTOP | DESKTOP_WINDOW) { break; }
        if with_dialog(parent, |_| ()).is_some() {
            return super::super::send_window(thread, parent, WM_CHAR as u16, first, second);
        }
    }
    super::def_window_proc(thread, source, WM_CHAR, first, second)
}

fn selectable(thread: &Thread<'_>, hwnd: u32) -> bool {
    hwnd != 0 && is_window_visible(thread, hwnd) != 0 && is_window_enabled(thread, hwnd) != 0
}

fn find_dialog_control(
    thread: &mut Thread<'_>, dialog: u32, mut matches: impl FnMut(&mut Thread<'_>, u32) -> bool,
) -> u32 {
    let mut child = query_window(thread, dialog, QW_TOP, 0);
    for _ in 0..WINDOW_CAPACITY {
        if child == 0 { break; }
        // A subclass can change the child list while answering the query.
        let next = query_window(thread, child, QW_NEXT, 0);
        if selectable(thread, child) && matches(thread, child) && is_child(thread, child, dialog) != 0 {
            return child;
        }
        child = next;
    }
    0
}

fn handle_character(thread: &mut Thread<'_>, hwnd: u32, first: usize, second: usize) -> bool {
    use super::super::{post_window, send_window};

    if first & KC_KEYUP != 0 || with_dialog(hwnd, |_| ()).is_none() { return false; }
    let focus = query_focus(thread, HWND_DESKTOP, 0);
    let focus = if is_child(thread, focus, hwnd) != 0 { focus } else { 0 };
    if first & KC_VIRTUALKEY != 0 {
        let vk = (second >> 16) as u16;
        match vk {
            VK_TAB | VK_BACKTAB => {
                let code = u16::from(vk == VK_BACKTAB) + if focus == 0 { 0 } else { 2 };
                let target = enum_dialog_item(thread, hwnd, focus, code, 0);
                return selectable(thread, target) && set_focus(thread, HWND_DESKTOP, target) != 0;
            }
            VK_LEFT | VK_UP | VK_RIGHT | VK_DOWN if focus != 0 => {
                let code = if matches!(vk, VK_LEFT | VK_UP) { 7 } else { 6 };
                let target = enum_dialog_item(thread, hwnd, focus, code, 0);
                if !selectable(thread, target) || set_focus(thread, HWND_DESKTOP, target) == 0 { return false; }
                if focus != target && button::auto_radio_cursor_select(thread, target) {
                    send_window(thread, target, button::BM_CLICK as u16, 1, 0);
                }
                return true;
            }
            VK_ENTER | VK_NEWLINE => {
                let target = if selectable(thread, focus)
                    && send_window(thread, focus, WM_QUERYDLGCODE as u16, 0, 0) & (DLGC_PUSHBUTTON | DLGC_DEFAULT) != 0
                {
                    focus
                } else {
                    find_dialog_control(thread, hwnd, |thread, child| {
                        send_window(thread, child, WM_QUERYDLGCODE as u16, 0, 0) & DLGC_DEFAULT != 0
                    })
                };
                if target == 0 { return false; }
                send_window(thread, target, button::BM_CLICK as u16, 1, 0);
                return true;
            }
            VK_ESC => return post_window(thread, hwnd, WM_COMMAND as u16, u32::from(DID_CANCEL), 1) != 0,
            _ => {}
        }
    }
    if first & KC_CHAR == 0 { return false; }
    let character = usize::from(second as u16);
    let target = find_dialog_control(thread, hwnd, |thread, child| {
        send_window(thread, child, WM_MATCHMNEMONIC as u16, character, 0) != 0
    });
    if target == 0 { return false; }
    let code = send_window(thread, target, WM_QUERYDLGCODE as u16, 0, 0);
    if target == focus && code & DLGC_BUTTON != 0 {
        send_window(thread, target, button::BM_CLICK as u16, 1, 0);
        return true;
    }
    let target = if code & DLGC_STATIC != 0 { enum_dialog_item(thread, hwnd, target, 2, 0) } else { target };
    selectable(thread, target) && set_focus(thread, HWND_DESKTOP, target) != 0
}

pub(in crate::pmwin_abi) unsafe extern "C" fn create(
    thread: &mut Thread<'_>, parent: u32, owner: u32, procedure: Option<WindowProc>,
    bytes: *const u8, size: usize, parameters: usize,
) -> u32 {
    if bytes.is_null() || size > isize::MAX as usize { return 0; }
    let bytes = unsafe { slice::from_raw_parts(bytes, size) };
    let Ok(dialog) = DialogTemplate::parse(bytes) else { return 0; };
    instantiate(thread, parent, owner, procedure, dialog, None, parameters)
}

pub(in crate::pmwin_abi) extern "C" fn load(
    thread: &mut Thread<'_>, parent: u32, owner: u32, procedure: Option<WindowProc>,
    fd: i32, id: u16, parameters: usize,
) -> u32 {
    let Some(module) = read_resource_module(fd) else { return 0; };
    let Ok(Some(dialog)) = DialogTemplate::from_module(&module, id) else { return 0; };
    instantiate(thread, parent, owner, procedure, dialog, Some(&module), parameters)
}

fn instantiate(
    thread: &mut Thread<'_>, parent: u32, owner: u32, procedure: Option<WindowProc>,
    dialog: DialogTemplate<'_>, module: Option<&[u8]>, parameters: usize,
) -> u32 {
    let mut items = dialog.items();
    if items.len() > WINDOW_CAPACITY { return 0; }
    let Some(root) = items.next() else { return 0; };
    let hwnd = create_item(thread, root, parent, owner, 0, module);
    if hwnd == 0 { return 0; }
    if populate(thread, hwnd, root, items, dialog.focus_index, procedure, module, parameters) {
        hwnd
    } else {
        destroy_window(thread, hwnd);
        0
    }
}

fn populate<'a>(
    thread: &mut Thread<'_>, hwnd: u32, root: DialogItem<'_>, items: impl ExactSizeIterator<Item = DialogItem<'a>>,
    focus_index: Option<u16>, procedure: Option<WindowProc>, module: Option<&[u8]>, parameters: usize,
) -> bool {
    let Some(default_proc) = subclass_window(hwnd, Some(procedure.unwrap_or(def_proc))) else {
        return false;
    };
    if !register_dialog(hwnd, default_proc) { return false; }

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
        let child = create_item(thread, item, parent.0, parent.0, hwnd, module);
        if child == 0 { return false; }
        if first_tab == 0 && query_window_ulong(thread, child, -2) & WS_TABSTOP != 0 { first_tab = child; }
        if focus_index.is_some_and(|target| usize::from(target) == index + 1) { focused = child; }
        if item.children != 0 {
            parents[depth] = (child, item.children);
            depth += 1;
        }
    }
    let focus = if focused == 0 { first_tab } else { focused };
    let set_default_focus = call_local_window(thread, hwnd, WM_INITDLG, focus as usize, parameters) == 0;
    let initial_focus = if set_default_focus { focus } else { 0 };
    let Some(dismissed) = with_dialog(hwnd, |state| {
        state.initial_focus = initial_focus;
        state.result.is_some()
    }) else { return false; };
    if !dismissed && root.style & WS_VISIBLE != 0 {
        if show_window(thread, hwnd, 1) == 0 { return false; }
        if initial_focus != 0 && is_window_enabled(thread, initial_focus) != 0 {
            set_focus(thread, HWND_DESKTOP, initial_focus);
        }
    }
    thread.window_proc(hwnd).is_some()
}

fn create_item(
    thread: &mut Thread<'_>, item: DialogItem<'_>, parent: u32, owner: u32, dialog: u32, module: Option<&[u8]>,
) -> u32 {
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
    let button_class = matches!(item.class, DialogClass::System(3) | DialogClass::Named(b"#3"));
    if (width < 0 || height < 0)
        && (!button_class || !button::auto_size_dimensions(item.style, width, height))
    {
        return 0;
    }
    let origin = dialog_point(Point::new(x, y), true);
    let size = dialog_point(Point::new(width, height), true);
    if i16::try_from(origin.x).is_err() || i16::try_from(size.x).is_err() { return 0; }
    let packed_image = matches!(item.class, DialogClass::System(5) | DialogClass::Named(b"#5"))
        && static_control::image_style(item.style) && item.text.starts_with(&[0xff]);
    if packed_image && item.text.len() < 3 { return 0; }
    let text_owner = if packed_image { 0 } else { dialog };
    let Some(text) = item_text(thread, text_owner, item.text) else { return 0; };
    if dialog != 0 && thread.window_proc(dialog).is_none() { return 0; }

    let frame_data;
    let button_data;
    if matches!(item.class, DialogClass::System(6) | DialogClass::Named(b"#6"))
        && item.control_data.is_some_and(|data| data.len() < entry_field::CONTROL_BYTES)
    {
        return 0;
    }
    if matches!(item.class, DialogClass::System(8) | DialogClass::Named(b"#8"))
        && item.control_data.is_some_and(|data| data.len() < super::scrollbar::control_bytes(item.style))
    {
        return 0;
    }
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
    } else if let Some(data) = item.control_data.filter(|_| button_class) {
        if data.len() < button::CONTROL_DATA_BYTES { return 0; }
        let mut data = unsafe { data.as_ptr().cast::<ButtonControlData>().read_unaligned() };
        // Resource bytes cannot supply a live process handle. The image ID is in the title.
        data.image = 0;
        button_data = data;
        ptr::from_ref(&button_data).cast()
    } else {
        item.control_data.map_or(ptr::null(), |data| data.as_ptr().cast())
    };
    let create = CreateWindow {
        presentation: ptr::null(), control, id: u32::from(item.id),
        behind: if dialog == 0 { HWND_TOP } else { HWND_BOTTOM }, owner,
        height: if height == -1 { height } else { size.y },
        width: if width == -1 { width } else { size.x }, y: origin.y, x: origin.x, parent,
        style: if dialog == 0 { item.style & !WS_VISIBLE } else { item.style },
        text: text.as_ptr(), class,
    };
    unsafe { create_window_with_resources(thread, &create, module) }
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

pub(super) fn control_text(thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize) -> usize {
    match message {
        WM_CREATE => {
            let Some(create) = (unsafe { (second as *const CreateWindow).as_ref() }) else { return 1; };
            let text = if create.text.is_null() { &[][..] }
                else { unsafe { CStr::from_ptr(create.text.cast()) }.to_bytes() };
            usize::from(!store_title(hwnd, text))
        }
        WM_SETWINDOWPARAMS | WM_QUERYWINDOWPARAMS => {
            let Some(params) = (unsafe { (first as *mut WindowParams).as_mut() }) else { return 0; };
            usize::from(frame::control_text_params(thread, hwnd, message, params).unwrap_or(false))
        }
        _ => super::def_window_proc(thread, hwnd, message, first, second),
    }
}
