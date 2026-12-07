extern crate alloc;

use core::{cell::UnsafeCell, sync::atomic::{AtomicU32, Ordering}};
use dcpu32_user::{
    close, getpid, open, poll::{poll, PollFd, POLLIN}, process::sched_yield,
    EAGAIN, EINTR, O_CLOEXEC, O_RDWR,
};
use dcpu32_win_user::pmwin::{
    ClassInfo, CreateWindow, Message, Paint, RectL, Thread, WindowPos, WindowProc, WindowState, DESKTOP_WINDOW,
    FC_NOLOSEFOCUS, FC_NOLOSESELECTION, FC_NOSETFOCUS, FC_NOSETSELECTION,
    HWND_BOTTOM, HWND_DESKTOP, HWND_OBJECT, HWND_TOP, OBJECT_WINDOW, SWP_ACTIVATE, SWP_DEACTIVATE, SWP_HIDE, SWP_MOVE, SWP_NOADJUST,
    SWP_MAXIMIZE, SWP_MINIMIZE, SWP_NOREDRAW, SWP_RESTORE, SWP_SHOW, SWP_SIZE, SWP_ZORDER, WM_ADJUSTWINDOWPOS,
    QW_PARENT, WM_ACTIVATE, WM_CALCVALIDRECTS, WM_CREATE, WM_DESTROY, WM_ENABLE, WM_FOCUSCHANGE,
    WM_MOVE, WM_PAINT, WM_SETFOCUS, WM_SETSELECTION, WM_SHOW, WM_SIZE, WM_WINDOWPOSCHANGED,
};
use dcpu32_win_user::Point;

use super::{owner, queue_record, queue_reply, read, wire, write_record};

mod frame;
mod position_call;
mod resize;

pub(super) use frame::owner::transport::receive as receive_window_positions;
pub(super) mod pointer;
pub(super) mod desktop;
pub(super) mod accelerator;
pub(super) mod text_resource;
pub(super) mod dialog;
pub(super) mod entry_field;
pub(super) mod icon_text;
pub(super) mod list_box;
pub(super) mod scrollbar;
pub(super) mod titlebar;
pub(super) mod size_border;
pub(super) mod button;
mod control_bitmap;
pub(super) mod static_control;
pub(super) mod help;
pub(super) mod message_box;
pub(super) mod menu;
pub(super) mod track;
pub(super) use frame::{create_frame_controls, create_std_window, format_frame, get_max_position, procedure as frame_window_proc};

pub(super) extern "C" fn get_min_position(
    thread: &Thread<'_>, hwnd: u32, output: Option<&mut WindowPos>, preferred: Option<&Point>,
) -> u32 {
    let (Some((_, fd)), Some(output)) = (queue_descriptor(thread), output) else { return 0; };
    let request = wire::reserve_icon_position(hwnd, preferred.map(|point| [point.x, point.y]));
    let Some(reply) = super::queue_record::<16>(fd, &request) else { return 0; };
    let [x, y, width, height] = reply.as_chunks::<4>().0 else { unreachable!() };
    output.x = i32::from_le_bytes(*x);
    output.y = i32::from_le_bytes(*y);
    output.width = i32::from_le_bytes(*width);
    output.height = i32::from_le_bytes(*height);
    output.flags |= SWP_MOVE | SWP_SIZE;
    1
}

pub(super) extern "C" fn flash_window(thread: &mut Thread<'_>, hwnd: u32, flash: u32) -> u32 {
    super::send_window(
        thread, hwnd, dcpu32_win_user::pmwin::WM_FLASHWINDOW as u16, usize::from(flash != 0), 0,
    ) as u32
}

const CLASS_NAME_LIMIT: usize = wire::CLASS_NAME_BYTES - 1;
const CLASS_LIMIT: usize = 32;
const CLASS_WINDOW_STYLES: u32 = 0x2000_0000 | 0x1000_0000 | 0x0800_0000 | 0x0400_0000 | 0x0200_0000;
const PRIVATE_OBJECT_CLASS_STYLES: u32 = CLASS_WINDOW_STYLES | 0x0001 | 0x0004 | 0x0008;
const CS_MOVENOTIFY: u32 = 0x0001;
const CS_SIZEREDRAW: u32 = 0x0004;
const WS_VISIBLE: u32 = 0x8000_0000;
const WS_MAXIMIZED: u32 = 0x0080_0000;
const WS_MINIMIZED: u32 = 0x0100_0000;
const PLACEMENT_FLAGS: u32 = SWP_SIZE | SWP_MOVE | SWP_ZORDER;
const CHANGE_FLAGS: u32 = PLACEMENT_FLAGS | SWP_SHOW | SWP_HIDE;
const FRAME_STATE_FLAGS: u32 = SWP_MAXIMIZE | SWP_MINIMIZE | SWP_RESTORE;
const ACTIVATION_FLAGS: u32 = SWP_ACTIVATE | SWP_DEACTIVATE;

struct Class {
    name: [u8; CLASS_NAME_LIMIT],
    len: usize,
    info: ClassInfo,
}

struct WindowProcedure {
    hwnd: u32,
    queue: u32,
    state: WindowState,
    transferred: bool,
    title: Option<dcpu32_user::allocator::Buffer<u8>>,
    accelerator: u32,
    resource_accelerator: u32,
    resource_icon: u32,
    dialog: Option<dialog::DialogState>,
    button: Option<button::State>,
    button_image: Option<button::Image>,
    static_image: Option<static_control::Image>,
    entry_field: Option<entry_field::EntryField>,
    list_box: Option<list_box::State>,
    icon_text: u32,
    scrollbar: Option<scrollbar::ScrollBar>,
    title_highlighted: Option<bool>,
    size_border: Option<size_border::SizeBorder>,
    menu: Option<alloc::vec::Vec<menu::Item>>,
    menu_tracking: Option<menu::tracking::Tracking>,
    menu_owner_callback: bool,
}

struct ProcessWindows {
    process: u32,
    classes: [Option<Class>; CLASS_LIMIT],
    procedures: [Option<WindowProcedure>; dcpu32_win_user::pmwin::WINDOW_CAPACITY],
    pointers: alloc::vec::Vec<(u32, dcpu32_win_user::pmwin::PointerImage)>,
    last_pointer: u32,
    accelerators: alloc::vec::Vec<(u32, dcpu32_user::allocator::Buffer<u8>)>,
    last_accelerator: u32,
}

impl ProcessWindows {
    fn release_frame_resources(&mut self, icon: u32, accelerator: u32) {
        if icon != 0 { self.pointers.retain(|(id, _)| *id != icon); }
        if accelerator != 0 { self.accelerators.retain(|(id, _)| *id != accelerator); }
    }
}

struct WindowRegistry {
    locking_process: AtomicU32,
    table: UnsafeCell<ProcessWindows>,
}

// Each address space owns its table. All access within it holds the PID-tagged lock.
unsafe impl Sync for WindowRegistry {}

static WINDOWS: WindowRegistry = WindowRegistry {
    locking_process: AtomicU32::new(0),
    table: UnsafeCell::new(ProcessWindows {
        process: 0,
        classes: [const { None }; CLASS_LIMIT],
        procedures: [const { None }; dcpu32_win_user::pmwin::WINDOW_CAPACITY],
        pointers: alloc::vec::Vec::new(),
        last_pointer: 0,
        accelerators: alloc::vec::Vec::new(),
        last_accelerator: 0,
    }),
};

impl WindowRegistry {
    fn with_table<T>(&self, action: impl FnOnce(&mut ProcessWindows) -> T) -> Option<T> {
        let process = getpid().ok()?;
        if process == 0 { return None; }
        loop {
            let held = self.locking_process.load(Ordering::Relaxed);
            if held != process {
                // Fork copies memory and can leave the parent's PID in the child's lock.
                if self.locking_process.compare_exchange(held, process, Ordering::Acquire, Ordering::Relaxed).is_ok() {
                    break;
                }
            } else {
                sched_yield().ok()?;
            }
        }
        let table = unsafe { &mut *self.table.get() };
        if table.process != process {
            table.classes = [const { None }; CLASS_LIMIT];
            for entry in &mut table.procedures { *entry = None; }
            table.pointers.clear();
            table.accelerators.clear();
            table.process = process;
        }
        let result = action(table);
        self.locking_process.store(0, Ordering::Release);
        Some(result)
    }
}

pub(super) fn read_resource_module(fd: i32) -> Option<alloc::vec::Vec<u8>> {
    use dcpu32_user::{fstat, pread, stat::{S_IFMT, S_IFREG}};

    let stat = fstat(fd).ok()?;
    let length = usize::try_from(stat.st_size).ok()?;
    if stat.st_mode & S_IFMT != S_IFREG || !(64..=isize::MAX as usize).contains(&length) {
        return None;
    }
    let mut file = alloc::vec::Vec::new();
    file.try_reserve_exact(length).ok()?;
    file.resize(length, 0);
    let mut offset = 0;
    while offset < length {
        match pread(fd, &mut file[offset..], offset as i64) {
            Ok(0) => return None,
            Ok(count) => offset += count,
            Err(EINTR) => continue,
            Err(_) => return None,
        }
    }
    Some(file)
}

unsafe fn class_name<'a>(name: *const u8) -> Option<&'a [u8]> {
    if let Some(name) = system_class_name(name as usize) {
        return Some(name);
    }
    if name.is_null() || (0xffff_0000..=u32::MAX as usize).contains(&(name as usize)) {
        return None;
    }
    for len in 0..=CLASS_NAME_LIMIT {
        if unsafe { name.add(len).read() } == 0 {
            return (len != 0).then(|| unsafe { core::slice::from_raw_parts(name, len) });
        }
    }
    None
}

pub(super) fn registered_window_proc(hwnd: u32) -> Option<WindowProc> {
    WINDOWS.with_table(|table| {
        table.procedures.iter().flatten().find(|entry| entry.hwnd == hwnd).map(|entry| entry.state.proc)
    }).flatten()
}

pub(super) fn registered_window_state(queue: u32, hwnd: u32, position: Option<WindowPos>) -> Option<WindowState> {
    registered_process_window(Some(queue), hwnd, position)
}

fn registered_process_window(queue: Option<u32>, hwnd: u32, position: Option<WindowPos>) -> Option<WindowState> {
    WINDOWS.with_table(|table| {
        let entry = table.procedures.iter_mut().flatten()
            .find(|entry| entry.hwnd == hwnd && queue.is_none_or(|queue| entry.queue == queue))?;
        if let Some(position) = position { entry.state.position = position; }
        Some(entry.state)
    }).flatten()
}

fn transferred_window_proc(hwnd: u32) -> Option<WindowProc> {
    WINDOWS.with_table(|table| {
        table.procedures.iter().flatten().find(|entry| entry.hwnd == hwnd && entry.transferred)
            .map(|entry| entry.state.proc)
    }).flatten()
}

pub(super) extern "C" fn query_window_proc(hwnd: u32) -> Option<WindowProc> {
    registered_window_proc(hwnd)
}

fn remember_window_proc(hwnd: u32, queue: u32, state: WindowState) -> bool {
    WINDOWS.with_table(|table| {
        let Some(slot) = table.procedures.iter_mut().find(|entry| entry.is_none()) else { return false; };
        *slot = Some(WindowProcedure {
            hwnd, queue, state, transferred: false, title: None, accelerator: 0, dialog: None,
            resource_accelerator: 0, resource_icon: 0,
            button: None,
            button_image: None,
            static_image: None,
            entry_field: None,
            list_box: None,
            icon_text: 0,
            scrollbar: None,
            title_highlighted: None,
            size_border: None,
            menu: core::ptr::fn_addr_eq(state.proc, menu::procedure as WindowProc).then(alloc::vec::Vec::new),
            menu_tracking: None,
            menu_owner_callback: false,
        });
        true
    }).unwrap_or(false)
}

fn register_dialog(hwnd: u32, default_proc: WindowProc) -> bool {
    WINDOWS.with_table(|table| {
        let Some(entry) = table.procedures.iter_mut().flatten().find(|entry| entry.hwnd == hwnd) else {
            return false;
        };
        entry.dialog = Some(dialog::DialogState::new(default_proc));
        true
    }).unwrap_or(false)
}

fn with_dialog<T>(hwnd: u32, action: impl FnOnce(&mut dialog::DialogState) -> T) -> Option<T> {
    WINDOWS.with_table(|table| {
        let entry = table.procedures.iter_mut().flatten().find(|entry| entry.hwnd == hwnd)?;
        entry.dialog.as_mut().map(action)
    }).flatten()
}

fn forget_window_proc(hwnd: u32, owned_windows: &mut [u32]) {
    WINDOWS.with_table(|table| {
        let entry = table.procedures.iter_mut()
            .find(|entry| entry.as_ref().is_some_and(|entry| entry.hwnd == hwnd))
            .and_then(Option::take);
        if let Some(handle) = entry.as_ref().and_then(|entry| entry.static_image.as_ref())
            .and_then(static_control::Image::owned_pointer)
        {
            table.pointers.retain(|(id, _)| *id != handle);
        }
        if let Some(entry) = entry {
            table.release_frame_resources(entry.resource_icon, entry.resource_accelerator);
            let menus = entry.menu.iter().flatten().map(|item| item.submenu());
            let children = core::iter::once(entry.icon_text).chain(menus).filter(|&window| window != 0);
            for (slot, child) in owned_windows.iter_mut().filter(|slot| **slot == 0).zip(children) {
                *slot = child;
            }
        }
        for entry in table.procedures.iter_mut().flatten().filter(|entry| entry.icon_text == hwnd) {
            entry.icon_text = 0;
        }
        for items in table.procedures.iter_mut().flatten().filter_map(|entry| entry.menu.as_mut()) {
            for item in items {
                item.forget_submenu(hwnd);
            }
        }
    });
}

pub(super) fn close_queue(queue: u32, fd: i32) -> Result<(), u32> {
    WINDOWS.with_table(|table| {
        for index in 0..table.procedures.len() {
            if table.procedures[index].as_ref().is_some_and(|entry| entry.queue == queue) {
                let entry = table.procedures[index].take().unwrap();
                table.release_frame_resources(entry.resource_icon, entry.resource_accelerator);
            }
        }
    });
    close(fd)
}

pub(super) extern "C" fn subclass_window(hwnd: u32, proc: Option<WindowProc>) -> Option<WindowProc> {
    let proc = proc?;
    WINDOWS.with_table(|table| {
        let entry = table.procedures.iter_mut().flatten().find(|entry| entry.hwnd == hwnd)?;
        Some(core::mem::replace(&mut entry.state.proc, proc))
    }).flatten()
}

pub(super) fn queue_descriptor(thread: &Thread<'_>) -> Option<(u32, i32)> {
    let owner = owner()?;
    let handle = thread.current_queue(owner)?;
    Some((handle, thread.descriptor_by_queue(handle, owner)?))
}

pub(super) extern "C" fn query_desktop_window(thread: &Thread<'_>, anchor: u32, device: u32) -> u32 {
    if thread.valid_anchor(anchor) && device == 0 { DESKTOP_WINDOW } else { 0 }
}

pub(super) extern "C" fn query_object_window(desktop: u32) -> u32 {
    if matches!(desktop, HWND_DESKTOP | DESKTOP_WINDOW) { OBJECT_WINDOW } else { 0 }
}

pub(super) extern "C" fn calc_frame_rect(
    thread: &mut Thread<'_>, hwnd: u32, rect: Option<&mut RectL>, client: u32,
) -> u32 {
    let Some(rect) = rect else { return 0; };
    let hwnd = session_window(hwnd);
    if let Some(proc) = thread.window_proc(hwnd) {
        return u32::from(proc(thread, hwnd, dcpu32_win_user::pmwin::WM_CALCFRAMERECT,
            core::ptr::from_mut(rect) as usize, client as usize) != 0);
    }

    let queue = queue_descriptor(thread);
    let Ok(fd) = open(wire::SEND_PATH, O_RDWR | O_CLOEXEC) else { return 0; };
    let mut request = [0; wire::FRAME_RECT_REQUEST_BYTES];
    let header = wire::window_request_with_value(0, 0, wire::CALC_FRAME_RECT, hwnd, client);
    request[..16].copy_from_slice(&header);
    request[..4].copy_from_slice(&queue.map_or(0, |(queue, _)| queue).to_le_bytes());
    request[16..].copy_from_slice(&encode_frame_rect(*rect));
    let result = write_record(fd, &request).and_then(|()|
        super::await_send_record::<{wire::SEND_RESULT_BYTES + wire::FRAME_RECT_BYTES}>(thread, queue, fd));
    let _ = close(fd);
    let Ok(result) = result else { return 0; };
    let (header, bytes) = result.split_first_chunk::<{wire::SEND_RESULT_BYTES}>().unwrap();
    *rect = decode_frame_rect(bytes.try_into().unwrap());
    u32::from(header[4..] != [0; 4])
}

pub(super) fn receive_calc_frame_rect(
    thread: &mut Thread<'_>, hwnd: u32, queue: (u32, i32), token: u32, client: u32,
) {
    let request = wire::window_relation(wire::READ_FRAME_RECT, 0, token);
    let Some(bytes) = queue_record::<{wire::FRAME_RECT_BYTES}>(queue.1, &request) else {
        let _ = write_record(queue.1, &wire::sent_reply(token, 0));
        return;
    };
    let mut rect = decode_frame_rect(bytes);
    let result = thread.dispatch_sent(hwnd, dcpu32_win_user::pmwin::WM_CALCFRAMERECT,
        core::ptr::from_mut(&mut rect) as usize, client as usize);
    if queue_descriptor(thread) != Some(queue) { return; }
    let mut reply = [0; wire::FRAME_RECT_REPLY_BYTES];
    let header = wire::window_relation(wire::REPLY_FRAME_RECT, result as u32, token);
    reply[..12].copy_from_slice(&header);
    reply[12..].copy_from_slice(&encode_frame_rect(rect));
    let _ = write_record(queue.1, &reply);
}

