//! Native DCPU-32 PMWIN entry points using the OS/2 4.99 export ordinals.
#![no_std]

use dcpu32_win_user::pmwin::{ClipboardInput, ClipboardOutput, ClassInfo, CreateWindow, Message, Paint, PostStamp, QueueApi, RectL, Thread, WindowPos, WindowProc};
use dcpu32_gpi::Gpi;
use dcpu32_gpi::bitmap::{Bitmap, LoadBitmap};
use dcpu32_win_user::Point;
use dcpu32_win_user::pmwin::{CreateStdWindow, CursorInfo, FrameCreateData, PointerImage};

#[path = "pmwin/rects.rs"]
mod rects;
#[path = "pmwin/engine_regions.rs"]
mod engine_regions;
#[path = "pmwin/engine_text.rs"]
mod engine_text;
#[path = "pmwin/engine_bitmap.rs"]
mod engine_bitmap;
#[path = "pmwin/engine_blt.rs"]
mod engine_blt;
#[path = "pmwin/engine_dc.rs"]
mod engine_dc;
#[path = "pmwin/keyboard.rs"]
mod keyboard;
#[path = "pmwin/heap.rs"]
mod heap;
#[path = "pmwin/thread_support.rs"]
mod thread_support;

unsafe extern "C" {
    static DCPU32_PMWIN_QUEUE: QueueApi;
}

/// A nonempty array must contain count readable WindowPos records.
#[link_section = ".text.os2.285"]
#[no_mangle]
pub unsafe extern "C" fn WINSAVEWINDOWPOS(
    thread: &mut Thread<'_>, handle: u32, positions: *const WindowPos, count: u16,
) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.save_window_pos)(thread, handle, positions, count) }
}

#[link_section = ".text.os2.198"]
#[no_mangle]
pub extern "C" fn WINSCREENSWITCH(to_text: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.switch_screen)(to_text) }
}

#[link_section = ".text.os2.200"]
#[no_mangle]
pub extern "C" fn WINQUERYHUNGPROCESS(process: Option<&mut u32>, thread: Option<&mut u32>) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.query_hung_process)(process, thread) }
}

#[link_section = ".text.os2.259"]
#[no_mangle]
pub extern "C" fn LOADMODULEHANDLE(handle: usize) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.retain_module_handle)(handle) }
}

#[link_section = ".text.os2.271"]
#[no_mangle]
pub extern "C" fn WININITIALIZESYSTEM() -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.initialize_system)() }
}

#[link_section = ".text.os2.273"]
#[no_mangle]
pub extern "C" fn WINLOCKSTARTINPUT(target_process: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.lock_start_input)(target_process) }
}

#[link_section = ".text.os2.272"]
#[no_mangle]
pub extern "C" fn WINTERMINATESYSTEM() -> u32 {
    1
}

#[link_section = ".text.os2.509"]
#[no_mangle]
pub extern "C" fn WINPROFCONTROL(_command: u32) {}

#[link_section = ".text.os2.274"]
#[no_mangle]
pub extern "C" fn WINMSGSEMWAIT(thread: &mut Thread<'_>, descriptor: i32, timeout_ms: i32) -> u32 {
    let request = dcpu32_win_user::pmwin::MsgSemaphoreWait { descriptors: core::slice::from_ref(&descriptor), timeout_ms };
    let mut ready = 0;
    unsafe { (DCPU32_PMWIN_QUEUE.msg_semaphore_wait)(thread, &request, &mut ready) }
}

#[link_section = ".text.os2.275"]
#[no_mangle]
pub extern "C" fn WINMSGMUXSEMWAIT(
    thread: &mut Thread<'_>, request: &dcpu32_win_user::pmwin::MsgSemaphoreWait<'_>, ready: &mut u16,
) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.msg_semaphore_wait)(thread, request, ready) }
}

#[link_section = ".text.os2.197"]
#[no_mangle]
pub extern "C" fn WINSYNCSTARTPGM(program: &dcpu32_win_user::pmwin::SyncProgram<'_>) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.sync_start_program)(program) }
}

#[link_section = ".text.os2.199"]
#[no_mangle]
pub extern "C" fn WINRESETHANG() -> u32 {
    1
}

#[link_section = ".text.os2.201"]
#[no_mangle]
pub extern "C" fn WINQUITAPP(_app: u32) -> u32 {
    1
}

#[link_section = ".text.os2.510"]
#[no_mangle]
pub extern "C" fn DEBUGINPUT(_buffer: *mut u8) -> u32 {
    1
}

#[link_section = ".text.os2.511"]
#[no_mangle]
pub extern "C" fn DEBUGOUTPUT() -> u32 {
    1
}

#[link_section = ".text.os2.512"]
#[no_mangle]
pub extern "C" fn DEBUGCURPOS() -> u32 {
    1
}

#[link_section = ".text.os2.513"]
#[no_mangle]
pub extern "C" fn DEBUGCLS(_reserved: u32) -> u32 {
    1
}

#[link_section = ".text.os2.514"]
#[no_mangle]
pub extern "C" fn WINDEBUGBREAK() {
    unsafe { (DCPU32_PMWIN_QUEUE.debug_break)() }
}

#[link_section = ".text.os2.1"]
#[no_mangle]
pub extern "C" fn WINQUERYDESKTOPWINDOW(thread: &Thread<'_>, anchor: u32, device: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.query_desktop_window)(thread, anchor, device) }
}

#[link_section = ".text.os2.98"]
#[no_mangle]
pub extern "C" fn WINCREATECURSOR(
    thread: &Thread<'_>, hwnd: u32, position: &Point, size: &Point, flags: u32, clip: Option<&RectL>,
) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.create_cursor)(thread, hwnd, position, size, flags, clip) }
}

#[link_section = ".text.os2.99"]
#[no_mangle]
pub extern "C" fn WINDESTROYCURSOR(thread: &Thread<'_>, hwnd: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.destroy_cursor)(thread, hwnd) }
}

#[link_section = ".text.os2.100"]
#[no_mangle]
pub extern "C" fn WINSHOWCURSOR(thread: &Thread<'_>, hwnd: u32, show: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.show_cursor)(thread, hwnd, show) }
}

#[link_section = ".text.os2.101"]
#[no_mangle]
pub extern "C" fn WINQUERYCURSORINFO(desktop: u32, output: Option<&mut CursorInfo>) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.query_cursor)(desktop, output) }
}

#[link_section = ".text.os2.143"]
#[no_mangle]
pub extern "C" fn WINCALCFRAMERECT(thread: &mut Thread<'_>, hwnd: u32, rect: Option<&mut RectL>, client: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.calc_frame_rect)(thread, hwnd, rect, client) }
}

#[link_section = ".text.os2.147"]
#[no_mangle]
pub extern "C" fn WINGETMAXPOSITION(thread: &Thread<'_>, hwnd: u32, output: Option<&mut WindowPos>) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.get_max_position)(thread, hwnd, output) }
}

#[link_section = ".text.os2.146"]
#[no_mangle]
pub extern "C" fn WINGETMINPOSITION(
    thread: &Thread<'_>, hwnd: u32, output: Option<&mut WindowPos>, preferred: Option<&Point>,
) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.get_min_position)(thread, hwnd, output, preferred) }
}

/// # Safety
/// The rectangle pointers and the output array must be valid for the provided lengths.
#[link_section = ".text.os2.142"]
#[no_mangle]
pub unsafe extern "C" fn WINFORMATFRAME(
    thread: &Thread<'_>, hwnd: u32, frame: *const RectL, positions: *mut WindowPos, capacity: u16, client: *mut RectL,
) -> i16 {
    unsafe { (DCPU32_PMWIN_QUEUE.format_frame)(thread, hwnd, frame, positions, capacity, client) }
}

/// # Safety
/// Non-null parameters must point to valid native inputs and a writable client handle.
#[link_section = ".text.os2.140"]
#[no_mangle]
pub unsafe extern "C" fn WINCREATESTDWINDOW(thread: &mut Thread<'_>, create: &CreateStdWindow) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.create_std_window)(thread, create) }
}

/// # Safety
/// The control data must be readable, and a non-null title must be NUL-terminated.
#[link_section = ".text.os2.141"]
#[no_mangle]
pub unsafe extern "C" fn WINCREATEFRAMECONTROLS(
    thread: &mut Thread<'_>, hwnd: u32, data: *const FrameCreateData, title: *const u8, module: u32,
) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.create_frame_controls)(thread, hwnd, data, title, module) }
}

#[link_section = ".text.os2.2"]
#[no_mangle]
pub extern "C" fn WINQUERYOBJECTWINDOW(desktop: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.query_object_window)(desktop) }
}

/// # Safety
/// The class name must point to a readable NUL-terminated string.
#[link_section = ".text.os2.3"]
#[no_mangle]
pub unsafe extern "C" fn WINREGISTERCLASS(
    thread: &Thread<'_>, anchor: u32, name: *const u8, proc: Option<WindowProc>, style: u32, window_data: u32,
) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.register_class)(thread, anchor, name, proc, style, window_data) }
}

