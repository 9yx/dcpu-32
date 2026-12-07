use super::{alloc::{ffi::CString, vec, vec::Vec}, pm_failure};
use core::{ffi::CStr, ptr, sync::atomic::{AtomicU32, Ordering::Relaxed}};

use dcpu32_user::{EIO, PATH_MAX};
use dcpu32_win_user::pmwin::{
    CreateStdWindow, CreateWindow, Message, RectL, Thread, WindowPos, HWND_DESKTOP, HWND_TOP,
    LM_DELETEALL, LM_INSERTITEM, LM_QUERYSELECTION, LM_SELECTITEM, LN_ENTER, LN_SELECT, SWP_ACTIVATE,
    DT_ERASERECT, DT_VCENTER, SWP_MOVE, SWP_NOREDRAW, SWP_SHOW, SWP_SIZE, SWP_ZORDER, WM_CHAR, WM_CLOSE, WM_COMMAND, WM_PAINT, WM_SIZE,
};

use crate::pmwin_abi::QUEUE_API as PM;

pub const CLOSE: u32 = 1;
pub const RESIZE: u32 = 2;
pub const SELECTION: u32 = 4;
pub const PRIMARY: u32 = 10;
const LIST: u32 = 3;
const WM_CONTROL: u32 = 0x30;
const VISIBLE: u32 = 0x8000_0000;
const CLIP_CHILDREN: u32 = 0x2000_0000;
const LABEL_STYLE: u32 = 1 | DT_ERASERECT | DT_VCENTER;
// A single UI thread dispatches the native callbacks. Work is deferred until the
// callback returns so nested WinSendMsg calls cannot alias the application state.
static ACTION: AtomicU32 = AtomicU32::new(0);

pub struct View {
    pub frame: u32,
    pub client: u32,
    list: u32,
    caption: u32,
    entry: u32,
    status: u32,
    buttons: Vec<u32>,
}

impl View {
    pub fn new(thread: &mut Thread<'_>, anchor: u32, title: &CStr, caption: &CStr,
               buttons: &[&CStr], has_entry: bool) -> Result<Self, u32> {
        let class = c"DcpuDesktopUtility".as_ptr().cast();
        if unsafe { (PM.register_class)(thread, anchor, class, Some(client_proc), 4, 0) } == 0 {
            return pm_failure(thread, anchor, b"cannot register client class");
        }
        let mut client = 0;
        let flags = 0x3b;
        let frame = unsafe { (PM.create_std_window)(thread, &CreateStdWindow {
            parent: HWND_DESKTOP, style: CLIP_CHILDREN, flags: &flags, client_class: class,
            title: title.as_ptr().cast(), client_style: CLIP_CHILDREN, module: 0, id: 1, client: &mut client,
        }) };
        if frame == 0 || client == 0 {
            return pm_failure(thread, anchor, b"cannot create main frame");
        }
        let result = (|| {
            let caption = control(thread, client, 0, c"#5", caption, LABEL_STYLE)?;
            let list = control(thread, client, LIST, c"#7", c"", 0x000c)?;
            let entry = if has_entry { control(thread, client, 0, c"#6", c"", 0x000c)? } else { 0 };
            if entry != 0 { (PM.send_window)(thread, entry, 0x0143, PATH_MAX, 0); }
            let status = control(thread, client, 0, c"#5", c"", LABEL_STYLE)?;
            let buttons = buttons.iter().enumerate()
                .map(|(index, text)| control(thread, client, PRIMARY + index as u32, c"#3", text, 0x10))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(Self { frame, client, list, caption, entry, status, buttons })
        })();
        if result.is_err() {
            let _: Result<(), u32> = pm_failure(thread, anchor, b"cannot create client controls");
            (PM.destroy_window)(thread, frame);
        }
        result
    }

