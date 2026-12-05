use core::{cell::UnsafeCell, sync::atomic::{AtomicU32, Ordering}};
use dcpu32_user::{getpid, process::sched_yield, EINTR};
use dcpu32_win_user::pmwin::{
    ClassInfo, CreateWindow, Message, Thread, WindowPos, WindowProc, DESKTOP_WINDOW, HWND_BOTTOM, HWND_DESKTOP,
    HWND_TOP, OBJECT_WINDOW, SWP_HIDE, SWP_MOVE, SWP_NOADJUST, SWP_RESTORE, SWP_SIZE,
    SWP_ZORDER, WM_ADJUSTWINDOWPOS, WM_CREATE, WM_DESTROY,
};

use super::{owner, read, wire, write_record};

const CLASS_NAME_LIMIT: usize = 255;
const CLASS_LIMIT: usize = 32;
const CLASS_WINDOW_STYLES: u32 = 0x2000_0000 | 0x1000_0000 | 0x0800_0000 | 0x0400_0000 | 0x0200_0000;
const PRIVATE_OBJECT_CLASS_STYLES: u32 = CLASS_WINDOW_STYLES | 0x0001 | 0x0004 | 0x0008;

struct Class {
    name: [u8; CLASS_NAME_LIMIT],
    len: usize,
    info: ClassInfo,
}

struct ClassTable {
    process: u32,
    classes: [Option<Class>; CLASS_LIMIT],
}

struct ClassRegistry {
    locking_process: AtomicU32,
    table: UnsafeCell<ClassTable>,
}

// Each address space owns its table. All access within it holds the PID-tagged lock.
unsafe impl Sync for ClassRegistry {}

static CLASSES: ClassRegistry = ClassRegistry {
    locking_process: AtomicU32::new(0),
    table: UnsafeCell::new(ClassTable { process: 0, classes: [const { None }; CLASS_LIMIT] }),
};

impl ClassRegistry {
    fn with_classes<T>(&self, action: impl FnOnce(&mut [Option<Class>; CLASS_LIMIT]) -> T) -> Option<T> {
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
            table.process = process;
        }
        let result = action(&mut table.classes);
        self.locking_process.store(0, Ordering::Release);
        Some(result)
    }
}