/// # Safety
/// The class name must point to a readable NUL-terminated string.
#[link_section = ".text.os2.5"]
#[no_mangle]
pub unsafe extern "C" fn WINQUERYCLASSINFO(
    thread: &Thread<'_>, anchor: u32, name: *const u8, output: Option<&mut ClassInfo>,
) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.query_class_info)(thread, anchor, name, output) }
}

/// # Safety
/// The class name must be readable. The window procedure defines the validity requirements for control data.
/// # Safety
/// Output must hold at least capacity bytes, or a full class name plus NUL when capacity is zero.
#[link_section = ".text.os2.4"]
#[no_mangle]
pub unsafe extern "C" fn WINQUERYCLASSNAME(
    thread: &Thread<'_>, hwnd: u32, capacity: i16, output: *mut u8,
) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.query_class_name)(thread, hwnd, capacity, output) }
}

#[link_section = ".text.os2.6"]
#[no_mangle]
pub unsafe extern "C" fn WINCREATEWINDOW(thread: &mut Thread<'_>, create: &CreateWindow) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.create_window)(thread, create) }
}

#[link_section = ".text.os2.7"]
#[no_mangle]
pub extern "C" fn WINDESTROYWINDOW(thread: &mut Thread<'_>, hwnd: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.destroy_window)(thread, hwnd) }
}

#[link_section = ".text.os2.10"]
#[no_mangle]
pub extern "C" fn WINQUERYWINDOWPOS(thread: &Thread<'_>, hwnd: u32, output: Option<&mut WindowPos>) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.query_window_pos)(thread, hwnd, output) }
}

#[link_section = ".text.os2.8"]
#[no_mangle]
pub extern "C" fn WINSETWINDOWPOS(thread: &mut Thread<'_>, position: &WindowPos) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.set_window_pos)(thread, position) }
}

/// # Safety
/// For a nonzero count, positions must point to count readable WindowPos records.
#[link_section = ".text.os2.9"]
#[no_mangle]
pub unsafe extern "C" fn WINSETMULTWINDOWPOS(
    thread: &mut Thread<'_>, anchor: u32, positions: *const WindowPos, count: u16,
) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.set_mult_window_pos)(thread, anchor, positions, count) }
}

#[link_section = ".text.os2.11"]
#[no_mangle]
pub extern "C" fn WINENABLEWINDOW(thread: &mut Thread<'_>, hwnd: u32, enable: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.enable_window)(thread, hwnd, enable) }
}

#[link_section = ".text.os2.12"]
#[no_mangle]
pub extern "C" fn WINISWINDOWENABLED(thread: &Thread<'_>, hwnd: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.is_window_enabled)(thread, hwnd) }
}

#[link_section = ".text.os2.13"]
#[no_mangle]
pub extern "C" fn WINSHOWWINDOW(thread: &mut Thread<'_>, hwnd: u32, show: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.show_window)(thread, hwnd, show) }
}

#[link_section = ".text.os2.14"]
#[no_mangle]
pub extern "C" fn WINENABLEWINDOWUPDATE(thread: &Thread<'_>, hwnd: u32, enable: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.enable_window_update)(thread, hwnd, enable) }
}

#[link_section = ".text.os2.15"]
#[no_mangle]
pub extern "C" fn WINISWINDOWVISIBLE(thread: &Thread<'_>, hwnd: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.is_window_visible)(thread, hwnd) }
}

#[link_section = ".text.os2.19"]
#[no_mangle]
pub extern "C" fn WINWINDOWFROMID(thread: &Thread<'_>, parent: u32, id: u16) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.window_from_id)(thread, parent, id) }
}

/// # Safety
/// For a nonempty ID range, output must point to a writable HWND per ID.
#[link_section = ".text.os2.20"]
#[no_mangle]
pub unsafe extern "C" fn WINMULTWINDOWFROMIDS(
    thread: &Thread<'_>, parent: u32, output: *mut u32, first: u16, last: u16,
) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.mult_window_from_ids)(thread, parent, output, first, last) }
}

#[link_section = ".text.os2.21"]
#[no_mangle]
pub extern "C" fn WINISWINDOW(thread: &Thread<'_>, anchor: u32, hwnd: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.is_window)(thread, anchor, hwnd) }
}

#[link_section = ".text.os2.22"]
#[no_mangle]
pub extern "C" fn WINISCHILD(thread: &Thread<'_>, hwnd: u32, parent: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.is_child)(thread, hwnd, parent) }
}

#[link_section = ".text.os2.23"]
#[no_mangle]
pub extern "C" fn WINSETPARENT(thread: &Thread<'_>, hwnd: u32, parent: u32, redraw: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.set_parent)(thread, hwnd, parent, redraw) }
}

#[link_section = ".text.os2.24"]
#[no_mangle]
pub extern "C" fn WINSETOWNER(thread: &Thread<'_>, hwnd: u32, owner: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.set_owner)(thread, hwnd, owner) }
}

#[link_section = ".text.os2.25"]
#[no_mangle]
pub extern "C" fn WINQUERYWINDOW(thread: &Thread<'_>, hwnd: u32, relation: u16, lock: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.query_window)(thread, hwnd, relation, lock) }
}

#[link_section = ".text.os2.26"]
#[no_mangle]
pub extern "C" fn WINQUERYWINDOWRECT(thread: &Thread<'_>, hwnd: u32, output: Option<&mut RectL>) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.query_window_rect)(thread, hwnd, output) }
}

#[link_section = ".text.os2.27"]
#[no_mangle]
pub extern "C" fn WINQUERYWINDOWPROCESS(
    thread: &Thread<'_>, hwnd: u32, pid: Option<&mut u32>, tid: Option<&mut u32>,
) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.query_window_process)(thread, hwnd, pid, tid) }
}

#[link_section = ".text.os2.28"]
#[no_mangle]
pub extern "C" fn WINSETWINDOWUSHORT(thread: &Thread<'_>, hwnd: u32, index: i16, value: u16) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.set_window_ushort)(thread, hwnd, index, value) }
}

#[link_section = ".text.os2.29"]
#[no_mangle]
pub extern "C" fn WINQUERYWINDOWUSHORT(thread: &Thread<'_>, hwnd: u32, index: i16) -> u16 {
    unsafe { (DCPU32_PMWIN_QUEUE.query_window_ushort)(thread, hwnd, index) }
}

#[link_section = ".text.os2.30"]
#[no_mangle]
pub extern "C" fn WINSETWINDOWULONG(thread: &Thread<'_>, hwnd: u32, index: i16, value: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.set_window_ulong)(thread, hwnd, index, value) }
}

#[link_section = ".text.os2.31"]
#[no_mangle]
pub extern "C" fn WINQUERYWINDOWULONG(thread: &Thread<'_>, hwnd: u32, index: i16) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.query_window_ulong)(thread, hwnd, index) }
}

#[link_section = ".text.os2.269"]
#[no_mangle]
pub extern "C" fn WINQUERYWINDOWPTR(thread: &Thread<'_>, hwnd: u32, index: i16) -> *mut core::ffi::c_void {
    if index == dcpu32_win_user::pmwin::QWP_PFNWP {
        return unsafe { (DCPU32_PMWIN_QUEUE.query_window_proc)(hwnd) }
            .map_or(core::ptr::null_mut(), |proc| proc as *mut core::ffi::c_void);
    }
    WINQUERYWINDOWULONG(thread, hwnd, index) as usize as *mut core::ffi::c_void
}

/// # Safety
/// For QWP_PFNWP, a non-null value must be callable as a WindowProc.
#[link_section = ".text.os2.270"]
#[no_mangle]
pub unsafe extern "C" fn WINSETWINDOWPTR(
    thread: &Thread<'_>, hwnd: u32, index: i16, value: *const core::ffi::c_void,
) -> u32 {
    if index == dcpu32_win_user::pmwin::QWP_PFNWP {
        if value.is_null() { return 0; }
        let proc = unsafe { core::mem::transmute::<*const core::ffi::c_void, WindowProc>(value) };
        return u32::from(WINSUBCLASSWINDOW(hwnd, Some(proc)).is_some());
    }
    let Ok(value) = u32::try_from(value as usize) else { return 0; };
    WINSETWINDOWULONG(thread, hwnd, index, value)
}

#[link_section = ".text.os2.278"]
#[no_mangle]
pub extern "C" fn WINSETWINDOWBITS(thread: &Thread<'_>, hwnd: u32, index: i16, value: u32, mask: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.set_window_bits)(thread, hwnd, index, value, mask) }
}

#[link_section = ".text.os2.32"]
#[no_mangle]
pub extern "C" fn WINBEGINENUMWINDOWS(thread: &Thread<'_>, parent: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.begin_enum_windows)(thread, parent) }
}

#[link_section = ".text.os2.33"]
#[no_mangle]
pub extern "C" fn WINGETNEXTWINDOW(thread: &Thread<'_>, enumeration: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.get_next_window)(thread, enumeration) }
}

#[link_section = ".text.os2.34"]
#[no_mangle]
pub extern "C" fn WINENDENUMWINDOWS(thread: &Thread<'_>, enumeration: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.end_enum_windows)(thread, enumeration) }
}