    pub fn show(&self, thread: &mut Thread<'_>, anchor: u32, width: i32, height: i32) -> bool {
        let mut desktop = RectL::default();
        (PM.query_window_rect)(thread, HWND_DESKTOP, Some(&mut desktop));
        if (PM.set_window_pos)(thread, &WindowPos {
            window: self.frame, x: (desktop.right - width).max(0) / 2,
            y: (desktop.top - height).max(0) / 2, width, height,
            flags: SWP_MOVE | SWP_SIZE | SWP_NOREDRAW,
            ..WindowPos::default()
        }) == 0 || !self.layout(thread, anchor, false) {
            return false;
        }
        let _ = ACTION.compare_exchange(RESIZE, 0, Relaxed, Relaxed);
        (PM.set_window_pos)(thread, &WindowPos {
            window: self.frame, behind: HWND_TOP, flags: SWP_SHOW | SWP_ZORDER | SWP_ACTIVATE,
            ..WindowPos::default()
        }) != 0 && (PM.invalidate_rect)(thread, self.frame, None, 1) != 0
    }

    pub fn layout(&self, thread: &mut Thread<'_>, anchor: u32, redraw: bool) -> bool {
        let mut rect = RectL::default();
        if (PM.query_window_rect)(thread, self.client, Some(&mut rect)) == 0 { return false; }
        let width = (rect.right - 20).max(1);
        let mut top = rect.top - 10;
        let flags = SWP_MOVE | SWP_SIZE | if redraw { 0 } else { SWP_NOREDRAW };
        let mut positions = Vec::with_capacity(self.buttons.len() + 4);
        let mut place = |window, x, y, width, height| positions.push(WindowPos {
            window, x, y, width, height, flags, ..WindowPos::default()
        });
        place(self.caption, 10, top - 18, width, 18);
        top -= 24;
        if self.entry != 0 {
            place(self.entry, 10, top - 21, width, 21);
            top -= 27;
        }
        let columns = (width / 88).max(1).min(self.buttons.len() as i32);
        let rows = self.buttons.len().div_ceil(columns as usize) as i32;
        let button_width = width / columns;
        for (index, &button) in self.buttons.iter().enumerate() {
            let index = index as i32;
            place(button, 10 + (index % columns) * button_width,
                28 + (rows - 1 - index / columns) * 25, (button_width - 5).max(1), 22);
        }
        let bottom = 33 + rows * 25;
        place(self.list, 10, bottom, width, (top - bottom).max(1));
        place(self.status, 10, 5, width, 18);
        unsafe {
            (PM.set_mult_window_pos)(thread, anchor, positions.as_ptr(), positions.len() as u16) != 0
        }
    }