fn encode_frame_rect(rect: RectL) -> [u8; wire::FRAME_RECT_BYTES] {
    let mut bytes = [0; wire::FRAME_RECT_BYTES];
    for (field, value) in bytes.as_chunks_mut::<4>().0.iter_mut().zip([rect.left, rect.bottom, rect.right, rect.top]) {
        *field = value.to_le_bytes();
    }
    bytes
}

fn decode_frame_rect(bytes: [u8; wire::FRAME_RECT_BYTES]) -> RectL {
    let [l, b, r, t] = *bytes.as_chunks::<4>().0 else { unreachable!() };
    RectL::new(i32::from_le_bytes(l), i32::from_le_bytes(b), i32::from_le_bytes(r), i32::from_le_bytes(t))
}

fn window_query<const N: usize>(thread: &Thread<'_>, request: &[u8]) -> Option<[u8; N]> {
    if let Some((_, fd)) = queue_descriptor(thread) {
        return queue_record(fd, request);
    }
    let fd = open(wire::PATH, O_RDWR | O_CLOEXEC).ok()?;
    let result = queue_record(fd, request);
    let _ = close(fd);
    result
}

fn wait_visibility_change(queue: u32) -> Result<(), u32> {
    let fd = open(wire::SEND_PATH, O_RDWR | O_CLOEXEC)?;
    let result = (|| {
        use dcpu32_user::EIO;

        write_record(fd, &wire::window_relation(wire::WAIT_VIS_REGIONS, 0, queue))?;
        let mut fds = [PollFd { fd, events: POLLIN, revents: 0 }];
        let mut reply = [0; wire::SEND_RESULT_BYTES];
        loop {
            match poll(&mut fds, -1) {
                Err(EINTR) => continue,
                Ok(_) if fds[0].revents & POLLIN != 0 => (),
                Ok(_) => return Err(EIO),
                Err(error) => return Err(error),
            }
            match read(fd, &mut reply) {
                Ok(length) if length == reply.len() => {
                    let errno = u32::from_le_bytes(reply[..4].try_into().unwrap());
                    return if errno == 0 { Ok(()) } else { Err(errno) };
                }
                Ok(_) => return Err(EIO),
                Err(EINTR | EAGAIN) => continue,
                Err(error) => return Err(error),
            }
        }
    })();
    let _ = close(fd);
    result
}

pub(super) fn write_visibility_change(thread: &Thread<'_>, queue: (u32, i32), request: &[u8]) -> Result<(), u32> {
    loop {
        if queue_descriptor(thread) != Some(queue) { return Err(dcpu32_user::EBADF); }
        match write_record(queue.1, request) {
            Err(EAGAIN) => wait_visibility_change(queue.0)?,
            result => return result,
        }
    }
}

fn visibility_change_reply(thread: &Thread<'_>, request: &[u8]) -> u32 {
    let Some(queue) = queue_descriptor(thread) else {
        return window_query(thread, request).map(u32::from_le_bytes).unwrap_or_default();
    };
    if write_visibility_change(thread, queue, request).is_err() { return 0; }
    super::read_record(queue.1).map(u32::from_le_bytes).unwrap_or_default()
}

pub(super) fn session_window(hwnd: u32) -> u32 {
    match hwnd {
        DESKTOP_WINDOW => HWND_DESKTOP,
        OBJECT_WINDOW => HWND_OBJECT,
        _ => hwnd,
    }
}

fn desktop_record<const N: usize>(request: &[u8]) -> Option<[u8; N]> {
    let descriptor = open(wire::SEND_PATH, O_RDWR | O_CLOEXEC).ok()?;
    let result = queue_record::<N>(descriptor, request);
    let _ = close(descriptor);
    let reply = result?;
    (reply[..4] == [0; 4]).then_some(reply)
}

fn desktop_result(request: &[u8]) -> Option<u32> {
    let descriptor = open(wire::SEND_PATH, O_RDWR | O_CLOEXEC).ok()?;
    let result = queue_record::<{wire::SEND_RESULT_BYTES}>(descriptor, request);
    let _ = close(descriptor);
    let [error, value] = *result?.as_chunks::<4>().0 else { unreachable!() };
    (error == [0; 4]).then(|| u32::from_le_bytes(value))
}

pub(super) extern "C" fn query_sys_value(desktop: u32, index: i16) -> i32 {
    let request = wire::window_relation(wire::QUERY_SYS_VALUE, session_window(desktop), i32::from(index) as u32);
    desktop_result(&request).unwrap_or_default() as i32
}

pub(super) extern "C" fn show_pointer(desktop: u32, show: u32) -> u32 {
    let request = wire::window_relation(wire::SHOW_POINTER, session_window(desktop), u32::from(show != 0));
    desktop_result(&request).unwrap_or_default()
}

pub(super) extern "C" fn create_cursor(
    thread: &Thread<'_>, hwnd: u32, position: &Point, size: &Point, flags: u32, clip: Option<&RectL>,
) -> u32 {
    let Some((_, fd)) = queue_descriptor(thread) else { return 0; };
    let rect = clip.copied().unwrap_or_default();
    let mut record = [0; wire::CREATE_CURSOR_BYTES];
    for (field, value) in record.as_chunks_mut::<4>().0.iter_mut().zip([
        wire::CREATE_CURSOR, session_window(hwnd), position.x as u32, position.y as u32, size.x as u32, size.y as u32,
        flags, u32::from(clip.is_some()), rect.left as u32, rect.bottom as u32, rect.right as u32, rect.top as u32,
    ]) {
        *field = value.to_le_bytes();
    }
    u32::from(write_record(fd, &record).is_ok())
}

pub(super) extern "C" fn destroy_cursor(thread: &Thread<'_>, hwnd: u32) -> u32 {
    let Some((_, fd)) = queue_descriptor(thread) else { return 0; };
    let request = wire::window_request(0, 0, wire::DESTROY_CURSOR, session_window(hwnd));
    u32::from(write_record(fd, &request).is_ok())
}

pub(super) extern "C" fn show_cursor(thread: &Thread<'_>, hwnd: u32, show: u32) -> u32 {
    let Some((_, fd)) = queue_descriptor(thread) else { return 0; };
    let request = wire::window_request(u16::from(show != 0), 0, wire::SHOW_CURSOR, session_window(hwnd));
    u32::from(write_record(fd, &request).is_ok())
}

pub(super) extern "C" fn query_cursor(desktop: u32, output: Option<&mut dcpu32_win_user::pmwin::CursorInfo>) -> u32 {
    let Some(output) = output else { return 0; };
    let Ok(fd) = open(wire::PATH, O_RDWR | O_CLOEXEC) else { return 0; };
    let request = wire::window_request(0, 0, wire::QUERY_CURSOR, session_window(desktop));
    let reply = queue_record::<{wire::CURSOR_INFO_BYTES}>(fd, &request);
    let _ = close(fd);
    let Some(reply) = reply else { return 0; };
    let [window, x, y, w, h, flags, l, b, r, t] = *reply.as_chunks::<4>().0 else { unreachable!() };
    *output = dcpu32_win_user::pmwin::CursorInfo {
        window: public_window(u32::from_le_bytes(window)),
        position: Point::new(i32::from_le_bytes(x), i32::from_le_bytes(y)),
        size: Point::new(i32::from_le_bytes(w), i32::from_le_bytes(h)),
        flags: u32::from_le_bytes(flags),
        clip: RectL::new(i32::from_le_bytes(l), i32::from_le_bytes(b), i32::from_le_bytes(r), i32::from_le_bytes(t)),
    };
    1
}

pub(super) extern "C" fn set_sys_value(desktop: u32, index: i16, value: i32) -> u32 {
    let mut request = [0; 16];
    request[..12].copy_from_slice(&wire::window_relation(wire::SET_SYS_VALUE, session_window(desktop), i32::from(index) as u32));
    request[12..].copy_from_slice(&value.to_le_bytes());
    desktop_result(&request).unwrap_or_default()
}

pub(super) extern "C" fn alarm(desktop: u32, style: u16) -> u32 {
    let request = wire::window_relation(wire::DESKTOP_ALARM, session_window(desktop), u32::from(style));
    desktop_result(&request).unwrap_or_default()
}

pub(super) extern "C" fn get_key_state(thread: &Thread<'_>, desktop: u32, key: i16) -> i16 {
    let request = wire::window_relation(wire::GET_KEY_STATE, session_window(desktop), u32::from(key as u8));
    window_query(thread, &request).map(u32::from_le_bytes).unwrap_or_default() as i16
}

pub(super) extern "C" fn set_keyboard_state_table(
    thread: &Thread<'_>, desktop: u32, table: Option<&mut [u8; wire::KEY_STATE_BYTES]>, set: u32,
) -> u32 {
    let (Some((_, fd)), Some(table)) = (queue_descriptor(thread), table) else { return 0; };
    let desktop = session_window(desktop);
    if set == 0 {
        let request = wire::window_relation(wire::QUERY_KEY_STATE_TABLE, desktop, 0);
        let Some(states) = queue_record(fd, &request) else { return 0; };
        *table = states;
        return 1;
    }
    let mut request = [0; 12 + wire::KEY_STATE_BYTES];
    request[..12].copy_from_slice(&wire::window_relation(wire::SET_KEY_STATE_TABLE, desktop, 0));
    request[12..].copy_from_slice(table);
    queue_reply(fd, &request).unwrap_or_default()
}

pub(super) extern "C" fn get_phys_key_state(desktop: u32, scan: i16) -> i16 {
    let request = wire::window_relation(wire::GET_PHYS_KEY_STATE, session_window(desktop), i32::from(scan) as u32);
    desktop_result(&request).unwrap_or_default() as i16
}

fn physical_input(thread: &Thread<'_>, desktop: u32, operation: u32) -> u32 {
    let desktop = session_window(desktop);
    if desktop != HWND_DESKTOP {
        thread.record_error(0x0008_1001, &[c"Physical input requires a desktop window."]);
        return 0;
    }
    let request = wire::window_relation(wire::PHYSICAL_INPUT, desktop, operation);
    window_query(thread, &request).map(u32::from_le_bytes).unwrap_or_default()
}

pub(super) extern "C" fn enable_phys_input(thread: &Thread<'_>, desktop: u32, enable: u32) -> u32 {
    let operation = if enable == 0 { wire::PHYS_INPUT_DISABLE } else { wire::PHYS_INPUT_ENABLE };
    physical_input(thread, desktop, operation)
}

pub(super) extern "C" fn is_phys_input_enabled(thread: &Thread<'_>, desktop: u32) -> u32 {
    physical_input(thread, desktop, wire::PHYS_INPUT_QUERY)
}

pub(super) extern "C" fn query_sys_color(desktop: u32, index: i32, _reserved: i32) -> i32 {
    let request = wire::window_relation(wire::QUERY_SYS_COLOR, session_window(desktop), index as u32);
    desktop_result(&request).unwrap_or(u32::MAX) as i32
}

pub(super) fn system_colors() -> Option<[u32; wire::SYSTEM_COLOR_COUNT]> {
    let descriptor = open(wire::SEND_PATH, O_RDWR | O_CLOEXEC).ok()?;
    let request = wire::window_relation(wire::SYS_COLORS_SNAPSHOT, HWND_DESKTOP, 0);
    let response = queue_record::<{wire::SEND_RESULT_BYTES + wire::SYSTEM_COLOR_BYTES}>(descriptor, &request);
    let _ = close(descriptor);
    let response = response?;
    if response[..8] != [0; 8] { return None; }
    let colors = response[8..].as_chunks::<4>().0;
    Some(core::array::from_fn(|i| u32::from_le_bytes(colors[i])))
}

pub(super) unsafe extern "C" fn set_sys_colors(
    thread: &mut Thread<'_>, desktop: u32, options: u32, format: u32,
    first: i32, count: usize, colors: *const i32,
) -> u32 {
    if count > isize::MAX as usize / core::mem::size_of::<i32>() || count != 0 && colors.is_null() {
        return 0;
    }
    let colors = if count == 0 { &[][..] } else { unsafe { core::slice::from_raw_parts(colors, count) } };
    let queue = queue_descriptor(thread);
    let source = queue.map_or(0, |(queue, _)| queue);
    let mut request = [0xff; wire::SET_SYS_COLORS_BYTES];
    request[..12].copy_from_slice(&wire::window_relation(wire::SET_SYS_COLORS, session_window(desktop), source));
    if let Some(update) = wire::SystemColorChange::parse(options, format, first, colors) {
        update.write((&mut request[12..]).try_into().unwrap());
    }
    let Ok(descriptor) = open(wire::SEND_PATH, O_RDWR | O_CLOEXEC) else { return 0; };
    let result = write_record(descriptor, &request)
        .and_then(|()| super::await_send(thread, queue, descriptor));
    let _ = close(descriptor);
    result.unwrap_or_default()
}

fn public_window(hwnd: u32) -> u32 {
    match hwnd {
        HWND_DESKTOP => DESKTOP_WINDOW,
        HWND_OBJECT => OBJECT_WINDOW,
        _ => hwnd,
    }
}

pub(super) extern "C" fn is_window(thread: &Thread<'_>, _anchor: u32, hwnd: u32) -> u32 {
    let request = wire::window_request(0, 0, wire::IS_WINDOW, session_window(hwnd));
    window_query(thread, &request).map(u32::from_le_bytes).unwrap_or_default()
}

pub(super) extern "C" fn is_child(thread: &Thread<'_>, hwnd: u32, parent: u32) -> u32 {
    let request = wire::window_relation(wire::IS_CHILD, session_window(hwnd), session_window(parent));
    window_query(thread, &request).map(u32::from_le_bytes).unwrap_or_default()
}

pub(super) extern "C" fn window_from_point(
    thread: &mut Thread<'_>, hwnd: u32, point: Option<&Point>, descendants: u32, lock: u32,
) -> u32 {
    let Some(point) = point else { return 0; };
    let root = session_window(hwnd);
    let point = [point.x, point.y];
    if descendants == 0 {
        let request = wire::window_from_point(root, point, false, lock != 0);
        return public_window(window_query(thread, &request).map(u32::from_le_bytes).unwrap_or_default());
    }

    let mut rejected = [0; wire::POINT_HIT_LIMIT];
    let mut buffer = [0; wire::POINT_HIT_HEADER + 4 * wire::POINT_HIT_LIMIT];
    for rejected_count in 0..rejected.len() {
        let request = wire::point_hit_candidate(root, point, lock != 0, &rejected[..rejected_count], &mut buffer);
        let Some(reply) = window_query::<16>(thread, request) else { return 0; };
        let [candidate, hit_test, x, y] = <[[u8; 4]; 4]>::try_from(reply.as_chunks::<4>().0).unwrap().map(u32::from_le_bytes);
        if candidate == 0 { return 0; }
        let coords = u32::from(x as u16) | (u32::from(y as u16) << 16);
        if hit_test == 0 { return public_window(candidate); }
        let accepted = evaluate_hit_test(thread, candidate, coords)
            .is_some_and(|result| result as i32 != wire::HT_TRANSPARENT);
        if accepted && (lock == 0 && is_window(thread, 0, candidate) != 0 || lock != 0 && lock_window(thread, candidate, 1) != 0) {
            return public_window(candidate);
        }
        rejected[rejected_count] = candidate;
    }
    0
}

fn evaluate_hit_test(thread: &mut Thread<'_>, window: u32, coords: u32) -> Option<u32> {
    if let Some(proc) = thread.window_proc(window) {
        return Some(proc(thread, window, wire::WM_HITTEST, coords as usize, 0) as u32);
    }
    let (mut owner, mut tid) = (0, 0);
    if query_window_process(thread, window, Some(&mut owner), Some(&mut tid)) == 0 { return None; }
    if getpid() == Ok(owner) && dcpu32_user::pthread::thread_self() == tid {
        let proc = query_window_proc(window)?;
        return Some(proc(thread, window, wire::WM_HITTEST, coords as usize, 0) as u32);
    }
    let queue = queue_descriptor(thread);
    let source = queue.map_or(0, |(queue, _)| queue);
    let fd = open(wire::SEND_PATH, O_RDWR | O_CLOEXEC).ok()?;
    let request = wire::send_message(source, window, wire::WM_HITTEST as u16, coords, 0);
    let result = write_record(fd, &request).and_then(|()| super::await_send(thread, queue, fd));
    let _ = close(fd);
    result.ok()
}

pub(super) extern "C" fn lock_window(thread: &Thread<'_>, hwnd: u32, acquire: u32) -> u32 {
    let request = wire::window_request(u16::from(acquire != 0), 0, wire::LOCK_WINDOW, session_window(hwnd));
    public_window(window_query(thread, &request).map(u32::from_le_bytes).unwrap_or_default())
}

pub(super) extern "C" fn open_window_dc(
    hwnd: u32, dc: Option<&dcpu32_gpi::device::NativeDc<'_>>,
) -> *const () {
    let Some(dc) = dc else { return core::ptr::null(); };
    crate::gpi_window_dc::open_window_device(session_window(hwnd), dc)
        .map_or(core::ptr::null(), |()| dc.handle())
}

pub(super) extern "C" fn query_window_dc(thread: &Thread<'_>, hwnd: u32) -> *const () {
    let request = wire::window_request(0, 0, wire::QUERY_WINDOW_DC, session_window(hwnd));
    let handle = window_query(thread, &request).map(u32::from_le_bytes).unwrap_or_default();
    core::ptr::without_provenance(handle as usize)
}

pub(super) extern "C" fn window_from_dc(thread: &Thread<'_>, dc: *const ()) -> u32 {
    let Ok(handle) = u32::try_from(dc.addr()) else { return 0; };
    let request = wire::window_request(0, 0, wire::WINDOW_FROM_DC, handle);
    public_window(window_query(thread, &request).map(u32::from_le_bytes).unwrap_or_default())
}