#[link_section = ".text.os2.35"]
#[no_mangle]
pub extern "C" fn WINWINDOWFROMPOINT(thread: &mut Thread<'_>, hwnd: u32, point: Option<&Point>, descendants: u32, lock: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.window_from_point)(thread, hwnd, point, descendants, lock) }
}

/// # Safety
/// For nonzero count, points must refer to that many writable POINTL values.
#[link_section = ".text.os2.36"]
#[no_mangle]
pub unsafe extern "C" fn WINMAPWINDOWPOINTS(thread: &Thread<'_>, from: u32, to: u32, points: *mut Point, count: i32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.map_window_points)(thread, from, to, points, count) }
}

#[link_section = ".text.os2.38"]
#[no_mangle]
pub extern "C" fn WINLOCKWINDOW(thread: &Thread<'_>, hwnd: u32, acquire: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.lock_window)(thread, hwnd, acquire) }
}

#[link_section = ".text.os2.39"]
#[no_mangle]
pub extern "C" fn WINQUERYWINDOWLOCKCOUNT(thread: &Thread<'_>, hwnd: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.query_window_lock_count)(thread, hwnd) }
}

#[link_section = ".text.os2.41"]
#[no_mangle]
pub extern "C" fn WINOPENWINDOWDC(
    hwnd: u32, dc: Option<&dcpu32_gpi::device::NativeDc<'_>>,
) -> *const () {
    unsafe { (DCPU32_PMWIN_QUEUE.open_window_dc)(hwnd, dc) }
}

#[link_section = ".text.os2.57"]
#[no_mangle]
pub extern "C" fn WINWINDOWFROMDC(thread: &Thread<'_>, dc: *const ()) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.window_from_dc)(thread, dc) }
}

#[link_section = ".text.os2.265"]
#[no_mangle]
pub extern "C" fn WINQUERYWINDOWDC(thread: &Thread<'_>, hwnd: u32) -> *const () {
    unsafe { (DCPU32_PMWIN_QUEUE.query_window_dc)(thread, hwnd) }
}

#[link_section = ".text.os2.42"]
#[no_mangle]
pub extern "C" fn WINGETSCREENPS(desktop: u32, slot: Option<&mut dcpu32_gpi::device::CachedWindowPs<'_>>) -> *mut () {
    unsafe { (DCPU32_PMWIN_QUEUE.get_screen_ps)(desktop, slot) }
}

#[link_section = ".text.os2.43"]
#[no_mangle]
pub extern "C" fn WINGETPS(hwnd: u32, slot: Option<&mut dcpu32_gpi::device::CachedWindowPs<'_>>) -> *mut () {
    unsafe { (DCPU32_PMWIN_QUEUE.get_ps)(hwnd, slot) }
}

#[link_section = ".text.os2.44"]
#[no_mangle]
pub extern "C" fn WINRELEASEPS(hps: *const (), slot: Option<&mut dcpu32_gpi::device::CachedWindowPs<'_>>) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.release_ps)(hps, slot) }
}

#[link_section = ".text.os2.279"]
#[no_mangle]
pub extern "C" fn WINGETCLIPPS(
    hwnd: u32, clip_window: u32, flags: u32, slot: Option<&mut dcpu32_gpi::device::CachedWindowPs<'_>>,
) -> *mut () {
    unsafe { (DCPU32_PMWIN_QUEUE.get_clip_ps)(hwnd, clip_window, flags, slot) }
}

#[link_section = ".text.os2.45"]
#[no_mangle]
pub extern "C" fn WINBEGINPAINT(thread: &Thread<'_>, hwnd: u32, paint: &mut Paint<'_, '_>, rect: Option<&mut RectL>) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.begin_paint)(thread, hwnd, paint, rect) }
}

#[link_section = ".text.os2.46"]
#[no_mangle]
pub extern "C" fn WINENDPAINT(thread: &Thread<'_>, paint: &mut Paint<'_, '_>) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.end_paint)(thread, paint) }
}

#[link_section = ".text.os2.47"]
#[no_mangle]
pub extern "C" fn WININVALIDATERECT(thread: &mut Thread<'_>, hwnd: u32, rect: Option<&RectL>, children: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.invalidate_rect)(thread, hwnd, rect, children) }
}

/// # Safety
/// Non-null argument pointers must reference live native objects, with writable update bounds.
#[link_section = ".text.os2.153"]
#[no_mangle]
pub unsafe extern "C" fn WINSCROLLWINDOW(thread: &mut Thread<'_>, request: &dcpu32_win_user::pmwin::ScrollWindow) -> i16 {
    unsafe { (DCPU32_PMWIN_QUEUE.scroll_window)(thread, request) }
}

#[link_section = ".text.os2.48"]
#[no_mangle]
pub extern "C" fn WININVALIDATEREGION(
    thread: &mut Thread<'_>, hwnd: u32, region: Option<&dcpu32_gpi::region::RegionHandle>, children: u32,
) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.invalidate_region)(thread, hwnd, region, children) }
}

#[link_section = ".text.os2.49"]
#[no_mangle]
pub extern "C" fn WINVALIDATERECT(thread: &Thread<'_>, hwnd: u32, rect: Option<&RectL>, children: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.validate_rect)(thread, hwnd, rect, children) }
}

#[link_section = ".text.os2.50"]
#[no_mangle]
pub extern "C" fn WINVALIDATEREGION(
    thread: &Thread<'_>, hwnd: u32, region: Option<&dcpu32_gpi::region::RegionHandle>, children: u32,
) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.validate_region)(thread, hwnd, region, children) }
}

#[link_section = ".text.os2.51"]
#[no_mangle]
pub extern "C" fn WINQUERYUPDATERECT(thread: &Thread<'_>, hwnd: u32, output: Option<&mut RectL>) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.query_update_rect)(thread, hwnd, output) }
}

#[link_section = ".text.os2.52"]
#[no_mangle]
pub extern "C" fn WINQUERYUPDATEREGION(hwnd: u32, output: Option<&dcpu32_gpi::region::RegionHandle>) -> i16 {
    unsafe { (DCPU32_PMWIN_QUEUE.query_update_region)(hwnd, output) }
}

#[link_section = ".text.os2.53"]
#[no_mangle]
pub extern "C" fn WINUPDATEWINDOW(thread: &mut Thread<'_>, hwnd: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.update_window)(thread, hwnd) }
}

#[link_section = ".text.os2.54"]
#[no_mangle]
pub extern "C" fn WINEXCLUDEUPDATEREGION<'a>(
    ps: Option<&mut Gpi<'a>>, hwnd: u32, destination: Option<&'a dcpu32_gpi::region::RegionHandle>,
) -> i16 {
    unsafe { (DCPU32_PMWIN_QUEUE.exclude_update_region)(ps, hwnd, destination) }
}

#[link_section = ".text.os2.55"]
#[no_mangle]
pub extern "C" fn WINLOCKWINDOWUPDATE(thread: &mut Thread<'_>, desktop: u32, hwnd: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.lock_window_update)(thread, desktop, hwnd) }
}

#[link_section = ".text.os2.56"]
#[no_mangle]
pub extern "C" fn WINLOCKVISREGIONS(thread: &mut Thread<'_>, desktop: u32, lock: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.lock_vis_regions)(thread, desktop, lock) }
}

#[link_section = ".text.os2.68"]
#[no_mangle]
pub extern "C" fn WINDISPATCHMSG(thread: &mut Thread<'_>, anchor: u32, message: Option<&Message>) -> usize {
    unsafe { (DCPU32_PMWIN_QUEUE.dispatch_message)(thread, anchor, message) }
}

/// # Safety
/// Output must hold at least the number of bytes copied, up to the size of QueueInfo.
#[link_section = ".text.os2.287"]
#[no_mangle]
pub unsafe extern "C" fn WINQUERYQUEUEINFO(
    thread: &Thread<'_>, queue: u32, output: *mut dcpu32_win_user::pmwin::QueueInfo, bytes: u16,
) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.query_queue_info)(thread, queue, output, bytes) }
}

#[link_section = ".text.os2.61"]
#[no_mangle]
pub extern "C" fn WINSENDMSG(thread: &mut Thread<'_>, hwnd: u32, id: u16, first: usize, second: usize) -> usize {
    unsafe { (DCPU32_PMWIN_QUEUE.send_window)(thread, hwnd, id, first, second) }
}

#[link_section = ".text.os2.127"]
#[no_mangle]
pub extern "C" fn WINSENDDLGITEMMSG(
    thread: &mut Thread<'_>, dialog: u32, item: u16, message: u16, first: usize, second: usize,
) -> usize {
    let child = WINWINDOWFROMID(thread, dialog, item);
    WINSENDMSG(thread, child, message, first, second)
}