    pub fn caption(&self, thread: &mut Thread<'_>, bytes: &[u8]) { set_text(thread, self.caption, bytes); }
    pub fn status(&self, thread: &mut Thread<'_>, bytes: &[u8]) { set_text(thread, self.status, bytes); }
    pub fn set_input(&self, thread: &mut Thread<'_>, bytes: &[u8]) { set_text(thread, self.entry, bytes); }
    pub fn input(&self, thread: &mut Thread<'_>) -> Vec<u8> { text(thread, self.entry) }

    pub fn rows(&self, thread: &mut Thread<'_>, labels: impl IntoIterator<Item = impl AsRef<[u8]>>) -> usize {
        (PM.send_window)(thread, self.list, LM_DELETEALL as u16, 0, 0);
        let mut count = 0;
        for label in labels {
            let Ok(label) = CString::new(label.as_ref()) else { break; };
            let index = (PM.send_window)(thread, self.list, LM_INSERTITEM as u16,
                usize::from(u16::MAX), label.as_ptr() as usize) as i16;
            if index < 0 { break; }
            count += 1;
        }
        count
    }

    pub fn selected(&self, thread: &mut Thread<'_>) -> Option<usize> {
        let selection = (PM.send_window)(thread, self.list, LM_QUERYSELECTION as u16,
            usize::from(u16::MAX), 0) as i16;
        usize::try_from(selection).ok()
    }

    pub fn select(&self, thread: &mut Thread<'_>, index: usize) {
        (PM.send_window)(thread, self.list, LM_SELECTITEM as u16, index, 1);
    }
}

impl View {
    pub fn keyboard(&self, thread: &mut Thread<'_>, message: &Message, entry_action: u32) -> bool {
        if message.id != WM_CHAR || message.param1 & 0x42 != 2 { return false; }
        let key = message.param2 >> 16;
        if !matches!(key, 6..=8) { return false; }
        let focus = (PM.query_focus)(thread, HWND_DESKTOP, 0);
        if key == 8 {
            if self.entry == 0 || focus != self.entry { return false; }
            ACTION.store(entry_action, Relaxed);
            return true;
        }
        let controls = [self.entry, self.list].into_iter().chain(self.buttons.iter().copied())
            .filter(|&window| window != 0);
        let target = if key == 7 {
            controls.clone().rev().skip_while(|&window| window != focus).nth(1)
                .or_else(|| controls.last())
        } else {
            controls.clone().skip_while(|&window| window != focus).nth(1)
                .or_else(|| controls.clone().next())
        };
        if let Some(target) = target { (PM.set_focus)(thread, HWND_DESKTOP, target); }
        true
    }
}

pub fn take_action() -> u32 { ACTION.swap(0, Relaxed) }

pub fn text(thread: &mut Thread<'_>, hwnd: u32) -> Vec<u8> {
    let count = (PM.query_window_text_length)(thread, hwnd).max(0);
    let capacity = count.saturating_add(1);
    let mut buffer = vec![0; capacity as usize];
    let copied = unsafe { (PM.query_window_text)(thread, hwnd, capacity, buffer.as_mut_ptr()) };
    buffer.truncate((copied.max(0) as usize).min(buffer.len()));
    if let Some(end) = buffer.iter().position(|&byte| byte == 0) { buffer.truncate(end); }
    buffer
}

fn set_text(thread: &mut Thread<'_>, hwnd: u32, bytes: &[u8]) {
    if let Ok(value) = CString::new(bytes) {
        unsafe { (PM.set_window_text)(thread, hwnd, value.as_ptr().cast()); }
    }
}

fn control(thread: &mut Thread<'_>, parent: u32, id: u32, class: &CStr, text: &CStr, style: u32) -> Result<u32, u32> {
    let hwnd = unsafe { (PM.create_window)(thread, &CreateWindow {
        presentation: ptr::null(), control: ptr::null(), id, behind: HWND_TOP, owner: parent,
        x: 0, y: 0, width: 1, height: 1, style: VISIBLE | style, text: text.as_ptr().cast(),
        class: class.as_ptr().cast(), parent,
    }) };
    if hwnd == 0 { Err(EIO) } else { Ok(hwnd) }
}

extern "C" fn client_proc(thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize) -> usize {
    match message {
        WM_CLOSE => ACTION.store(CLOSE, Relaxed),
        WM_SIZE => { let _ = ACTION.compare_exchange(0, RESIZE, Relaxed, Relaxed); }
        WM_COMMAND => ACTION.store(u32::from(first as u16), Relaxed),
        WM_CONTROL if first as u16 == LIST as u16 && (first >> 16) as u16 == LN_ENTER =>
            ACTION.store(PRIMARY, Relaxed),
        WM_CONTROL if first as u16 == LIST as u16 && (first >> 16) as u16 == LN_SELECT => {
            let _ = ACTION.compare_exchange(0, SELECTION, Relaxed, Relaxed);
        }
        WM_PAINT => paint_background(thread, hwnd),
        _ => return (PM.def_window_proc)(thread, hwnd, message, first, second),
    }
    0
}

fn paint_background(thread: &mut Thread<'_>, hwnd: u32) {
    crate::pmwin_abi::window::paint_opaque(thread, hwnd, |_, ps, damage| {
        (PM.fill_rect)(Some(ps), Some(&damage), -24);
    });
}