unsafe fn class_name<'a>(name: *const u8) -> Option<&'a [u8]> {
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

extern "C" fn default_object_proc(_: &mut Thread<'_>, _: u32, _: u32, _: usize, _: usize) -> usize {
    0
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

pub(super) unsafe extern "C" fn register_class(
    thread: &Thread<'_>, anchor: u32, name: *const u8, proc: Option<WindowProc>, style: u32, window_data: u32,
) -> u32 {
    if !thread.valid_anchor(anchor) || style & !PRIVATE_OBJECT_CLASS_STYLES != 0 || window_data != 0 {
        return 0;
    }
    let Some(name) = (unsafe { class_name(name) }) else { return 0; };
    u32::from(CLASSES.with_classes(|classes| {
        if classes.iter().flatten().any(|class| &class.name[..class.len] == name) {
            return false;
        }
        let Some(slot) = classes.iter_mut().find(|class| class.is_none()) else { return false; };
        let mut bytes = [0; CLASS_NAME_LIMIT];
        bytes[..name.len()].copy_from_slice(name);
        let info = ClassInfo { proc: Some(proc.unwrap_or(default_object_proc)), style, window_data };
        *slot = Some(Class { name: bytes, len: name.len(), info });
        true
    }).unwrap_or(false))
}

fn private_class(name: &[u8]) -> Option<ClassInfo> {
    CLASSES.with_classes(|classes| {
        classes.iter().flatten().find(|class| &class.name[..class.len] == name).map(|class| class.info)
    }).flatten()
}

pub(super) unsafe extern "C" fn query_class_info(
    thread: &Thread<'_>, anchor: u32, name: *const u8, output: Option<&mut ClassInfo>,
) -> u32 {
    if !thread.valid_anchor(anchor) { return 0; }
    let (Some(name), Some(output)) = (unsafe { class_name(name) }, output) else { return 0; };
    let Some(info) = private_class(name) else { return 0; };
    *output = info;
    1
}

fn release_window(thread: &mut Thread<'_>, hwnd: u32, notify: bool) -> bool {
    let Some(queue) = queue_descriptor(thread) else { return false; };
    if !thread.begin_window_destruction(hwnd) { return false; }
    if notify {
        let mut previous = 0;
        while let Some((window, proc)) = thread.next_destroying_window(hwnd, previous) {
            proc(thread, window, WM_DESTROY, 0, 0);
            previous = window;
        }
    }
    // The callback can destroy the queue. That operation releases each server HWND.
    let removed = queue_descriptor(thread) != Some(queue)
        || write_record(queue.1, &wire::window_request(0, 0, wire::DESTROY_WINDOW, hwnd)).is_ok();
    thread.end_window_destruction(hwnd, removed);
    removed
}

pub(super) unsafe extern "C" fn create_window(thread: &mut Thread<'_>, create: &CreateWindow) -> u32 {
    const WS_VISIBLE: u32 = 0x8000_0000;
    if !thread.window_child_allowed(create.parent) || create.owner != 0
        || create.style & WS_VISIBLE != 0 || !create.presentation.is_null()
        || !matches!(create.behind, HWND_TOP | HWND_BOTTOM)
    {
        return 0;
    }
    let Some((_, queue)) = queue_descriptor(thread) else { return 0; };
    let Some(name) = (unsafe { class_name(create.class) }) else { return 0; };
    let Some(proc) = private_class(name).and_then(|class| class.proc) else { return 0; };

    let parent = if create.parent == OBJECT_WINDOW { wire::HWND_OBJECT } else { create.parent };
    let mut reply = [0; 4];
    if write_record(queue, &wire::window_request(0, 0, wire::CREATE_WINDOW, parent)).is_err() {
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
        flags: SWP_SIZE | SWP_MOVE | SWP_ZORDER | SWP_HIDE | SWP_RESTORE, height: create.height, width: create.width,
        y: create.y, x: create.x, behind: create.behind, window: hwnd, reserved: [0; 2],
    };
    if !thread.remember_window(hwnd, parent, proc, position) {
        let _ = write_record(queue, &wire::window_request(0, 0, wire::DESTROY_WINDOW, hwnd));
        return 0;
    }

    let mut info = *create;
    info.parent = if parent == wire::HWND_OBJECT { OBJECT_WINDOW } else { parent };
    let info_ptr = &mut info as *mut CreateWindow;
    if proc(thread, hwnd, WM_CREATE, create.control as usize, info_ptr as usize) != 0 {
        release_window(thread, hwnd, false);
        return 0;
    }
    if thread.window_proc(hwnd).is_none() {
        return 0;
    }
    let mut adjusted = position;
    adjusted.flags = SWP_SIZE | SWP_MOVE | SWP_ZORDER | SWP_NOADJUST;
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
    if thread.set_window_position(hwnd, position) { hwnd } else { 0 }
}

pub(super) extern "C" fn destroy_window(thread: &mut Thread<'_>, hwnd: u32) -> u32 {
    u32::from(release_window(thread, hwnd, true))
}

pub(super) extern "C" fn dispatch_message(thread: &mut Thread<'_>, anchor: u32, message: Option<&Message>) -> usize {
    if !thread.valid_anchor(anchor) || queue_descriptor(thread).is_none() { return 0; }
    let Some(message) = message else { return 0; };
    let Some(proc) = thread.window_proc(message.window) else { return 0; };
    proc(thread, message.window, message.id, message.param1 as usize, message.param2 as usize)
}

pub(super) extern "C" fn query_window_pos(thread: &Thread<'_>, hwnd: u32, output: Option<&mut WindowPos>) -> u32 {
    if queue_descriptor(thread).is_none() { return 0; }
    let (Some(position), Some(output)) = (thread.window_position(hwnd), output) else { return 0; };
    *output = position;
    1
}