/// # Safety
/// For a nonzero count, points must refer to that many writable POINTL values.
#[link_section = ".text.os2.130"]
#[no_mangle]
pub unsafe extern "C" fn WINMAPDLGPOINTS(
    thread: &Thread<'_>, dialog: u32, points: *mut Point, count: u16, to_pixels: u32,
) -> u32 {
    if (count != 0 && points.is_null()) || WINISWINDOW(thread, 0, dialog) == 0 { return 0; }
    if count == 0 { return 1; }

    let map = |point: &Point| dcpu32_win_user::pmwin::dialog_point(*point, to_pixels != 0);
    let points = unsafe { core::slice::from_raw_parts_mut(points, usize::from(count)) };
    if points.iter().map(map).any(|point| i16::try_from(point.x).is_err() || i16::try_from(point.y).is_err()) {
        return 0;
    }
    for point in points {
        *point = map(point);
    }
    1
}

#[link_section = ".text.os2.133"]
#[no_mangle]
pub extern "C" fn WINENUMDLGITEM(thread: &Thread<'_>, dialog: u32, child: u32, code: u16, lock: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.enum_dialog_item)(thread, dialog, child, code, lock) }
}

/// # Safety
/// A non-null text pointer must refer to a readable, NUL-terminated string.
#[link_section = ".text.os2.134"]
#[no_mangle]
pub unsafe extern "C" fn WINSETDLGITEMTEXT(
    thread: &mut Thread<'_>, dialog: u32, item: u16, text: *const u8,
) -> u32 {
    let child = WINWINDOWFROMID(thread, dialog, item);
    unsafe { WINSETWINDOWTEXT(thread, child, text) }
}

/// # Safety
/// A positive capacity requires that text point to that many writable bytes.
#[link_section = ".text.os2.135"]
#[no_mangle]
pub unsafe extern "C" fn WINQUERYDLGITEMTEXT(
    thread: &mut Thread<'_>, dialog: u32, item: u16, capacity: i16, text: *mut u8,
) -> u16 {
    let child = WINWINDOWFROMID(thread, dialog, item);
    unsafe { WINQUERYWINDOWTEXT(thread, child, capacity, text) as u16 }
}

#[link_section = ".text.os2.128"]
#[no_mangle]
pub extern "C" fn WINSETDLGITEMSHORT(
    thread: &mut Thread<'_>, dialog: u32, item: u16, value: u16, signed: u32,
) -> u32 {
    let negative = signed != 0 && (value as i16).is_negative();
    let mut magnitude = if negative { value.wrapping_neg() } else { value };
    let mut text = [0; 7];
    let mut start = text.len() - 1;
    loop {
        start -= 1;
        text[start] = b'0' + (magnitude % 10) as u8;
        magnitude /= 10;
        if magnitude == 0 { break; }
    }
    if negative {
        start -= 1;
        text[start] = b'-';
    }
    unsafe { WINSETDLGITEMTEXT(thread, dialog, item, text[start..].as_ptr()) }
}

#[link_section = ".text.os2.129"]
#[no_mangle]
pub extern "C" fn WINQUERYDLGITEMSHORT(
    thread: &mut Thread<'_>, dialog: u32, item: u16, output: Option<&mut u16>, signed: u32,
) -> u32 {
    let Some(output) = output else { return 0; };
    *output = 0;
    let mut buffer = [0; 32];
    unsafe { WINQUERYDLGITEMTEXT(thread, dialog, item, buffer.len() as i16, buffer.as_mut_ptr()); }
    let mut text = buffer.as_slice();
    while let Some(rest) = text.strip_prefix(b" ") {
        text = rest;
    }
    let negative = signed != 0 && text.starts_with(b"-");
    if negative { text = &text[1..]; }
    let limit = if signed != 0 { i16::MAX as u16 } else { u16::MAX };
    let mut value = 0u16;
    let mut digits = 0;
    for &byte in text.iter().take_while(|&&byte| byte != 0) {
        if !byte.is_ascii_digit() { break; }
        let Some(next) = value.checked_mul(10).and_then(|value| value.checked_add(u16::from(byte - b'0')))
            .filter(|&value| value <= limit) else { return 0; };
        value = next;
        digits += 1;
    }
    *output = if negative { value.wrapping_neg() } else { value };
    u32::from(digits != 0 && text.get(digits) == Some(&0))
}

#[link_section = ".text.os2.84"]
#[no_mangle]
pub extern "C" fn WINSTARTTIMER(thread: &Thread<'_>, anchor: u32, hwnd: u32, id: u16, milliseconds: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.start_timer)(thread, anchor, hwnd, id, milliseconds) }
}

#[link_section = ".text.os2.85"]
#[no_mangle]
pub extern "C" fn WINSTOPTIMER(thread: &Thread<'_>, anchor: u32, hwnd: u32, id: u16) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.stop_timer)(thread, anchor, hwnd, id) }
}

#[link_section = ".text.os2.246"]
#[no_mangle]
pub extern "C" fn WININITIALIZE(thread: &mut Thread<'_>, options: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.initialize)(thread, options) }
}

#[link_section = ".text.os2.247"]
#[no_mangle]
pub extern "C" fn WINTERMINATE(thread: &mut Thread<'_>, anchor: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.terminate)(thread, anchor) }
}

#[link_section = ".text.os2.58"]
#[no_mangle]
pub extern "C" fn WINCREATEMSGQUEUE(thread: &mut Thread<'_>, anchor: u32, count: i32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.create)(thread, anchor, count) }
}

#[link_section = ".text.os2.59"]
#[no_mangle]
pub extern "C" fn WINDESTROYMSGQUEUE(thread: &mut Thread<'_>, queue: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.destroy)(thread, queue) }
}

#[link_section = ".text.os2.70"]
#[no_mangle]
pub extern "C" fn WINPOSTQUEUEMSG(
    thread: &mut Thread<'_>, queue: u32, id: u16, param1: u32, param2: u32, stamp: &PostStamp,
) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.post)(thread, queue, id, param1, param2, stamp) }
}

#[link_section = ".text.os2.69"]
#[no_mangle]
pub extern "C" fn WINPOSTMSG(
    thread: &mut Thread<'_>, window: u32, id: u16, param1: u32, param2: u32,
) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.post_window)(thread, window, id, param1, param2) }
}

#[link_section = ".text.os2.66"]
#[no_mangle]
pub extern "C" fn WINPEEKMSG(
    thread: &mut Thread<'_>, anchor: u32, output: Option<&mut Message>,
    window: u32, first: u16, last: u16, flags: u32,
) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.peek)(thread, anchor, output, window, first, last, flags) }
}

#[link_section = ".text.os2.71"]
#[no_mangle]
pub extern "C" fn WINQUERYMSGPOS(thread: &Thread<'_>, anchor: u32, output: Option<&mut Point>) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.query_pos)(thread, anchor, output) }
}

#[link_section = ".text.os2.72"]
#[no_mangle]
pub extern "C" fn WINQUERYMSGTIME(thread: &Thread<'_>, anchor: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.query_time)(thread, anchor) }
}

#[link_section = ".text.os2.65"]
#[no_mangle]
pub extern "C" fn WINGETMSG(
    thread: &mut Thread<'_>, anchor: u32, output: Option<&mut Message>,
    window: u32, first: u16, last: u16,
) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.get)(thread, anchor, output, window, first, last) }
}

#[link_section = ".text.os2.67"]
#[no_mangle]
pub extern "C" fn WINWAITMSG(thread: &mut Thread<'_>, anchor: u32, first: u16, last: u16) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.wait)(thread, anchor, first, last) }
}

#[link_section = ".text.os2.77"]
#[no_mangle]
pub extern "C" fn WINSETFOCUS(thread: &mut Thread<'_>, desktop: u32, target: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.set_focus)(thread, desktop, target) }
}

#[link_section = ".text.os2.78"]
#[no_mangle]
pub extern "C" fn WINQUERYFOCUS(thread: &Thread<'_>, desktop: u32, lock: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.query_focus)(thread, desktop, lock) }
}

#[link_section = ".text.os2.286"]
#[no_mangle]
pub extern "C" fn WINFOCUSCHANGE(thread: &mut Thread<'_>, desktop: u32, target: u32, flags: u16) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.focus_change)(thread, desktop, target, flags) }
}

#[link_section = ".text.os2.79"]
#[no_mangle]
pub extern "C" fn WINSETACTIVEWINDOW(thread: &mut Thread<'_>, desktop: u32, target: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.set_active_window)(thread, desktop, target) }
}

#[link_section = ".text.os2.80"]
#[no_mangle]
pub extern "C" fn WINQUERYACTIVEWINDOW(thread: &Thread<'_>, desktop: u32, lock: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.query_active_window)(thread, desktop, lock) }
}

#[link_section = ".text.os2.83"]
#[no_mangle]
pub extern "C" fn WINISTHREADACTIVE(thread: &Thread<'_>, anchor: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.is_thread_active)(thread, anchor) }
}

#[link_section = ".text.os2.178"]
#[no_mangle]
pub extern "C" fn WINDEFWINDOWPROC(thread: &mut Thread<'_>, hwnd: u32, id: u32, first: usize, second: usize) -> usize {
    unsafe { (DCPU32_PMWIN_QUEUE.def_window_proc)(thread, hwnd, id, first, second) }
}

#[link_section = ".text.os2.144"]
#[no_mangle]
pub extern "C" fn WINFLASHWINDOW(thread: &mut Thread<'_>, hwnd: u32, flash: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.flash_window)(thread, hwnd, flash) }
}