pub(super) extern "C" fn get_ps(
    hwnd: u32, slot: Option<&mut dcpu32_gpi::device::CachedWindowPs<'_>>,
) -> *mut () {
    cached_ps(hwnd, None, slot)
}

pub(super) extern "C" fn get_screen_ps(
    desktop: u32, slot: Option<&mut dcpu32_gpi::device::CachedWindowPs<'_>>,
) -> *mut () {
    if session_window(desktop) != HWND_DESKTOP { return core::ptr::null_mut(); }
    cached_ps(desktop, Some(0), slot)
}

pub(super) extern "C" fn get_clip_ps(
    hwnd: u32, _clip_window: u32, flags: u32, slot: Option<&mut dcpu32_gpi::device::CachedWindowPs<'_>>,
) -> *mut () {
    // OS/2 4.99 uses the target window as the Z-order reference.
    cached_ps(hwnd, Some(flags), slot)
}

fn cached_ps(
    hwnd: u32, flags: Option<u32>, slot: Option<&mut dcpu32_gpi::device::CachedWindowPs<'_>>,
) -> *mut () {
    let Some(slot) = slot else { return core::ptr::null_mut(); };
    let Some(colors) = system_colors() else { return core::ptr::null_mut(); };
    let Ok(ps) = crate::gpi_window_dc::open_cached_ps(session_window(hwnd), flags, slot) else {
        return core::ptr::null_mut();
    };
    ps.set_system_colors(colors);
    core::ptr::from_mut(ps).cast()
}

pub(super) extern "C" fn release_ps(
    hps: *const (), slot: Option<&mut dcpu32_gpi::device::CachedWindowPs<'_>>,
) -> u32 {
    u32::from(slot.is_some_and(|slot| slot.release(hps)))
}

pub(super) extern "C" fn query_window_lock_count(thread: &Thread<'_>, hwnd: u32) -> u32 {
    let request = wire::window_request(0, 0, wire::QUERY_LOCK_COUNT, session_window(hwnd));
    window_query(thread, &request).map(u32::from_le_bytes).unwrap_or_default()
}

pub(super) extern "C" fn query_window(thread: &Thread<'_>, hwnd: u32, relation: u16, lock: u32) -> u32 {
    let request = wire::window_request(relation, u16::from(lock != 0), wire::QUERY_WINDOW, session_window(hwnd));
    public_window(window_query(thread, &request).map(u32::from_le_bytes).unwrap_or_default())
}

/// # Safety
/// Output must hold at least capacity bytes, or a full class name plus NUL when capacity is zero.
pub(super) unsafe extern "C" fn query_class_name(
    thread: &Thread<'_>, hwnd: u32, capacity: i16, output: *mut u8,
) -> u32 {
    if output.is_null() || capacity < 0 { return 0; }
    let request = wire::window_request(0, 0, wire::QUERY_CLASS_NAME, session_window(hwnd));
    let Some(reply) = window_query::<{ wire::CLASS_NAME_BYTES }>(thread, &request) else { return 0; };
    let Some(len) = reply.iter().position(|&byte| byte == 0) else { return 0; };
    let len = if capacity == 0 { len } else { len.min(capacity as usize - 1) };
    unsafe {
        core::ptr::copy_nonoverlapping(reply.as_ptr(), output, len);
        output.add(len).write(0);
    }
    len as u32
}

pub(super) extern "C" fn query_window_process(
    thread: &Thread<'_>, hwnd: u32, process: Option<&mut u32>, task: Option<&mut u32>,
) -> u32 {
    let request = wire::window_request(0, 0, wire::QUERY_WINDOW_PROCESS, session_window(hwnd));
    let Some(reply) = window_query::<8>(thread, &request) else { return 0; };
    let [pid, tid] = reply.as_chunks::<4>().0 else { unreachable!() };
    if let Some(process) = process { *process = u32::from_le_bytes(*pid); }
    if let Some(task) = task { *task = u32::from_le_bytes(*tid); }
    1
}

pub(super) extern "C" fn set_parent(thread: &Thread<'_>, hwnd: u32, parent: u32, redraw: u32) -> u32 {
    let request = wire::window_request_with_value(
        u16::from(redraw != 0), 0, wire::SET_WINDOW_PARENT, session_window(hwnd), session_window(parent),
    );
    visibility_change_reply(thread, &request)
}

pub(super) extern "C" fn set_owner(thread: &Thread<'_>, hwnd: u32, owner: u32) -> u32 {
    let request = wire::window_relation(wire::SET_WINDOW_OWNER, session_window(hwnd), session_window(owner));
    window_query(thread, &request).map(u32::from_le_bytes).unwrap_or_default()
}

pub(super) extern "C" fn enum_dialog_item(thread: &Thread<'_>, dialog: u32, child: u32, code: u16, lock: u32) -> u32 {
    let request = wire::window_request_with_value(
        code, u16::from(lock != 0), wire::ENUM_DIALOG_ITEM, session_window(dialog), session_window(child),
    );
    window_query(thread, &request).map(u32::from_le_bytes).unwrap_or_default()
}

pub(super) extern "C" fn window_from_id(thread: &Thread<'_>, parent: u32, id: u16) -> u32 {
    let request = wire::window_request(id, 0, wire::WINDOW_FROM_ID, session_window(parent));
    window_query(thread, &request).map(u32::from_le_bytes).unwrap_or_default()
}

/// # Safety
/// For a nonempty ID range, output must point to a writable HWND per ID.
pub(super) unsafe extern "C" fn mult_window_from_ids(
    thread: &Thread<'_>, parent: u32, output: *mut u32, first: u16, last: u16,
) -> u32 {
    let Some(span) = last.checked_sub(first) else { return 0; };
    if output.is_null() { return 0; }
    let request = wire::window_request(first, last, wire::WINDOWS_FROM_IDS, session_window(parent));
    let Some(reply) = window_query::<{ wire::CHILD_IDS_BYTES }>(thread, &request) else { return 0; };
    let (header, records) = reply.split_first_chunk::<4>().unwrap();
    let count = u32::from_le_bytes(*header);
    let Some(records) = records.as_chunks::<8>().0.get(..count as usize) else { return 0; };
    let word = |record: &[u8]| u32::from_le_bytes(record.try_into().unwrap());
    if records.iter().any(|record| !(u32::from(first)..=u32::from(last)).contains(&word(&record[..4]))) {
        return 0;
    }
    let output = unsafe { core::slice::from_raw_parts_mut(output, usize::from(span) + 1) };
    output.fill(0);
    for record in records {
        output[(word(&record[..4]) - u32::from(first)) as usize] = word(&record[4..]);
    }
    count
}

fn query_window_data(thread: &Thread<'_>, hwnd: u32, index: i16, bytes: u16) -> Option<u32> {
    let request = wire::window_request(index as u16, bytes, wire::QUERY_WINDOW_DATA, session_window(hwnd));
    window_query(thread, &request).map(u32::from_le_bytes)
}

fn set_window_data(thread: &Thread<'_>, hwnd: u32, index: i16, bytes: u16, value: u32) -> u32 {
    let request = wire::window_request_with_value(index as u16, bytes, wire::SET_WINDOW_DATA, session_window(hwnd), value);
    if index == -2 && bytes == 4 { return visibility_change_reply(thread, &request); }
    if index == -4 && bytes == 4 { return rebind_window_queue(thread, hwnd, value, u32::MAX, &request); }
    window_query(thread, &request).map(u32::from_le_bytes).unwrap_or_default()
}

pub(super) extern "C" fn set_window_ushort(thread: &Thread<'_>, hwnd: u32, index: i16, value: u16) -> u32 {
    set_window_data(thread, hwnd, index, 2, u32::from(value))
}

pub(super) extern "C" fn query_window_ushort(thread: &Thread<'_>, hwnd: u32, index: i16) -> u16 {
    query_window_data(thread, hwnd, index, 2).unwrap_or_default() as u16
}

pub(super) extern "C" fn set_window_ulong(thread: &Thread<'_>, hwnd: u32, index: i16, value: u32) -> u32 {
    set_window_data(thread, hwnd, index, 4, value)
}

pub(super) extern "C" fn query_window_ulong(thread: &Thread<'_>, hwnd: u32, index: i16) -> u32 {
    query_window_data(thread, hwnd, index, 4).unwrap_or_default()
}

pub(super) extern "C" fn set_window_bits(thread: &Thread<'_>, hwnd: u32, index: i16, value: u32, mask: u32) -> u32 {
    let mut request = [0; 20];
    request[..16].copy_from_slice(&wire::window_request_with_value(
        index as u16, 0, wire::SET_WINDOW_BITS, session_window(hwnd), value,
    ));
    request[16..].copy_from_slice(&mask.to_le_bytes());
    if index == -2 { return visibility_change_reply(thread, &request); }
    if index == -4 { return rebind_window_queue(thread, hwnd, value, mask, &request); }
    window_query(thread, &request).map(u32::from_le_bytes).unwrap_or_default()
}

fn rebind_window_queue(thread: &Thread<'_>, hwnd: u32, value: u32, mask: u32, request: &[u8]) -> u32 {
    let Some((_, fd)) = queue_descriptor(thread) else { return 0; };
    WINDOWS.with_table(|table| {
        let Some(entry) = table.procedures.iter_mut().flatten().find(|entry| entry.hwnd == hwnd) else {
            return 0;
        };
        if queue_reply(fd, request) != Some(1) { return 0; }
        let target = (entry.queue & !mask) | (value & mask);
        entry.transferred |= entry.queue != target;
        entry.queue = target;
        1
    }).unwrap_or(0)
}

fn current_window_position(thread: &Thread<'_>, hwnd: u32) -> Option<WindowPos> {
    read_applied_position(thread, thread.window_position(hwnd)?)
}

fn read_applied_position(thread: &Thread<'_>, mut position: WindowPos) -> Option<WindowPos> {
    let request = wire::window_request(0, 0, wire::QUERY_APPLIED_PLACEMENT, position.window);
    let reply = window_query::<{wire::APPLIED_PLACEMENT_BYTES}>(thread, &request)?;
    let [style, x, y, width, height] = reply.as_chunks::<4>().0 else { unreachable!() };
    let flags = placement_flags(u32::from_le_bytes(*style));
    position.flags = (position.flags & !(SWP_SHOW | SWP_HIDE | FRAME_STATE_FLAGS)) | flags;
    if flags & SWP_MINIMIZE != 0 {
        [position.x, position.y, position.width, position.height] = [*x, *y, *width, *height].map(i32::from_le_bytes);
    }
    Some(position)
}

fn placement_flags(style: u32) -> u32 {
    let visibility = if style & WS_VISIBLE != 0 { SWP_SHOW } else { SWP_HIDE };
    let state = match style & (WS_MAXIMIZED | WS_MINIMIZED) {
        WS_MAXIMIZED => SWP_MAXIMIZE,
        WS_MINIMIZED => SWP_MINIMIZE,
        _ => SWP_RESTORE,
    };
    visibility | state
}

fn query_placement(thread: &Thread<'_>, hwnd: u32) -> Option<WindowPos> {
    let request = wire::window_request(1, 0, wire::QUERY_APPLIED_PLACEMENT, session_window(hwnd));
    let reply = window_query::<{wire::WINDOW_PLACEMENT_BYTES}>(thread, &request)?;
    let [style, x, y, width, height, behind] = reply.as_chunks::<4>().0 else { unreachable!() };
    Some(WindowPos {
        flags: PLACEMENT_FLAGS | placement_flags(u32::from_le_bytes(*style)),
        x: i32::from_le_bytes(*x), y: i32::from_le_bytes(*y),
        width: i32::from_le_bytes(*width), height: i32::from_le_bytes(*height),
        behind: u32::from_le_bytes(*behind), window: hwnd, reserved: [0; 2],
    })
}

fn enum_request(thread: &Thread<'_>, operation: u32, handle: u32) -> u32 {
    let request = wire::window_request(0, 0, operation, handle);
    window_query(thread, &request).map(u32::from_le_bytes).unwrap_or_default()
}

pub(super) extern "C" fn begin_enum_windows(thread: &Thread<'_>, parent: u32) -> u32 {
    let parent = if parent == 0 { HWND_DESKTOP } else { session_window(parent) };
    enum_request(thread, wire::BEGIN_WINDOW_ENUM, parent)
}

pub(super) extern "C" fn get_next_window(thread: &Thread<'_>, enumeration: u32) -> u32 {
    enum_request(thread, wire::NEXT_WINDOW_ENUM, enumeration)
}

pub(super) extern "C" fn end_enum_windows(thread: &Thread<'_>, enumeration: u32) -> u32 {
    enum_request(thread, wire::END_WINDOW_ENUM, enumeration)
}

/// # Safety
/// For nonzero count, points must refer to that many writable POINTL values.
pub(super) unsafe extern "C" fn map_window_points(
    thread: &Thread<'_>, from: u32, to: u32, points: *mut Point, count: i32,
) -> u32 {
    if !(0..=i32::from(i16::MAX)).contains(&count) || (count != 0 && points.is_null()) {
        return 0;
    }
    let screen = |hwnd| if hwnd == 0 { HWND_DESKTOP } else { session_window(hwnd) };
    let request = wire::window_relation(wire::MAP_OFFSET, screen(from), screen(to));
    let Some(reply) = window_query::<8>(thread, &request) else { return 0; };
    let [x, y] = reply.as_chunks::<4>().0 else { unreachable!() };
    let dx = i32::from_le_bytes(*x) as i16;
    let dy = i32::from_le_bytes(*y) as i16;
    if count != 0 {
        for point in unsafe { core::slice::from_raw_parts_mut(points, count as usize) } {
            point.x = i32::from((point.x as i16).wrapping_add(dx));
            point.y = i32::from((point.y as i16).wrapping_add(dy));
        }
    }
    1
}

pub(super) unsafe extern "C" fn register_class(
    thread: &Thread<'_>, anchor: u32, name: *const u8, proc: Option<WindowProc>, style: u32, window_data: u32,
) -> u32 {
    if !thread.valid_anchor(anchor) || style & !PRIVATE_OBJECT_CLASS_STYLES != 0 || window_data > u32::from(u16::MAX) {
        return 0;
    }
    let Some(name) = (unsafe { class_name(name) }) else { return 0; };
    if matches!(name, b"#1" | b"#3" | b"#5" | b"#6" | b"#7" | b"#8" | b"#9" | b"#10")
        || name == icon_text::CLASS_NAME { return 0; }
    u32::from(WINDOWS.with_table(|table| {
        let classes = &mut table.classes;
        if classes.iter().flatten().any(|class| &class.name[..class.len] == name) {
            return false;
        }
        let Some(slot) = classes.iter_mut().find(|class| class.is_none()) else { return false; };
        let mut bytes = [0; CLASS_NAME_LIMIT];
        bytes[..name.len()].copy_from_slice(name);
        let info = ClassInfo { proc: Some(proc.unwrap_or(def_window_proc)), style, window_data };
        *slot = Some(Class { name: bytes, len: name.len(), info });
        true
    }).unwrap_or(false))
}

fn system_class_name(class: usize) -> Option<&'static [u8]> {
    match class {
        0xffff_0001 => Some(frame::CLASS_NAME),
        0xffff_0003 => Some(b"#3"),
        0xffff_0004 => Some(menu::CLASS_NAME),
        0xffff_0005 => Some(b"#5"),
        0xffff_0006 => Some(b"#6"),
        dcpu32_win_user::pmwin::WC_LISTBOX => Some(b"#7"),
        0xffff_0008 => Some(b"#8"),
        0xffff_0009 => Some(b"#9"),
        0xffff_000a => Some(b"#10"),
        dcpu32_win_user::pmwin::WC_ICONTEXT => Some(icon_text::CLASS_NAME),
        _ => None,
    }
}

fn private_class(name: &[u8]) -> Option<ClassInfo> {
    WINDOWS.with_table(|table| {
        let classes = &mut table.classes;
        classes.iter().flatten().find(|class| &class.name[..class.len] == name).map(|class| class.info)
    }).flatten()
}

fn window_class(name: &[u8]) -> Option<ClassInfo> {
    match name {
        b"#1" => return Some(frame::CLASS),
        b"#3" => return Some(button::CLASS),
        b"#4" => return Some(menu::CLASS),
        b"#5" => return Some(static_control::CLASS),
        b"#6" => return Some(entry_field::CLASS),
        b"#7" => return Some(list_box::CLASS),
        b"#8" => return Some(scrollbar::CLASS),
        b"#9" => return Some(titlebar::CLASS),
        b"#10" => return Some(size_border::CLASS),
        icon_text::CLASS_NAME => return Some(icon_text::CLASS),
        _ => (),
    }
    private_class(name)
}

pub(super) unsafe extern "C" fn query_class_info(
    thread: &Thread<'_>, anchor: u32, name: *const u8, output: Option<&mut ClassInfo>,
) -> u32 {
    if !thread.valid_anchor(anchor) { return 0; }
    let (Some(name), Some(output)) = (unsafe { class_name(name) }, output) else { return 0; };
    let Some(info) = window_class(name) else { return 0; };
    *output = info;
    1
}

/// The non-null text pointer must address a readable NUL-terminated string.
pub(super) unsafe extern "C" fn set_window_text(thread: &mut Thread<'_>, hwnd: u32, text: *const u8) -> u32 {
    let hwnd = session_window(hwnd);
    let bytes = if text.is_null() {
        &[][..]
    } else {
        unsafe { core::ffi::CStr::from_ptr(text.cast()) }.to_bytes()
    };
    let Ok(length) = u16::try_from(bytes.len()) else { return 0; };
    if thread.window_proc(hwnd).is_some() {
        return set_text_params(thread, hwnd, text.cast_mut(), false);
    }
    let queue = queue_descriptor(thread);
    let length = if text.is_null() { wire::NULL_WINDOW_TEXT } else { u32::from(length) };
    let request = wire::window_text_request(wire::SET_WINDOW_TEXT, hwnd, queue.map_or(0, |(id, _)| id), length);
    let Ok(fd) = open(wire::SEND_PATH, O_RDWR | O_CLOEXEC) else { return 0; };
    let result = write_record(fd, &request)
        .and_then(|()| write_text_bytes(fd, bytes))
        .and_then(|()| super::await_send(thread, queue, fd));
    let _ = close(fd);
    result.unwrap_or_default()
}