#[link_section = ".text.os2.180"]
#[no_mangle]
pub extern "C" fn WINFRAMEWNDPROC(thread: &mut Thread<'_>, hwnd: u32, id: u32, first: usize, second: usize) -> usize {
    unsafe { (DCPU32_PMWIN_QUEUE.frame_window_proc)(thread, hwnd, id, first, second) }
}

#[link_section = ".text.os2.95"]
#[no_mangle]
pub extern "C" fn WINSETPOINTERPOS(thread: &Thread<'_>, desktop: u32, x: i16, y: i16) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.set_pointer_pos)(thread, desktop, x, y) }
}

#[link_section = ".text.os2.96"]
#[no_mangle]
pub extern "C" fn WINQUERYPOINTERPOS(thread: &Thread<'_>, desktop: u32, output: Option<&mut Point>) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.query_pointer_pos)(thread, desktop, output) }
}

#[link_section = ".text.os2.87"]
#[no_mangle]
pub extern "C" fn WINLOADPOINTER(desktop: u32, module_fd: i32, id: u16) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.load_pointer)(desktop, module_fd, id) }
}

#[link_section = ".text.os2.88"]
#[no_mangle]
pub extern "C" fn WINCREATEPOINTER(desktop: u32, bitmap: Option<&Bitmap<'_>>, pointer: u32, x: i16, y: i16) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.create_pointer)(desktop, bitmap, pointer, x, y) }
}

#[link_section = ".text.os2.89"]
#[no_mangle]
pub extern "C" fn WINDESTROYPOINTER(handle: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.destroy_pointer)(handle) }
}

#[link_section = ".text.os2.90"]
#[no_mangle]
pub extern "C" fn WINQUERYPOINTERINFO(handle: u32, output: Option<&mut PointerImage>) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.query_pointer_info)(handle, output) }
}

#[link_section = ".text.os2.91"]
#[no_mangle]
pub extern "C" fn WINQUERYSYSPOINTER(desktop: u32, id: i16, copy: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.query_sys_pointer)(desktop, id, copy) }
}

#[link_section = ".text.os2.92"]
#[no_mangle]
pub extern "C" fn WINSETPOINTER(desktop: u32, handle: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.set_pointer)(desktop, handle) }
}

#[link_section = ".text.os2.93"]
#[no_mangle]
pub extern "C" fn WINQUERYPOINTER(desktop: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.query_pointer)(desktop) }
}

#[link_section = ".text.os2.94"]
#[no_mangle]
pub extern "C" fn WINSHOWPOINTER(desktop: u32, show: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.show_pointer)(desktop, show) }
}

#[link_section = ".text.os2.102"]
#[no_mangle]
pub extern "C" fn WINLOADACCELTABLE(thread: &Thread<'_>, anchor: u32, fd: i32, id: u16) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.load_accel_table)(thread, anchor, fd, id) }
}

#[link_section = ".text.os2.103"]
#[no_mangle]
pub unsafe extern "C" fn WINCREATEACCELTABLE(thread: &Thread<'_>, anchor: u32, input: *const u8) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.create_accel_table)(thread, anchor, input) }
}

#[link_section = ".text.os2.104"]
#[no_mangle]
pub extern "C" fn WINDESTROYACCELTABLE(handle: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.destroy_accel_table)(handle) }
}

#[link_section = ".text.os2.108"]
#[no_mangle]
pub unsafe extern "C" fn WINCOPYACCELTABLE(handle: u32, output: *mut u8, capacity: u16) -> u16 {
    unsafe { (DCPU32_PMWIN_QUEUE.copy_accel_table)(handle, output, capacity) }
}

#[link_section = ".text.os2.105"]
#[no_mangle]
pub extern "C" fn WINTRANSLATEACCEL(
    thread: &Thread<'_>, anchor: u32, window: u32, handle: u32, message: Option<&mut Message>,
) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.translate_accel)(thread, anchor, window, handle, message) }
}

#[link_section = ".text.os2.106"]
#[no_mangle]
pub extern "C" fn WINSETACCELTABLE(thread: &mut Thread<'_>, anchor: u32, handle: u32, frame: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.set_accel_table)(thread, anchor, handle, frame) }
}

#[link_section = ".text.os2.107"]
#[no_mangle]
pub extern "C" fn WINQUERYACCELTABLE(thread: &mut Thread<'_>, anchor: u32, frame: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.query_accel_table)(thread, anchor, frame) }
}

#[link_section = ".text.os2.177"]
#[no_mangle]
pub extern "C" fn WINDRAWPOINTER(ps: Option<&mut Gpi<'_>>, x: i16, y: i16, handle: u32, flags: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.draw_pointer)(ps, x, y, handle, flags) }
}

#[link_section = ".text.os2.157"]
#[no_mangle]
pub unsafe extern "C" fn WINLOADSTRING(
    thread: &Thread<'_>, anchor: u32, fd: i32, id: u16, capacity: i16, output: *mut u8,
) -> i16 {
    unsafe { (DCPU32_PMWIN_QUEUE.load_string)(thread, anchor, fd, id, capacity, output) }
}

#[link_section = ".text.os2.158"]
#[no_mangle]
pub unsafe extern "C" fn WINLOADMESSAGE(
    thread: &Thread<'_>, anchor: u32, fd: i32, id: u16, capacity: i16, output: *mut u8,
) -> i16 {
    unsafe { (DCPU32_PMWIN_QUEUE.load_message)(thread, anchor, fd, id, capacity, output) }
}

#[link_section = ".text.os2.86"]
#[no_mangle]
pub extern "C" fn WINGETCURRENTTIME(anchor: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.get_current_time)(anchor) }
}

#[link_section = ".text.os2.64"]
#[no_mangle]
pub extern "C" fn WININSENDMSG(thread: &Thread<'_>, anchor: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.in_send_message)(thread, anchor) }
}

#[link_section = ".text.os2.60"]
#[no_mangle]
pub extern "C" fn WINQUERYQUEUESTATUS(thread: &Thread<'_>, desktop: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.query_queue_status)(thread, desktop) }
}

#[link_section = ".text.os2.250"]
#[no_mangle]
pub extern "C" fn WINQUERYVERSION(_anchor: u32) -> u32 {
    0x0000_0a0a
}

#[link_section = ".text.os2.172"]
#[no_mangle]
pub extern "C" fn WININVERTRECT(ps: Option<&mut Gpi<'_>>, rect: Option<&RectL>) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.invert_rect)(ps, rect) }
}

#[link_section = ".text.os2.173"]
#[no_mangle]
pub extern "C" fn WINFILLRECT(ps: Option<&mut Gpi<'_>>, rect: Option<&RectL>, color: i32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.fill_rect)(ps, rect, color) }
}

#[link_section = ".text.os2.266"]
#[no_mangle]
pub extern "C" fn WINDRAWBORDER(
    thread: &Thread<'_>, ps: Option<&mut Gpi<'_>>, rect: Option<&RectL>, x: i32, y: i32,
    foreground: i32, background: i32, flags: u32,
) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.draw_border)(thread, ps, rect, x, y, foreground, background, flags) }
}

#[link_section = ".text.os2.267"]
#[no_mangle]
/// # Safety
/// Text must be readable for count bytes, or NUL-terminated when count is -1.
pub unsafe extern "C" fn WINDRAWTEXT(
    thread: &Thread<'_>, ps: Option<&mut Gpi<'_>>, count: i32, text: *const u8,
    rect: Option<&mut RectL>, foreground: i32, background: i32, flags: u32,
) -> i32 {
    unsafe { (DCPU32_PMWIN_QUEUE.draw_text)(thread, ps, count, text, rect, foreground, background, flags) }
}

#[link_section = ".text.os2.154"]
#[no_mangle]
pub extern "C" fn WINTRACKRECT(
    thread: &mut Thread<'_>, hwnd: u32, ps: Option<&Gpi<'_>>,
    info: Option<&mut dcpu32_win_user::pmwin::TrackInfo>,
) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.track_rect)(thread, hwnd, ps, info) }
}

#[link_section = ".text.os2.155"]
#[no_mangle]
pub extern "C" fn WINSHOWTRACKRECT(hwnd: u32, show: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.show_track_rect)(hwnd, show) }
}

#[link_section = ".text.os2.109"]
#[no_mangle]
pub unsafe extern "C" fn WINSETHOOK(
    thread: &mut Thread<'_>, anchor: u32, queue: u32, kind: i32,
    procedure: Option<dcpu32_win_user::pmwin::HookProcedure>, module: u32,
) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.set_hook)(thread, anchor, queue, kind, procedure, module) }
}

#[link_section = ".text.os2.110"]
#[no_mangle]
pub unsafe extern "C" fn WINRELEASEHOOK(
    thread: &mut Thread<'_>, anchor: u32, queue: u32, kind: i32,
    procedure: Option<dcpu32_win_user::pmwin::HookProcedure>, module: u32,
) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.release_hook)(thread, anchor, queue, kind, procedure, module) }
}

#[link_section = ".text.os2.73"]
#[no_mangle]
pub extern "C" fn WINCALLMSGFILTER(
    thread: &mut Thread<'_>, anchor: u32, message: Option<&mut Message>, code: u32,
) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.call_msg_filter)(thread, anchor, message, code) }
}

#[link_section = ".text.os2.268"]
#[no_mangle]
pub unsafe extern "C" fn WINDRAWBITMAP(
    ps: Option<&mut Gpi<'_>>, bitmap: Option<&Bitmap<'_>>, source: Option<&RectL>,
    destination: *const Point, foreground: i32, background: i32, flags: u32,
) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.draw_bitmap)(ps, bitmap, source, destination, foreground, background, flags) }
}

#[link_section = ".text.os2.156"]
#[no_mangle]
pub extern "C" fn GPILOADBITMAP(
    thread: &Thread<'_>, ps: Option<&Gpi<'_>>, fd: i32, id: u16, width: i32, height: i32,
    output: &mut LoadBitmap<'_, '_>,
) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.load_bitmap)(thread, ps, fd, id, width, height, output) }
}

#[link_section = ".text.os2.97"]
#[no_mangle]
pub extern "C" fn WINGETSYSBITMAP(desktop: u32, id: u16, output: &mut LoadBitmap<'_, '_>) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.get_sys_bitmap)(desktop, id, output) }
}

#[link_section = ".text.os2.233"]
#[no_mangle]
pub extern "C" fn WINCREATEATOMTABLE(initial_bytes: u16, buckets: u16) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.create_atom_table)(initial_bytes, buckets) }
}

#[link_section = ".text.os2.234"]
#[no_mangle]
pub extern "C" fn WINDESTROYATOMTABLE(table: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.destroy_atom_table)(table) }
}

/// # Safety
/// Name must be a NUL-terminated string, a !-prefixed two-byte atom, or an encoded atom.
#[link_section = ".text.os2.235"]
#[no_mangle]
pub unsafe extern "C" fn WINADDATOM(table: u32, name: *const u8) -> u16 {
    unsafe { (DCPU32_PMWIN_QUEUE.add_atom)(table, name) }
}

/// # Safety
/// Name must be a NUL-terminated string, a !-prefixed two-byte atom, or an encoded atom.
#[link_section = ".text.os2.236"]
#[no_mangle]
pub unsafe extern "C" fn WINFINDATOM(table: u32, name: *const u8) -> u16 {
    unsafe { (DCPU32_PMWIN_QUEUE.find_atom)(table, name) }
}

#[link_section = ".text.os2.237"]
#[no_mangle]
pub extern "C" fn WINDELETEATOM(table: u32, atom: u16) -> u16 {
    unsafe { (DCPU32_PMWIN_QUEUE.delete_atom)(table, atom) }
}

#[link_section = ".text.os2.238"]
#[no_mangle]
pub extern "C" fn WINQUERYATOMUSAGE(table: u32, atom: u16) -> u16 {
    unsafe { (DCPU32_PMWIN_QUEUE.query_atom_usage)(table, atom) }
}

#[link_section = ".text.os2.239"]
#[no_mangle]
pub extern "C" fn WINQUERYATOMLENGTH(table: u32, atom: u16) -> u16 {
    unsafe { (DCPU32_PMWIN_QUEUE.query_atom_length)(table, atom) }
}

/// # Safety
/// Output must be writable for capacity bytes.
#[link_section = ".text.os2.240"]
#[no_mangle]
pub unsafe extern "C" fn WINQUERYATOMNAME(table: u32, atom: u16, output: *mut u8, capacity: u16) -> u16 {
    unsafe { (DCPU32_PMWIN_QUEUE.query_atom_name)(table, atom, output, capacity) }
}

#[link_section = ".text.os2.241"]
#[no_mangle]
pub extern "C" fn WINQUERYSYSTEMATOMTABLE() -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.query_system_atom_table)() }
}

#[link_section = ".text.os2.111"]
#[no_mangle]
pub extern "C" fn WINOPENCLIPBRD(thread: &mut Thread<'_>, anchor: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.open_clipboard)(thread, anchor) }
}

#[link_section = ".text.os2.112"]
#[no_mangle]
pub extern "C" fn WINCLOSECLIPBRD(thread: &mut Thread<'_>, anchor: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.close_clipboard)(thread, anchor) }
}

/// Publish caller data, transfer a native GPI object or declare a delayed format.
///
/// # Safety
/// Caller-supplied spans must remain valid and disjoint from the context throughout the call.
#[link_section = ".text.os2.116"]
#[no_mangle]
pub unsafe extern "C" fn WINSETCLIPBRDDATA(
    thread: &mut Thread<'_>, anchor: u32, input: &mut ClipboardInput<'_, '_>, format: u16, flags: u16,
) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.set_clipboard_data)(thread, anchor, input, format, flags) }
}

/// Copy data or restore a GPI object in storage owned by the recipient.
///
/// # Safety
/// Caller-supplied spans must remain valid and disjoint from the context and output handle.
#[link_section = ".text.os2.117"]
#[no_mangle]
pub unsafe extern "C" fn WINQUERYCLIPBRDDATA(
    thread: &mut Thread<'_>, anchor: u32, format: u16, output: ClipboardOutput<'_, '_>,
) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.query_clipboard_data)(thread, anchor, format, output) }
}

#[link_section = ".text.os2.118"]
#[no_mangle]
pub extern "C" fn WINENUMCLIPBRDFMTS(thread: &Thread<'_>, anchor: u32, last: u16) -> u16 {
    unsafe { (DCPU32_PMWIN_QUEUE.enum_clipboard_formats)(thread, anchor, last) }
}

#[link_section = ".text.os2.119"]
#[no_mangle]
pub extern "C" fn WINQUERYCLIPBRDFMTINFO(thread: &Thread<'_>, anchor: u32, format: u16, flags: Option<&mut u16>) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.query_clipboard_format_info)(thread, anchor, format, flags) }
}

#[link_section = ".text.os2.113"]
#[no_mangle]
pub extern "C" fn WINEMPTYCLIPBRD(thread: &mut Thread<'_>, anchor: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.empty_clipboard)(thread, anchor) }
}

#[link_section = ".text.os2.114"]
#[no_mangle]
pub extern "C" fn WINSETCLIPBRDOWNER(thread: &Thread<'_>, anchor: u32, hwnd: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.set_clipboard_owner)(thread, anchor, hwnd) }
}

#[link_section = ".text.os2.115"]
#[no_mangle]
pub extern "C" fn WINQUERYCLIPBRDOWNER(thread: &Thread<'_>, anchor: u32, lock: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.query_clipboard_owner)(thread, anchor, lock) }
}

#[link_section = ".text.os2.120"]
#[no_mangle]
pub extern "C" fn WINSETCLIPBRDVIEWER(thread: &mut Thread<'_>, anchor: u32, hwnd: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.set_clipboard_viewer)(thread, anchor, hwnd) }
}

#[link_section = ".text.os2.121"]
#[no_mangle]
pub extern "C" fn WINQUERYCLIPBRDVIEWER(thread: &Thread<'_>, anchor: u32, lock: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.query_clipboard_viewer)(thread, anchor, lock) }
}

#[link_section = ".text.os2.138"]
#[no_mangle]
pub extern "C" fn WINALARM(desktop: u32, style: u16) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.alarm)(desktop, style) }
}

#[link_section = ".text.os2.149"]
#[no_mangle]
pub extern "C" fn WINQUERYSYSVALUE(desktop: u32, index: i16) -> i32 {
    unsafe { (DCPU32_PMWIN_QUEUE.query_sys_value)(desktop, index) }
}

#[link_section = ".text.os2.150"]
#[no_mangle]
pub extern "C" fn WINSETSYSVALUE(desktop: u32, index: i16, value: i32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.set_sys_value)(desktop, index, value) }
}

/// # Safety
/// For a nonempty table, colors must point to count readable i32 values.
#[link_section = ".text.os2.151"]
#[no_mangle]
pub unsafe extern "C" fn WINSETSYSCOLORS(
    thread: &mut Thread<'_>, desktop: u32, options: u32, format: u32, first: i32, count: usize, colors: *const i32,
) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.set_sys_colors)(thread, desktop, options, format, first, count, colors) }
}

#[link_section = ".text.os2.152"]
#[no_mangle]
pub extern "C" fn WINQUERYSYSCOLOR(desktop: u32, index: i32, reserved: i32) -> i32 {
    unsafe { (DCPU32_PMWIN_QUEUE.query_sys_color)(desktop, index, reserved) }
}

#[link_section = ".text.os2.75"]
#[no_mangle]
pub extern "C" fn WINSETCAPTURE(thread: &Thread<'_>, desktop: u32, target: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.set_capture)(thread, desktop, target) }
}

#[link_section = ".text.os2.76"]
#[no_mangle]
pub extern "C" fn WINQUERYCAPTURE(thread: &Thread<'_>, desktop: u32, lock: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.query_capture)(thread, desktop, lock) }
}

#[link_section = ".text.os2.81"]
#[no_mangle]
pub extern "C" fn WINSETSYSMODALWINDOW(thread: &Thread<'_>, desktop: u32, target: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.set_sys_modal)(thread, desktop, target) }
}