fn write_text_bytes(fd: i32, bytes: &[u8]) -> Result<(), u32> {
    let mut written = 0;
    while written < bytes.len() {
        let end = (written + wire::TEXT_CHUNK_BYTES).min(bytes.len());
        match dcpu32_user::write(fd, &bytes[written..end]) {
            Ok(count) if (1..=end - written).contains(&count) => written += count,
            Ok(_) => return Err(dcpu32_user::EIO),
            Err(EINTR) => (),
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

pub(super) fn receive_set_text(thread: &mut Thread<'_>, hwnd: u32, fd: i32, token: u32, length: u32) -> u32 {
    if length == wire::NULL_WINDOW_TEXT {
        return set_text_params(thread, hwnd, core::ptr::null_mut(), true);
    }
    let Ok(length) = u16::try_from(length) else { return 0; };
    let Ok(mut buffer) = text_buffer(usize::from(length) + 1) else { return 0; };
    if read_text_bytes(fd, token, &mut buffer[..usize::from(length)]).is_err() { return 0; }
    set_text_params(thread, hwnd, buffer.as_mut_ptr(), true)
}

fn text_buffer(mut length: usize) -> Result<dcpu32_user::allocator::Buffer<u8>, u32> {
    let mut buffer = dcpu32_user::allocator::Buffer::new();
    let zeros = [0; 128];
    while length != 0 {
        let count = length.min(zeros.len());
        buffer.extend(&zeros[..count])?;
        length -= count;
    }
    Ok(buffer)
}

fn read_text_bytes(fd: i32, token: u32, bytes: &mut [u8]) -> Result<(), u32> {
    for (index, chunk) in bytes.chunks_mut(wire::TEXT_CHUNK_BYTES).enumerate() {
        let offset = (index * wire::TEXT_CHUNK_BYTES) as u32;
        let request = wire::window_text_request(wire::READ_WINDOW_TEXT_CHUNK, offset, token, chunk.len() as u32);
        read_text_chunk(fd, &request, chunk)?;
    }
    Ok(())
}

fn read_text_chunk(fd: i32, request: &[u8], chunk: &mut [u8]) -> Result<(), u32> {
    write_record(fd, request)?;
    loop {
        match read(fd, chunk) {
            Ok(count) if count == chunk.len() => return Ok(()),
            Err(EINTR) => (),
            Err(error) => return Err(error),
            _ => return Err(dcpu32_user::EIO),
        }
    }
}

fn set_text_params(thread: &mut Thread<'_>, hwnd: u32, text: *mut u8, sent: bool) -> u32 {
    use dcpu32_win_user::pmwin::{WindowParams, WM_SETWINDOWPARAMS, WPM_TEXT};
    let mut params = WindowParams { status: WPM_TEXT, text, ..WindowParams::default() };
    u32::from(run_window_params(thread, hwnd, WM_SETWINDOWPARAMS, &mut params, sent) != 0)
}

/// A positive capacity requires that text point to that many writable bytes.
pub(super) unsafe extern "C" fn query_window_text(
    thread: &mut Thread<'_>, hwnd: u32, capacity: i16, text: *mut u8,
) -> i16 {
    let Ok(capacity) = u16::try_from(capacity) else { return 0; };
    if capacity != 0 && text.is_null() { return capacity as i16; }
    let hwnd = session_window(hwnd);
    if thread.window_proc(hwnd).is_some() {
        return query_text_params(thread, hwnd, capacity, text, false) as i16;
    }
    let request = wire::window_text_request(
        wire::QUERY_WINDOW_TEXT, hwnd, queue_descriptor(thread).map_or(0, |(id, _)| id), u32::from(capacity),
    );
    unsafe { read_window_text_response(thread, &request, text, usize::from(capacity)) }
        .unwrap_or(u32::from(capacity)) as i16
}

// A reply may copy up to capacity bytes into output, which may be uninitialized.
unsafe fn read_window_text_response(
    thread: &mut Thread<'_>, request: &[u8], output: *mut u8, capacity: usize,
) -> Result<u32, u32> {
    let queue = queue_descriptor(thread);
    let fd = open(wire::SEND_PATH, O_RDWR | O_CLOEXEC)?;
    let result = write_record(fd, request).and_then(|()| super::await_send(thread, queue, fd)).and_then(|result| {
        let copied = (result >> 16) as usize;
        if copied > capacity { return Err(dcpu32_user::EIO); }
        let mut buffer = text_buffer(copied)?;
        for (index, chunk) in buffer.chunks_mut(wire::TEXT_CHUNK_BYTES).enumerate() {
            let offset = (index * wire::TEXT_CHUNK_BYTES) as u32;
            let request = wire::window_text_request(wire::TAKE_WINDOW_TEXT_CHUNK, offset, 0, chunk.len() as u32);
            read_text_chunk(fd, &request, chunk)?;
        }
        if copied != 0 {
            unsafe { core::ptr::copy_nonoverlapping(buffer.as_ptr(), output, copied); }
        }
        Ok(result)
    });
    let _ = close(fd);
    result
}

pub(super) fn receive_query_text(
    thread: &mut Thread<'_>, hwnd: u32, fd: i32, token: u32, capacity: u32, substitution: u32,
) -> u32 {
    let Ok(capacity) = u16::try_from(capacity) else { return 0; };
    let limit = usize::from(capacity);
    let Ok(mut buffer) = text_buffer(limit.max(1)) else { return u32::from(capacity); };
    let count = if let Some(digit) = substitution.checked_sub(1) {
        use dcpu32_win_user::pmwin::WM_SUBSTITUTESTRING;
        let result = thread.dispatch_sent(hwnd, WM_SUBSTITUTESTRING, digit as usize, 0);
        let Some(count) = (unsafe { text_resource::copy_replacement(result, &mut buffer) }) else { return 0; };
        count as u16
    } else {
        let text = if capacity == 0 { core::ptr::null_mut() } else { buffer.as_mut_ptr() };
        query_text_params(thread, hwnd, capacity, text, true)
    };
    if limit == 0 || count == capacity && buffer.iter().all(|&byte| byte == 0) {
        return u32::from(count);
    }
    buffer[limit - 1] = 0;
    let copied = buffer.iter().position(|&byte| byte == 0).unwrap() + 1;
    let mut request = [0; wire::TEXT_REQUEST_BYTES + wire::TEXT_CHUNK_BYTES];
    for (index, chunk) in buffer[..copied].chunks(wire::TEXT_CHUNK_BYTES).enumerate() {
        let offset = (index * wire::TEXT_CHUNK_BYTES) as u32;
        request[..wire::TEXT_REQUEST_BYTES].copy_from_slice(&wire::window_text_request(
            wire::WRITE_WINDOW_TEXT_CHUNK, offset, token, chunk.len() as u32,
        ));
        let length = wire::TEXT_REQUEST_BYTES + chunk.len();
        request[wire::TEXT_REQUEST_BYTES..length].copy_from_slice(chunk);
        if write_record(fd, &request[..length]).is_err() { return wire::WINDOW_TEXT_TRANSFER_FAILED; }
    }
    (copied as u32) << 16 | u32::from(count)
}

fn query_text_params(thread: &mut Thread<'_>, hwnd: u32, capacity: u16, text: *mut u8, sent: bool) -> u16 {
    use dcpu32_win_user::pmwin::{WindowParams, WM_QUERYWINDOWPARAMS, WPM_CCHTEXT, WPM_TEXT};
    let mut params = WindowParams {
        status: WPM_CCHTEXT | WPM_TEXT, text_length: capacity, text, ..WindowParams::default()
    };
    run_window_params(thread, hwnd, WM_QUERYWINDOWPARAMS, &mut params, sent);
    params.text_length
}

pub(super) extern "C" fn query_window_text_length(thread: &mut Thread<'_>, hwnd: u32) -> i16 {
    let hwnd = session_window(hwnd);
    if thread.window_proc(hwnd).is_some() {
        return query_text_length(thread, hwnd, false) as i16;
    }
    let queue = queue_descriptor(thread);
    let request = wire::window_relation(wire::QUERY_WINDOW_TEXT_LENGTH, hwnd, queue.map_or(0, |(id, _)| id));
    let Ok(fd) = open(wire::SEND_PATH, O_RDWR | O_CLOEXEC) else { return 0; };
    let result = write_record(fd, &request).and_then(|()| super::await_send(thread, queue, fd));
    let _ = close(fd);
    result.unwrap_or_default() as i16
}

pub(super) fn query_text_length(thread: &mut Thread<'_>, hwnd: u32, sent: bool) -> u16 {
    use dcpu32_win_user::pmwin::{WindowParams, WM_QUERYWINDOWPARAMS, WPM_CCHTEXT};

    let mut params = WindowParams { status: WPM_CCHTEXT, ..WindowParams::default() };
    let result = run_window_params(thread, hwnd, WM_QUERYWINDOWPARAMS, &mut params, sent);
    if result != 0 { params.text_length } else { 0 }
}

fn run_window_params(
    thread: &mut Thread<'_>, hwnd: u32, message: u32, params: &mut dcpu32_win_user::pmwin::WindowParams, sent: bool,
) -> usize {
    if let Some(result) = frame::title_params(thread, hwnd, message, params) {
        if result && message == dcpu32_win_user::pmwin::WM_SETWINDOWPARAMS && icon_text::caption(hwnd) != 0 {
            icon_text::sync(thread, hwnd);
        }
        return usize::from(result);
    }
    let parameter = params as *mut _ as usize;
    if sent {
        thread.dispatch_sent(hwnd, message, parameter, 0)
    } else {
        call_local_window(thread, hwnd, message, parameter, 0)
    }
}

fn with_title<T>(hwnd: u32, action: impl FnOnce(&[u8]) -> T) -> Option<T> {
    WINDOWS.with_table(|table| {
        let entry = table.procedures.iter().flatten().find(|entry| entry.hwnd == hwnd)?;
        Some(action(entry.title.as_deref().unwrap_or_default()))
    }).flatten()
}

fn store_title(hwnd: u32, bytes: &[u8]) -> bool {
    let mut buffer = dcpu32_user::allocator::Buffer::new();
    if bytes.len() > u16::MAX as usize || buffer.extend(bytes).is_err() { return false; }
    WINDOWS.with_table(|table| {
        let Some(entry) = table.procedures.iter_mut().flatten().find(|entry| entry.hwnd == hwnd)
        else { return false; };
        entry.title = Some(buffer);
        true
    }).unwrap_or(false)
}

fn call_local_window(thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize) -> usize {
    thread.window_proc(hwnd).map_or(0, |proc| proc(thread, hwnd, message, first, second))
}

pub(super) extern "C" fn register_window_destroy(thread: &Thread<'_>, hwnd: u32, register: u32) -> u32 {
    let request = wire::window_relation(wire::REGISTER_WINDOW_DESTROY, session_window(hwnd), u32::from(register != 0));
    window_query(thread, &request).map(u32::from_le_bytes).unwrap_or_default()
}

fn send_registered_destroy(thread: &mut Thread<'_>, queue: (u32, i32), hwnd: u32) {
    let Ok(fd) = open(wire::SEND_PATH, O_RDWR | O_CLOEXEC) else { return; };
    let request = wire::window_relation(wire::SEND_WINDOW_DESTROYING, hwnd, queue.0);
    if write_record(fd, &request).is_ok() {
        let _ = super::await_send(thread, Some(queue), fd);
    }
    let _ = close(fd);
}

fn read_window_scope(fd: i32) -> Option<([u32; dcpu32_win_user::pmwin::WINDOW_CAPACITY], usize)> {
    let scope = super::read_record::<{wire::WINDOW_SCOPE_BYTES}>(fd)?;
    let (header, handles) = scope.split_first_chunk::<4>()?;
    let len = u32::from_le_bytes(*header) as usize;
    let mut windows = [0; dcpu32_win_user::pmwin::WINDOW_CAPACITY];
    for (hwnd, value) in windows.get_mut(..len)?.iter_mut().zip(handles.as_chunks::<4>().0) {
        *hwnd = u32::from_le_bytes(*value);
    }
    Some((windows, len))
}

fn notify_remote_destroy(thread: &mut Thread<'_>, queue: (u32, i32), window: u32) {
    let Ok(fd) = open(wire::SEND_PATH, O_RDWR | O_CLOEXEC) else { return; };
    let request = wire::window_relation(wire::NOTIFY_WINDOW_DESTROY, window, queue.0);
    if write_record(fd, &request).is_ok() { let _ = super::await_send(thread, Some(queue), fd); }
    let _ = close(fd);
}

pub(super) fn notify_queue_destroy(thread: &mut Thread<'_>, queue: (u32, i32)) {
    let request = wire::window_request(0, 0, wire::PREPARE_QUEUE_DESTROY, 0);
    if write_visibility_change(thread, queue, &request).is_err() { return; }
    let Some((windows, count)) = read_window_scope(queue.1) else {
        let _ = write_record(queue.1, &wire::window_request(0, 0, wire::CANCEL_DESTROY_WINDOW, wire::WHOLE_QUEUE_SCOPE));
        return;
    };
    for &hwnd in &windows[..count] {
        if queue_descriptor(thread) != Some(queue) { break; }
        if thread.window_proc(hwnd).is_none() {
            notify_remote_destroy(thread, queue, hwnd);
        }
    }
}

fn release_window(thread: &mut Thread<'_>, hwnd: u32, notify: bool) -> bool {
    let Some(queue) = queue_descriptor(thread) else { return false; };
    let prepare = wire::window_request(0, 0, wire::PREPARE_WINDOW_DESTROY, hwnd);
    if write_visibility_change(thread, queue, &prepare).is_err() { return false; }
    let cancel = || { let _ = write_record(queue.1, &wire::window_request(0, 0, wire::CANCEL_DESTROY_WINDOW, hwnd)); };
    let Some((windows, count)) = read_window_scope(queue.1) else {
        cancel();
        return false;
    };
    let windows = &windows[..count];
    if windows.first().copied() != Some(hwnd) || !thread.mark_window_destruction(hwnd, windows) {
        cancel();
        return false;
    }
    if notify {
        let focused = query_focus(thread, HWND_DESKTOP, 0);
        if focused != 0 && is_child(thread, focused, hwnd) != 0 {
            set_focus(thread, HWND_DESKTOP, 0);
        }
        let clipboard_owner = query_clipboard_owner(thread, 0, 0);
        if clipboard_owner != 0 && is_child(thread, clipboard_owner, hwnd) != 0 {
            super::send_window(thread, clipboard_owner, wire::WM_RENDERALLFMTS, 0, 0);
        }
        for &window in windows.iter() {
            if queue_descriptor(thread) != Some(queue) { break; }
            send_registered_destroy(thread, queue, window);
            if queue_descriptor(thread) != Some(queue) { break; }
            if !dispatch_window_destroy(thread, window) {
                notify_remote_destroy(thread, queue, window);
            }
        }
    }
    // The callback can destroy the queue and release its server HWNDs.
    let still_owned = queue_descriptor(thread) == Some(queue);
    let removed = !still_owned || wait_for_destroy(queue.1, hwnd);
    let mut owned_windows = [0; dcpu32_win_user::pmwin::WINDOW_CAPACITY];
    if removed {
        let mut previous = 0;
        while let Some((window, _)) = thread.next_destroying_window(hwnd, previous) {
            forget_window_proc(window, &mut owned_windows);
            previous = window;
        }
    } else {
        cancel();
    }
    thread.end_window_destruction(hwnd, removed);
    for window in owned_windows.into_iter().take_while(|&window| window != 0) {
        release_window(thread, window, notify);
    }
    removed
}

fn dispatch_window_destroy(thread: &mut Thread<'_>, hwnd: u32) -> bool {
    let Some(proc) = thread.window_proc(hwnd) else { return false; };
    proc(thread, hwnd, WM_DESTROY, 0, 0);
    if thread.window_proc(hwnd).is_some() {
        thread.call_destroy_window_hooks(hwnd);
    }
    true
}

pub(super) fn receive_window_destroy(thread: &mut Thread<'_>, hwnd: u32) -> u32 {
    if !thread.mark_window_destruction(hwnd, &[hwnd]) { return 0; }
    dispatch_window_destroy(thread, hwnd);
    let mut owned_windows = [0; dcpu32_win_user::pmwin::WINDOW_CAPACITY];
    forget_window_proc(hwnd, &mut owned_windows);
    thread.end_window_destruction(hwnd, true);
    for window in owned_windows.into_iter().take_while(|&window| window != 0) {
        destroy_window(thread, window);
    }
    1
}

fn wait_for_destroy(fd: i32, hwnd: u32) -> bool {
    if write_record(fd, &wire::window_request(1, 0, wire::DESTROY_WINDOW, hwnd)).is_err() {
        return false;
    }
    let mut fds = [PollFd { fd, events: POLLIN, revents: 0 }];
    let mut reply = [0; 4];
    loop {
        match poll(&mut fds, -1) {
            Err(EINTR) => continue,
            Ok(_) if fds[0].revents & POLLIN != 0 => (),
            _ => break,
        }
        match read(fd, &mut reply) {
            Ok(4) if u32::from_le_bytes(reply) == hwnd => return true,
            Err(EINTR | EAGAIN) => continue,
            _ => break,
        }
    }
    let _ = write_record(fd, &wire::window_request(0, 0, wire::CANCEL_DESTROY_WINDOW, hwnd));
    false
}

pub(super) unsafe extern "C" fn create_window(thread: &mut Thread<'_>, create: &CreateWindow) -> u32 {
    unsafe { create_window_with_resources(thread, create, None) }
}

fn can_create_child(thread: &Thread<'_>, parent: u32) -> bool {
    thread.window_child_allowed(parent) || (thread.window_proc(parent).is_none() && is_window(thread, 0, parent) != 0)
}

unsafe fn create_window_with_resources(thread: &mut Thread<'_>, create: &CreateWindow, module: Option<&[u8]>) -> u32 {
    if !can_create_child(thread, create.parent) || !create.presentation.is_null() { return 0; }
    let Some((_, queue)) = queue_descriptor(thread) else { return 0; };
    if !matches!(create.behind, HWND_TOP | HWND_BOTTOM)
        && session_window(query_window(thread, create.behind, QW_PARENT, 0)) != session_window(create.parent)
    {
        return 0;
    }
    let Some(name) = (unsafe { class_name(create.class) }) else { return 0; };
    if (create.width < 0 || create.height < 0)
        && (name != b"#3" || !button::auto_size_dimensions(create.style, create.width, create.height))
    {
        return 0;
    }
    if name == frame::CLASS_NAME { return unsafe { frame::create_frame(thread, queue, create) }; }
    let Some(class) = window_class(name) else { return 0; };
    create_named_window(thread, queue, create, name, class, module)
}

fn create_named_window(
    thread: &mut Thread<'_>, queue: i32, create: &CreateWindow, name: &[u8], class: ClassInfo,
    module: Option<&[u8]>,
) -> u32 {
    let Some(proc) = class.proc else { return 0; };

    let parent = match create.parent {
        OBJECT_WINDOW => wire::HWND_OBJECT,
        DESKTOP_WINDOW => HWND_DESKTOP,
        value => value,
    };
    let mut reply = [0; 4];
    let mut request = [0; 20 + CLASS_NAME_LIMIT];
    let operation = if class.style & wire::CS_HITTEST != 0 { wire::CREATE_HIT_TEST_WINDOW }
        else { wire::CREATE_NAMED_WINDOW };
    request[..16].copy_from_slice(&wire::window_request_with_value(
        create.id as u16, class.window_data as u16, operation, parent,
        create.style | (class.style & CLASS_WINDOW_STYLES),
    ));
    request[16..20].copy_from_slice(&session_window(create.owner).to_le_bytes());
    request[20..20 + name.len()].copy_from_slice(name);
    if write_record(queue, &request[..20 + name.len()]).is_err() {
        return 0;
    }
    loop {
        match read(queue, &mut reply) {
            Ok(length) if length == reply.len() => break,
            Err(EINTR) => continue,
            _ => return 0,
        }
    }
    let hwnd = u32::from_le_bytes(reply);
    let mut position = WindowPos {
        flags: PLACEMENT_FLAGS | SWP_HIDE | SWP_RESTORE, height: create.height, width: create.width,
        y: create.y, x: create.x, behind: create.behind, window: hwnd, reserved: [0; 2],
    };
    let queue_id = queue_descriptor(thread).map_or(0, |(queue, _)| queue);
    if !remember_window_proc(hwnd, queue_id, WindowState { parent, proc, position, class_style: class.style })
        || !thread.remember_confirmed_window(hwnd, parent, proc, position, class.style)
    {
        forget_window_proc(hwnd, &mut []);
        if let Some(queue) = queue_descriptor(thread) {
            let _ = write_visibility_change(thread, queue, &wire::window_request(0, 0, wire::DESTROY_WINDOW, hwnd));
        }
        return 0;
    }

    let mut info = *create;
    info.parent = match parent {
        wire::HWND_OBJECT => OBJECT_WINDOW,
        HWND_DESKTOP => DESKTOP_WINDOW,
        value => value,
    };
    let info_ptr = &mut info as *mut CreateWindow;
    if proc(thread, hwnd, WM_CREATE, create.control as usize, info_ptr as usize) != 0 {
        release_window(thread, hwnd, false);
        return 0;
    }
    if name == b"#3" {
        if let Some(module) = module { button::set_resource_image(hwnd, create.style, module); }
        if position.width == -1 || position.height == -1 {
            let Some(size) = button::preferred_size(hwnd, create.style) else {
                release_window(thread, hwnd, false);
                return 0;
            };
            if position.width == -1 { position.width = size.x; }
            if position.height == -1 { position.height = size.y; }
        }
    }
    if name == b"#5" && !static_control::initialize_image(hwnd, create.style, module) {
        release_window(thread, hwnd, false);
        return 0;
    }
    let Some(proc) = thread.window_proc(hwnd) else { return 0; };
    let mut adjusted = position;
    adjusted.flags = PLACEMENT_FLAGS | SWP_NOADJUST;
    if proc(thread, hwnd, WM_ADJUSTWINDOWPOS, &mut adjusted as *mut WindowPos as usize, 0) != 0 {
        if adjusted.flags & SWP_MOVE != 0 {
            position.x = adjusted.x;
            position.y = adjusted.y;
        }
        if adjusted.flags & SWP_SIZE != 0 {
            position.width = adjusted.width;
            position.height = adjusted.height;
        }
    }
    if create.style & WS_VISIBLE != 0 {
        position.flags = (position.flags & !SWP_HIDE) | SWP_SHOW;
    }
    if !commit_position(thread, position, true, position.behind) {
        release_window(thread, hwnd, false);
        return 0;
    }
    if position.flags & SWP_SHOW != 0 {
        let previous = WindowPos { flags: SWP_HIDE, ..position };
        let outer = thread.begin_placement_paints();
        thread.defer_placement_paint(hwnd);
        notify_position(thread, position, previous, SWP_SHOW, class.style, PositionScope::Local);
        flush_placement_paints(thread, outer);
    }
    if thread.window_proc(hwnd).is_some() { hwnd } else { 0 }
}

fn commit_position(thread: &mut Thread<'_>, position: WindowPos, redraw: bool, behind: u32) -> bool {
    let Some(queue) = queue_descriptor(thread) else { return false; };
    if thread.window_proc(position.window).is_none() { return false; }
    let bounds = [position.x, position.y, position.width, position.height];
    let request = wire::position_window(position.window, bounds, position.flags & SWP_SHOW != 0, redraw, behind);
    write_visibility_change(thread, queue, &request).is_ok() && thread.set_window_position(position.window, position)
}

fn notify_position(
    thread: &mut Thread<'_>, position: WindowPos, previous: WindowPos, changes: u32, style: u32, scope: PositionScope,
) {
    fn pair(low: i32, high: i32) -> usize {
        (u32::from(low as u16) | (u32::from(high as u16) << 16)) as usize
    }
    let hwnd = position.window;
    if changes & SWP_MINIMIZE != 0 {
        let focused = query_focus(thread, HWND_DESKTOP, 0);
        if focused == hwnd || (focused != 0 && is_child(thread, focused, hwnd) != 0) {
            set_focus(thread, HWND_DESKTOP, 0);
        }
    }
    let mut positions = [WindowPos { flags: changes, ..position }, previous];
    let local = thread.window_proc(hwnd).is_some();
    if local {
        call_local_window(thread, hwnd, WM_WINDOWPOSCHANGED, positions.as_mut_ptr() as usize, 0);
    } else if scope != PositionScope::Local {
        if frame::owner::transport::call(thread, scope.root(), hwnd, WM_WINDOWPOSCHANGED, &mut positions).is_none() {
            return;
        }
    } else {
        return;
    }
    let send = |thread: &mut Thread<'_>, id: u32, first, second| {
        if local {
            call_local_window(thread, hwnd, id, first, second);
        } else {
            super::send_window(thread, hwnd, id as u16, first, second);
        }
    };
    if changes & SWP_MOVE != 0 && style & CS_MOVENOTIFY != 0 {
        send(thread, WM_MOVE, pair(previous.x, previous.y), pair(position.x, position.y));
    }
    if changes & (SWP_SIZE | FRAME_STATE_FLAGS) != 0 {
        send(thread, WM_SIZE, pair(previous.width, previous.height), pair(position.width, position.height));
    }
    if changes & (SWP_SHOW | SWP_HIDE) != 0 {
        send(thread, WM_SHOW, usize::from(changes & SWP_SHOW != 0), 0);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PositionScope {
    Local,
    Owned(u32),
    Session(u32),
}

impl PositionScope {
    fn root(self) -> u32 {
        if let Self::Owned(root) = self { root } else { 0 }
    }

    fn version(self) -> u16 {
        match self {
            Self::Local => 1,
            Self::Owned(_) => wire::OWNED_POSITION_BATCH_VERSION,
            Self::Session(_) => wire::SESSION_POSITION_BATCH_VERSION,
        }
    }

    fn current(self, thread: &Thread<'_>, window: u32) -> Option<WindowPos> {
        if self == Self::Local { current_window_position(thread, window) }
        else { query_placement(thread, window) }
    }
}

#[derive(Clone, Copy)]
struct PreparedPosition {
    position: WindowPos,
    previous: WindowPos,
    changed: u32,
    style: u32,
    redraw: bool,
    frame: wire::PmFramePlacement,
    scope: PositionScope,
    copy: Option<wire::PmResizeCopy>,
}

impl PreparedPosition {
    fn adjustment(self) -> WindowPos {
        WindowPos { flags: self.changed, ..self.position }
    }

    fn behind(self) -> u32 {
        if self.changed & SWP_ZORDER != 0 { self.position.behind } else { 0 }
    }

    fn sync_committed(&mut self, thread: &mut Thread<'_>) -> bool {
        if matches!(self.frame, wire::PmFramePlacement::Minimize(_)) {
            let Some(position) = read_applied_position(thread, self.position) else { return false; };
            if (position.x, position.y) != (self.previous.x, self.previous.y) { self.changed |= SWP_MOVE; }
            if (position.width, position.height) != (self.previous.width, self.previous.height) { self.changed |= SWP_SIZE; }
            self.position = position;
        }
        let hwnd = self.position.window;
        if self.scope == PositionScope::Local {
            return thread.set_window_position(hwnd, self.position);
        }
        if registered_process_window(None, hwnd, Some(self.position)).is_some() { return true; }
        let mut positions = [WindowPos::default(); 2];
        frame::owner::transport::call(thread, self.scope.root(), hwnd, wire::SYNC_COMMITTED_POSITION, &mut positions) == Some(1)
    }
}

pub(in crate::pmwin_abi) fn sync_remote_position(thread: &mut Thread<'_>, hwnd: u32) -> bool {
    query_placement(thread, hwnd).is_some_and(|position| thread.set_window_position(hwnd, position))
}

fn prepare_position(
    thread: &mut Thread<'_>, request: &WindowPos, previous: WindowPos,
) -> Option<PreparedPosition> {
    let hwnd = request.window;
    if request.flags & !(CHANGE_FLAGS | SWP_NOADJUST | SWP_NOREDRAW | FRAME_STATE_FLAGS | ACTIVATION_FLAGS) != 0
        || request.flags & (SWP_SHOW | SWP_HIDE) == (SWP_SHOW | SWP_HIDE)
        || (request.flags & FRAME_STATE_FLAGS).count_ones() > 1
    {
        return None;
    }
    let style = thread.window_class_style(hwnd)?;
    let proc = thread.window_proc(hwnd)?;
    let mut change = *request;
    if change.flags & SWP_NOADJUST == 0
        && proc(thread, hwnd, WM_ADJUSTWINDOWPOS, core::ptr::from_mut(&mut change) as usize, 0) == 0
    {
        change = *request;
    }
    let activation = if change.flags & ACTIVATION_FLAGS != 0 && frame::class_prefix(thread, hwnd) == *b"#1\0\0" {
        if change.flags & SWP_ACTIVATE != 0 {
            if change.flags & SWP_HIDE == 0 { change.flags |= SWP_SHOW; }
            if change.flags & SWP_ZORDER == 0 {
                let request = wire::window_request(0, 0, wire::QUERY_FRAME_ACTIVATION_BEHIND, hwnd);
                change.behind = window_query(thread, &request).map(u32::from_le_bytes)?;
                change.flags |= SWP_ZORDER;
            }
            SWP_ACTIVATE
        } else if query_active_window(thread, HWND_DESKTOP, 0) == hwnd {
            if change.flags & SWP_ZORDER == 0 {
                change.behind = HWND_BOTTOM;
                change.flags |= SWP_ZORDER;
            }
            SWP_DEACTIVATE
        } else {
            0
        }
    } else {
        0
    };
    let frame = if change.flags & FRAME_STATE_FLAGS == 0 {
        wire::PmFramePlacement::Unchanged
    } else {
        frame::prepare_frame_position(thread, hwnd, &mut change, previous)?
    };
    let mut position = previous;
    let mut changed = match frame {
        wire::PmFramePlacement::Unchanged => 0,
        wire::PmFramePlacement::Maximize(_) => SWP_MAXIMIZE,
        wire::PmFramePlacement::Minimize(_) => SWP_MINIMIZE,
        wire::PmFramePlacement::Restore => SWP_RESTORE,
    };
    if changed != 0 { position.flags = (position.flags & !FRAME_STATE_FLAGS) | changed; }
    if change.flags & SWP_MOVE != 0 && (change.x, change.y) != (previous.x, previous.y) {
        position.x = change.x;
        position.y = change.y;
        changed |= SWP_MOVE;
    }
    if change.flags & SWP_SIZE != 0 && (change.width, change.height) != (previous.width, previous.height) {
        if change.width < 0 || change.height < 0 { return None; }
        position.width = change.width;
        position.height = change.height;
        changed |= SWP_SIZE;
    }
    if change.flags & SWP_ZORDER != 0 {
        if change.behind == 0 { return None; }
        position.behind = change.behind;
        changed |= SWP_ZORDER;
    }
    let visibility = change.flags & (SWP_SHOW | SWP_HIDE);
    if visibility == (SWP_SHOW | SWP_HIDE) { return None; }
    if visibility != 0 && visibility & previous.flags == 0 {
        position.flags = (position.flags & !(SWP_SHOW | SWP_HIDE)) | visibility;
        changed |= visibility;
    }
    let copy = if changed & SWP_SIZE != 0 && style & CS_SIZEREDRAW == 0 {
        let rect = |pos: WindowPos| RectL::new(pos.x, pos.y,
            pos.x.saturating_add(pos.width), pos.y.saturating_add(pos.height));
        let [before, after] = [previous, position].map(rect);
        let mut old = before;
        let mut new = after;
        let flags = call_local_window(thread, hwnd, WM_CALCVALIDRECTS,
            core::ptr::from_mut(&mut old) as usize, core::ptr::from_mut(&mut new) as usize) as u32;
        if previous.flags & position.flags & SWP_SHOW != 0 && change.flags & SWP_NOREDRAW == 0
            && matches!(frame, wire::PmFramePlacement::Unchanged)
        {
            resize::valid_pixels(before, after, [old, new], flags)
        } else {
            None
        }
    } else {
        None
    };
    Some(PreparedPosition {
        position, previous, changed: changed | activation, style, redraw: change.flags & SWP_NOREDRAW == 0,
        frame, scope: PositionScope::Local, copy,
    })
}

pub(super) extern "C" fn set_window_pos(thread: &mut Thread<'_>, request: &WindowPos) -> u32 {
    let Some(queue) = queue_descriptor(thread) else { return 0; };
    if thread.window_proc(request.window).is_none() {
        let mut positions = [*request, WindowPos::default()];
        return frame::owner::transport::call(thread, 0, request.window, wire::APPLY_WINDOW_POSITION, &mut positions)
            .unwrap_or_default();
    }
    let Some(previous) = current_window_position(thread, request.window) else { return 0; };
    let Some(mut change) = prepare_position(thread, request, previous) else { return 0; };
    if change.changed == 0 { return u32::from(thread.window_proc(request.window).is_some()); }
    let Ok(saved) = collect_saved_positions(thread, change.adjustment()) else { return 0; };
    if let Some(saved) = saved {
        let mut batch = dcpu32_user::allocator::Buffer::new();
        if batch.extend(&[change]).is_err() || !append_saved_positions(thread, change, &saved, &mut batch, false) {
            return 0;
        }
        return apply_prepared_positions(thread, queue, &mut batch);
    }
    if current_window_position(thread, request.window) != Some(previous) { return 0; }
    let committed = match change.frame {
        wire::PmFramePlacement::Unchanged if change.copy.is_none() =>
            commit_position(thread, change.position, change.redraw, change.behind()),
        _ => write_final_positions(thread, queue, core::slice::from_ref(&change)) && change.sync_committed(thread),
    };
    if !committed { return 0; }
    notify_committed_positions(thread, core::slice::from_ref(&change))
}

pub(super) fn deactivate_shutdown_window(thread: &mut Thread<'_>, window: u32) {
    let position = WindowPos {
        window, behind: dcpu32_win_user::pmwin::HWND_BOTTOM, flags: SWP_ZORDER, ..WindowPos::default()
    };
    if set_window_pos(thread, &position) != 0 && query_active_window(thread, HWND_DESKTOP, 0) == window {
        set_focus(thread, HWND_DESKTOP, 0);
    }
}

/// # Safety
/// For a nonzero count, positions must point to count readable WindowPos records.
pub(super) unsafe extern "C" fn set_mult_window_pos(
    thread: &mut Thread<'_>, anchor: u32, positions: *const WindowPos, count: u16,
) -> u32 {
    let length = usize::from(count);
    if !thread.valid_anchor(anchor) || (length != 0 && positions.is_null()) { return 0; }
    if length == 0 { return 1; }

    let mut records = dcpu32_user::allocator::Buffer::new();
    if records.extend(unsafe { core::slice::from_raw_parts(positions, length) }).is_err() { return 0; }
    set_window_positions(thread, &records)
}

fn set_window_positions(thread: &mut Thread<'_>, records: &[WindowPos]) -> u32 {
    use dcpu32_win_user::pmwin::{QW_PARENT, WINDOW_CAPACITY};

    if records.is_empty() { return 1; }
    let Some(queue) = queue_descriptor(thread) else { return 0; };
    let parent = query_window(thread, records[0].window, QW_PARENT, 0);
    if parent == 0 { return 0; }
    let mut originals = [WindowPos::default(); WINDOW_CAPACITY];
    let mut distinct = 0;
    let mut cross_queue = false;
    for record in records.iter() {
        let hwnd = record.window;
        if originals[..distinct].iter().any(|position| position.window == hwnd) { continue; }
        if distinct == WINDOW_CAPACITY || query_window(thread, hwnd, QW_PARENT, 0) != parent
        {
            return 0;
        }
        let scope = if thread.window_proc(hwnd).is_some() { PositionScope::Local } else {
            cross_queue = true;
            PositionScope::Session(parent)
        };
        let Some(previous) = scope.current(thread, hwnd) else { return 0; };
        originals[distinct] = previous;
        distinct += 1;
    }

    let mut changes = dcpu32_user::allocator::Buffer::new();
    for record in records.iter() {
        let Some(&previous) = originals[..distinct].iter().find(|position| position.window == record.window)
        else { return 0; };
        let prepared = if thread.window_proc(record.window).is_some() {
            prepare_position(thread, record, previous)
        } else {
            prepare_on_window_queue(thread, *record, previous, PositionScope::Session(parent))
        };
        let Some(prepared) = prepared else { return 0; };
        if changes.extend(&[prepared]).is_err() { return 0; }
    }
    for index in 0..changes.len() {
        let change = changes[index];
        let position = change.adjustment();
        let saved = if change.scope != PositionScope::Local {
            position_call::collect(thread, position, change.scope.root())
        } else {
            collect_saved_positions(thread, position)
        };
        let Ok(saved) = saved else { return 0; };
        if let Some(saved) = saved {
            if !append_saved_positions(thread, change, &saved, &mut changes, cross_queue) { return 0; }
        }
    }
    apply_prepared_positions(thread, queue, &mut changes)
}

fn prepare_on_window_queue(
    thread: &mut Thread<'_>, record: WindowPos, previous: WindowPos, scope: PositionScope,
) -> Option<PreparedPosition> {
    let mut prepared = position_call::prepare(thread, record, scope.root())?;
    if prepared.previous != previous { return None; }
    prepared.scope = scope;
    Some(prepared)
}

fn apply_prepared_positions(thread: &mut Thread<'_>, queue: (u32, i32), changes: &mut [PreparedPosition]) -> u32 {
    if queue_descriptor(thread) != Some(queue) || changes.iter().any(|change| {
        change.scope.current(thread, change.previous.window) != Some(change.previous)
    }) {
        return 0;
    }
    if !write_final_positions(thread, queue, changes) { return 0; }
    for change in changes.iter_mut() {
        if !change.sync_committed(thread) { return 0; }
    }
    notify_committed_positions(thread, changes)
}

fn notify_committed_positions(thread: &mut Thread<'_>, changes: &[PreparedPosition]) -> u32 {
    let outer = thread.begin_placement_paints();
    for change in changes.iter().filter(|change| change.changed != 0) {
        if change.redraw {
            let hwnd = change.position.window;
            thread.defer_placement_paint(query_window(thread, hwnd, QW_PARENT, 0));
            thread.defer_placement_paint(hwnd);
        }
        notify_position(thread, change.position, change.previous, change.changed, change.style, change.scope);
    }
    let mut result = 1;
    for change in changes { result &= finish_position_activation(thread, change); }
    flush_placement_paints(thread, outer);
    result
}

#[inline(never)]
fn flush_placement_paints(thread: &mut Thread<'_>, outer: bool) {
    if !outer { return; }
    for hwnd in thread.take_placement_paints() {
        if thread.window_proc(hwnd).is_some() {
            paint_if_synchronous(thread, hwnd);
        } else if queue_descriptor(thread).is_some_and(|(_, fd)| {
            queue_reply(fd, &wire::window_request(1, 0, wire::SYNC_PAINT_READY, session_window(hwnd))) == Some(1)
        }) {
            let mut records = [WindowPos::default(); 2];
            let _ = frame::owner::transport::call(thread, 0, hwnd, wire::PAINT_PLACED_WINDOW, &mut records);
        }
    }
}

pub(in crate::pmwin_abi) fn paint_if_synchronous(thread: &mut Thread<'_>, hwnd: u32) -> bool {
    let Some((_, fd)) = queue_descriptor(thread) else { return false; };
    let request = wire::window_request(0, 0, wire::SYNC_PAINT_READY, hwnd);
    if queue_reply(fd, &request) != Some(1) { return false; }
    super::send_window(thread, hwnd, wire::WM_PAINT, 0, 0);
    true
}

fn finish_position_activation(thread: &mut Thread<'_>, change: &PreparedPosition) -> u32 {
    if change.changed & ACTIVATION_FLAGS == 0 { return 1; }
    change_activation(thread, change.position.window, wire::ACTIVATION_NO_RAISE,
        change.changed & SWP_DEACTIVATE != 0)
}

fn collect_saved_positions(
    thread: &mut Thread<'_>, position: WindowPos,
) -> Result<Option<alloc::vec::Vec<WindowPos>>, ()> {
    use dcpu32_win_user::pmwin::WM_ADJUSTFRAMEPOS;
    let hwnd = position.window;
    let adjustments = SWP_MOVE | SWP_SIZE | SWP_SHOW | SWP_HIDE | FRAME_STATE_FLAGS;
    if position.flags & adjustments == 0 || frame::class_prefix(thread, hwnd) != *b"#1\0\0" {
        return Ok(None);
    }
    thread.collect_frame_positions_checked(|thread, handle| {
        call_local_window(thread, hwnd, WM_ADJUSTFRAMEPOS, core::ptr::from_ref(&position) as usize, handle as usize);
    })
}

fn append_saved_positions(
    thread: &mut Thread<'_>, frame: PreparedPosition, saved: &[WindowPos],
    changes: &mut dcpu32_user::allocator::Buffer<PreparedPosition>, cross_queue: bool,
) -> bool {
    use dcpu32_win_user::pmwin::QW_PARENT;

    let parent = query_window(thread, frame.position.window, QW_PARENT, 0);
    if parent == 0 || changes.len().saturating_add(saved.len()) > u16::MAX as usize { return false; }
    for record in saved {
        if record.window == frame.position.window || query_window(thread, record.window, QW_PARENT, 0) != parent {
            return false;
        }
        let scope = if thread.window_proc(record.window).is_some() { PositionScope::Local }
            else if cross_queue { PositionScope::Session(parent) }
            else { PositionScope::Owned(frame.position.window) };
        let previous = changes.iter().find(|change| change.position.window == record.window && change.scope == scope)
            .map(|change| change.previous).or_else(|| scope.current(thread, record.window));
        let Some(previous) = previous else { return false; };
        let change = if scope == PositionScope::Local {
            prepare_position(thread, record, previous)
        } else {
            prepare_on_window_queue(thread, *record, previous, scope)
        };
        let Some(change) = change else { return false; };
        if changes.extend(&[change]).is_err() { return false; }
    }
    true
}

pub(super) unsafe extern "C" fn save_window_pos(
    thread: &mut Thread<'_>, handle: u32, positions: *const WindowPos, count: u16,
) -> u32 {
    let positions = if count == 0 {
        &[]
    } else {
        if positions.is_null() { return 0; }
        unsafe { core::slice::from_raw_parts(positions, usize::from(count)) }
    };
    u32::from(thread.save_frame_positions(handle, positions))
}

fn write_final_positions(thread: &Thread<'_>, queue: (u32, i32), changes: &[PreparedPosition]) -> bool {
    let mut version = changes.iter().map(|change| change.scope.version()).max().unwrap_or(1);
    let copies = changes.iter().any(|change| change.copy.is_some());
    if copies { version |= wire::RESIZE_POSITION_BATCH; }
    let streaming = version > 1 || changes.len() > wire::POSITION_RECORDS_PER_WRITE;
    let expected_parent = changes.iter().find_map(|change| match change.scope {
        PositionScope::Session(parent) => Some(session_window(parent)),
        _ => None,
    }).unwrap_or(0);
    if streaming && write_record(queue.1, &wire::window_request(
        changes.len() as u16, version, wire::BEGIN_POSITION_BATCH, expected_parent,
    )).is_err() {
        return false;
    }
    let header = if streaming { wire::POSITION_BATCH_CHUNK } else { wire::FRAME_POSITION_BATCH_HEADER };
    let mut request = [0; wire::POSITION_BATCH_HEADER.len() + wire::POSITION_RECORDS_PER_WRITE * wire::POSITION_FIELDS_BYTES];
    let record_size = if copies { wire::RESIZE_POSITION_FIELDS_BYTES } else { wire::POSITION_FIELDS_BYTES };
    let chunk_size = (request.len() - header.len()) / record_size;
    request[..header.len()].copy_from_slice(&header);
    for chunk in changes.chunks(chunk_size) {
        let mut length = header.len();
        for change in chunk {
            let position = change.position;
            let fields = wire::position_fields(
                position.window, [position.x, position.y, position.width, position.height],
                position.flags & SWP_SHOW != 0, change.redraw, change.behind(), change.frame,
            );
            request[length..length + fields.len()].copy_from_slice(&fields);
            length += fields.len();
            if copies {
                let copy = change.copy.unwrap_or_default().fields();
                request[length..length + copy.len()].copy_from_slice(&copy);
                length += copy.len();
            }
        }
        if write_visibility_change(thread, queue, &request[..length]).is_err() {
            if streaming { let _ = write_record(queue.1, &wire::CANCEL_POSITION_BATCH); }
            return false;
        }
    }
    true
}

pub(super) extern "C" fn show_window(thread: &mut Thread<'_>, hwnd: u32, show: u32) -> u32 {
    let visibility = if show != 0 { SWP_SHOW } else { SWP_HIDE };
    set_window_pos(thread, &WindowPos { window: hwnd, flags: visibility | SWP_NOADJUST, ..WindowPos::default() })
}

pub(super) extern "C" fn is_window_visible(thread: &Thread<'_>, hwnd: u32) -> u32 {
    let Some((_, fd)) = queue_descriptor(thread) else { return 0; };
    let hwnd = if hwnd == DESKTOP_WINDOW { HWND_DESKTOP } else { hwnd };
    queue_reply(fd, &wire::window_request(0, 0, wire::QUERY_VISIBLE, hwnd)).unwrap_or(0)
}

pub(super) extern "C" fn enable_window_update(thread: &Thread<'_>, hwnd: u32, enable: u32) -> u32 {
    let request = wire::window_request(u16::from(enable != 0), 0, wire::ENABLE_WINDOW_UPDATE, session_window(hwnd));
    window_query(thread, &request).map(u32::from_le_bytes).unwrap_or_default()
}

pub(super) extern "C" fn is_window_enabled(thread: &Thread<'_>, hwnd: u32) -> u32 {
    let request = wire::window_request(0, 0, wire::QUERY_ENABLED, session_window(hwnd));
    window_query(thread, &request).map(u32::from_le_bytes).unwrap_or_default()
}

pub(super) extern "C" fn set_clipboard_owner(thread: &Thread<'_>, _anchor: u32, hwnd: u32) -> u32 {
    let request = wire::window_request(0, 0, wire::SET_CLIPBOARD_OWNER, session_window(hwnd));
    window_query(thread, &request).map(u32::from_le_bytes).unwrap_or_default()
}

pub(super) extern "C" fn query_clipboard_owner(thread: &Thread<'_>, _anchor: u32, lock: u32) -> u32 {
    let request = wire::window_request(u16::from(lock != 0), 0, wire::QUERY_CLIPBOARD_OWNER, 0);
    public_window(window_query(thread, &request).map(u32::from_le_bytes).unwrap_or_default())
}

pub(super) extern "C" fn query_clipboard_viewer(thread: &Thread<'_>, _anchor: u32, lock: u32) -> u32 {
    let request = wire::window_request(u16::from(lock != 0), 0, wire::QUERY_CLIPBOARD_VIEWER, 0);
    public_window(window_query(thread, &request).map(u32::from_le_bytes).unwrap_or_default())
}

/// # Safety
/// Output must hold at least the number of bytes copied, up to the size of QueueInfo.
pub(super) unsafe extern "C" fn query_queue_info(
    thread: &Thread<'_>, hmq: u32, output: *mut dcpu32_win_user::pmwin::QueueInfo, bytes: u16,
) -> u32 {
    const _: () = assert!(core::mem::size_of::<dcpu32_win_user::pmwin::QueueInfo>() == wire::QUEUE_INFO_BYTES);
    let count = usize::from(bytes & !1).min(wire::QUEUE_INFO_BYTES);
    if count != 0 && output.is_null() { return 0; }
    let request = wire::window_request(0, 0, wire::QUERY_QUEUE_INFO, hmq);
    let Some(info) = window_query::<{wire::QUEUE_INFO_BYTES}>(thread, &request) else { return 0; };
    if count != 0 {
        unsafe { core::ptr::copy_nonoverlapping(info.as_ptr(), output.cast::<u8>(), count); }
    }
    1
}

pub(super) extern "C" fn query_queue_status(thread: &Thread<'_>, desktop: u32) -> u32 {
    let Some((_, fd)) = queue_descriptor(thread) else { return 0; };
    let request = wire::window_request(0, 0, wire::QUERY_QUEUE_STATUS, session_window(desktop));
    queue_reply(fd, &request).unwrap_or_default()
}

pub(super) extern "C" fn query_cp(thread: &Thread<'_>, queue: u32) -> u32 {
    let request = wire::window_request(0, 0, wire::QUERY_QUEUE_CODE_PAGE, queue);
    match window_query(thread, &request) {
        Some(reply) => u32::from_le_bytes(reply),
        None => super::code_page::error(thread, 0x1002),
    }
}

pub(super) extern "C" fn set_cp(thread: &Thread<'_>, queue: u32, page: u32) -> u32 {
    let request = wire::window_relation(wire::SET_QUEUE_CODE_PAGE, queue, page);
    let result = if let Some((_, fd)) = queue_descriptor(thread) {
        write_record(fd, &request)
    } else {
        open(wire::PATH, O_RDWR | O_CLOEXEC).and_then(|fd| {
            let result = write_record(fd, &request);
            let _ = close(fd);
            result
        })
    };
    match result {
        Ok(()) => 1,
        Err(dcpu32_user::ENOENT) => super::code_page::error(thread, 0x100a),
        Err(_) => super::code_page::error(thread, 0x1002),
    }
}

pub(super) extern "C" fn set_pointer_pos(thread: &Thread<'_>, desktop: u32, x: i16, y: i16) -> u32 {
    let request = wire::window_request(x as u16, y as u16, wire::SET_POINTER_POS, session_window(desktop));
    window_query(thread, &request).map(u32::from_le_bytes).unwrap_or_default()
}

pub(super) extern "C" fn query_pointer_pos(thread: &Thread<'_>, desktop: u32, output: Option<&mut Point>) -> u32 {
    let Some(output) = output else { return 0; };
    let request = wire::window_request(0, 0, wire::QUERY_POINTER_POS, session_window(desktop));
    let Some(reply) = window_query::<8>(thread, &request) else { return 0; };
    let [x, y] = reply.as_chunks::<4>().0 else { unreachable!() };
    *output = Point::new(i32::from_le_bytes(*x), i32::from_le_bytes(*y));
    1
}

pub(super) extern "C" fn query_focus(thread: &Thread<'_>, desktop: u32, lock: u32) -> u32 {
    let request = wire::window_request(u16::from(lock != 0), 0, wire::QUERY_FOCUS, session_window(desktop));
    window_query(thread, &request).map(u32::from_le_bytes).unwrap_or_default()
}

pub(super) extern "C" fn query_active_window(thread: &Thread<'_>, desktop: u32, lock: u32) -> u32 {
    let request = wire::window_request(u16::from(lock != 0), 0, wire::QUERY_ACTIVE_WINDOW, session_window(desktop));
    window_query(thread, &request).map(u32::from_le_bytes).unwrap_or_default()
}

pub(super) extern "C" fn is_thread_active(thread: &Thread<'_>, anchor: u32) -> u32 {
    let Some(fd) = owner().and_then(|owner| thread.descriptor(anchor, owner)) else { return 0; };
    let request = wire::window_request(0, 0, wire::QUERY_ACTIVE_WINDOW, HWND_DESKTOP);
    let Some(window) = queue_reply(fd, &request) else { return 0; };
    u32::from(thread.window_position(window).is_some())
}

pub(super) extern "C" fn set_active_window(thread: &mut Thread<'_>, desktop: u32, target: u32) -> u32 {
    if session_window(desktop) != HWND_DESKTOP { return 0; }
    change_activation(thread, target, 0, false)
}

fn change_activation(thread: &mut Thread<'_>, target: u32, flags: u16, deactivate: bool) -> u32 {
    let Some(queue) = queue_descriptor(thread) else { return 0; };
    let operation = if deactivate { wire::ACTIVATION_REPLACE } else { 0 };
    let begin = wire::window_request(flags, operation, wire::BEGIN_ACTIVATION, session_window(target));
    let Some(reply) = queue_record::<8>(queue.1, &begin) else { return 0; };
    let [previous, target] = *reply.as_chunks::<4>().0 else { unreachable!() };
    change_focus(thread, queue, u32::from_le_bytes(previous), u32::from_le_bytes(target), flags)
}

pub(super) extern "C" fn set_capture(thread: &Thread<'_>, desktop: u32, target: u32) -> u32 {
    let request = wire::window_relation(wire::SET_CAPTURE, session_window(desktop), session_window(target));
    window_query(thread, &request).map(u32::from_le_bytes).unwrap_or_default()
}

pub(super) extern "C" fn query_capture(thread: &Thread<'_>, desktop: u32, lock: u32) -> u32 {
    let request = wire::window_relation(wire::QUERY_CAPTURE, session_window(desktop), u32::from(lock != 0));
    window_query(thread, &request).map(u32::from_le_bytes).map(public_window).unwrap_or_default()
}

pub(super) extern "C" fn set_sys_modal(thread: &Thread<'_>, desktop: u32, target: u32) -> u32 {
    let request = wire::window_relation(wire::SET_SYS_MODAL, session_window(desktop), session_window(target));
    window_query(thread, &request).map(u32::from_le_bytes).unwrap_or_default()
}

pub(super) extern "C" fn query_sys_modal(thread: &Thread<'_>, desktop: u32, lock: u32) -> u32 {
    let request = wire::window_relation(wire::QUERY_SYS_MODAL, session_window(desktop), u32::from(lock != 0));
    window_query(thread, &request).map(u32::from_le_bytes).map(public_window).unwrap_or_default()
}

pub(super) extern "C" fn set_focus(thread: &mut Thread<'_>, desktop: u32, target: u32) -> u32 {
    focus_change(thread, desktop, target, 0)
}

pub(super) extern "C" fn focus_change(thread: &mut Thread<'_>, desktop: u32, target: u32, flags: u16) -> u32 {
    if session_window(desktop) != HWND_DESKTOP { return 0; }
    let Some(queue) = queue_descriptor(thread) else { return 0; };
    let target = match session_window(target) {
        HWND_DESKTOP => 0,
        target => target,
    };
    // The original public entry clears this reserved bit before delivery.
    let flags = flags & !0x0100;
    let begin = wire::window_request(flags, 0, wire::BEGIN_FOCUS, target);
    let Some(previous) = queue_reply(queue.1, &begin) else { return 0; };
    change_focus(thread, queue, previous, target, flags)
}

fn change_focus(thread: &mut Thread<'_>, queue: (u32, i32), previous: u32, target: u32, flags: u16) -> u32 {
    if previous == target { return 1; }
    let params = usize::from(flags) << 16;
    if previous != 0 { super::send_window(thread, previous, WM_FOCUSCHANGE as u16, target as usize, params); }
    if queue_descriptor(thread) != Some(queue) { return 0; }
    let commit = wire::window_request(0, 0, wire::COMMIT_FOCUS, target);
    let committed = queue_reply(queue.1, &commit) == Some(1);
    if committed && target != 0 { super::send_window(thread, target, WM_FOCUSCHANGE as u16, previous as usize, params | 1); }
    if queue_descriptor(thread) == Some(queue) {
        let _ = write_record(queue.1, &wire::window_request(0, 0, wire::END_FOCUS, 0));
    }
    u32::from(committed)
}

fn focus_notifications(thread: &mut Thread<'_>, hwnd: u32, other: usize, gaining: bool, flags: u16) {
    if flags & wire::FRAME_FOCUS_SKIP_DEFAULT != 0 { return; }
    if !gaining && flags & FC_NOLOSEFOCUS == 0 {
        super::send_window(thread, hwnd, WM_SETFOCUS as u16, other, 0);
    }
    let selection_mask = if gaining { FC_NOSETSELECTION } else { FC_NOLOSESELECTION };
    if flags & selection_mask == 0 {
        super::send_window(thread, hwnd, WM_SETSELECTION as u16, usize::from(gaining), 0);
    }
    if gaining && flags & FC_NOSETFOCUS == 0 {
        super::send_window(thread, hwnd, WM_SETFOCUS as u16, other, 1);
    }
}

pub(super) extern "C" fn def_window_proc(
    thread: &mut Thread<'_>, hwnd: u32, id: u32, first: usize, second: usize,
) -> usize {
    use dcpu32_win_user::pmwin::{WindowParams, WM_CLOSE, WM_QUERYWINDOWPARAMS, WM_QUIT,
        WM_SYSCOMMAND, WM_TRANSLATEACCEL, WVR_ALIGNTOP, WVR_ALIGNLEFT};
    match id {
        WM_CALCVALIDRECTS if thread.window_proc(hwnd).is_some() || is_window(thread, 0, hwnd) != 0 => {
            return (WVR_ALIGNLEFT | WVR_ALIGNTOP) as usize;
        }
        WM_QUERYWINDOWPARAMS if first != 0 && (thread.window_proc(hwnd).is_some() || is_window(thread, 0, hwnd) != 0) => {
            let parameters = unsafe { &mut *(first as *mut WindowParams) };
            parameters.text_length = 0;
            parameters.presentation_bytes = 0;
            parameters.control_bytes = 0;
        }
        WM_CLOSE if hwnd != 0 => {
            super::post_window(thread, hwnd, WM_QUIT as u16, 0, 0);
        }
        WM_SYSCOMMAND | WM_TRANSLATEACCEL => {
            let parent = session_window(query_window(thread, hwnd, QW_PARENT, 0));
            if parent > HWND_OBJECT {
                return super::send_window(thread, parent, id as u16, first, second);
            }
        }
        wire::WM_HITTEST if is_window_enabled(thread, hwnd) == 0 => return wire::HT_ERROR as usize,
        dcpu32_win_user::pmwin::WM_CONTROLPOINTER => return second,
        id if id == u32::from(wire::WM_MOUSEMOVE) => {
            pointer::set_for_window(thread, hwnd, dcpu32_win_user::pmwin::SPTR_ARROW);
        }
        dcpu32_win_user::pmwin::WM_MENUSELECT => return 1,
        dcpu32_win_user::pmwin::WM_HELP => return help::default_window(thread, hwnd, first, second),
        dcpu32_win_user::pmwin::WM_CHAR if menu::tracking::activate_for_child(thread, hwnd, first, second) => return 1,
        WM_FOCUSCHANGE => {
            let parent = session_window(query_window(thread, hwnd, QW_PARENT, 0));
            if parent > HWND_OBJECT {
                super::send_window(thread, parent, WM_FOCUSCHANGE as u16, first, second);
            } else if query_focus(thread, HWND_DESKTOP, 0) == hwnd && hwnd != 0 {
                focus_notifications(thread, hwnd, first, second as u16 != 0, (second >> 16) as u16);
            }
        }
        WM_PAINT => { validate_rect(thread, hwnd, None, 0); }
        _ => {}
    }
    0
}

fn frame_focus_change(thread: &mut Thread<'_>, frame: u32, other: usize, params: u32) {
    let getting_focus = params as u16 != 0;
    let request = wire::window_request(u16::from(getting_focus), (params >> 16) as u16, wire::APPLY_FRAME_FOCUS, frame);
    let Some(reply) = window_query::<8>(thread, &request) else { return; };
    let [focused, actions] = *reply.as_chunks::<4>().0 else { unreachable!() };
    let focused = u32::from_le_bytes(focused);
    let actions = u32::from_le_bytes(actions);
    let flags = (actions >> 16) as u16;
    if !getting_focus { focus_notifications(thread, focused, other, false, flags); }
    if actions & wire::FRAME_FOCUS_RAISE != 0 {
        set_window_pos(thread, &WindowPos {
            window: frame, flags: SWP_ZORDER, behind: HWND_TOP, ..WindowPos::default()
        });
    }
    if actions & wire::FRAME_FOCUS_ACTIVATE != 0 {
        super::send_window(thread, frame, WM_ACTIVATE as u16, usize::from(getting_focus), focused as usize);
    }
    if getting_focus { focus_notifications(thread, focused, other, true, flags); }
}

pub(super) extern "C" fn enable_window(thread: &mut Thread<'_>, hwnd: u32, enable: u32) -> u32 {
    let Some((_, fd)) = queue_descriptor(thread) else { return 0; };
    let enabled = enable != 0;
    let request = wire::window_request(u16::from(enabled), 0, wire::ENABLE_WINDOW, session_window(hwnd));
    match queue_reply(fd, &request) {
        Some(1) => 1,
        Some(2) => {
            // Build 4.99 delivers the enable flag in bit 6 of MPARAM1.
            super::send_window(thread, hwnd, WM_ENABLE as u16, usize::from(enabled) << 6, 0);
            1
        }
        _ => 0,
    }
}

pub(super) extern "C" fn query_window_rect(thread: &Thread<'_>, hwnd: u32, output: Option<&mut RectL>) -> u32 {
    if queue_descriptor(thread).is_none() { return 0; }
    let Some(output) = output else { return 0; };
    let (width, height) = if let Some(position) = thread.window_position(hwnd) {
        (position.width, position.height)
    } else {
        let request = wire::window_request(0, 0, wire::QUERY_APPLIED_PLACEMENT, session_window(hwnd));
        let Some(reply) = window_query::<{wire::APPLIED_PLACEMENT_BYTES}>(thread, &request) else { return 0; };
        let [_, _, _, width, height] = reply.as_chunks::<4>().0 else { unreachable!() };
        (i32::from_le_bytes(*width), i32::from_le_bytes(*height))
    };
    *output = RectL::new(0, 0, width, height);
    1
}

pub(super) extern "C" fn invalidate_rect(thread: &Thread<'_>, hwnd: u32, bounds: Option<&RectL>, children: u32) -> u32 {
    let Some((_, fd)) = queue_descriptor(thread) else { return 0; };
    let rect = bounds.map(|rect| [rect.left, rect.bottom, rect.right, rect.top]);
    u32::from(write_record(fd, &wire::invalidate(session_window(hwnd), rect, children != 0)).is_ok())
}

pub(super) extern "C" fn invalidate_rect_with_paint(
    thread: &mut Thread<'_>, hwnd: u32, bounds: Option<&RectL>, children: u32,
) -> u32 {
    let Some(queue) = queue_descriptor(thread) else { return 0; };
    let bounds = bounds.map(|rect| [rect.left, rect.bottom, rect.right, rect.top]);
    let mut request = wire::invalidate(session_window(hwnd), bounds, children != 0);
    let mode = u32::from_le_bytes(request[..4].try_into().unwrap()) | wire::INVALIDATE_RECT_PAINT_SCOPE;
    request[..4].copy_from_slice(&mode.to_le_bytes());
    if write_record(queue.1, &request).is_err() { return 0; }
    u32::from(paint_pending_scope(thread, queue))
}

pub(super) extern "C" fn invalidate_region(
    thread: &mut Thread<'_>, hwnd: u32, source: Option<&dcpu32_gpi::region::RegionHandle>, children: u32,
) -> u32 {
    let Some(queue) = queue_descriptor(thread) else { return 0; };
    let region = match source.map(|source| source.window_region()).transpose() {
        Ok(region) => region,
        Err(_) => return 0,
    };
    let count = region.as_ref().map_or(wire::WHOLE_UPDATE_REGION, |region| region.rectangles().count() as u16);
    let request = wire::window_request(u16::from(children != 0), count, wire::BEGIN_INVALIDATE_REGION, session_window(hwnd));
    if write_record(queue.1, &request).is_err()
        || region.as_ref().is_some_and(|region| write_region(queue.1, region).is_err())
    {
        return 0;
    }
    u32::from(paint_pending_scope(thread, queue))
}

fn paint_pending_scope(thread: &mut Thread<'_>, queue: (u32, i32)) -> bool {
    let Some((windows, count)) = read_window_scope(queue.1) else { return false; };
    for &window in &windows[..count] {
        if queue_descriptor(thread) != Some(queue) { break; }
        if !thread.defer_placement_paint(window) { paint_if_synchronous(thread, window); }
    }
    true
}

/// # Safety
/// Non-null request pointers reference live native objects with appropriate access.
pub(super) unsafe extern "C" fn scroll_window(
    thread: &mut Thread<'_>, request: &dcpu32_win_user::pmwin::ScrollWindow,
) -> i16 {
    let Some(queue) = queue_descriptor(thread) else { return 0; };
    if request.flags & !(wire::SW_SCROLLCHILDREN | wire::SW_INVALIDATERGN) != 0 { return 0; }
    let target_region = unsafe { request.update_region.as_ref() };
    if target_region.is_some_and(|region| region.window_region().is_err()) { return 0; }
    let Some(mut region) = empty_region_storage() else { return 0; };
    let unpack = |rect: *const RectL| {
        unsafe { rect.as_ref() }.map(|rect| [rect.left, rect.bottom, rect.right, rect.top])
    };
    let hwnd = session_window(request.window);
    let delta = [request.dx, request.dy];
    let record = wire::scroll_window(hwnd, delta, unpack(request.area), unpack(request.clip), request.flags);
    if write_record(queue.1, &record).is_err()
        || read_damage_pages(queue.1, wire::SCROLL_WINDOW, &mut region).is_none()
    {
        return 0;
    }
    let kind = region.kind() as i16;
    let bounds = region.bounds();
    if let Some(target) = target_region {
        if target.replace_window_region(&mut region).is_err() { return 0; }
    }
    if !bounds.is_empty() && !request.update_bounds.is_null() {
        unsafe { request.update_bounds.write(RectL::new(bounds.left, bounds.bottom, bounds.right, bounds.top)); }
    }
    if request.flags & wire::SW_SCROLLCHILDREN != 0 && delta != [0, 0] {
        let enumeration = begin_enum_windows(thread, hwnd);
        if enumeration == 0 { return 0; }
        let mut positions = dcpu32_user::allocator::Buffer::new();
        let mut allocated = true;
        let redraw = if request.flags & wire::SW_INVALIDATERGN != 0 { 0 } else { SWP_NOREDRAW };
        loop {
            let child = get_next_window(thread, enumeration);
            if child == 0 { break; }
            let position = thread.window_position(child);
            // WinGetNextWindow pins each returned handle until WinLockWindow releases it.
            if lock_window(thread, child, 0) != child {
                allocated = false;
                break;
            }
            if let Some(position) = position {
                let position = WindowPos {
                    x: position.x.saturating_add(delta[0]), y: position.y.saturating_add(delta[1]),
                    flags: SWP_MOVE | SWP_NOADJUST | redraw, ..position
                };
                allocated = positions.extend(&[position]).is_ok();
                if !allocated { break; }
            }
        }
        end_enum_windows(thread, enumeration);
        if !allocated || set_window_positions(thread, &positions) != 1 { return 0; }
    }
    if request.flags & wire::SW_INVALIDATERGN != 0 {
        let record = wire::window_request(0, 0, wire::SCROLL_PAINT_SCOPE, 0);
        if write_record(queue.1, &record).is_err() || !paint_pending_scope(thread, queue) { return 0; }
    }
    kind
}

pub(super) extern "C" fn validate_rect(thread: &Thread<'_>, hwnd: u32, bounds: Option<&RectL>, children: u32) -> u32 {
    let Some((_, fd)) = queue_descriptor(thread) else { return 0; };
    let hwnd = session_window(hwnd);
    if let Some(rect) = bounds {
        let request = wire::validate_rectangle(hwnd, [rect.left, rect.bottom, rect.right, rect.top], children != 0);
        return u32::from(write_record(fd, &request).is_ok());
    }
    let flags = u16::from(children != 0);
    u32::from(write_record(fd, &wire::window_request(flags, 0, wire::VALIDATE_WINDOW, hwnd)).is_ok())
}

pub(super) extern "C" fn validate_region(
    thread: &Thread<'_>, hwnd: u32, source: Option<&dcpu32_gpi::region::RegionHandle>, children: u32,
) -> u32 {
    let Some(source) = source else { return validate_rect(thread, hwnd, None, children); };
    let (Some((_, fd)), Ok(region)) = (queue_descriptor(thread), source.window_region()) else { return 0; };
    let request = wire::window_request(
        u16::from(children != 0), region.rectangles().count() as u16,
        wire::BEGIN_VALIDATE_REGION, session_window(hwnd),
    );
    if write_record(fd, &request).is_err() { return 0; }
    u32::from(write_region(fd, &region).is_ok())
}

fn write_region(fd: i32, region: &dcpu32_gpi::region::Region) -> Result<(), u32> {
    const HEADER: usize = wire::REGION_CHUNK.len();
    let mut buffer = [0; wire::UPDATE_REGION_PAGE];
    buffer[..HEADER].copy_from_slice(&wire::REGION_CHUNK);
    let mut used = HEADER;
    for rect in region.rectangles() {
        if used + wire::UPDATE_REGION_RECTANGLE > buffer.len() {
            write_record(fd, &buffer[..used])?;
            used = HEADER;
        }
        for coordinate in [rect.left, rect.bottom, rect.right, rect.top] {
            buffer[used..used + 4].copy_from_slice(&coordinate.to_le_bytes());
            used += 4;
        }
    }
    if used > HEADER { write_record(fd, &buffer[..used])?; }
    Ok(())
}

pub(super) extern "C" fn query_update_rect(thread: &Thread<'_>, hwnd: u32, output: Option<&mut RectL>) -> u32 {
    let (Some((_, fd)), Some(output)) = (queue_descriptor(thread), output) else { return 0; };
    let request = wire::window_request(0, 0, wire::QUERY_DAMAGE, session_window(hwnd));
    let Some(reply) = queue_record::<16>(fd, &request) else { return 0; };
    let [left, bottom, right, top] = core::array::from_fn(|i| i32::from_le_bytes(reply.as_chunks::<4>().0[i]));
    *output = RectL::new(left, bottom, right, top);
    u32::from(!output.is_empty())
}

pub(super) extern "C" fn query_update_region(hwnd: u32, output: Option<&dcpu32_gpi::region::RegionHandle>) -> i16 {
    let Some(output) = output else { return 0; };
    let Some(mut region) = empty_region_storage() else { return 0; };
    if read_update_region(hwnd, wire::QUERY_UPDATE_REGION, &mut region).is_none() {
        return 0;
    }
    output.replace_window_region(&mut region).map_or(0, |kind| kind as i16)
}

pub(super) extern "C" fn exclude_update_region<'a>(
    ps: Option<&mut dcpu32_gpi::Gpi<'a>>, hwnd: u32,
    destination: Option<&'a dcpu32_gpi::region::RegionHandle>,
) -> i16 {
    let (Some(ps), Some(mut damage)) = (ps, empty_region_storage()) else { return 0; };
    let Some(whole) = read_update_region(hwnd, wire::QUERY_EXCLUDED_DAMAGE, &mut damage) else { return 0; };
    if !whole && damage.kind() == dcpu32_gpi::region::RegionKind::Empty {
        return ps.query_clip_box().map_or(0, |(kind, _)| kind as i16);
    }
    let Some(mut work) = empty_region_storage() else { return 0; };
    ps.exclude_window_update_region(&damage, whole, destination, &mut work).map_or(0, |kind| kind as i16)
}

fn read_update_region(hwnd: u32, operation: u32, region: &mut dcpu32_gpi::region::Region) -> Option<bool> {
    let fd = open(wire::PATH, O_RDWR | O_CLOEXEC).ok()?;
    let result = read_update_region_pages(fd, session_window(hwnd), operation, region);
    let _ = close(fd);
    result
}

fn read_update_region_pages(fd: i32, hwnd: u32, operation: u32, region: &mut dcpu32_gpi::region::Region) -> Option<bool> {
    write_record(fd, &wire::window_request(0, 0, operation, hwnd)).ok()?;
    read_damage_pages(fd, operation, region)
}

fn read_damage_pages(fd: i32, operation: u32, region: &mut dcpu32_gpi::region::Region) -> Option<bool> {
    use dcpu32_gpi::{region::Region, Rect};
    use dcpu32_user::allocator::Buffer;

    let mut buffer = [0; wire::UPDATE_REGION_PAGE];
    let mut rects = Buffer::new();
    let mut expected = None;
    loop {
        let length = match read(fd, &mut buffer) {
            Ok(length) => length,
            Err(EINTR) => continue,
            Err(_) => return None,
        };
        let (header, bytes) = buffer.get(..length)?.split_first_chunk::<{wire::UPDATE_REGION_HEADER}>()?;
        let fields = header.as_chunks::<4>().0;
        let [encoded_total, first] = core::array::from_fn(|i| u32::from_le_bytes(fields[i]));
        let total = (encoded_total & !wire::ENTIRE_WINDOW_DAMAGE) as usize;
        let first = first as usize;
        let whole = encoded_total & wire::ENTIRE_WINDOW_DAMAGE != 0;
        if whole && (total != 0 || operation != wire::QUERY_EXCLUDED_DAMAGE) { return None; }
        let (records, tail) = bytes.as_chunks::<{wire::UPDATE_REGION_RECTANGLE}>();
        if total > Region::RECTANGLE_LIMIT || first != rects.len() || first + records.len() > total
            || *expected.get_or_insert(total) != total || !tail.is_empty()
            || (records.is_empty() && first != total)
        {
            return None;
        }
        for record in records {
            let fields = record.as_chunks::<4>().0;
            let [l, b, r, t] = core::array::from_fn(|i| i32::from_le_bytes(fields[i]));
            rects.extend(&[Rect::new(l, b, r, t)]).ok()?;
        }
        if rects.len() == total {
            region.load_disjoint_rects(rects.iter().copied()).ok()?;
            return Some(whole);
        }
    }
}

pub(super) extern "C" fn update_window(thread: &mut Thread<'_>, hwnd: u32) -> u32 {
    let Some(queue) = queue_descriptor(thread) else { return 0; };
    let root = session_window(hwnd);
    let request = wire::window_request(0, 0, wire::WINDOW_UPDATE_SCOPE, root);
    if write_record(queue.1, &request).is_err() { return 0; }
    let Some((windows, count)) = read_window_scope(queue.1) else { return 0; };
    let mut painted = false;
    for &window in &windows[..count] {
        if queue_descriptor(thread) != Some(queue) { break; }
        let Some(proc) = thread.window_proc(window) else { continue; };
        // A preceding window procedure may have changed damage or window ancestry.
        let request = wire::window_relation(wire::WINDOW_UPDATE_TARGET, window, root);
        if queue_reply(queue.1, &request) == Some(1) {
            proc(thread, window, u32::from(wire::WM_PAINT), 0, 0);
            painted = true;
        }
    }
    u32::from(painted)
}

pub(super) extern "C" fn lock_window_update(thread: &mut Thread<'_>, desktop: u32, hwnd: u32) -> u32 {
    if session_window(desktop) != HWND_DESKTOP { return 0; }
    let Some(queue) = queue_descriptor(thread) else { return 0; };
    let Ok(call) = open(wire::SEND_PATH, O_RDWR | O_CLOEXEC) else { return 0; };
    let record = wire::window_relation(wire::LOCK_WINDOW_UPDATE, session_window(hwnd), queue.0);
    let result = write_record(call, &record).and_then(|()| super::await_send(thread, Some(queue), call));
    let _ = close(call);
    result.unwrap_or_default()
}

pub(super) extern "C" fn lock_vis_regions(thread: &mut Thread<'_>, desktop: u32, lock: u32) -> u32 {
    if session_window(desktop) != HWND_DESKTOP { return 0; }
    let Some(queue) = queue_descriptor(thread) else { return 0; };
    let Ok(call) = open(wire::SEND_PATH, O_RDWR | O_CLOEXEC) else { return 0; };
    let request = wire::window_relation(wire::LOCK_VIS_REGIONS, u32::from(lock != 0), queue.0);
    let result = write_record(call, &request).and_then(|()| super::await_send(thread, Some(queue), call));
    let _ = close(call);
    result.unwrap_or_default()
}

fn take_damage_region(
    fd: i32, hwnd: u32, offset: Point, empty_bounds: &mut Option<RectL>,
) -> Option<alloc::boxed::Box<dcpu32_gpi::region::Region>> {
    // Reserve storage before asking the service to take the window's damage.
    let mut region = empty_region_storage()?;
    read_paint_region(fd, hwnd, offset, &mut region, empty_bounds)?;
    Some(region)
}

fn empty_region_storage() -> Option<alloc::boxed::Box<dcpu32_gpi::region::Region>> {
    use alloc::{alloc::{alloc, Layout}, boxed::Box};
    use core::ptr::NonNull;
    use dcpu32_gpi::region::Region;

    static EMPTY: Region = Region::EMPTY;

    let region = NonNull::new(unsafe { alloc(Layout::new::<Region>()) }.cast::<Region>())?;
    // Initialize directly from the static value so no full Region is staged on the stack.
    unsafe {
        core::ptr::copy_nonoverlapping(&EMPTY, region.as_ptr(), 1);
        Some(Box::from_raw(region.as_ptr()))
    }
}

fn read_paint_region(
    fd: i32, hwnd: u32, offset: Point, region: &mut dcpu32_gpi::region::Region, empty_bounds: &mut Option<RectL>,
) -> Option<()> {
    use dcpu32_gpi::Rect;

    write_record(fd, &wire::window_request(0, 0, wire::TAKE_DAMAGE, hwnd)).ok()?;
    let mut reply = [0; wire::PAINT_DAMAGE_BYTES];
    let length = loop {
        match read(fd, &mut reply) {
            Ok(length) => break length,
            Err(EINTR) => continue,
            _ => return None,
        }
    };
    let (header, bytes) = reply.get(..length)?.split_first_chunk::<4>()?;
    if u32::from_le_bytes(*header) == wire::PAINT_LOCKED {
        let (coordinates, tail) = bytes.as_chunks::<4>();
        let [x, y] = coordinates else { return None; };
        if !tail.is_empty() { return None; }
        let (x, y) = (i32::from_le_bytes(*x), i32::from_le_bytes(*y));
        *empty_bounds = Some(RectL::new(x, y, x, y));
        return Some(());
    }
    let (records, tail) = bytes.as_chunks::<{wire::PAINT_RECTANGLE_BYTES}>();
    if !tail.is_empty() || u32::from_le_bytes(*header) as usize != records.len() {
        return None;
    }
    region.load_disjoint_rects(records.iter().map(|record| {
        let fields = record.as_chunks::<2>().0;
        let [left, bottom, right, top] = core::array::from_fn(|i| i32::from(u16::from_le_bytes(fields[i])));
        Rect::new(left.saturating_add(offset.x), bottom.saturating_add(offset.y),
            right.saturating_add(offset.x), top.saturating_add(offset.y))
    })).ok()
}

fn paint_offset(fd: i32, from: u32, to: u32) -> Option<Point> {
    let reply = queue_record::<8>(fd, &wire::window_relation(wire::MAP_OFFSET, from, to))?;
    let [x, y] = reply.as_chunks::<4>().0 else { unreachable!() };
    Some(Point::new(i32::from_le_bytes(*x), i32::from_le_bytes(*y)))
}

fn paint_surface_matches(thread: &Thread<'_>, hwnd: u32, ps: &dcpu32_gpi::Gpi<'_>) -> bool {
    use dcpu32_user::ninep::{HGC_HEIGHT, HGC_WIDTH};

    let (width, height) = (ps.width(), ps.height());
    (1..=HGC_WIDTH as i32).contains(&width) && (1..=HGC_HEIGHT as i32).contains(&height)
        && ps.pixels().len() == width as usize * height as usize
        && thread.window_position(hwnd).is_some_and(|position| (position.width, position.height) == (width, height))
}

/// Paint controls that replace every pixel of their invalid region into a local HPS.
pub(crate) fn paint_opaque(
    thread: &mut Thread<'_>, hwnd: u32,
    draw: impl FnOnce(&mut Thread<'_>, &mut dcpu32_gpi::Gpi<'_>, RectL),
) -> bool {
    use dcpu32_gpi::{Gpi, Rgb, device::CachedWindowPs};
    use alloc::boxed::Box;
    use dcpu32_user::{allocator::Buffer, ninep::{HGC_HEIGHT, HGC_WIDTH}};

    let mut bounds = RectL::EMPTY;
    if query_window_rect(thread, hwnd, Some(&mut bounds)) == 0 { return false; }
    let (width, height) = (bounds.right, bounds.top);
    let mut pixels = Buffer::new();
    if (1..=HGC_WIDTH as i32).contains(&width) && (1..=HGC_HEIGHT as i32).contains(&height)
        && is_child(thread, hwnd, HWND_DESKTOP) != 0
        && pixels.resize(width as usize * height as usize, 0).is_ok()
    {
        if let Ok(ps) = Gpi::new(&mut pixels, width as u32, height as u32, &[Rgb::BLACK, Rgb::WHITE]) {
            let mut ps = Box::write(Box::new_uninit(), ps);
            if crate::gpi_window_dc::select_system_font(&mut ps).is_ok() {
                let mut paint = Paint::new(&mut ps);
                let mut damage = RectL::EMPTY;
                if begin_paint(thread, hwnd, &mut paint, Some(&mut damage)) != 0 {
                    if damage != RectL::EMPTY { draw(thread, paint.presentation_space(), damage); }
                    end_paint(thread, &mut paint);
                    return true;
                }
            }
        }
    }

    let mut slot = Box::write(Box::new_uninit(), CachedWindowPs::default());
    let mut paint = Paint::cached(&mut slot);
    let mut damage = RectL::EMPTY;
    if begin_paint(thread, hwnd, &mut paint, Some(&mut damage)) == 0 { return false; }
    draw(thread, paint.presentation_space(), damage);
    end_paint(thread, &mut paint);
    true
}

pub(super) extern "C" fn begin_paint(
    thread: &Thread<'_>, hwnd: u32, paint: &mut Paint<'_, '_>, output: Option<&mut RectL>,
) -> u32 {
    let Some((queue, fd)) = queue_descriptor(thread) else { return 0; };
    let Some(colors) = system_colors() else { return 0; };
    let hwnd = session_window(hwnd);
    if !paint.prepare(|slot| crate::gpi_window_dc::open_cached_ps(hwnd, None, slot).is_ok()) {
        return 0;
    }
    let Ok(guard) = open(wire::PATH, O_RDWR | O_CLOEXEC) else {
        paint.cancel_preparation();
        return 0;
    };
    let request = wire::window_relation(wire::SUPPRESS_PAINT_CURSOR, hwnd, queue);
    if write_record(guard, &request).is_err() {
        let _ = close(guard);
        paint.cancel_preparation();
        return 0;
    }
    paint.hold_paint_cursor(guard, |fd| { let _ = close(fd); });
    let bounds = begin_prepared_paint(thread, queue, fd, hwnd, paint);
    let Some(bounds) = bounds else {
        paint.cancel_preparation();
        return 0;
    };
    paint.presentation_space().set_system_colors(colors);
    if let Some(output) = output { *output = bounds; }
    1
}

fn begin_prepared_paint(
    thread: &Thread<'_>, queue: u32, fd: i32, hwnd: u32, paint: &mut Paint<'_, '_>,
) -> Option<RectL> {
    let ps = paint.presentation_space();
    let raster = ps.raster_window();
    let mut offset = Point::default();
    let mut empty_bounds = None;
    let empty_raster = if let Some(window) = raster {
        offset = paint_offset(fd, hwnd, window)?;
        let Point { x, y } = paint_offset(fd, HWND_DESKTOP, window)?;
        RectL::new(x, y, x, y)
    } else {
        if !paint_surface_matches(thread, hwnd, ps) { return None; }
        RectL::EMPTY
    };
    let bounds = paint.begin_region(queue, hwnd, || take_damage_region(fd, hwnd, offset, &mut empty_bounds))?;
    if raster.is_none() { return Some(empty_bounds.unwrap_or(bounds)); }
    match paint.presentation_space().device_clip_bounds() {
        Ok(rect) if rect.is_empty() => Some(empty_raster),
        Ok(rect) => Some(RectL::new(rect.left, rect.bottom, rect.right, rect.top)),
        Err(_) => {
            paint.end(queue, |hwnd, _, ps| {
                if let Some(region) = ps.paint_damage_clip() {
                    for rect in region.rectangles() {
                        let bounds = [rect.left.saturating_sub(offset.x), rect.bottom.saturating_sub(offset.y),
                            rect.right.saturating_sub(offset.x), rect.top.saturating_sub(offset.y)];
                        let _ = write_record(fd, &wire::invalidate(hwnd, Some(bounds), false));
                    }
                }
                false
            });
            None
        }
    }
}

pub(super) extern "C" fn end_paint(thread: &Thread<'_>, paint: &mut Paint<'_, '_>) -> u32 {
    let Some((queue, fd)) = queue_descriptor(thread) else { return 0; };
    u32::from(paint.end(queue, |hwnd, _, ps| {
        if ps.raster_window().is_some() { return true; }
        let Some(region) = ps.paint_damage_clip() else { return false; };
        let published = paint_surface_matches(thread, hwnd, ps) && region.rectangles().all(|rect| {
            let bounds = RectL::new(rect.left, rect.bottom, rect.right, rect.top);
            crate::hgc::publish_pm_paint(hwnd, bounds, ps).is_ok()
        });
        if !published {
            for rect in region.rectangles() {
                let bounds = [rect.left, rect.bottom, rect.right, rect.top];
                let _ = write_record(fd, &wire::invalidate(hwnd, Some(bounds), false));
            }
        }
        published
    }))
}
pub(super) extern "C" fn destroy_window(thread: &mut Thread<'_>, hwnd: u32) -> u32 {
    u32::from(release_window(thread, hwnd, true))
}

pub(super) fn local_frame_message(id: u32) -> bool {
    use dcpu32_win_user::pmwin::{WM_CALCFRAMERECT, WM_FORMATFRAME, WM_OWNERPOSCHANGE, WM_QUERYBORDERSIZE, WM_QUERYTRACKINFO, WM_TRANSLATEACCEL};
    matches!(id, WM_ADJUSTWINDOWPOS | dcpu32_win_user::pmwin::WM_ADJUSTFRAMEPOS | WM_CALCFRAMERECT | WM_FORMATFRAME | WM_QUERYBORDERSIZE
        | WM_OWNERPOSCHANGE | WM_WINDOWPOSCHANGED | WM_CALCVALIDRECTS | WM_QUERYTRACKINFO | WM_TRANSLATEACCEL)
}

pub(super) fn local_control_message(id: u32) -> bool {
    use dcpu32_win_user::pmwin::{WM_QUERYWINDOWPARAMS, WM_SETWINDOWPARAMS};
    matches!(id, WM_QUERYWINDOWPARAMS | WM_SETWINDOWPARAMS)
        || id == size_border::QUERY_SIZE || id == icon_text::ADJUST_POSITION || menu::local_pointer_message(id)
        || static_control::local_pointer_message(id) || list_box::local_pointer_message(id)
}

pub(super) extern "C" fn dispatch_message(thread: &mut Thread<'_>, anchor: u32, message: Option<&Message>) -> usize {
    if !thread.valid_anchor(anchor) || queue_descriptor(thread).is_none() { return 0; }
    let Some(message) = message else { return 0; };
    if message.window == 0 {
        return super::queue_proc::window_proc(
            thread, dcpu32_win_user::pmwin::HMQ_CURRENT, message.id, message.param1 as usize, message.param2 as usize,
        );
    }
    if local_frame_message(message.id) || local_control_message(message.id) { return 0; }
    if session_window(message.window) == HWND_DESKTOP {
        return desktop::procedure(thread, message.window, message.id, message.param1 as usize, message.param2 as usize);
    }
    let Some(proc) = thread.window_proc(message.window).or_else(|| transferred_window_proc(message.window)) else {
        return 0;
    };
    proc(thread, message.window, message.id, message.param1 as usize, message.param2 as usize)
}

pub(super) extern "C" fn query_window_pos(thread: &Thread<'_>, hwnd: u32, output: Option<&mut WindowPos>) -> u32 {
    if queue_descriptor(thread).is_none() { return 0; }
    let Some(output) = output else { return 0; };
    let Some(position) = query_placement(thread, hwnd) else {
        // SEVERITY_ERROR and PMERR_INVALID_HWND.
        thread.record_error(0x0008_1001, &[
            c"WIN00001E The window handle is invalid.",
            c"WinQueryWindowPos could not find this window.",
            c"Use the handle of an existing window.",
        ]);
        return 0;
    };
    *output = position;
    1
}