#[link_section = ".text.os2.82"]
#[no_mangle]
pub extern "C" fn WINQUERYSYSMODALWINDOW(thread: &Thread<'_>, desktop: u32, lock: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.query_sys_modal)(thread, desktop, lock) }
}

#[link_section = ".text.os2.212"]
#[no_mangle]
pub extern "C" fn WINGETPHYSKEYSTATE(desktop: u32, scan: i16) -> i16 {
    unsafe { (DCPU32_PMWIN_QUEUE.get_phys_key_state)(desktop, scan) }
}

#[link_section = ".text.os2.211"]
#[no_mangle]
pub extern "C" fn WINGETKEYSTATE(thread: &Thread<'_>, desktop: u32, key: i16) -> i16 {
    unsafe { (DCPU32_PMWIN_QUEUE.get_key_state)(thread, desktop, key) }
}

#[link_section = ".text.os2.213"]
#[no_mangle]
pub extern "C" fn WINSETKEYBOARDSTATETABLE(
    thread: &Thread<'_>, desktop: u32, table: Option<&mut [u8; dcpu32_win_user::pmwin::KEY_STATE_BYTES]>, set: u32,
) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.set_keyboard_state_table)(thread, desktop, table, set) }
}

#[link_section = ".text.os2.40"]
#[no_mangle]
pub extern "C" fn WINREGISTERWINDOWDESTROY(thread: &Thread<'_>, hwnd: u32, register: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.register_window_destroy)(thread, hwnd, register) }
}

#[link_section = ".text.os2.63"]
#[no_mangle]
pub extern "C" fn WINBROADCASTMSG(
    thread: &mut Thread<'_>, parent: u32, id: u16, first: u32, second: u32, flags: u16,
) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.broadcast_message)(thread, parent, id, first, second, flags) }
}

#[link_section = ".text.os2.18"]
#[no_mangle]
pub extern "C" fn WINQUERYWINDOWTEXTLENGTH(thread: &mut Thread<'_>, hwnd: u32) -> i16 {
    unsafe { (DCPU32_PMWIN_QUEUE.query_window_text_length)(thread, hwnd) }
}

/// # Safety
/// A non-null text pointer must address a readable NUL-terminated string.
#[link_section = ".text.os2.16"]
#[no_mangle]
pub unsafe extern "C" fn WINSETWINDOWTEXT(thread: &mut Thread<'_>, hwnd: u32, text: *const u8) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.set_window_text)(thread, hwnd, text) }
}

/// # Safety
/// A positive capacity requires that text point to that many writable bytes.
#[link_section = ".text.os2.17"]
#[no_mangle]
pub unsafe extern "C" fn WINQUERYWINDOWTEXT(thread: &mut Thread<'_>, hwnd: u32, capacity: i16, text: *mut u8) -> i16 {
    unsafe { (DCPU32_PMWIN_QUEUE.query_window_text)(thread, hwnd, capacity, text) }
}

#[link_section = ".text.os2.37"]
#[no_mangle]
pub extern "C" fn WINSUBCLASSWINDOW(hwnd: u32, proc: Option<WindowProc>) -> Option<WindowProc> {
    unsafe { (DCPU32_PMWIN_QUEUE.subclass_window)(hwnd, proc) }
}

/// # Safety
/// Source must be null-terminated and disjoint from the writable output buffer.
#[link_section = ".text.os2.132"]
#[no_mangle]
pub unsafe extern "C" fn WINSUBSTITUTESTRINGS(
    thread: &mut Thread<'_>, hwnd: u32, source: *const u8, capacity: i16, output: *mut u8,
) -> i16 {
    unsafe { (DCPU32_PMWIN_QUEUE.substitute_strings)(thread, hwnd, source, capacity, output) }
}

#[link_section = ".text.os2.242"]
#[no_mangle]
pub extern "C" fn WINSETLASTERROR(thread: &Thread<'_>, anchor: u32, error: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.set_last_error)(thread, anchor, error) }
}

#[link_section = ".text.os2.243"]
#[no_mangle]
pub extern "C" fn WINGETLASTERROR(thread: &Thread<'_>, anchor: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.get_last_error)(thread, anchor) }
}

#[link_section = ".text.os2.244"]
#[no_mangle]
pub extern "C" fn WINGETERRORINFO(thread: &Thread<'_>, anchor: u32) -> *mut dcpu32_win_user::pmwin::ErrorInfo {
    unsafe { (DCPU32_PMWIN_QUEUE.get_error_info)(thread, anchor) }
}

#[link_section = ".text.os2.245"]
#[no_mangle]
pub extern "C" fn WINFREEERRORINFO(thread: &Thread<'_>, info: *const dcpu32_win_user::pmwin::ErrorInfo) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.free_error_info)(thread, info) }
}

/// # Safety
/// The template points to size readable bytes for the duration of this call.
#[link_section = ".text.os2.123"]
#[no_mangle]
pub unsafe extern "C" fn WINCREATEDLG(
    thread: &mut Thread<'_>, parent: u32, owner: u32, procedure: Option<WindowProc>,
    template: *const u8, size: usize, parameters: usize,
) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.create_dialog)(thread, parent, owner, procedure, template, size, parameters) }
}

#[link_section = ".text.os2.122"]
#[no_mangle]
pub extern "C" fn WINLOADDLG(
    thread: &mut Thread<'_>, parent: u32, owner: u32, procedure: Option<WindowProc>,
    descriptor: i32, id: u16, parameters: usize,
) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.load_dialog)(thread, parent, owner, procedure, descriptor, id, parameters) }
}

#[link_section = ".text.os2.124"]
#[no_mangle]
pub extern "C" fn WINPROCESSDLG(thread: &mut Thread<'_>, hwnd: u32) -> u16 {
    unsafe { (DCPU32_PMWIN_QUEUE.process_dialog)(thread, hwnd) }
}

#[link_section = ".text.os2.125"]
#[no_mangle]
pub extern "C" fn WINDLGBOX(
    thread: &mut Thread<'_>, parent: u32, owner: u32, procedure: Option<WindowProc>,
    descriptor: i32, id: u16, parameters: usize,
) -> u16 {
    unsafe { (DCPU32_PMWIN_QUEUE.dialog_box)(thread, parent, owner, procedure, descriptor, id, parameters) }
}

#[link_section = ".text.os2.126"]
#[no_mangle]
pub extern "C" fn WINDISMISSDLG(thread: &mut Thread<'_>, hwnd: u32, result: u16) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.dismiss_dialog)(thread, hwnd, result) }
}

#[link_section = ".text.os2.179"]
#[no_mangle]
pub extern "C" fn WINDEFDLGPROC(thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize) -> usize {
    unsafe { (DCPU32_PMWIN_QUEUE.def_dialog)(thread, hwnd, message, first, second) }
}

#[link_section = ".text.os2.136"]
#[no_mangle]
pub extern "C" fn WINLOADMENU(thread: &mut Thread<'_>, parent: u32, descriptor: i32, id: u16) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.load_menu)(thread, parent, descriptor, id) }
}

#[link_section = ".text.os2.137"]
#[no_mangle]
pub unsafe extern "C" fn WINCREATEMENU(thread: &mut Thread<'_>, parent: u32, bytes: *const u8, size: usize) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.create_menu)(thread, parent, bytes, size) }
}

#[link_section = ".text.os2.139"]
#[no_mangle]
pub unsafe extern "C" fn WINMESSAGEBOX(
    thread: &mut Thread<'_>, parent: u32, owner: u32, text: *const u8,
    caption: *const u8, id: u32, style: u32,
) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.message_box)(thread, parent, owner, text, caption, id, style) }
}

#[link_section = ".text.os2.288"]
#[no_mangle]
pub extern "C" fn WINCALLHELPHOOK(
    thread: &mut Thread<'_>, mode: i32, topic: u32, subtopic: u32, position: Option<&mut RectL>,
) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.call_help_hook)(thread, mode, topic, subtopic, position) }
}

#[link_section = ".text.os2.182"]
#[no_mangle]
pub extern "C" fn WINBUTTONWNDPROC(
    thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize,
) -> usize {
    unsafe { (DCPU32_PMWIN_QUEUE.button_proc)(thread, hwnd, message, first, second) }
}

#[link_section = ".text.os2.181"]
#[no_mangle]
pub extern "C" fn WINSTATICWNDPROC(
    thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize,
) -> usize {
    unsafe { (DCPU32_PMWIN_QUEUE.static_proc)(thread, hwnd, message, first, second) }
}

#[link_section = ".text.os2.183"]
#[no_mangle]
pub extern "C" fn WINEDITWNDPROC(
    thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize,
) -> usize {
    unsafe { (DCPU32_PMWIN_QUEUE.edit_proc)(thread, hwnd, message, first, second) }
}

#[link_section = ".text.os2.184"]
#[no_mangle]
pub extern "C" fn WINSCROLLBARWNDPROC(
    thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize,
) -> usize {
    unsafe { (DCPU32_PMWIN_QUEUE.scrollbar_proc)(thread, hwnd, message, first, second) }
}

#[link_section = ".text.os2.192"]
#[no_mangle]
pub extern "C" fn WINSTATICWNDPROC2(
    thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize,
) -> usize {
    unsafe { (DCPU32_PMWIN_QUEUE.static_proc)(thread, hwnd, message, first, second) }
}

#[link_section = ".text.os2.193"]
#[no_mangle]
pub extern "C" fn WINBUTTONWNDPROC2(
    thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize,
) -> usize {
    unsafe { (DCPU32_PMWIN_QUEUE.button_proc)(thread, hwnd, message, first, second) }
}

#[link_section = ".text.os2.194"]
#[no_mangle]
pub extern "C" fn WINSCROLLBARWNDPROC2(
    thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize,
) -> usize {
    unsafe { (DCPU32_PMWIN_QUEUE.scrollbar_proc)(thread, hwnd, message, first, second) }
}

#[link_section = ".text.os2.188"]
#[no_mangle]
pub extern "C" fn WINTITLEBARWNDPROC(
    thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize,
) -> usize {
    unsafe { (DCPU32_PMWIN_QUEUE.titlebar_proc)(thread, hwnd, message, first, second) }
}

#[link_section = ".text.os2.189"]
#[no_mangle]
pub extern "C" fn WINSIZEWNDPROC(
    thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize,
) -> usize {
    unsafe { (DCPU32_PMWIN_QUEUE.size_border_proc)(thread, hwnd, message, first, second) }
}

#[link_section = ".text.os2.186"]
#[no_mangle]
pub extern "C" fn WINDESKTOPWNDPROC(
    thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize,
) -> usize {
    unsafe { (DCPU32_PMWIN_QUEUE.desktop_proc)(thread, hwnd, message, first, second) }
}

#[link_section = ".text.os2.195"]
#[no_mangle]
pub extern "C" fn WINDESKTOPWNDPROC2(
    thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize,
) -> usize {
    unsafe { (DCPU32_PMWIN_QUEUE.desktop_proc)(thread, hwnd, message, first, second) }
}

#[link_section = ".text.os2.187"]
#[no_mangle]
pub extern "C" fn WINMESSAGEBOXWNDPROC(
    thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize,
) -> usize {
    unsafe { (DCPU32_PMWIN_QUEUE.message_box_proc)(thread, hwnd, message, first, second) }
}

#[link_section = ".text.os2.185"]
#[no_mangle]
pub extern "C" fn MUWNDPROC(
    thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize,
) -> usize {
    unsafe { (DCPU32_PMWIN_QUEUE.menu_proc)(thread, hwnd, message, first, second) }
}

#[link_section = ".text.os2.191"]
#[no_mangle]
pub extern "C" fn WINLISTBOXWNDPROC(
    thread: &mut Thread<'_>,
    hwnd: u32,
    message: u32,
    first: usize,
    second: usize,
) -> usize {
    unsafe { (DCPU32_PMWIN_QUEUE.list_box_proc)(thread, hwnd, message, first, second) }
}

#[link_section = ".text.os2.196"]
#[no_mangle]
pub extern "C" fn WINICONTEXTWNDPROC(
    thread: &mut Thread<'_>,
    hwnd: u32,
    message: u32,
    first: usize,
    second: usize,
) -> usize {
    unsafe { (DCPU32_PMWIN_QUEUE.icon_text_proc)(thread, hwnd, message, first, second) }
}

#[link_section = ".text.os2.210"]
#[no_mangle]
pub extern "C" fn WINQUERYPROCESSCP() -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.query_process_cp)() }
}

#[link_section = ".text.os2.215"]
#[no_mangle]
pub extern "C" fn WINSETCP(thread: &Thread<'_>, queue: u32, page: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.set_cp)(thread, queue, page) }
}

#[link_section = ".text.os2.216"]
#[no_mangle]
pub extern "C" fn WINQUERYCP(thread: &Thread<'_>, queue: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.query_cp)(thread, queue) }
}

#[link_section = ".text.os2.217"]
#[no_mangle]
pub unsafe extern "C" fn WINQUERYCPLIST(thread: &Thread<'_>, anchor: u32, capacity: u32, output: *mut u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.query_cp_list)(thread, anchor, capacity, output) }
}

#[link_section = ".text.os2.218"]
#[no_mangle]
pub unsafe extern "C" fn WINCPTRANSLATESTRING(
    thread: &Thread<'_>, anchor: u32, from: u32, source: *const u8, to: u32, capacity: u32, output: *mut u8,
) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.cp_translate_string)(thread, anchor, from, source, to, capacity, output) }
}

#[link_section = ".text.os2.219"]
#[no_mangle]
pub extern "C" fn WINCPTRANSLATECHAR(thread: &Thread<'_>, anchor: u32, from: u32, byte: u8, to: u32) -> u8 {
    unsafe { (DCPU32_PMWIN_QUEUE.cp_translate_char)(thread, anchor, from, byte, to) }
}

#[link_section = ".text.os2.220"]
#[no_mangle]
pub unsafe extern "C" fn WINCOMPARESTRINGS(
    thread: &Thread<'_>, anchor: u32, page: u32, country: u32, left: *const u8, right: *const u8, reserved: u32,
) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.compare_strings)(thread, anchor, page, country, left, right, reserved) }
}

#[link_section = ".text.os2.221"]
#[no_mangle]
pub unsafe extern "C" fn WINUPPER(thread: &Thread<'_>, anchor: u32, page: u32, country: u32, text: *mut u8) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.upper)(thread, anchor, page, country, text) }
}

#[link_section = ".text.os2.222"]
#[no_mangle]
pub extern "C" fn WINUPPERCHAR(thread: &Thread<'_>, anchor: u32, page: u32, country: u32, byte: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.upper_char)(thread, anchor, page, country, byte) }
}

#[link_section = ".text.os2.223"]
#[no_mangle]
pub unsafe extern "C" fn WINNEXTCHAR(
    thread: &Thread<'_>, anchor: u32, page: u32, country: u32, current: *const u8,
) -> *const u8 {
    unsafe { (DCPU32_PMWIN_QUEUE.next_char)(thread, anchor, page, country, current) }
}

#[link_section = ".text.os2.224"]
#[no_mangle]
pub unsafe extern "C" fn WINPREVCHAR(
    thread: &Thread<'_>, anchor: u32, page: u32, country: u32, start: *const u8, current: *const u8,
) -> *const u8 {
    unsafe { (DCPU32_PMWIN_QUEUE.prev_char)(thread, anchor, page, country, start, current) }
}

#[link_section = ".text.os2.214"]
#[no_mangle]
pub extern "C" fn WINENABLEPHYSINPUT(thread: &Thread<'_>, desktop: u32, enable: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.enable_phys_input)(thread, desktop, enable) }
}

#[link_section = ".text.os2.264"]
#[no_mangle]
pub extern "C" fn WINISPHYSINPUTENABLED(thread: &Thread<'_>, desktop: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.is_phys_input_enabled)(thread, desktop) }
}

#[link_section = ".text.os2.74"]
#[no_mangle]
pub extern "C" fn WINSETMSGINTEREST(thread: &mut Thread<'_>, window: u32, class: u32, control: i32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.set_msg_interest)(thread, window, class, control) }
}

#[link_section = ".text.os2.276"]
#[no_mangle]
pub extern "C" fn WINSYSTEMSHUTDOWN(thread: &Thread<'_>, anchor: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.system_shutdown)(thread, anchor) }
}

#[link_section = ".text.os2.277"]
#[no_mangle]
pub extern "C" fn WINCANCELSHUTDOWN(thread: &mut Thread<'_>, queue: u32, always: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.cancel_shutdown)(thread, queue, always) }
}

#[link_section = ".text.os2.280"]
#[no_mangle]
pub extern "C" fn WINQUEUEWNDPROC(thread: &mut Thread<'_>, queue: u32, id: u32, first: usize, second: usize) -> usize {
    unsafe { (DCPU32_PMWIN_QUEUE.queue_window_proc)(thread, queue, id, first, second) }
}

#[link_section = ".text.os2.281"]
#[no_mangle]
pub extern "C" fn WINSENDQUEUEMSG(thread: &mut Thread<'_>, queue: u32, id: u16, first: u32, second: u32) -> usize {
    unsafe { (DCPU32_PMWIN_QUEUE.send_queue_message)(thread, queue, id, first, second) }
}

#[link_section = ".text.os2.282"]
#[no_mangle]
pub extern "C" fn WINSETQUEUEPROC(thread: &mut Thread<'_>, anchor: u32, proc: Option<WindowProc>) -> usize {
    unsafe { (DCPU32_PMWIN_QUEUE.set_queue_proc)(thread, anchor, proc) }
}

#[link_section = ".text.os2.283"]
#[no_mangle]
pub extern "C" fn WINDEFQUEUEPROC(thread: &mut Thread<'_>, queue: u32, id: u32, first: usize, second: usize) -> usize {
    unsafe { (DCPU32_PMWIN_QUEUE.def_queue_proc)(thread, queue, id, first, second) }
}
