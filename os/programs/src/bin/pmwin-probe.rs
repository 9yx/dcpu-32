#![no_std]
#![no_main]

extern crate alloc;

use alloc::boxed::Box;
use dcpu32_programs::{gpi_files::NativeModule, io::{number, write_all}, startup::Startup};
use core::sync::atomic::{AtomicU32, AtomicUsize, Ordering::{Acquire, Relaxed, Release}};
use dcpu32_win_user::pmwin::{
    ClipboardBuffer, ClipboardInput, ClipboardOutput, ClassInfo, CreateWindow, Message, Paint, PostStamp, RectL, Thread, WindowPos, WindowProc, DESKTOP_WINDOW,
    HWND_DESKTOP, HWND_OBJECT, HWND_TOP, PM_REMOVE, QW_BOTTOM, QW_FRAMEOWNER, QW_NEXT, QW_OWNER, QW_PARENT, QW_PREV, QW_TOP,
    SWP_MOVE, SWP_NOADJUST, SWP_NOREDRAW, SWP_SIZE, SWP_ZORDER, WM_ADJUSTWINDOWPOS, WM_CREATE, WM_DESTROY, WM_ENABLE,
    WM_PAINT, WM_QUIT, WM_FOCUSCHANGE, WM_SHOW, WM_SIZE, WM_TIMER, WM_WINDOWPOSCHANGED,
};
use dcpu32_win_user::Point;

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

type DestroyWindow = extern "C" fn(&mut Thread<'_>, u32) -> u32;
type InSend = extern "C" fn(&Thread<'_>, u32) -> u32;
type SendWindow = extern "C" fn(&mut Thread<'_>, u32, u16, usize, usize) -> usize;
type DestroyQueue = extern "C" fn(&mut Thread<'_>, u32) -> u32;
static TRACE: AtomicU32 = AtomicU32::new(0);
static BUTTON_NOTICE: AtomicU32 = AtomicU32::new(0);
static BUTTON_SOURCE: AtomicU32 = AtomicU32::new(0);
static BUTTON_PAINT: AtomicU32 = AtomicU32::new(0);
static BUTTON_PAINT_WINDOW: AtomicU32 = AtomicU32::new(0);
static REJECTED_WINDOW: AtomicU32 = AtomicU32::new(0);
static ACCEL_TEST_CLIENT: AtomicU32 = AtomicU32::new(0);
static ACCEL_COMMAND: AtomicU32 = AtomicU32::new(0);
static DIALOG_NUMBER_OUTPUT: AtomicU32 = AtomicU32::new(0);
const DIALOG_NUMBER_OUTPUTS: &[&[u8]] = &[b"", b"-32768", b"65535", b"0", b"-1"];
static DIALOG_NUMBER_INPUT: AtomicU32 = AtomicU32::new(0);
const DIALOG_NUMBER_INPUTS: &[&[u8]] = &[b"", b"65535\0", b"65536\0", b"-32767\0",
    b"-32768\0", b"-1\0", b" 1\0", b"+1\0", b"-1x\0", b"1 \0", b"\0", b"\t1\0"];

static PARENT_WINDOW: AtomicU32 = AtomicU32::new(0);
static DESTROY_ENTRY: AtomicUsize = AtomicUsize::new(0);
static SEND_ENTRY: AtomicUsize = AtomicUsize::new(0);
static DESTROY_QUEUE_ENTRY: AtomicUsize = AtomicUsize::new(0);
static SEND_TRACE: AtomicU32 = AtomicU32::new(0);
static IN_SEND_ENTRY: AtomicUsize = AtomicUsize::new(0);
static SEND_CANCELED: AtomicU32 = AtomicU32::new(0);
static BATCH_NOTICE_WINDOW: AtomicU32 = AtomicU32::new(0);
static BATCH_OTHER_WINDOW: AtomicU32 = AtomicU32::new(0);
static BATCH_QUERY_POSITION: AtomicUsize = AtomicUsize::new(0);
static BATCH_OTHER_X: AtomicU32 = AtomicU32::new(0);
static REPARENT_DESTROY_TARGET: AtomicU32 = AtomicU32::new(0);
static REPARENT_DESTROY_THREAD: AtomicU32 = AtomicU32::new(0);
static REPARENT_DESTROY_HOOK: AtomicU32 = AtomicU32::new(0);
static REPARENT_IS_WINDOW: AtomicUsize = AtomicUsize::new(0);
static UPDATE_PAINT_TRACE: AtomicU32 = AtomicU32::new(0);
static UPDATE_VALIDATE: AtomicUsize = AtomicUsize::new(0);
static POSITION_TRACE: AtomicU32 = AtomicU32::new(0);
static ENABLE_QUERY: AtomicUsize = AtomicUsize::new(0);
static ENABLE_TRACE: AtomicU32 = AtomicU32::new(0);
static FOCUS_QUERY: AtomicUsize = AtomicUsize::new(0);
static FOCUS_TRACE: AtomicU32 = AtomicU32::new(0);
static FOCUS_PEER: AtomicU32 = AtomicU32::new(0);
static CLIPBOARD_TRACE: AtomicU32 = AtomicU32::new(0);
type SetClipboardData = unsafe extern "C" fn(&mut Thread<'_>, u32, &mut ClipboardInput<'_, '_>, u16, u16) -> u32;
type QueryClipboardData = unsafe extern "C" fn(&mut Thread<'_>, u32, u16, ClipboardOutput<'_, '_>) -> u32;
static SET_CLIPBOARD_DATA: AtomicUsize = AtomicUsize::new(0);
static RENDERED: AtomicU32 = AtomicU32::new(0);
static QUERY_SYS_COLOR: AtomicUsize = AtomicUsize::new(0);
static COLOR_NOTIFICATION: AtomicU32 = AtomicU32::new(0);
static VIEWER_TRACE: AtomicU32 = AtomicU32::new(0);
static LOCK_TEST_WINDOW: AtomicU32 = AtomicU32::new(0);
static LOCK_DESTROY_NOTIFIED: AtomicU32 = AtomicU32::new(0);
static REGISTERED_DESTROY_TRACE: AtomicU32 = AtomicU32::new(0);
static BROADCAST_COUNT: AtomicU32 = AtomicU32::new(0);

extern "C" fn replacement_proc(thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize) -> usize {
    if matches!(message, 0x0490 | dcpu32_win_user::pmwin::WM_FORMATFRAME) { 42 }
    else { window_proc(thread, hwnd, message, first, second) }
}

extern "C" fn window_proc(thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize) -> usize {
    let record = |event| TRACE.store((TRACE.load(Relaxed) << 4) | event, Relaxed);
    match message {
        0x0030 if first == 0x3_0533 => {
            use dcpu32_gpi::{Gpi, Rect};
            use dcpu32_win_user::pmwin::UserButton;

            let Some(request) = (unsafe { (second as *const UserButton).as_ref() }) else { return 0; };
            if request.window != BUTTON_PAINT_WINDOW.load(Relaxed) { return 0; }
            let send: SendWindow = unsafe { core::mem::transmute(SEND_ENTRY.load(Relaxed)) };
            if send(thread, request.window, 0x122, 0, 0) != usize::from(request.state & 0x100 != 0) {
                return 0;
            }
            let Some(ps) = (unsafe { request.presentation_space.cast::<Gpi<'_>>().as_mut() }) else { return 0; };
            if ps.fill_device_rectangle(Rect::new(0, 0, 40, 20), -18).is_ok() {
                BUTTON_PAINT.store(0x8000_0000 | (request.old_state << 16) | request.state, Relaxed);
            }
            0
        }
        0x0030 if matches!(first as u16, 0x530..=0x532) => {
            BUTTON_NOTICE.store(first as u32, Relaxed);
            BUTTON_SOURCE.store(second as u32, Relaxed);
            0
        }
        dcpu32_win_user::pmwin::WM_SUBSTITUTESTRING if second == 0 => match first {
            0 if thread.in_send_message() => c"remote%1".as_ptr() as usize,
            0 => c"local%1".as_ptr() as usize,
            1 => c"".as_ptr() as usize,
            3 if thread.in_send_message() => {
                static LONG: [u8; 2052] = {
                    let mut text = [b'R'; 2052];
                    text[2051] = 0;
                    text
                };
                LONG.as_ptr() as usize
            }
            _ => 0,
        },
        dcpu32_win_user::pmwin::WM_TRANSLATEACCEL if hwnd == ACCEL_TEST_CLIENT.load(Relaxed) && first != 0 => {
            let key = unsafe { &mut *(first as *mut Message) };
            if key.param2 as u16 == u16::from(b'z') && key.param1 & 0x0040 == 0 {
                key.id = dcpu32_win_user::pmwin::WM_COMMAND;
                key.param1 = 0x401;
                key.param2 = 3;
                1
            } else {
                0
            }
        }
        dcpu32_win_user::pmwin::WM_COMMAND if hwnd == ACCEL_TEST_CLIENT.load(Relaxed) => {
            ACCEL_COMMAND.store(first as u32, Relaxed);
            1
        }
        dcpu32_win_user::pmwin::WM_CALCFRAMERECT if first != 0 => {
            let rect = unsafe { &mut *(first as *mut RectL) };
            rect.left += 7;
            rect.right += 13;
            usize::from(second != 2)
        }
        WM_CREATE => {
            let create = unsafe { &*(second as *const CreateWindow) };
            let standard_client = create.id == u32::from(dcpu32_win_user::pmwin::FID_CLIENT) && first == 0;
            if (!standard_client && first != create.id as usize)
                || first != create.control as usize || create.style != 0
            {
                record(0xf);
                return 1;
            }
            record(1);
            if create.id == 99 {
                REJECTED_WINDOW.store(hwnd, Relaxed);
                return 1;
            }
            0
        }
        WM_ADJUSTWINDOWPOS => {
            let position = unsafe { &mut *(first as *mut WindowPos) };
            if position.window != hwnd || position.flags != 0x47 || second != 0 {
                record(0xf);
                return 0;
            }
            record(2);
            position.x += 3;
            1
        }
        WM_ENABLE => {
            let address = ENABLE_QUERY.load(Acquire);
            if address == 0 { return 0; }
            let query: IsWindowEnabled = unsafe { core::mem::transmute(address) };
            let enabled = query(thread, hwnd);
            let marker = match (first, second, enabled) {
                (0, 0, 0) => 1,
                (0x40, 0, 1) => 2,
                _ => 0xf,
            };
            ENABLE_TRACE.store((ENABLE_TRACE.load(Relaxed) << 4) | marker, Release);
            0
        }
        WM_FOCUSCHANGE if hwnd == ACCEL_TEST_CLIENT.load(Relaxed) => {
            let default: WindowProc = unsafe { core::mem::transmute(DEFAULT_FOCUS_PROC.load(Relaxed)) };
            default(thread, hwnd, message, first, second)
        }
        WM_FOCUSCHANGE => {
            let address = FOCUS_QUERY.load(Acquire);
            if address == 0 { return 0; }
            let query: QueryFocus = unsafe { core::mem::transmute(address) };
            let marker = match (query(thread, HWND_DESKTOP, 0) == hwnd, second) {
                (true, 1) => 1,
                (true, 0) => 2,
                _ => 0xf,
            };
            FOCUS_PEER.store(first as u32, Relaxed);
            FOCUS_TRACE.store((FOCUS_TRACE.load(Relaxed) << 4) | marker, Release);
            0
        }
        dcpu32_win_user::pmwin::WM_SETWINDOWPARAMS if first != 0 && second == 0 => {
            use dcpu32_win_user::pmwin::{WindowParams, WPM_TEXT};
            let params = unsafe { &*(first as *const WindowParams) };
            if params.status != WPM_TEXT || params.text_length != 0 || hwnd == PARENT_WINDOW.load(Relaxed) {
                return 0;
            }
            if params.text.is_null() { return 1; }
            let value = unsafe { core::ffi::CStr::from_ptr(params.text.cast()) }.to_bytes();
            let numeric = DIALOG_NUMBER_OUTPUT.load(Relaxed) as usize;
            if numeric != 0 {
                return usize::from(value == DIALOG_NUMBER_OUTPUTS[numeric]);
            }
            usize::from(value == b"native caption" || value.len() == 4101 && value.iter().all(|&byte| byte == b'Z'))
        }
        dcpu32_win_user::pmwin::WM_QUERYWINDOWPARAMS if first != 0 && second == 0 => {
            use dcpu32_win_user::pmwin::{WindowParams, WPM_CCHTEXT, WPM_TEXT};
            let params = unsafe { &mut *(first as *mut WindowParams) };
            if params.status == WPM_CCHTEXT | WPM_TEXT {
                let numeric = DIALOG_NUMBER_INPUT.load(Relaxed) as usize;
                if numeric != 0 && params.text_length == 32 && !params.text.is_null() {
                    let text = DIALOG_NUMBER_INPUTS[numeric];
                    let destination = unsafe { core::slice::from_raw_parts_mut(params.text, text.len()) };
                    destination.copy_from_slice(text);
                    params.text_length = text.len() as u16 - 1;
                    return 1;
                }
                if hwnd != PARENT_WINDOW.load(Relaxed) && params.text_length != 0 && !params.text.is_null() {
                    let output = unsafe { core::slice::from_raw_parts_mut(params.text, usize::from(params.text_length)) };
                    let end = (output.len() - 1).min(4101);
                    output[..end].fill(b'Q');
                    output[end] = 0;
                    params.text_length = end as u16;
                }
                return 0;
            }
            if params.status != WPM_CCHTEXT || !params.text.is_null() || params.text_length != 0 {
                return 0;
            }
            params.text_length = 42;
            usize::from(hwnd != PARENT_WINDOW.load(Relaxed))
        }
        0x0409 if first == 19 && second == 31 => {
            BROADCAST_COUNT.fetch_add(1, Relaxed);
            0
        }
        0x040a if first == 19 && second == 31 => hwnd as usize,
        0x0003 if first as u32 == LOCK_TEST_WINDOW.load(Relaxed) && second == 0 => {
            REGISTERED_DESTROY_TRACE.fetch_add(1, Relaxed);
            0
        }
        0x002b if first == 0 && second == 0 => {
            let address = QUERY_SYS_COLOR.load(Acquire);
            if address != 0 {
                let query: extern "C" fn(u32, i32, i32) -> i32 = unsafe { core::mem::transmute(address) };
                COLOR_NOTIFICATION.store(query(HWND_DESKTOP, -15, 0) as u32, Release);
            }
            0
        }
        0x0060 if first == 1 && second == 0 => {
            let address = SET_CLIPBOARD_DATA.load(Acquire);
            if address != 0 {
                let set: SetClipboardData = unsafe { core::mem::transmute(address) };
                let bytes = b"rendered\0";
                let mut input = ClipboardInput::Bytes { bytes: bytes.as_ptr(), length: bytes.len() };
                let written = unsafe { set(thread, 0, &mut input, 1, 0x0400) };
                RENDERED.store(written, Release);
            }
            0
        }
        0x0067 => {
            if first == 0 && second == 0 { VIEWER_TRACE.fetch_add(1, Relaxed); }
            0
        }
        0x0061 | 0x0062 => {
            if first == 0 && second == 0 {
                CLIPBOARD_TRACE.store((CLIPBOARD_TRACE.load(Relaxed) << 4) | (message & 0x0f), Relaxed);
            }
            0
        }
        WM_DESTROY => {
            if REPARENT_DESTROY_TARGET.load(Relaxed) == hwnd {
                REPARENT_DESTROY_THREAD.store(dcpu32_user::pthread::thread_self(), Release);
            }
            if hwnd == LOCK_TEST_WINDOW.load(Relaxed) {
                let focus_lost = FOCUS_TRACE.load(Acquire) == 0x1212;
                LOCK_DESTROY_NOTIFIED.store(if focus_lost { 1 } else { 2 }, Release);
            }
            let destroy: DestroyWindow = unsafe { core::mem::transmute(DESTROY_ENTRY.load(Relaxed)) };
            if destroy(thread, hwnd) != 0 {
                record(0xf);
            } else {
                record(if hwnd == PARENT_WINDOW.load(Relaxed) { 4 } else { 5 });
            }
            0
        }
        0x481 => {
            record(3);
            first + second
        }
        0x482 => {
            let in_send: InSend = unsafe { core::mem::transmute(IN_SEND_ENTRY.load(Relaxed)) };
            if in_send(thread, 0) != 1 { return 0; }
            SEND_TRACE.store((SEND_TRACE.load(Relaxed) << 4) | 2, Relaxed);
            let send: SendWindow = unsafe { core::mem::transmute(SEND_ENTRY.load(Relaxed)) };
            let nested = send(thread, first as u32, 0x483, 18, 24);
            if in_send(thread, u32::MAX) != 1 { return 0; }
            SEND_TRACE.store((SEND_TRACE.load(Relaxed) << 4) | 4, Relaxed);
            nested + 1
        }
        0x483 => {
            let in_send: InSend = unsafe { core::mem::transmute(IN_SEND_ENTRY.load(Relaxed)) };
            if in_send(thread, 0) != u32::from(first == 18) { return 0; }
            SEND_TRACE.store((SEND_TRACE.load(Relaxed) << 4) | 3, Relaxed);
            first + second
        }
        0x484 => {
            let destroy: DestroyQueue = unsafe { core::mem::transmute(DESTROY_QUEUE_ENTRY.load(Relaxed)) };
            SEND_CANCELED.store(destroy(thread, first as u32), Relaxed);
            77
        }
        WM_WINDOWPOSCHANGED | WM_SHOW | WM_SIZE => {
            if message == WM_WINDOWPOSCHANGED && hwnd == BATCH_NOTICE_WINDOW.load(Relaxed) {
                let query: extern "C" fn(&Thread<'_>, u32, Option<&mut WindowPos>) -> u32 =
                    unsafe { core::mem::transmute(BATCH_QUERY_POSITION.load(Relaxed)) };
                let mut other = WindowPos::default();
                if query(thread, BATCH_OTHER_WINDOW.load(Relaxed), Some(&mut other)) == 1 {
                    BATCH_OTHER_X.store(other.x as u32, Relaxed);
                }
            }
            let event = match message { WM_WINDOWPOSCHANGED => 1, WM_SHOW => 2, _ => 3 };
            POSITION_TRACE.store((POSITION_TRACE.load(Relaxed) << 4) | event, Relaxed);
            0
        }
        _ => 0,
    }
}

type QueryClipboardOwner = extern "C" fn(&Thread<'_>, u32, u32) -> u32;

fn check_desktop_colors(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>,
) -> Result<(), u32> {
    let set: unsafe extern "C" fn(&mut Thread<'_>, u32, u32, u32, i32, usize, *const i32) -> u32 =
        unsafe { core::mem::transmute(entry(151, b"WINSETSYSCOLORS")?) };
    let query: extern "C" fn(u32, i32, i32) -> i32 =
        unsafe { core::mem::transmute(entry(152, b"WINQUERYSYSCOLOR")?) };
    QUERY_SYS_COLOR.store(query as usize, Release);
    let initial = query(HWND_DESKTOP, -15, 0);
    let changed = 0x123456;
    let indexed = [-15, 0x654321];
    if initial != 0xffff3f || query(HWND_OBJECT, -15, 0) != -1 { return Err(line!()); }
    if unsafe { set(thread, HWND_DESKTOP, 0, 2, -15, 1, &changed) } != 1 { return Err(line!()); }
    if COLOR_NOTIFICATION.load(Acquire) != changed as u32 { return Err(line!()); }
    if unsafe { set(thread, DESKTOP_WINDOW, 0, 1, 0, indexed.len(), indexed.as_ptr()) } != 1 { return Err(line!()); }
    if COLOR_NOTIFICATION.load(Acquire) != indexed[1] as u32 { return Err(line!()); }
    if unsafe { set(thread, HWND_DESKTOP, 0, 1, 0, 1, indexed.as_ptr()) } != 0 { return Err(line!()); }
    if query(HWND_DESKTOP, -15, 0) != indexed[1] { return Err(line!()); }
    if unsafe { set(thread, HWND_DESKTOP, 1, 2, 0, 0, core::ptr::null()) } != 1 { return Err(line!()); }
    if COLOR_NOTIFICATION.load(Acquire) != indexed[1] as u32 { return Err(line!()); }
    if unsafe { set(thread, HWND_DESKTOP, 0, 2, -15, 1, &initial) } != 1 { return Err(line!()); }
    if COLOR_NOTIFICATION.load(Acquire) != initial as u32 { return Err(line!()); }
    QUERY_SYS_COLOR.store(0, Release);
    Ok(())
}

fn check_logical_key_table(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &Thread<'_>,
) -> Result<(), u32> {
    use dcpu32_win_user::pmwin::KEY_STATE_BYTES;
    let get: extern "C" fn(&Thread<'_>, u32, i16) -> i16 =
        unsafe { core::mem::transmute(entry(211, b"WINGETKEYSTATE")?) };
    let copy: extern "C" fn(&Thread<'_>, u32, Option<&mut [u8; KEY_STATE_BYTES]>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(213, b"WINSETKEYBOARDSTATETABLE")?) };
    let mut previous = [0; KEY_STATE_BYTES];
    let mut table = [0; KEY_STATE_BYTES];
    table[32] = 0x81;
    table[33] = 0x80;
    table[34] = 0x19;
    table[255] = 0x81;
    let mut result = [0x55; KEY_STATE_BYTES];
    if copy(thread, HWND_DESKTOP, Some(&mut previous), 0) != 1
        || copy(thread, HWND_OBJECT, Some(&mut result), 0) != 0 || result != [0x55; KEY_STATE_BYTES]
        || copy(thread, HWND_DESKTOP, Some(&mut table), 1) != 1
        || get(thread, DESKTOP_WINDOW, 32) as u16 != 0x8001
        || get(thread, HWND_DESKTOP, 33) as u16 != 0x8000
        || get(thread, HWND_DESKTOP, 34) != 0x19
        || get(thread, HWND_DESKTOP, 255) as u16 != 0x8001
        || copy(thread, DESKTOP_WINDOW, Some(&mut result), 0) != 1 || table != result
        || copy(thread, HWND_DESKTOP, Some(&mut previous), 1) != 1
    {
        return Err(line!());
    }
    Ok(())
}

fn check_physical_key_state(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>,
) -> Result<(), u32> {
    let get: extern "C" fn(u32, i16) -> i16 =
        unsafe { core::mem::transmute(entry(212, b"WINGETPHYSKEYSTATE")?) };
    let scan = 0x1e;
    if get(HWND_DESKTOP, scan) != 0 || get(HWND_OBJECT, scan) != 0 || get(HWND_DESKTOP, -1) != 0 {
        return Err(line!());
    }
    write_all(1, b"native PMWIN press key\n").map_err(|_| line!())?;
    for _ in 0..128 {
        match get(HWND_DESKTOP, scan) as u16 {
            0 => continue,
            0x8001 => {
                if get(DESKTOP_WINDOW, scan) as u16 != 0x8000 { return Err(line!()); }
                write_all(1, b"native PMWIN release key\n").map_err(|_| line!())?;
                for _ in 0..128 {
                    match get(HWND_DESKTOP, scan) as u16 {
                        0 => return Ok(()),
                        0x8000 => continue,
                        _ => return Err(line!()),
                    }
                }
                return Err(line!());
            }
            _ => return Err(line!()),
        }
    }
    Err(line!())
}

fn check_desktop_settings(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>,
) -> Result<(), u32> {
    let alarm: extern "C" fn(u32, u16) -> u32 =
        unsafe { core::mem::transmute(entry(138, b"WINALARM")?) };
    let query: extern "C" fn(u32, i16) -> i32 =
        unsafe { core::mem::transmute(entry(149, b"WINQUERYSYSVALUE")?) };
    let set: extern "C" fn(u32, i16, i32) -> u32 =
        unsafe { core::mem::transmute(entry(150, b"WINSETSYSVALUE")?) };
    let desktop = HWND_DESKTOP;
    let delay = query(desktop, 1);
    let sound = query(desktop, 6);
    if delay != 500 || query(DESKTOP_WINDOW, 20) != 720 || query(desktop, 21) != 348
        || query(0, 1) != 0 || query(HWND_OBJECT, 1) != 0
        || set(desktop, 20, 32) != 0 || query(desktop, 20) != 720
        || set(DESKTOP_WINDOW, 1, 373) != 1 || query(desktop, 1) != 373
        || set(desktop, 1, delay) != 1
        || set(desktop, 6, 0) != 1 || alarm(desktop, 0) != 0
        || set(desktop, 6, sound) != 1 || alarm(desktop, 3) != 0
    {
        return Err(line!());
    }
    Ok(())
}

fn check_clipboard_data(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>, anchor: u32, hwnd: u32,
) -> Result<(), u32> {
    let open: extern "C" fn(&mut Thread<'_>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(111, b"WINOPENCLIPBRD")?) };
    let close: extern "C" fn(&mut Thread<'_>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(112, b"WINCLOSECLIPBRD")?) };
    let empty: extern "C" fn(&mut Thread<'_>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(113, b"WINEMPTYCLIPBRD")?) };
    let owner: extern "C" fn(&Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(114, b"WINSETCLIPBRDOWNER")?) };
    let set: SetClipboardData = unsafe { core::mem::transmute(entry(116, b"WINSETCLIPBRDDATA")?) };
    let query: QueryClipboardData = unsafe { core::mem::transmute(entry(117, b"WINQUERYCLIPBRDDATA")?) };
    let info: extern "C" fn(&Thread<'_>, u32, u16, Option<&mut u16>) -> u32 =
        unsafe { core::mem::transmute(entry(119, b"WINQUERYCLIPBRDFMTINFO")?) };
    let bytes = b"native\0";
    let mut buffer = [0; 9];
    let mut flags = 0;
    let mut input = ClipboardInput::Bytes { bytes: bytes.as_ptr(), length: bytes.len() };
    SET_CLIPBOARD_DATA.store(set as usize, Release);
    if unsafe { set(thread, anchor, &mut input, 1, 0x0400) } != 0
        || open(thread, anchor) != 1
        || unsafe { set(thread, anchor, &mut input, 1, 0x0401) } != 1
        || info(thread, anchor, 1, Some(&mut flags)) != 1 || flags != 0x0401
        || unsafe { query(thread, anchor, 1, ClipboardOutput::Bytes(ClipboardBuffer::new(&mut buffer[..2]))) } != 7
        || buffer != [0; 9]
        || unsafe { query(thread, anchor, 1, ClipboardOutput::Bytes(ClipboardBuffer::new(&mut buffer))) } != 7
        || &buffer[..7] != bytes
        || owner(thread, anchor, hwnd) != 1
        || unsafe { set(thread, anchor, &mut ClipboardInput::Deferred, 1, 0x0400) } != 1
        || unsafe { query(thread, anchor, 1, ClipboardOutput::Bytes(ClipboardBuffer::new(&mut buffer))) } != 9
        || RENDERED.load(Acquire) != 1 || &buffer != b"rendered\0"
    {
        return Err(line!());
    }
    check_clipboard_objects(set, query, thread, anchor)?;
    if empty(thread, anchor) != 1 || close(thread, anchor) != 1
        || unsafe { query(thread, anchor, 1, ClipboardOutput::Size) } != 0
    {
        return Err(line!());
    }
    Ok(())
}

fn check_clipboard_objects(
    set: SetClipboardData, query: QueryClipboardData, thread: &mut Thread<'_>, anchor: u32,
) -> Result<(), u32> {
    use dcpu32_gpi::{bitmap::{Bitmap, BitmapInfo}, metafile::Metafile, Rgb};
    use dcpu32_win_user::pmwin::{CFI_HANDLE, CFI_OWNERFREE};

    let colors = [Rgb::BLACK, Rgb::new(0, 100, 200)];
    let pixels = [0x80, 0, 0, 0];
    let dimensions = BitmapInfo { width: 2, height: 1, bits: 1 };
    let bitmap = Bitmap::new(dimensions, &colors, &pixels).map_err(|_| line!())?;
    bitmap.set_dimension(25, 30);
    let mut source = Some(bitmap);
    let mut encoded = [0; 30];
    let packet = |handle: &mut Option<Bitmap<'_>>, buffer: &mut [u8], thread: &mut Thread<'_>, flags| {
        let mut input = ClipboardInput::Bitmap { handle, buffer: ClipboardBuffer::new(buffer) };
        unsafe { set(thread, anchor, &mut input, 2, flags) }
    };
    if packet(&mut source, &mut encoded[..29], thread, CFI_HANDLE) != 0 || source.is_none()
        || packet(&mut source, &mut encoded, thread, CFI_HANDLE | CFI_OWNERFREE) != 1 || source.is_none()
        || packet(&mut source, &mut encoded, thread, CFI_HANDLE) != 1 || source.is_some()
    {
        return Err(line!());
    }
    let mut decoded = [0; 30];
    let mut palette = [Rgb::BLACK; 256];
    let mut bitmap = None;
    let result = ClipboardOutput::Bitmap {
        handle: &mut bitmap, buffer: ClipboardBuffer::new(&mut decoded), colors: &mut palette,
    };
    if unsafe { query(thread, anchor, 2, result) } != 30 { return Err(line!()); }
    let bitmap = bitmap.ok_or(line!())?;
    let mut rebuilt = [0; 30];
    if bitmap.parameters() != dimensions || bitmap.dimension() != (25, 30)
        || bitmap.write_clipboard_bitmap(&mut rebuilt).map_err(|_| line!())? != encoded
    {
        return Err(line!());
    }

    let document = [0, 8, 0xd3, 0xa8, 0xa8, 0, 0, 0, 0, 8, 0xd3, 0xa9, 0xa8, 0, 0, 0];
    let mut source_bytes = document;
    let mut metafile = Some(Metafile::load(&mut source_bytes).map_err(|_| line!())?);
    if unsafe { set(thread, anchor, &mut ClipboardInput::Metafile(&mut metafile), 5, CFI_HANDLE) } != 1
        || metafile.is_some()
    {
        return Err(line!());
    }
    let mut restored = [0; 16];
    let mut metafile = None;
    let output = ClipboardOutput::Metafile { handle: &mut metafile, buffer: ClipboardBuffer::new(&mut restored) };
    if unsafe { query(thread, anchor, 5, output) } != 16 || metafile.ok_or(line!())?.bytes() != document {
        return Err(line!());
    }
    Ok(())
}

fn check_clipboard_viewer(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>,
    anchor: u32, hwnd: u32,
) -> Result<QueryClipboardOwner, u32> {
    let set: extern "C" fn(&mut Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(120, b"WINSETCLIPBRDVIEWER")?) };
    let query: QueryClipboardOwner =
        unsafe { core::mem::transmute(entry(121, b"WINQUERYCLIPBRDVIEWER")?) };
    let empty: extern "C" fn(&mut Thread<'_>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(113, b"WINEMPTYCLIPBRD")?) };
    let lock: LockWindow = unsafe { core::mem::transmute(entry(38, b"WINLOCKWINDOW")?) };
    let count: QueryLockCount = unsafe { core::mem::transmute(entry(39, b"WINQUERYWINDOWLOCKCOUNT")?) };
    VIEWER_TRACE.store(0, Relaxed);
    if query(thread, anchor, 0) != 0 || set(thread, anchor, hwnd) != 1
        || VIEWER_TRACE.load(Relaxed) != 1 || set(thread, anchor, hwnd) != 1
        || VIEWER_TRACE.load(Relaxed) != 2 || query(thread, anchor, 1) != hwnd
        || count(thread, hwnd) != 1 || lock(thread, hwnd, 0) != hwnd
        || empty(thread, anchor) != 1 || VIEWER_TRACE.load(Relaxed) != 3
        || set(thread, anchor, 0) != 1 || query(thread, anchor, 0) != 0
        || set(thread, anchor, hwnd) != 1 || VIEWER_TRACE.load(Relaxed) != 4
    {
        return Err(line!());
    }
    Ok(query)
}

fn check_clipboard_owner(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>,
    anchor: u32, hwnd: u32,
) -> Result<QueryClipboardOwner, u32> {
    let empty: extern "C" fn(&mut Thread<'_>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(113, b"WINEMPTYCLIPBRD")?) };
    let set: extern "C" fn(&Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(114, b"WINSETCLIPBRDOWNER")?) };
    let query: QueryClipboardOwner =
        unsafe { core::mem::transmute(entry(115, b"WINQUERYCLIPBRDOWNER")?) };
    let lock: LockWindow = unsafe { core::mem::transmute(entry(38, b"WINLOCKWINDOW")?) };
    let count: QueryLockCount = unsafe { core::mem::transmute(entry(39, b"WINQUERYWINDOWLOCKCOUNT")?) };

    CLIPBOARD_TRACE.store(0, Relaxed);
    if query(thread, anchor, 0) != 0
        || set(thread, anchor, HWND_DESKTOP) != 1 || query(thread, anchor, 0) != DESKTOP_WINDOW
        || set(thread, anchor, hwnd) != 1 || query(thread, anchor, 1) != hwnd
        || count(thread, hwnd) != 1 || lock(thread, hwnd, 0) != hwnd
        || set(thread, anchor, u32::MAX) != 0
        || empty(thread, anchor) != 1 || query(thread, anchor, 0) != 0
        || CLIPBOARD_TRACE.load(Relaxed) != 2 || set(thread, anchor, hwnd) != 1
    {
        return Err(line!());
    }
    Ok(query)
}

fn check_clipboard(entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>) -> Result<(), u32> {
    use dcpu32_user::poll::{poll, PollFd, POLLIN};

    let open: extern "C" fn(&mut Thread<'_>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(111, b"WINOPENCLIPBRD")?) };
    let close: extern "C" fn(&mut Thread<'_>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(112, b"WINCLOSECLIPBRD")?) };
    let enumerate: extern "C" fn(&Thread<'_>, u32, u16) -> u16 =
        unsafe { core::mem::transmute(entry(118, b"WINENUMCLIPBRDFMTS")?) };
    let mut buffer = [];
    let mut thread = Thread::new(&mut buffer);
    if close(&mut thread, 0) != 1 || open(&mut thread, 0) != 1
        || open(&mut thread, u32::MAX) != 1 || enumerate(&thread, 0, 0) != 0
    {
        return Err(line!());
    }

    let (reader, writer) = dcpu32_user::pipe().map_err(|_| line!())?;
    let child = dcpu32_user::fork().map_err(|_| line!())?;
    if child == 0 {
        let _ = dcpu32_user::close(reader);
        let committed = dcpu32_user::write(writer, b"w") == Ok(1)
            && open(&mut thread, 0) == 1
            && dcpu32_user::write(writer, b"a") == Ok(1)
            && close(&mut thread, 0) == 1;
        dcpu32_user::exit(i32::from(!committed));
    }

    dcpu32_user::close(writer).map_err(|_| line!())?;
    let mut mark = [0u8];
    let mut poll_fd = [PollFd { fd: reader, events: POLLIN, revents: 0 }];
    let wait = dcpu32_user::read(reader, &mut mark) == Ok(1) && mark == *b"w"
        && poll(&mut poll_fd, 25) == Ok(0);
    if close(&mut thread, 0) != 1 || !wait || poll(&mut poll_fd, 500) != Ok(1)
        || dcpu32_user::read(reader, &mut mark) != Ok(1) || mark != *b"a"
        || dcpu32_user::waitpid(child, 0) != Ok((child, 0))
    {
        return Err(line!());
    }
    dcpu32_user::close(reader).map_err(|_| line!())?;

    let info: extern "C" fn(&Thread<'_>, u32, u16, Option<&mut u16>) -> u32 =
        unsafe { core::mem::transmute(entry(119, b"WINQUERYCLIPBRDFMTINFO")?) };
    let mut flags = u16::MAX;
    let mut win_clipboard = dcpu32_programs::user_files::open_clipboard(None).map_err(|_| line!())?;
    win_clipboard.set_clipboard_data(0x81, b"display text\0").map_err(|_| line!())?;
    if info(&thread, 0, 3, Some(&mut flags)) != 1 || flags != 0x0400
        || info(&thread, 0, 3, None) != 1 || info(&thread, 0, 0x81, Some(&mut flags)) != 0
        || flags != 0x0400 || enumerate(&thread, 0, 0) != 3 || enumerate(&thread, 0, 3) != 0
    {
        return Err(line!());
    }
    drop(win_clipboard);
    if open(&mut thread, 0) != 1 || enumerate(&thread, 0, 0) != 3 || enumerate(&thread, 0, 3) != 0
        || info(&thread, 0, 3, Some(&mut flags)) != 1 || flags != 0x0400
    {
        return Err(line!());
    }
    let empty: extern "C" fn(&mut Thread<'_>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(113, b"WINEMPTYCLIPBRD")?) };
    if empty(&mut thread, 0) != 1 || close(&mut thread, 0) != 1 || info(&thread, 0, 3, None) != 0 {
        return Err(line!());
    }
    Ok(())
}

fn check_atoms(entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>) -> Result<(), u32> {
    let create: extern "C" fn(u16, u16) -> u32 =
        unsafe { core::mem::transmute(entry(233, b"WINCREATEATOMTABLE")?) };
    let destroy: extern "C" fn(u32) -> u32 =
        unsafe { core::mem::transmute(entry(234, b"WINDESTROYATOMTABLE")?) };
    let add: unsafe extern "C" fn(u32, *const u8) -> u16 =
        unsafe { core::mem::transmute(entry(235, b"WINADDATOM")?) };
    let find: unsafe extern "C" fn(u32, *const u8) -> u16 =
        unsafe { core::mem::transmute(entry(236, b"WINFINDATOM")?) };
    let delete: extern "C" fn(u32, u16) -> u16 =
        unsafe { core::mem::transmute(entry(237, b"WINDELETEATOM")?) };
    let usage: extern "C" fn(u32, u16) -> u16 =
        unsafe { core::mem::transmute(entry(238, b"WINQUERYATOMUSAGE")?) };
    let length: extern "C" fn(u32, u16) -> u16 =
        unsafe { core::mem::transmute(entry(239, b"WINQUERYATOMLENGTH")?) };
    let name: unsafe extern "C" fn(u32, u16, *mut u8, u16) -> u16 =
        unsafe { core::mem::transmute(entry(240, b"WINQUERYATOMNAME")?) };
    let system: extern "C" fn() -> u32 =
        unsafe { core::mem::transmute(entry(241, b"WINQUERYSYSTEMATOMTABLE")?) };

    let table = create(256, 37);
    let global = system();
    if table == 0 || global == 0 || table == global { return Err(line!()); }
    let text = c"Sample".as_ptr().cast();
    let lower = c"sample".as_ptr().cast();
    let id = unsafe { add(table, text) };
    let upper_again = unsafe { add(table, (0xffff_0000usize | usize::from(id)) as *const u8) };
    let lower_id = unsafe { add(table, lower) };
    let integer = unsafe { add(table, c"#00009".as_ptr().cast()) };
    let global_id = unsafe { add(global, text) };
    let mut buffer = [0x55; 8];
    if id < 0xc000 || upper_again != id || lower_id == 0 || lower_id == id || global_id == 0
        || unsafe { find(table, text) } != id || unsafe { find(table, lower) } != lower_id
        || usage(table, id) != 2 || length(table, id) != 6
        || unsafe { name(table, id, buffer.as_mut_ptr(), 3) } != 2 || &buffer[..4] != b"Sa\0U"
        || integer != 9 || usage(table, integer) != u16::MAX || length(table, integer) != 6
        || unsafe { name(table, integer, buffer.as_mut_ptr(), 8) } != 2 || &buffer[..3] != b"#9\0"
        || unsafe { add(table, c"#9x".as_ptr().cast()) } != 0
        || delete(table, id) != 0 || usage(table, id) != 1
    {
        return Err(line!());
    }

    let child = dcpu32_user::fork().map_err(|_| line!())?;
    if child == 0 {
        let added = unsafe { add(system(), text) } == global_id;
        let isolated = unsafe { find(table, text) } == 0;
        dcpu32_user::exit(i32::from(!(added && isolated)));
    }
    if dcpu32_user::waitpid(child, 0) != Ok((child, 0)) || usage(global, global_id) != 2
        || delete(global, global_id) != 0 || delete(global, global_id) != 0
        || usage(global, global_id) != 0 || destroy(table) != 0
        || unsafe { find(table, text) } != 0
    {
        return Err(line!());
    }
    Ok(())
}

#[inline(never)]
fn register_probe_class(
    initialize: Initialize,
    register: unsafe extern "C" fn(&Thread<'_>, u32, *const u8, Option<WindowProc>, u32, u32) -> u32,
    class: *const u8,
) -> bool {
    let mut buffer = [];
    let mut thread = Thread::new(&mut buffer);
    let anchor = initialize(&mut thread, 0);
    unsafe { register(&thread, anchor, class, Some(window_proc), 0x2000_0004, 8) == 1 }
}

#[inline(never)]
fn check(dll: &NativeModule<'_>) -> Result<(), u32> {
    let entry = |ordinal, name: &[u8]| {
        let address = dll.entry_by_ordinal(ordinal).ok_or(u32::from(ordinal))?;
        (dll.entry(name) == Some(address)).then_some(address).ok_or(u32::from(ordinal))
    };
    check_atoms(&entry)?;
    check_desktop_settings(&entry)?;
    check_physical_key_state(&entry)?;
    check_clipboard(&entry)?;
    let query_version: extern "C" fn(u32) -> u32 =
        unsafe { core::mem::transmute(entry(250, b"WINQUERYVERSION")?) };
    if query_version(0) != 0x0000_0a0a || query_version(u32::MAX) != 0x0000_0a0a {
        return Err(line!());
    }
    let initialize: extern "C" fn(&mut Thread<'_>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(246, b"WININITIALIZE")?) };
    let create: extern "C" fn(&mut Thread<'_>, u32, i32) -> u32 =
        unsafe { core::mem::transmute(entry(58, b"WINCREATEMSGQUEUE")?) };
    let post: extern "C" fn(&mut Thread<'_>, u32, u16, u32, u32, &PostStamp) -> u32 =
        unsafe { core::mem::transmute(entry(70, b"WINPOSTQUEUEMSG")?) };
    let peek: extern "C" fn(&mut Thread<'_>, u32, Option<&mut Message>, u32, u16, u16, u32) -> u32 =
        unsafe { core::mem::transmute(entry(66, b"WINPEEKMSG")?) };
    let destroy: extern "C" fn(&mut Thread<'_>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(59, b"WINDESTROYMSGQUEUE")?) };
    let terminate: extern "C" fn(&mut Thread<'_>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(247, b"WINTERMINATE")?) };
    let query_pos: extern "C" fn(&Thread<'_>, u32, Option<&mut Point>) -> u32 =
        unsafe { core::mem::transmute(entry(71, b"WINQUERYMSGPOS")?) };
    let query_time: extern "C" fn(&Thread<'_>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(72, b"WINQUERYMSGTIME")?) };
    let get: extern "C" fn(&mut Thread<'_>, u32, Option<&mut Message>, u32, u16, u16) -> u32 =
        unsafe { core::mem::transmute(entry(65, b"WINGETMSG")?) };
    let wait: extern "C" fn(&mut Thread<'_>, u32, u16, u16) -> u32 =
        unsafe { core::mem::transmute(entry(67, b"WINWAITMSG")?) };
    let post_window: extern "C" fn(&mut Thread<'_>, u32, u16, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(69, b"WINPOSTMSG")?) };

    let queue_status: extern "C" fn(&Thread<'_>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(60, b"WINQUERYQUEUESTATUS")?) };
    let get_current_time: extern "C" fn(u32) -> u32 =
        unsafe { core::mem::transmute(entry(86, b"WINGETCURRENTTIME")?) };
    let millis = || dcpu32_user::time::monotonic_micros().map(|time| (time / 1_000) as u32).map_err(|_| line!());
    let before = millis()?;
    let sampled = get_current_time(0);
    if sampled.wrapping_sub(before) > millis()?.wrapping_sub(before) {
        return Err(line!());
    }

    let mut storage = [Message::default(); 2];
    let mut thread = Thread::new(&mut storage);
    let anchor = initialize(&mut thread, 0);
    let queue = create(&mut thread, anchor, 2);
    let mut message = Message::default();
    let mut point = Point::new(1, 1);
    let stamp = PostStamp { time: 42, x: -3, y: 7 };
    macro_rules! expect {
        ($condition:expr) => {
            if !$condition {
                return Err(line!());
            }
        };
    }

    expect!(anchor != 0 && queue != 0);
    check_accel_tables(&entry, &thread, anchor)?;
    check_text_resources(&entry, &thread, anchor)?;
    check_scan_tables(&entry)?;
    check_character_tables(&entry)?;
    check_key_translation(&entry)?;
    check_local_heap(&entry)?;
    check_fsr_semaphores(&entry)?;
    check_queue_info(&entry, &thread, queue, dcpu32_user::pthread::thread_self())?;
    check_logical_key_table(&entry, &thread)?;
    expect!(query_version(anchor) == 0x0000_0a0a);
    let before = millis()?;
    let sampled = get_current_time(anchor);
    expect!(sampled.wrapping_sub(before) <= millis()?.wrapping_sub(before));
    expect!(queue_status(&thread, HWND_DESKTOP) == 0);
    expect!(query_time(&thread, anchor) == 0);
    expect!(query_pos(&thread, anchor, Some(&mut point)) == 1);
    expect!(point == Point::new(0, 0));
    expect!(post(&mut thread, queue, 0x401, 1, 2, &stamp) == 1);
    expect!(post(&mut thread, queue, 0x402, 3, 4, &stamp) == 1);
    expect!(post(&mut thread, queue, 0x403, 5, 6, &stamp) == 0);
    expect!(queue_status(&thread, HWND_OBJECT) == 0);
    expect!(queue_status(&thread, DESKTOP_WINDOW) == 0x0020_0020);
    expect!(queue_status(&thread, HWND_DESKTOP) == 0x0020_0000);
    expect!(terminate(&mut thread, anchor) == 1);
    expect!(peek(&mut thread, anchor, Some(&mut message), 0, 0x402, 0x401, PM_REMOVE) == 0);
    expect!(peek(&mut thread, anchor, Some(&mut message), 0, 0x402, 0x402, 0) == 1);
    expect!(query_time(&thread, anchor) == message.time);
    expect!(query_pos(&thread, anchor, Some(&mut point)) == 1);
    expect!(point == Point::new(message.x, message.y));
    expect!(message.window == 0 && message.id == 0x402 && message.param1 == 3 && message.param2 == 4);
    let peeked = message;
    expect!(peek(&mut thread, anchor, Some(&mut message), 0, 0x402, 0x402, PM_REMOVE) == 1);
    expect!(message == peeked);
    expect!(peek(&mut thread, anchor, Some(&mut message), 0, 0, 0, PM_REMOVE) == 1);
    expect!(message.id == 0x401);
    expect!(queue_status(&thread, HWND_DESKTOP) == 0);
    expect!(peek(&mut thread, anchor, Some(&mut message), 0, 0, 0, PM_REMOVE) == 0);
    check_input_hook(&entry, &mut thread, queue)?;

    let desktop_window: extern "C" fn(&Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(1, b"WINQUERYDESKTOPWINDOW")?) };
    let object_window: extern "C" fn(u32) -> u32 =
        unsafe { core::mem::transmute(entry(2, b"WINQUERYOBJECTWINDOW")?) };
    let register_class: unsafe extern "C" fn(&Thread<'_>, u32, *const u8, Option<WindowProc>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(3, b"WINREGISTERCLASS")?) };
    let query_class_info: unsafe extern "C" fn(&Thread<'_>, u32, *const u8, Option<&mut ClassInfo>) -> u32 =
        unsafe { core::mem::transmute(entry(5, b"WINQUERYCLASSINFO")?) };
    let create_window: unsafe extern "C" fn(&mut Thread<'_>, &CreateWindow) -> u32 =
        unsafe { core::mem::transmute(entry(6, b"WINCREATEWINDOW")?) };
    let destroy_window: DestroyWindow = unsafe { core::mem::transmute(entry(7, b"WINDESTROYWINDOW")?) };
    let query_window_pos: extern "C" fn(&Thread<'_>, u32, Option<&mut WindowPos>) -> u32 =
        unsafe { core::mem::transmute(entry(10, b"WINQUERYWINDOWPOS")?) };
    let dispatch: extern "C" fn(&mut Thread<'_>, u32, Option<&Message>) -> usize =
        unsafe { core::mem::transmute(entry(68, b"WINDISPATCHMSG")?) };

    let desktop = desktop_window(&thread, anchor, 0);
    expect!(desktop != 0 && desktop_window(&thread, 0, 0) == 0);
    let object = object_window(desktop);
    expect!(object != 0 && object_window(HWND_DESKTOP) == object && object_window(0) == 0);
    let class = c"ProbeWindow".as_ptr().cast();
    expect!(register_probe_class(initialize, register_class, class));
    expect!(unsafe { register_class(&thread, anchor, class, Some(window_proc), 0, 0) } == 0);
    expect!(unsafe { register_class(&thread, anchor, c"probewindow".as_ptr().cast(), None, 0, 0) } == 1);
    let mut definition = ClassInfo::default();
    expect!(unsafe { query_class_info(&thread, anchor, class, Some(&mut definition)) } == 1);
    expect!((definition.style, definition.window_data, definition.proc.map(|proc| proc as usize))
        == (0x2000_0004, 8, Some(window_proc as WindowProc as usize)));
    let create_hwnd = |thread: &mut Thread<'_>, parent, id| unsafe {
        create_window(thread, &CreateWindow {
            presentation: core::ptr::null(), control: id as usize as *const _, id, behind: HWND_TOP,
            owner: 0, height: 20, width: 30, y: 8, x: -5, style: 0,
            text: c"Object".as_ptr().cast(), class, parent,
        })
    };
    DESTROY_ENTRY.store(destroy_window as usize, Relaxed);
    let parent = create_hwnd(&mut thread, object, 11);
    let hwnd = create_hwnd(&mut thread, parent, 12);
    expect!(parent != 0 && hwnd != 0 && parent != hwnd);
    PARENT_WINDOW.store(parent, Relaxed);
    let mut position = WindowPos::default();
    check_system_controls(&entry, hwnd, &thread)?;
    check_detailed_error(&entry, &thread, anchor, query_window_pos)?;
    check_message_interest(&entry, &mut thread, queue, hwnd)?;
    check_shutdown(&entry, &mut thread, queue)?;
    check_code_pages(&entry, &thread, queue)?;
    check_country_strings(&entry, &thread)?;
    expect!(query_window_pos(&thread, hwnd, Some(&mut position)) == 1);
    expect!((position.x, position.y, position.width, position.height) == (-2, 8, 30, 20));
    expect!(position.flags == 0x1017 && position.window == hwnd && position.reserved == [0; 2]);
    expect!(create_hwnd(&mut thread, HWND_OBJECT, 99) == 0);
    let rejected = REJECTED_WINDOW.load(Relaxed);
    expect!(rejected != 0 && post_window(&mut thread, rejected, 0x481, 8, 9) == 0);
    expect!(TRACE.load(Relaxed) == 0x12121);
    let text_length: extern "C" fn(&mut Thread<'_>, u32) -> i16 =
        unsafe { core::mem::transmute(entry(18, b"WINQUERYWINDOWTEXTLENGTH")?) };
    expect!(text_length(&mut thread, hwnd) == 42);
    expect!(text_length(&mut thread, parent) == 0);
    expect!(text_length(&mut thread, 0) == 0);
    let set_text: unsafe extern "C" fn(&mut Thread<'_>, u32, *const u8) -> u32 =
        unsafe { core::mem::transmute(entry(16, b"WINSETWINDOWTEXT")?) };
    expect!(unsafe { set_text(&mut thread, hwnd, c"native caption".as_ptr().cast()) } == 1);
    expect!(unsafe { set_text(&mut thread, parent, c"native caption".as_ptr().cast()) } == 0);
    expect!(unsafe { set_text(&mut thread, hwnd, core::ptr::null()) } == 1);
    let query_text: unsafe extern "C" fn(&mut Thread<'_>, u32, i16, *mut u8) -> i16 =
        unsafe { core::mem::transmute(entry(17, b"WINQUERYWINDOWTEXT")?) };
    let mut label = [b'!'; 9];
    expect!(unsafe { query_text(&mut thread, hwnd, 8, label.as_mut_ptr()) } == 7);
    expect!(&label == b"QQQQQQQ\0!");
    expect!(unsafe { query_text(&mut thread, 0, 8, label.as_mut_ptr()) } == 8);
    expect!(&label == b"QQQQQQQ\0!");

    let substitute: SubstituteStrings =
        unsafe { core::mem::transmute(entry(132, b"WINSUBSTITUTESTRINGS")?) };
    check_substitute_strings(substitute, &mut thread, hwnd, false)?;
    check_clipboard_data(&entry, &mut thread, anchor, hwnd)?;
    let query_clipboard_viewer = check_clipboard_viewer(&entry, &mut thread, anchor, hwnd)?;
    let query_clipboard_owner = check_clipboard_owner(&entry, &mut thread, anchor, hwnd)?;

    let enable: EnableWindow = unsafe { core::mem::transmute(entry(11, b"WINENABLEWINDOW")?) };
    let enabled: IsWindowEnabled = unsafe { core::mem::transmute(entry(12, b"WINISWINDOWENABLED")?) };
    ENABLE_QUERY.store(enabled as usize, Release);
    ENABLE_TRACE.store(0, Relaxed);
    let query_ptr: extern "C" fn(&Thread<'_>, u32, i16) -> *mut core::ffi::c_void =
        unsafe { core::mem::transmute(entry(269, b"WINQUERYWINDOWPTR")?) };
    expect!(query_ptr(&thread, hwnd, dcpu32_win_user::pmwin::QWP_PFNWP) as usize == window_proc as WindowProc as usize);
    let subclass: extern "C" fn(u32, Option<WindowProc>) -> Option<WindowProc> =
        unsafe { core::mem::transmute(entry(37, b"WINSUBCLASSWINDOW")?) };
    let reparent: extern "C" fn(&Thread<'_>, u32, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(23, b"WINSETPARENT")?) };
    check_msg_semaphore_wait(&entry, &mut thread, anchor, hwnd)?;
    let sender = dcpu32_user::fork().map_err(|_| line!())?;
    if sender == 0 {
        let mut unused = [];
        let mut sender = Thread::new(&mut unused);
        let unbound = post_window(&mut sender, 0, 0x481, 8, 9) == 0;
        let queried = text_length(&mut sender, hwnd) == 42 && text_length(&mut sender, parent) == 0;
        let mut caption = [b'Z'; 4102];
        caption[4101] = 0;
        let substituted = check_substitute_strings(substitute, &mut sender, hwnd, true).is_ok()
            && unsafe { substitute(&mut sender, hwnd, c"%3".as_ptr().cast(), 2052, caption.as_mut_ptr()) } == 2051
            && caption[2051] == 0 && caption[..2051].iter().all(|&byte| byte == b'R');
        caption[..4101].fill(b'Z');
        let set_text = unsafe { set_text(&mut sender, hwnd, caption.as_ptr()) } == 1;
        caption.fill(b'!');
        let read_text = unsafe { query_text(&mut sender, hwnd, 4102, caption.as_mut_ptr()) } == 4101
            && caption[4101] == 0 && caption[..4101].iter().all(|&byte| byte == b'Q');
        let mut unchanged = [b'!'; 4];
        let read_unhandled = unsafe { query_text(&mut sender, parent, 4, unchanged.as_mut_ptr()) } == 4
            && unchanged == [b'!'; 4];
        let hab = initialize(&mut sender, 0);
        let hmq = create(&mut sender, hab, 1);
        let reparented = reparent(&sender, hwnd, HWND_OBJECT, 0) == 1
            && reparent(&sender, hwnd, parent, 0) == 1;
        let isolated = hmq != 0 && create_hwnd(&mut sender, HWND_OBJECT, 13) == 0
            && destroy_window(&mut sender, hwnd) == 0 && subclass(hwnd, Some(replacement_proc)).is_none()
            && query_ptr(&sender, hwnd, dcpu32_win_user::pmwin::QWP_PFNWP).is_null();
        let toggled = enable(&mut sender, hwnd, 0) == 1 && enabled(&sender, hwnd) == 0
            && enable(&mut sender, hwnd, 1) == 1 && enabled(&sender, hwnd) == 1;
        let posted = post_window(&mut sender, hwnd, 0x481, 8, 9) == 1;
        dcpu32_user::exit(i32::from(!(unbound && queried && substituted && set_text && read_text && read_unhandled && reparented && isolated && toggled && posted)));
    }
    expect!(post_window(&mut thread, 0, 0x481, 6, 7) == 1);
    expect!(get(&mut thread, anchor, Some(&mut message), parent, 0x481, 0x481) == 1);
    expect!(dcpu32_user::waitpid(sender, 0) == Ok((sender, 0)) && ENABLE_TRACE.load(Acquire) == 0x12);
    expect!((message.window, message.param1, message.param2) == (hwnd, 8, 9));
    expect!(dispatch(&mut thread, anchor, Some(&message)) == 17);
    expect!(TRACE.load(Relaxed) == 0x121213);
    expect!(get(&mut thread, anchor, Some(&mut message), 0, 0, 0) == 1);
    expect!((message.window, message.param1, message.param2) == (0, 6, 7));
    expect!(post_window(&mut thread, hwnd, 0x481, 3, 4) == 1);
    TRACE.store(0, Relaxed);
    expect!(destroy_window(&mut thread, parent) == 1 && TRACE.load(Relaxed) == 0x45);
    expect!(query_clipboard_owner(&thread, 0, 0) == 0 && CLIPBOARD_TRACE.load(Relaxed) == 0x21);
    expect!(query_clipboard_viewer(&thread, anchor, 0) == 0);
    expect!(query_window_pos(&thread, hwnd, Some(&mut position)) == 0);
    expect!(post_window(&mut thread, hwnd, 0x481, 3, 4) == 0);
    expect!(peek(&mut thread, anchor, Some(&mut message), 0, 0, 0, PM_REMOVE) == 0);
    let auto_closed_hwnd = create_hwnd(&mut thread, HWND_OBJECT, 13);
    expect!(auto_closed_hwnd != 0);

    expect!(post(&mut thread, queue, 0x480, 1, 0, &stamp) == 1);
    expect!(peek(&mut thread, anchor, Some(&mut message), 0, 0x480, 0x480, 0) == 1);
    let old_time = message.time;
    expect!(peek(&mut thread, anchor, Some(&mut message), 0, 0x500, 0x500, 0) == 0);
    let (release_read, release_write) = dcpu32_user::pipe().map_err(|_| line!())?;
    let child = dcpu32_user::fork().map_err(|_| line!())?;
    if child == 0 {
        let mut unused = [];
        let mut sender = Thread::new(&mut unused);
        let delay = dcpu32_user::time::Timespec::new(0, 10_000_000);
        let sent = dcpu32_user::close(release_write).is_ok()
            && dcpu32_user::time::nanosleep(delay, None).is_ok()
            && post(&mut sender, queue, 0x480, 2, 0, &stamp) == 1;
        let passed = sent && dcpu32_user::read(release_read, &mut [0]) == Ok(1)
            && post(&mut sender, queue, 0x480, 3, 0, &stamp) == 0;
        dcpu32_user::exit(i32::from(!passed));
    }
    expect!(dcpu32_user::close(release_read).is_ok());
    expect!(wait(&mut thread, anchor, 0x480, 0x480) == 1);
    expect!(query_time(&thread, anchor).wrapping_sub(old_time) >= 1);
    expect!(get(&mut thread, anchor, Some(&mut message), 0, 0, 0) == 1 && message.param1 == 1);
    expect!(get(&mut thread, anchor, Some(&mut message), 0, 0, 0) == 1 && message.param1 == 2);
    expect!(post(&mut thread, queue, WM_QUIT as u16, 9, 0, &stamp) == 1);
    expect!(get(&mut thread, anchor, Some(&mut message), 0, 0, 0) == 0);
    expect!(message.window == 0 && message.id == WM_QUIT && message.param1 == 9);
    expect!(destroy(&mut thread, queue) == 1);
    expect!(TRACE.load(Relaxed) == 0x4512);
    expect!(post_window(&mut thread, auto_closed_hwnd, 0x481, 3, 4) == 0);
    expect!(post(&mut thread, queue, 0x401, 0, 0, &stamp) == 0);
    expect!(dcpu32_user::write(release_write, &[1]) == Ok(1));
    expect!(dcpu32_user::close(release_write).is_ok());
    expect!(dcpu32_user::waitpid(child, 0) == Ok((child, 0)));
    expect!(terminate(&mut thread, anchor) == 1);
    check_rects(entry, anchor)?;
    check_send(entry)?;
    Ok(())
}

type Initialize = extern "C" fn(&mut Thread<'_>, u32) -> u32;
type CreateQueue = extern "C" fn(&mut Thread<'_>, u32, i32) -> u32;
type SetLastError = extern "C" fn(&Thread<'_>, u32, u32) -> u32;
type GetLastError = extern "C" fn(&Thread<'_>, u32) -> u32;
type CreateHwnd = unsafe extern "C" fn(&mut Thread<'_>, &CreateWindow) -> u32;
type PostWindow = extern "C" fn(&mut Thread<'_>, u32, u16, u32, u32) -> u32;
type GetMsg = extern "C" fn(&mut Thread<'_>, u32, Option<&mut Message>, u32, u16, u16) -> u32;
type PeekMsg = extern "C" fn(&mut Thread<'_>, u32, Option<&mut Message>, u32, u16, u16, u32) -> u32;
type DispatchPmMessage = extern "C" fn(&mut Thread<'_>, u32, Option<&Message>) -> usize;
type SendHookEntry = extern "C" fn(
    &mut Thread<'_>, u32, u32, i32, Option<dcpu32_win_user::pmwin::SendMessageHook>, u32,
) -> u32;
type DestroyHookEntry = extern "C" fn(
    &mut Thread<'_>, u32, u32, i32, Option<dcpu32_win_user::pmwin::DestroyWindowHook>, u32,
) -> u32;
type HelpHookEntry = extern "C" fn(
    &mut Thread<'_>, u32, u32, i32, Option<dcpu32_win_user::pmwin::HelpHook>, u32,
) -> u32;

static HELP_TRACE: AtomicU32 = AtomicU32::new(0);

extern "C" fn help_spare(_: &mut Thread<'_>, _: u32, _: i32, _: u32, _: u32, _: Option<&mut RectL>) -> u32 {
    HELP_TRACE.fetch_or(0x80, Relaxed);
    0
}

extern "C" fn help_capture(
    thread: &mut Thread<'_>, anchor: u32, mode: i32, topic: u32, subtopic: u32, mut rect: Option<&mut RectL>,
) -> u32 {
    use dcpu32_win_user::pmwin::{HLPM_FRAME, HLPM_MENU, HLPM_WINDOW};
    let bit = match (anchor == thread.anchor(), mode, topic, subtopic) {
        (true, -4, 0x135, 0x26) if rect.as_deref() == Some(&RectL::new(15, 20, 45, 50)) => {
            rect.as_mut().unwrap().right = 46;
            0x10
        }
        (true, -4, 0x246, 0x37) if rect.is_none() => 0x20,
        (true, _, _, _) if rect.is_some_and(|r| r.left < r.right && r.bottom < r.top) => match (mode, topic, subtopic) {
            (HLPM_WINDOW, 0x23a, 7) => 1,
            (HLPM_WINDOW, 0x23a, 8) => 2,
            (HLPM_FRAME, _, u32::MAX) => 4,
            (HLPM_MENU, _, 100) => 8,
            _ => 0x80,
        },
        _ => 0x80,
    };
    HELP_TRACE.fetch_or(bit, Relaxed);
    1
}

extern "C" fn check_destroy_hook_window(thread: &mut Thread<'_>, anchor: u32, hwnd: u32, reserved: u32) {
    if hwnd != REPARENT_DESTROY_TARGET.load(Relaxed) { return; }
    let is_window: IsWindow = unsafe { core::mem::transmute(REPARENT_IS_WINDOW.load(Relaxed)) };
    if reserved == 0 && thread.anchor() == anchor
        && REPARENT_DESTROY_THREAD.load(Acquire) == dcpu32_user::pthread::thread_self()
        && is_window(thread, anchor, hwnd) == 1
    {
        REPARENT_DESTROY_HOOK.fetch_add(1, Release);
    }
}

static SEND_HOOK_CONTEXTS: AtomicU32 = AtomicU32::new(0);

extern "C" fn newest_send_hook(
    _: &mut Thread<'_>, _: u32, message: &mut dcpu32_win_user::pmwin::SendHookMessage, intertask: u32,
) {
    if message.id == 0x48a && message.model == dcpu32_win_user::pmwin::PM_MODEL_2X && intertask < 2 {
        message.id = 0x481;
        message.param1 += 1;
        message.param2 = 100;
        SEND_HOOK_CONTEXTS.fetch_or(1 << intertask, Relaxed);
    }
}

extern "C" fn oldest_send_hook(
    _: &mut Thread<'_>, _: u32, message: &mut dcpu32_win_user::pmwin::SendHookMessage, _: u32,
) {
    if message.id == 0x481 && message.param2 == 100 {
        message.param1 *= 2;
    }
}

extern "C" fn receiver_send_hook(
    _: &mut Thread<'_>, _: u32, message: &mut dcpu32_win_user::pmwin::SendHookMessage, _: u32,
) {
    if message.id == 0x481 && message.param2 == 100 {
        message.param2 = 500;
    }
}

#[derive(Clone, Copy)]
struct SendTest {
    initialize: Initialize,
    create_queue: CreateQueue,
    create_window: CreateHwnd,
    post: PostWindow,
    get: GetMsg,
    peek: PeekMsg,
    set_last_error: SetLastError,
    get_last_error: GetLastError,
    set_send_hook: SendHookEntry,
    set_destroy_hook: DestroyHookEntry,
    set_queue_proc: SetQueueProc,
    report: i32,
}

impl SendTest {
    fn create_object(self, thread: &mut Thread<'_>) -> (u32, u32, u32) {
        let hab = (self.initialize)(thread, 0);
        let hmq = (self.create_queue)(thread, hab, 2);
        let hwnd = self.new_object(thread);
        (hab, hmq, hwnd)
    }

    fn new_object(self, thread: &mut Thread<'_>) -> u32 {
        unsafe { (self.create_window)(thread, &CreateWindow {
            presentation: core::ptr::null(), control: 21_usize as *const _, id: 21, behind: HWND_TOP,
            owner: 0, height: 20, width: 30, y: 8, x: -5, style: 0,
            text: c"Send test".as_ptr().cast(), class: c"ProbeWindow".as_ptr().cast(), parent: HWND_OBJECT,
        }) }
    }
}

static TRANSFER_DESTROYED_BY: AtomicU32 = AtomicU32::new(0);

extern "C" fn transferred_window(
    _: &mut Thread<'_>, _: u32, id: u32, first: usize, _: usize,
) -> usize {
    let tid = dcpu32_user::pthread::thread_self();
    match id {
        WM_DESTROY => { TRANSFER_DESTROYED_BY.store(tid, Relaxed); 0 }
        0x1700 | 0x1701 => tid as usize + first,
        _ => 0,
    }
}

struct QueueTransferProbe {
    test: SendTest,
    commands: i32,
    reports: i32,
    dispatch: DispatchPmMessage,
    set_pos: SetWindowPos,
    destroy_window: DestroyWindow,
    destroy: DestroyQueue,
}

unsafe extern "C" fn queue_transfer_receiver(argument: *mut core::ffi::c_void) -> *mut core::ffi::c_void {
    let probe = unsafe { Box::from_raw(argument.cast::<QueueTransferProbe>()) };
    let result = (|| {
        let mut storage = [];
        let mut thread = Thread::new(&mut storage);
        let hab = (probe.test.initialize)(&mut thread, 0);
        let queue = (probe.test.create_queue)(&mut thread, hab, 3);
        write_all(probe.reports, &queue.to_le_bytes()).map_err(|_| line!())?;
        if queue == 0 { return Err(line!()); }
        let mut request = [0; 8];
        if dcpu32_user::read(probe.commands, &mut request) != Ok(8) { return Err(line!()); }
        let [hwnd, explicit] = request.as_chunks::<4>().0 else { unreachable!() };
        let (hwnd, explicit) = (u32::from_le_bytes(*hwnd), u32::from_le_bytes(*explicit));
        let mut message = Message::default();
        let peek = probe.test.peek;
        if peek(&mut thread, hab, Some(&mut message), hwnd, 0x1700, 0x1700, PM_REMOVE) != 0
            || peek(&mut thread, hab, Some(&mut message), hwnd, WM_TIMER as u16, WM_TIMER as u16, PM_REMOVE) != 0
        { return Err(line!()); }
        let tid = dcpu32_user::pthread::thread_self();
        if peek(&mut thread, hab, Some(&mut message), hwnd, 0x1701, 0x1701, PM_REMOVE) != 1
            || message.window != hwnd || (probe.dispatch)(&mut thread, hab, Some(&message)) != tid as usize + 20
        { return Err(line!()); }
        if (probe.set_pos)(&mut thread, &WindowPos {
            window: hwnd, x: 17, y: 29, flags: SWP_MOVE, ..WindowPos::default()
        }) != 1 { return Err(line!()); }
        if (probe.destroy_window)(&mut thread, explicit) != 1 || TRANSFER_DESTROYED_BY.load(Relaxed) != tid {
            return Err(line!());
        }
        TRANSFER_DESTROYED_BY.store(0, Relaxed);
        if (probe.destroy)(&mut thread, queue) != 1 || TRANSFER_DESTROYED_BY.load(Relaxed) != 0 { return Err(line!()); }
        Ok(())
    })();
    core::ptr::without_provenance_mut(result.err().unwrap_or(0) as usize)
}

fn check_window_queue_rebind(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, test: SendTest,
) -> Result<(), u32> {
    use dcpu32_user::{close, ffi::pthread_create, pipe, pthread::{thread_join, thread_self}, read};
    use dcpu32_win_user::pmwin::QWL_HMQ;

    let set: extern "C" fn(&Thread<'_>, u32, i16, u32) -> u32 =
        unsafe { core::mem::transmute(entry(30, b"WINSETWINDOWULONG")?) };
    let bits: extern "C" fn(&Thread<'_>, u32, i16, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(278, b"WINSETWINDOWBITS")?) };
    let query: extern "C" fn(&Thread<'_>, u32, i16) -> u32 =
        unsafe { core::mem::transmute(entry(31, b"WINQUERYWINDOWULONG")?) };
    let dispatch: DispatchPmMessage = unsafe { core::mem::transmute(entry(68, b"WINDISPATCHMSG")?) };
    let set_pos: SetWindowPos = unsafe { core::mem::transmute(entry(8, b"WINSETWINDOWPOS")?) };
    let destroy_window: DestroyWindow = unsafe { core::mem::transmute(entry(7, b"WINDESTROYWINDOW")?) };
    let destroy: DestroyQueue = unsafe { core::mem::transmute(entry(59, b"WINDESTROYMSGQUEUE")?) };
    let exists: IsWindow = unsafe { core::mem::transmute(entry(21, b"WINISWINDOW")?) };
    let subclass: extern "C" fn(u32, Option<WindowProc>) -> Option<WindowProc> =
        unsafe { core::mem::transmute(entry(37, b"WINSUBCLASSWINDOW")?) };
    let start: extern "C" fn(&Thread<'_>, u32, u32, u16, u32) -> u32 =
        unsafe { core::mem::transmute(entry(84, b"WINSTARTTIMER")?) };
    let stop: extern "C" fn(&Thread<'_>, u32, u32, u16) -> u32 =
        unsafe { core::mem::transmute(entry(85, b"WINSTOPTIMER")?) };
    let (commands, command) = pipe().map_err(|_| line!())?;
    let (report, reports) = pipe().map_err(|_| line!())?;
    let mut storage = [];
    let mut origin = Thread::new(&mut storage);
    let (hab, source, hwnd) = test.create_object(&mut origin);
    let explicit = test.new_object(&mut origin);
    if source == 0 || hwnd == 0 || explicit == 0
        || subclass(hwnd, Some(transferred_window)).is_none() || subclass(explicit, Some(transferred_window)).is_none()
    {
        return Err(line!());
    }
    let context = Box::into_raw(Box::new(QueueTransferProbe { test, commands, reports, dispatch, set_pos, destroy_window, destroy }));
    let mut worker = 0;
    if unsafe { pthread_create(&mut worker, core::ptr::null(), queue_transfer_receiver, context.cast()) } != 0 {
        drop(unsafe { Box::from_raw(context) });
        return Err(line!());
    }
    let mut handle = [0; 4];
    if read(report, &mut handle) != Ok(4) { return Err(line!()); }
    let target = u32::from_le_bytes(handle);
    if target == 0 || target == source || query(&origin, hwnd, QWL_HMQ) != source {
        return Err(line!());
    }
    let mask = source ^ target;
    if set(&origin, hwnd, QWL_HMQ, u32::MAX) != 0 || query(&origin, hwnd, QWL_HMQ) != source
        || bits(&origin, hwnd, QWL_HMQ, target, mask) != 1 || query(&origin, hwnd, QWL_HMQ) != target
        || bits(&origin, hwnd, QWL_HMQ, source, mask) != 1 || query(&origin, hwnd, QWL_HMQ) != source
    { return Err(line!()); }
    let timer = 0x41;
    if (test.post)(&mut origin, hwnd, 0x1700, 10, 0) != 1 || start(&origin, hab, hwnd, timer, 100) != u32::from(timer)
        || set(&origin, hwnd, QWL_HMQ, target) != 1 || query(&origin, hwnd, QWL_HMQ) != target
        || set(&origin, explicit, QWL_HMQ, target) != 1
        || (test.post)(&mut origin, hwnd, 0x1701, 20, 0) != 1
    { return Err(line!()); }
    let mut message = Message::default();
    if (test.peek)(&mut origin, hab, Some(&mut message), hwnd, 0x1701, 0x1701, PM_REMOVE) != 0
        || (test.peek)(&mut origin, hab, Some(&mut message), hwnd, 0x1700, 0x1700, PM_REMOVE) != 1
        || message.window != hwnd || dispatch(&mut origin, hab, Some(&message)) != thread_self() as usize + 10
    { return Err(line!()); }
    if (test.get)(&mut origin, hab, Some(&mut message), hwnd, WM_TIMER as u16, WM_TIMER as u16) != 1
        || message.window != hwnd || message.param1 != u32::from(timer) || stop(&origin, hab, hwnd, timer) != 1
    { return Err(line!()); }
    TRANSFER_DESTROYED_BY.store(0, Relaxed);
    if destroy(&mut origin, source) != 1 || exists(&origin, hab, hwnd) != 1 || exists(&origin, hab, explicit) != 1 {
        return Err(line!());
    }
    let mut windows = [0; 8];
    windows[..4].copy_from_slice(&hwnd.to_le_bytes());
    windows[4..].copy_from_slice(&explicit.to_le_bytes());
    write_all(command, &windows).map_err(|_| line!())?;
    match thread_join(worker) {
        Ok(0) => (),
        Ok(check) => return Err(check),
        Err(_) => return Err(line!()),
    }
    for fd in [commands, command, report, reports] { close(fd).map_err(|_| line!())?; }
    if exists(&origin, hab, hwnd) != 0 || exists(&origin, hab, explicit) != 0 { return Err(line!()); }
    Ok(())
}

unsafe extern "C" fn send_receiver(arg: *mut core::ffi::c_void) -> *mut core::ffi::c_void {
    let test = unsafe { *arg.cast::<SendTest>() };
    let mut buffer = [];
    let mut thread = Thread::new(&mut buffer);
    let error_isolated = (test.get_last_error)(&thread, 0) == 0
        && (test.set_last_error)(&thread, 0, 0x0002_1003) == 0
        && (test.get_last_error)(&thread, 0) == 0x0002_1003
        && (test.get_last_error)(&thread, 0) == 0;
    let (hab, hmq, hwnd) = test.create_object(&mut thread);
    (test.set_queue_proc)(&mut thread, hab, Some(queue_callback));
    let hook_installed = (test.set_send_hook)(
        &mut thread, hab, hmq, dcpu32_win_user::pmwin::HK_SENDMSG, Some(receiver_send_hook), 0,
    ) == 1 && (test.set_destroy_hook)(
        &mut thread, hab, hmq, dcpu32_win_user::pmwin::HK_DESTROYWINDOW, Some(check_destroy_hook_window), 0,
    ) == 1;
    let extra = test.new_object(&mut thread);
    let mut handles = [0; 12];
    handles[..4].copy_from_slice(&hwnd.to_le_bytes());
    handles[4..8].copy_from_slice(&hmq.to_le_bytes());
    handles[8..].copy_from_slice(&extra.to_le_bytes());
    let queued = hwnd != 0 && extra != 0 && (test.post)(&mut thread, hwnd, 0x401, 7, 8) == 1;
    let written = dcpu32_user::write(test.report, &handles) == Ok(handles.len());
    let mut message = Message::default();
    let passed = queued && written
        && (test.get)(&mut thread, hab, Some(&mut message), hwnd, 0x500, 0x500) == 1
        && message.id == 0x500
        && (test.peek)(&mut thread, hab, Some(&mut message), hwnd, 0x401, 0x401, PM_REMOVE) == 1
        && (message.param1, message.param2) == (7, 8)
        && dcpu32_user::write(test.report, &[1]) == Ok(1)
        && (test.get)(&mut thread, hab, Some(&mut message), hwnd, 0x501, 0x501) == 0;
    usize::from(!(passed && error_isolated && hook_installed)) as *mut core::ffi::c_void
}

type SetQueueProc = extern "C" fn(&mut Thread<'_>, u32, Option<WindowProc>) -> usize;
type SendQueue = extern "C" fn(&mut Thread<'_>, u32, u16, u32, u32) -> usize;
const QUEUE_PROC_MESSAGE: u16 = 0x1200;

extern "C" fn queue_callback(thread: &mut Thread<'_>, hmq: u32, id: u32, first: usize, second: usize) -> usize {
    if id != u32::from(QUEUE_PROC_MESSAGE) || first != hmq as usize { return 0; }
    second | if thread.in_send_message() { 1 << 31 } else { 0 }
}

static QUEUE_DEFAULT_DELIVERIES: AtomicU32 = AtomicU32::new(0);

extern "C" fn queue_test_window(_: &mut Thread<'_>, _: u32, id: u32, first: usize, second: usize) -> usize {
    if id == u32::from(QUEUE_PROC_MESSAGE) && (first, second) == (7, 9) {
        QUEUE_DEFAULT_DELIVERIES.fetch_add(1, Relaxed);
    }
    0
}

#[inline(never)]
fn check_queue_procedures(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, api: SendTest, thread: &mut Thread<'_>, hmq: u32,
) -> Result<(), u32> {
    use dcpu32_win_user::pmwin::HMQ_CURRENT;
    let send: SendQueue = unsafe { core::mem::transmute(entry(281, b"WINSENDQUEUEMSG")?) };
    let window_proc: WindowProc = unsafe { core::mem::transmute(entry(280, b"WINQUEUEWNDPROC")?) };
    let default: WindowProc = unsafe { core::mem::transmute(entry(283, b"WINDEFQUEUEPROC")?) };
    let register: unsafe extern "C" fn(&Thread<'_>, u32, *const u8, Option<WindowProc>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(3, b"WINREGISTERCLASS")?) };
    let destroy: DestroyWindow = unsafe { core::mem::transmute(entry(7, b"WINDESTROYWINDOW")?) };
    let post: extern "C" fn(&mut Thread<'_>, u32, u16, u32, u32, &PostStamp) -> u32 =
        unsafe { core::mem::transmute(entry(70, b"WINPOSTQUEUEMSG")?) };
    let dispatch: extern "C" fn(&mut Thread<'_>, u32, Option<&Message>) -> usize =
        unsafe { core::mem::transmute(entry(68, b"WINDISPATCHMSG")?) };
    let hab = thread.anchor();
    let id = QUEUE_PROC_MESSAGE;
    let class = c"QueueDefaultProbe".as_ptr().cast();
    QUEUE_DEFAULT_DELIVERIES.store(0, Relaxed);
    if unsafe { register(thread, hab, class, Some(queue_test_window), 0, 0) } != 1 { return Err(line!()); }
    let new_window = |thread: &mut Thread<'_>, parent, id| unsafe {
        (api.create_window)(thread, &CreateWindow {
            presentation: core::ptr::null(), control: core::ptr::null(), id, behind: HWND_TOP,
            owner: 0, height: 20, width: 30, y: 0, x: 0, style: 0,
            text: core::ptr::null(), class, parent,
        })
    };
    let first = new_window(thread, HWND_DESKTOP, 1);
    let second = new_window(thread, HWND_DESKTOP, 2);
    let child = new_window(thread, first, 3);
    let object = new_window(thread, HWND_OBJECT, 4);
    if [first, second, child, object].contains(&0) || send(thread, hmq, id, 7, 9) != 0
        || QUEUE_DEFAULT_DELIVERIES.load(Relaxed) != 2
        || (api.set_queue_proc)(thread, hab, Some(queue_callback)) != 0
        || window_proc(thread, hmq, u32::from(id), hmq as usize, 11) != 11
        || send(thread, HMQ_CURRENT, id, hmq, 12) != 12
        || default(thread, hmq, u32::from(id), 7, 9) != 0
        || QUEUE_DEFAULT_DELIVERIES.load(Relaxed) != 4
    {
        return Err(line!());
    }
    let mut message = Message::default();
    if post(thread, hmq, id, hmq, 13, &PostStamp::default()) != 1
        || (api.peek)(thread, hab, Some(&mut message), 0, id, id, PM_REMOVE) != 1
        || dispatch(thread, hab, Some(&message)) != 13
        || (api.set_queue_proc)(thread, hab, None) != 0
        || send(thread, hmq, id, hmq, 14) != 0
        || (api.set_queue_proc)(thread, hab, Some(queue_callback)) != 0
        || send(thread, hmq, id, hmq, 15) != 0
        || destroy(thread, object) != 1 || destroy(thread, second) != 1 || destroy(thread, first) != 1
    {
        return Err(line!());
    }
    Ok(())
}

fn check_send(entry: impl Fn(u16, &[u8]) -> Result<*const u8, u32>) -> Result<(), u32> {
    use dcpu32_win_user::pmwin::HK_DESTROYWINDOW;

    let (input, report) = dcpu32_user::pipe().map_err(|_| line!())?;
    let mut test = SendTest {
        initialize: unsafe { core::mem::transmute(entry(246, b"WININITIALIZE")?) },
        create_queue: unsafe { core::mem::transmute(entry(58, b"WINCREATEMSGQUEUE")?) },
        create_window: unsafe { core::mem::transmute(entry(6, b"WINCREATEWINDOW")?) },
        post: unsafe { core::mem::transmute(entry(69, b"WINPOSTMSG")?) },
        get: unsafe { core::mem::transmute(entry(65, b"WINGETMSG")?) },
        peek: unsafe { core::mem::transmute(entry(66, b"WINPEEKMSG")?) },
        set_last_error: unsafe { core::mem::transmute(entry(242, b"WINSETLASTERROR")?) },
        get_last_error: unsafe { core::mem::transmute(entry(243, b"WINGETLASTERROR")?) },
        set_send_hook: unsafe { core::mem::transmute(entry(109, b"WINSETHOOK")?) },
        set_destroy_hook: unsafe { core::mem::transmute(entry(109, b"WINSETHOOK")?) },
        set_queue_proc: unsafe { core::mem::transmute(entry(282, b"WINSETQUEUEPROC")?) },
        report,
    };
    let destroy: DestroyQueue = unsafe { core::mem::transmute(entry(59, b"WINDESTROYMSGQUEUE")?) };
    let send: SendWindow = unsafe { core::mem::transmute(entry(61, b"WINSENDMSG")?) };
    let in_send: InSend = unsafe { core::mem::transmute(entry(64, b"WININSENDMSG")?) };
    IN_SEND_ENTRY.store(in_send as usize, Relaxed);
    SEND_ENTRY.store(send as usize, Relaxed);
    DESTROY_QUEUE_ENTRY.store(destroy as usize, Relaxed);
    check_window_queue_rebind(&entry, test)?;
    let mut buffer = [];
    let mut thread = Thread::new(&mut buffer);
    let (hab, hmq, local) = test.create_object(&mut thread);
    if local == 0 || send(&mut thread, local, 0x483, 5, 6) != 11 { return Err(line!()); }
    check_frame_class(&entry, test, &mut thread, hab)?;
    check_frame_format(&entry, test, &mut thread)?;
    check_standard_window(&entry, test, &mut thread, hab)?;
    check_dialog_construction(&entry, test, &mut thread, hab)?;
    check_static_controls(&entry, test, &mut thread, local)?;
    check_static_images(&entry, test, &mut thread, local)?;
    check_static_pointer(&entry, test, &mut thread, hab, local)?;
    check_entry_field(&entry, test, &mut thread, local)?;
    check_list_box(&entry, test, &mut thread, hab, local)?;
    check_scrollbar(&entry, test, &mut thread, hab, local)?;
    check_message_box(&entry, test, &mut thread, hab)?;
    check_buttons(&entry, test, &mut thread, hab)?;
    check_menu_construction(&entry, &mut thread, hab)?;
    check_frame_control_factory(&entry, test, &mut thread)?;
    check_active_window(&entry, &mut thread, hab)?;
    check_queue_procedures(&entry, test, &mut thread, hmq)?;
    (test.get_last_error)(&thread, hab);
    if (test.set_last_error)(&thread, hab, 0x0008_1001) != 0
        || (test.set_last_error)(&thread, 0, 0x0002_1003) != 0x0008_1001
        || (test.set_last_error)(&thread, hab, 0) != 0x0002_1003
        || (test.set_last_error)(&thread, 0, 0x0008_1001) != 0
    {
        return Err(line!());
    }

    let mut receiver = 0;
    let arg = (&mut test as *mut SendTest).cast();
    if unsafe { dcpu32_user::ffi::pthread_create(&mut receiver, core::ptr::null(), send_receiver, arg) } != 0 {
        return Err(line!());
    }
    let mut handles = [0; 12];
    if dcpu32_user::read(input, &mut handles) != Ok(handles.len()) { return Err(line!()); }
    if (test.get_last_error)(&thread, 0) != 0x0008_1001 || (test.get_last_error)(&thread, hab) != 0 {
        return Err(line!());
    }
    let remote = u32::from_le_bytes(handles[..4].try_into().unwrap());
    let remote_queue = u32::from_le_bytes(handles[4..8].try_into().unwrap());
    let remote_child = u32::from_le_bytes(handles[8..].try_into().unwrap());
    let send_queue: SendQueue = unsafe { core::mem::transmute(entry(281, b"WINSENDQUEUEMSG")?) };
    if send_queue(&mut thread, remote_queue, QUEUE_PROC_MESSAGE, remote_queue, 19) != 0x8000_0013
        || thread.in_send_message()
    {
        return Err(line!());
    }
    check_send_hooks(&entry, &mut thread, test.set_send_hook, send, local, remote)?;
    check_queue_info(&entry, &thread, remote_queue, receiver)?;
    check_window_metadata(&entry, &thread, local, remote, receiver)?;
    check_calc_frame_rect(&entry, &mut thread, local, remote)?;
    let subclass: extern "C" fn(u32, Option<WindowProc>) -> Option<WindowProc> =
        unsafe { core::mem::transmute(entry(37, b"WINSUBCLASSWINDOW")?) };
    let original = subclass(remote, Some(replacement_proc));
    if original.map(|proc| proc as usize) != Some(window_proc as WindowProc as usize)
        || subclass(0, Some(replacement_proc)).is_some()
        || subclass(remote, None).is_some()
        || send(&mut thread, remote, 0x0490, 0, 0) != 42
        || send(&mut thread, remote, dcpu32_win_user::pmwin::WM_FORMATFRAME as u16, 1, 1) != 0
        || send(&mut thread, local, 0x0490, 0, 0) != 0
        || subclass(remote, original).map(|proc| proc as usize) != Some(replacement_proc as WindowProc as usize)
        || send(&mut thread, remote, 0x0490, 0, 0) != 0
    {
        return Err(line!());
    }
    let set_parent: extern "C" fn(&Thread<'_>, u32, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(23, b"WINSETPARENT")?) };
    let destroy_window: DestroyWindow = unsafe { core::mem::transmute(entry(7, b"WINDESTROYWINDOW")?) };
    let is_window: IsWindow = unsafe { core::mem::transmute(entry(21, b"WINISWINDOW")?) };
    let release_destroy_hook: DestroyHookEntry = unsafe { core::mem::transmute(entry(110, b"WINRELEASEHOOK")?) };
    REPARENT_IS_WINDOW.store(is_window as usize, Relaxed);
    REPARENT_DESTROY_HOOK.store(0, Relaxed);
    let temporary = test.new_object(&mut thread);
    if temporary == 0 || remote_child == 0
        || set_parent(&thread, remote_child, temporary, 0) != 1
        || set_parent(&thread, temporary, remote_child, 0) != 0
    {
        return Err(line!());
    }
    REPARENT_DESTROY_TARGET.store(remote_child, Relaxed);
    REPARENT_DESTROY_THREAD.store(0, Relaxed);
    if destroy_window(&mut thread, temporary) != 1
        || REPARENT_DESTROY_THREAD.load(Acquire) != receiver
        || REPARENT_DESTROY_HOOK.load(Acquire) != 1
        || is_window(&thread, 0, remote_child) != 0
    {
        return Err(line!());
    }
    check_window_enabled(&entry, &mut thread, remote, None)?;
    SEND_TRACE.store(1, Relaxed);
    if remote == 0 || send(&mut thread, remote, 0x482, local as usize, 0) != 43
        || SEND_TRACE.load(Relaxed) != 0x1234 || in_send(&thread, hab) != 0
    {
        return Err(line!());
    }
    let attached = test.new_object(&mut thread);
    if attached == 0 || set_parent(&thread, attached, remote, 1) != 1 {
        return Err(line!());
    }
    REPARENT_DESTROY_TARGET.store(attached, Relaxed);
    REPARENT_DESTROY_THREAD.store(0, Relaxed);
    if (test.set_destroy_hook)(&mut thread, hab, hmq, HK_DESTROYWINDOW, Some(check_destroy_hook_window), 0) != 1
        || (test.post)(&mut thread, remote, 0x500, 0, 0) != 1
        || dcpu32_user::read(input, &mut [0]) != Ok(1)
        || send(&mut thread, remote, 0x484, remote_queue as usize, 0) != 0
        || SEND_CANCELED.load(Relaxed) != 1
        || dcpu32_user::pthread::thread_join(receiver) != Ok(0)
    {
        return Err(line!());
    }
    if REPARENT_DESTROY_THREAD.load(Acquire) != dcpu32_user::pthread::thread_self()
        || REPARENT_DESTROY_HOOK.load(Acquire) != 2
        || is_window(&thread, 0, attached) != 0 || subclass(remote, Some(replacement_proc)).is_some()
    {
        return Err(line!());
    }
    let hooked = test.new_object(&mut thread);
    REPARENT_DESTROY_TARGET.store(hooked, Relaxed);
    REPARENT_DESTROY_THREAD.store(0, Relaxed);
    if hooked == 0 || destroy_window(&mut thread, hooked) != 1
        || REPARENT_DESTROY_HOOK.load(Acquire) != 3 || is_window(&thread, 0, hooked) != 0
        || release_destroy_hook(&mut thread, hab, hmq, HK_DESTROYWINDOW, Some(check_destroy_hook_window), 0) != 1
        || release_destroy_hook(&mut thread, hab, hmq, HK_DESTROYWINDOW, Some(check_destroy_hook_window), 0) != 0
    {
        return Err(line!());
    }
    REPARENT_DESTROY_TARGET.store(0, Relaxed);
    check_timers(&entry, test, &mut thread, hab, local)?;
    check_visibility_lock(&entry, test, &mut thread, local)?;
    check_window_state(&entry, test, &mut thread, hab)?;
    check_size_border(&entry, test, &mut thread, hab)?;
    if destroy(&mut thread, hmq) != 1 || dcpu32_user::close(input).is_err() || dcpu32_user::close(report).is_err() {
        return Err(line!());
    }
    Ok(())
}

#[inline(never)]
fn check_static_controls(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, api: SendTest, thread: &mut Thread<'_>,
    owner: u32,
) -> Result<(), u32> {
    use dcpu32_gpi::{device::CachedWindowPs, Point};
    use dcpu32_win_user::pmwin::{DT_CENTER, DT_ERASERECT, DT_VCENTER};

    let update: extern "C" fn(&mut Thread<'_>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(53, b"WINUPDATEWINDOW")?) };
    let get: extern "C" fn(u32, Option<&mut CachedWindowPs<'_>>) -> *mut () =
        unsafe { core::mem::transmute(entry(42, b"WINGETSCREENPS")?) };
    let release: extern "C" fn(*const (), Option<&mut CachedWindowPs<'_>>) -> u32 =
        unsafe { core::mem::transmute(entry(44, b"WINRELEASEPS")?) };
    let destroy: DestroyWindow = unsafe { core::mem::transmute(entry(7, b"WINDESTROYWINDOW")?) };
    let procedure: WindowProc = unsafe { core::mem::transmute(entry(181, b"WINSTATICWNDPROC")?) };
    let mut windows = [0; 3];
    for (index, style) in [1 | DT_CENTER | DT_VCENTER | DT_ERASERECT, 2, 6].into_iter().enumerate() {
        let window = unsafe { (api.create_window)(thread, &CreateWindow {
            presentation: core::ptr::null(), control: core::ptr::null(), id: 45 + index as u32, behind: HWND_TOP,
            owner, height: 20, width: 40, y: 80, x: 90 + index as i32 * 45,
            style: 0x8000_0000 | style, text: c"~I".as_ptr().cast(),
            class: 0xffff_0005usize as *const u8, parent: HWND_DESKTOP,
        }) };
        if window == 0 || update(thread, window) != 1 { return Err(line!()); }
        let hit = procedure(thread, window, 0x000c, 0, 0);
        if hit != if index == 0 { 0 } else { usize::MAX } { return Err(line!()); }
        windows[index] = window;
    }

    let mut slot = cached_ps_storage();
    let screen = get(HWND_DESKTOP, Some(&mut slot));
    let ps = slot.presentation().ok_or(line!())?;
    let samples = [(109, 89), (91, 89), (139, 93), (155, 93), (181, 85), (182, 85)]
        .map(|(x, y)| ps.pel_at(Point::new(x, y)));
    if screen.is_null() || release(screen, Some(&mut slot)) != 1 { return Err(line!()); }
    let [Ok(letter), Ok(text_bg), Ok(caption_gap), Ok(frame), Ok(light), Ok(dark)] = samples
        else { return Err(line!()); };
    if letter == text_bg || caption_gap == frame || light == dark { return Err(line!()); }
    for window in windows {
        if destroy(thread, window) != 1 { return Err(line!()); }
    }
    Ok(())
}

#[inline(never)]
fn check_static_images(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, api: SendTest, thread: &mut Thread<'_>,
    owner: u32,
) -> Result<(), u32> {
    use dcpu32_gpi::bitmap::{Bitmap, BitmapInfo};
    use dcpu32_win_user::pmwin::SWP_SIZE;

    let send: SendWindow = unsafe { core::mem::transmute(entry(61, b"WINSENDMSG")?) };
    let destroy: DestroyWindow = unsafe { core::mem::transmute(entry(7, b"WINDESTROYWINDOW")?) };
    let set: SetWindowPos = unsafe { core::mem::transmute(entry(8, b"WINSETWINDOWPOS")?) };
    let query: extern "C" fn(&Thread<'_>, u32, Option<&mut WindowPos>) -> u32 =
        unsafe { core::mem::transmute(entry(10, b"WINQUERYWINDOWPOS")?) };
    let system: extern "C" fn(u32, i16, u32) -> u32 =
        unsafe { core::mem::transmute(entry(91, b"WINQUERYSYSPOINTER")?) };
    let create = |thread: &mut Thread<'_>, style: u32, id, x, text: *const u8| unsafe {
        (api.create_window)(thread, &CreateWindow {
            presentation: core::ptr::null(), control: core::ptr::null(), id, behind: HWND_TOP,
            owner, height: 12, width: 20, y: 80, x,
            style: 0x8000_0000 | style, text,
            class: 0xffff_0005usize as *const u8, parent: HWND_DESKTOP,
        })
    };
    let window = create(thread, 4, 48, 90, c"".as_ptr().cast());
    let bitmap = Bitmap::new(BitmapInfo { width: 2, height: 1, bits: 1 }, &[], &[0x80, 0, 0, 0])
        .map_err(|_| line!())?;
    let handle = &bitmap as *const Bitmap<'_> as usize;
    if window == 0 || send(thread, window, 0x101, 0, 0) != 0
        || (api.post)(thread, window, 0x100, handle as u32, 0) != 0
        || send(thread, window, 0x100, handle, 0) != handle
        || send(thread, window, 0x101, 0, 0) != handle
    {
        return Err(line!());
    }
    let mut position = WindowPos::default();
    if set(thread, &WindowPos { window, width: 15, height: 15, flags: SWP_SIZE, ..position }) != 1
        || query(thread, window, Some(&mut position)) != 1
        || (position.width, position.height) != (2, 1)
    {
        return Err(line!());
    }
    check_control_bitmap(entry, thread, window)?;
    if send(thread, window, 0x100, 0, 0) != 0 || send(thread, window, 0x101, 0, 0) != 0
        || destroy(thread, window) != 1
    {
        return Err(line!());
    }

    let icon_name = [0xff, 1, 0];
    let icon = create(thread, 11, 49, 145, icon_name.as_ptr());
    let handle = system(HWND_DESKTOP, 1, 0) as usize;
    if icon == 0 || handle == 0 || send(thread, icon, 0x101, 0, 0) != handle
        || query(thread, icon, Some(&mut position)) != 1
        || position.width <= 0 || position.width != position.height
        || destroy(thread, icon) != 1 || create(thread, 11, 49, 145, c"#32767".as_ptr().cast()) != 0
    {
        return Err(line!());
    }
    Ok(())
}

#[inline(never)]
fn check_static_pointer(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, api: SendTest, thread: &mut Thread<'_>,
    hab: u32, owner: u32,
) -> Result<(), u32> {
    let destroy: DestroyWindow = unsafe { core::mem::transmute(entry(7, b"WINDESTROYWINDOW")?) };
    let create = |thread: &mut Thread<'_>, style: u32, id, x| unsafe {
        (api.create_window)(thread, &CreateWindow {
            presentation: core::ptr::null(), control: core::ptr::null(), id, behind: HWND_TOP,
            owner, height: 20, width: 40, y: 80, x,
            style: 0x8000_0000 | style, text: c"".as_ptr().cast(),
            class: 0xffff_0005usize as *const u8, parent: HWND_DESKTOP,
        })
    };
    let below = create(thread, 1, 50, 90);
    let above = create(thread, 6, 51, 96);
    if below == 0 || above == 0 { return Err(line!()); }
    write_all(1, b"native PMWIN static pointer\n").map_err(|_| line!())?;
    let mut message = Message::default();
    if (api.get)(thread, hab, Some(&mut message), 0, 0x71, 0x71) != 1
        || message.window != below || message.param1 != 0x0005_000c
        || destroy(thread, above) != 1 || destroy(thread, below) != 1
    {
        return Err(line!());
    }
    Ok(())
}

#[inline(never)]
fn check_entry_field(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, api: SendTest, thread: &mut Thread<'_>,
    owner: u32,
) -> Result<(), u32> {
    use dcpu32_user::ninep::pm_queue::SV_INSERTMODE;
    use dcpu32_win_user::pmwin::{CursorInfo, CURSOR_FLASH, CURSOR_FRAME};

    let standard: WindowProc = unsafe { core::mem::transmute(entry(183, b"WINEDITWNDPROC")?) };
    let send: SendWindow = unsafe { core::mem::transmute(entry(61, b"WINSENDMSG")?) };
    let destroy: DestroyWindow = unsafe { core::mem::transmute(entry(7, b"WINDESTROYWINDOW")?) };
    let query: unsafe extern "C" fn(&mut Thread<'_>, u32, i16, *mut u8) -> i16 =
        unsafe { core::mem::transmute(entry(17, b"WINQUERYWINDOWTEXT")?) };
    let set: unsafe extern "C" fn(&mut Thread<'_>, u32, *const u8) -> u32 =
        unsafe { core::mem::transmute(entry(16, b"WINSETWINDOWTEXT")?) };
    let update: extern "C" fn(&mut Thread<'_>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(53, b"WINUPDATEWINDOW")?) };
    let empty: extern "C" fn(&mut Thread<'_>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(113, b"WINEMPTYCLIPBRD")?) };
    let focus: extern "C" fn(&mut Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(77, b"WINSETFOCUS")?) };
    let caret: extern "C" fn(u32, Option<&mut CursorInfo>) -> u32 =
        unsafe { core::mem::transmute(entry(101, b"WINQUERYCURSORINFO")?) };
    let query_value: extern "C" fn(u32, i16) -> i32 =
        unsafe { core::mem::transmute(entry(149, b"WINQUERYSYSVALUE")?) };
    let set_value: extern "C" fn(u32, i16, i32) -> u32 =
        unsafe { core::mem::transmute(entry(150, b"WINSETSYSVALUE")?) };
    let control = [8u16, 6, 1, 3];
    let window = unsafe { (api.create_window)(thread, &CreateWindow {
        presentation: core::ptr::null(), control: control.as_ptr().cast(), id: 52, behind: HWND_TOP,
        owner, height: 22, width: 58, y: 80, x: 90, style: 0x8002_000c,
        text: c"ABCDE".as_ptr().cast(), class: 0xffff_0006usize as *const u8, parent: HWND_DESKTOP,
    }) };
    let mut buffer = [0; 12];
    if window == 0 || standard(thread, window, 0x3a, 0, 0) != 1
        || query_value(HWND_DESKTOP, SV_INSERTMODE) != 1
        || standard(thread, owner, 0x14c, 0, 0) != 0
        || query_value(HWND_DESKTOP, SV_INSERTMODE) != 1
        || send(thread, window, 0x141, 0, 0) != 0x0003_0001
        || send(thread, window, 0x145, 0, 0) != 1
        || send(thread, window, dcpu32_win_user::pmwin::WM_CHAR as u16, 0x0001_0001, b'x' as usize) != 1
        || send(thread, window, 0x140, 0, 0) != 1
        || send(thread, window, 0x140, 0, 0) != 0
        || unsafe { query(thread, window, 12, buffer.as_mut_ptr()) } != 4
        || &buffer[..5] != b"AxDE\0"
    {
        return Err(line!());
    }
    if send(thread, window, 0x147, 0, 0) != 1
        || send(thread, window, dcpu32_win_user::pmwin::WM_CHAR as u16, 0x0001_0001, b'y' as usize) != 0
        || unsafe { query(thread, window, 12, buffer.as_mut_ptr()) } != 6
        || &buffer[..7] != b"AxBCDE\0"
        || send(thread, window, 0x140, 0, 0) != 0
        || send(thread, window, 0x142, 0xffff_0000, 0) != 1
        || send(thread, window, 0x141, 0, 0) != 0x0006_0000
    {
        return Err(line!());
    }
    if send(thread, window, 0x14b, 1, 0) != 0 || send(thread, window, 0x14a, 0, 0) != 1
        || send(thread, window, 0x146, 0, 0) != 0 || send(thread, window, 0x14b, 0, 0) != 1
        || send(thread, window, 0x144, 0, 0) != 1
        || unsafe { query(thread, window, 12, buffer.as_mut_ptr()) } != 0 || buffer[0] != 0
        || send(thread, window, 0x143, 8, 0) != 1
        || unsafe { set(thread, window, c"12345678".as_ptr().cast()) } != 1
        || send(thread, window, 0x149, 2, 0) != 1 || send(thread, window, 0x148, 0, 0) != 2
        || update(thread, window) != 1 || empty(thread, 0) != 1
    {
        return Err(line!());
    }
    let mut cursor = CursorInfo::default();
    if send(thread, window, 0x142, 0, 0) != 1 || focus(thread, HWND_DESKTOP, window) != 1
        || caret(HWND_DESKTOP, Some(&mut cursor)) != 1 || cursor.window != window
        || cursor.size.x != 1 || cursor.flags != CURSOR_FLASH
    {
        return Err(line!());
    }
    let first = cursor.position;
    if send(thread, window, 0x142, 0x0001_0001, 0) != 1
        || caret(HWND_DESKTOP, Some(&mut cursor)) != 1 || cursor.position.x <= first.x
        || send(thread, window, 0x14c, 0, 0) != 1
        || query_value(HWND_DESKTOP, SV_INSERTMODE) != 0
        || caret(HWND_DESKTOP, Some(&mut cursor)) != 1 || cursor.size.x <= 1
        || cursor.flags != CURSOR_FLASH | CURSOR_FRAME
        || send(thread, window, 0x142, 0x0002_0000, 0) != 1 || caret(HWND_DESKTOP, Some(&mut cursor)) != 0
        || send(thread, window, 0x142, 0, 0) != 1 || caret(HWND_DESKTOP, Some(&mut cursor)) != 1
        || focus(thread, HWND_DESKTOP, 0) != 1 || caret(HWND_DESKTOP, Some(&mut cursor)) != 0
        || destroy(thread, window) != 1
    {
        return Err(line!());
    }
    let other = unsafe { (api.create_window)(thread, &CreateWindow {
        presentation: core::ptr::null(), control: core::ptr::null(), id: 53, behind: HWND_TOP,
        owner, height: 22, width: 58, y: 80, x: 150, style: 0x8002_0000,
        text: c"ABC".as_ptr().cast(), class: 0xffff_0006usize as *const u8, parent: HWND_DESKTOP,
    }) };
    let char_msg = dcpu32_win_user::pmwin::WM_CHAR as u16;
    if other == 0 || focus(thread, HWND_DESKTOP, other) != 1
        || caret(HWND_DESKTOP, Some(&mut cursor)) != 1 || cursor.window != other || cursor.flags & CURSOR_FRAME == 0
        || send(thread, other, char_msg, 0x0001_0001, b'X' as usize) != 1
        || unsafe { query(thread, other, 12, buffer.as_mut_ptr()) } != 3 || &buffer[..4] != b"XBC\0"
        || send(thread, other, char_msg, 0x0001_0002, 0x001a_0000) != 1
        || query_value(HWND_DESKTOP, SV_INSERTMODE) != 1
        || caret(HWND_DESKTOP, Some(&mut cursor)) != 1 || cursor.flags != CURSOR_FLASH
        || send(thread, other, char_msg, 0x0001_0001, b'Y' as usize) != 1
        || unsafe { query(thread, other, 12, buffer.as_mut_ptr()) } != 4 || &buffer[..5] != b"XYBC\0"
        || set_value(HWND_DESKTOP, SV_INSERTMODE, 0) != 1
        || send(thread, other, char_msg, 0x0001_0001, b'Z' as usize) != 1
        || unsafe { query(thread, other, 12, buffer.as_mut_ptr()) } != 4 || &buffer[..5] != b"XYZC\0"
        || set_value(HWND_DESKTOP, SV_INSERTMODE, 1) != 1
        || destroy(thread, other) != 1
    {
        return Err(line!());
    }
    Ok(())
}

#[inline(never)]
fn check_list_box(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, api: SendTest, thread: &mut Thread<'_>,
    hab: u32, owner: u32,
) -> Result<(), u32> {
    use dcpu32_win_user::pmwin::*;

    static PREVIOUS: AtomicUsize = AtomicUsize::new(0);
    static SELECTED: AtomicU32 = AtomicU32::new(0);
    static ENTERED: AtomicU32 = AtomicU32::new(0);
    static MEASURED: AtomicU32 = AtomicU32::new(0);
    static DRAWN: AtomicU32 = AtomicU32::new(0);

    extern "C" fn owner_proc(thread: &mut Thread<'_>, hwnd: u32, msg: u32, first: usize, second: usize) -> usize {
        match (msg, first as u16) {
            (0x30, 65) => match (first >> 16) as u16 {
                LN_SELECT => { SELECTED.store(second as u32, Relaxed); return 0; }
                LN_ENTER => { ENTERED.store(second as u32, Relaxed); return 0; }
                _ => (),
            },
            (WM_MEASUREITEM, 66) if second == 0 => {
                MEASURED.fetch_add(1, Relaxed);
                return 16;
            }
            (WM_DRAWITEM, 66) if second != 0 => {
                let item = unsafe { &*(second as *const OwnerItem) };
                if item.id == 0 && item.handle == 0x8765_4321 && item.state == 1
                    && item.rect.top - item.rect.bottom == 16 && !item.presentation_space.is_null()
                {
                    DRAWN.store(item.window, Relaxed);
                }
                return 0;
            }
            _ => (),
        }
        let previous: WindowProc = unsafe { core::mem::transmute(PREVIOUS.load(Relaxed)) };
        previous(thread, hwnd, msg, first, second)
    }

    let standard: WindowProc = unsafe { core::mem::transmute(entry(191, b"WINLISTBOXWNDPROC")?) };
    let send: SendWindow = unsafe { core::mem::transmute(entry(61, b"WINSENDMSG")?) };
    let query_class: unsafe extern "C" fn(&Thread<'_>, u32, *const u8, Option<&mut ClassInfo>) -> u32 =
        unsafe { core::mem::transmute(entry(5, b"WINQUERYCLASSINFO")?) };
    let subclass: extern "C" fn(u32, Option<WindowProc>) -> Option<WindowProc> =
        unsafe { core::mem::transmute(entry(37, b"WINSUBCLASSWINDOW")?) };
    let destroy: DestroyWindow = unsafe { core::mem::transmute(entry(7, b"WINDESTROYWINDOW")?) };
    let update: extern "C" fn(&mut Thread<'_>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(53, b"WINUPDATEWINDOW")?) };
    let window_from_id: extern "C" fn(&Thread<'_>, u32, u16) -> u32 =
        unsafe { core::mem::transmute(entry(19, b"WINWINDOWFROMID")?) };

    let class = WC_LISTBOX as *const u8;
    let mut info = ClassInfo { proc: None, style: 0, window_data: 0 };
    if unsafe { query_class(thread, hab, class, Some(&mut info)) } != 1 || info.proc.is_none() {
        return Err(line!());
    }
    let previous = subclass(owner, Some(owner_proc)).ok_or(line!())?;
    PREVIOUS.store(previous as usize, Relaxed);
    SELECTED.store(0, Relaxed);
    ENTERED.store(0, Relaxed);
    MEASURED.store(0, Relaxed);
    DRAWN.store(0, Relaxed);

    let create = CreateWindow {
        presentation: core::ptr::null(), control: core::ptr::null(), id: 65, behind: HWND_TOP,
        owner, height: 45, width: 110, y: 120, x: 80, style: 0x8000_0000 | LS_HORZSCROLL,
        text: core::ptr::null(), class, parent: HWND_DESKTOP,
    };
    let list = unsafe { (api.create_window)(thread, &create) };
    let call = |thread: &mut Thread<'_>, msg: u32, first, second| send(thread, list, msg as u16, first, second);
    let insert = |thread: &mut Thread<'_>, index: i16, text: &core::ffi::CStr| {
        call(thread, LM_INSERTITEM, index as u16 as usize, text.as_ptr() as usize) as i16
    };
    if list == 0
        || standard(thread, list, LM_QUERYITEMCOUNT, 0, 0) != 0
        || call(thread, LM_QUERYTOPINDEX, 0, 0) as i16 != LIT_NONE
        || insert(thread, LIT_SORTASCENDING, c"pear") != 0
        || insert(thread, LIT_SORTASCENDING, c"Banana") != 0
        || insert(thread, LIT_SORTASCENDING, c"apple") != 1
        || insert(thread, LIT_SORTASCENDING, c"apple") != 2
        || insert(thread, 99, c"invalid") != LIT_ERROR
        || call(thread, LM_INSERTITEM, 1, 0) as i16 != LIT_ERROR
        || call(thread, LM_QUERYITEMCOUNT, 0, 0) != 4
        || call(thread, LM_SETITEMHANDLE, 2, 0x9876_5432) != 1
        || call(thread, LM_SELECTITEM, 2, 1) != 1
        || SELECTED.load(Relaxed) != list
        || call(thread, LM_QUERYSELECTION, 9, 0) != 2
        || call(thread, LM_DELETEITEM, 0, 0) != 3
        || call(thread, LM_QUERYITEMHANDLE, 1, 0) != 0x9876_5432
        || call(thread, LM_QUERYSELECTION, 0, 0) != 1
    {
        return Err(line!());
    }

    let mut text = [0x55_u8; 8];
    let search = |thread: &mut Thread<'_>, start: i16, mode: u16, text: &core::ffi::CStr| {
        call(thread, LM_SEARCHSTRING, ((start as u16 as usize) << 16) | mode as usize, text.as_ptr() as usize) as i16
    };
    if call(thread, LM_SETITEMTEXT, 0, c"Apricot".as_ptr() as usize) != 1
        || call(thread, LM_QUERYITEMTEXTLENGTH, 0, 0) != 7
        || call(thread, LM_QUERYITEMTEXT, 4 << 16, text.as_mut_ptr() as usize) != 3
        || text != [b'A', b'p', b'r', 0, 0x55, 0x55, 0x55, 0x55]
        || search(thread, 2, LSS_PREFIX, c"aPR") != 0
        || search(thread, 2, LSS_SUBSTRING, c"PPL") != 1
        || search(thread, LIT_FIRST, LSS_CASESENSITIVE, c"apricot") != LIT_NONE
        || search(thread, LIT_FIRST, 0, c"Apricot") != 0
        || insert(thread, LIT_END, c"A very wide list item with room to scroll") != 3
        || call(thread, LM_SETTOPINDEX, 1, 0) != 1
        || call(thread, LM_QUERYTOPINDEX, 0, 0) != 1
        || window_from_id(thread, list, 0xc001) == 0
        || window_from_id(thread, list, 0xc002) == 0
    {
        return Err(line!());
    }
    SELECTED.store(0, Relaxed);
    if standard(thread, list, WM_CHAR, 2, 0x18 << 16) != 0
        || call(thread, LM_QUERYSELECTION, 0, 0) != 2
        || SELECTED.load(Relaxed) != list
        || standard(thread, list, WM_CHAR, 2, 0x1e << 16) != 0
        || ENTERED.load(Relaxed) != list
        || standard(thread, list, WM_CHAR, 1, b'a' as usize) != 0
        || call(thread, LM_QUERYSELECTION, 0, 0) != 3
        || call(thread, LM_SELECTITEM, 0xffff, 0) != 1
        || call(thread, LM_QUERYSELECTION, 0, 0) as i16 != LIT_NONE
        || call(thread, LM_DELETEALL, 0, 0) != 1
        || call(thread, LM_QUERYTOPINDEX, 0, 0) as i16 != LIT_NONE
        || destroy(thread, list) != 1
    {
        return Err(line!());
    }
    let multi = unsafe { (api.create_window)(thread, &CreateWindow {
        id: 66, style: 0x8000_0000 | LS_MULTIPLESEL | LS_OWNERDRAW | LS_NOADJUSTPOS, ..create
    }) };
    let call = |thread: &mut Thread<'_>, msg: u32, first, second| send(thread, multi, msg as u16, first, second);
    if multi == 0 || MEASURED.load(Relaxed) != 1
        || call(thread, LM_INSERTITEM, 0, c"first".as_ptr() as usize) != 0
        || call(thread, LM_INSERTITEM, 1, c"second".as_ptr() as usize) != 1
        || call(thread, LM_SETITEMHEIGHT, 0, 0) != 0
        || call(thread, LM_SETITEMHEIGHT, 16, 0) != 1
        || call(thread, LM_SETITEMHANDLE, 0, 0x8765_4321) != 1
        || call(thread, LM_SELECTITEM, 0, 1) != 1
        || call(thread, LM_SELECTITEM, 1, 1) != 1
        || call(thread, LM_QUERYSELECTION, 0xffff, 0) != 0
        || call(thread, LM_QUERYSELECTION, 0, 0) != 1
        || call(thread, LM_QUERYSELECTION, 1, 0) as i16 != LIT_NONE
        || update(thread, multi) != 1 || DRAWN.load(Relaxed) != multi
        || call(thread, LM_SELECTITEM, 0, 0) != 1
        || call(thread, LM_QUERYSELECTION, 0xffff, 0) != 1
        || destroy(thread, multi) != 1
        || subclass(owner, Some(previous)).is_none()
    {
        return Err(line!());
    }
    Ok(())
}

#[inline(never)]
fn check_scrollbar(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, api: SendTest, thread: &mut Thread<'_>,
    hab: u32, owner: u32,
) -> Result<(), u32> {
    let standard: WindowProc = unsafe { core::mem::transmute(entry(184, b"WINSCROLLBARWNDPROC")?) };
    let send: SendWindow = unsafe { core::mem::transmute(entry(61, b"WINSENDMSG")?) };
    let destroy: DestroyWindow = unsafe { core::mem::transmute(entry(7, b"WINDESTROYWINDOW")?) };
    let update: extern "C" fn(&mut Thread<'_>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(53, b"WINUPDATEWINDOW")?) };
    let enabled: extern "C" fn(&Thread<'_>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(12, b"WINISWINDOWENABLED")?) };
    let data = [10i16, 0, 10, 110, 60];
    let bar = unsafe { (api.create_window)(thread, &CreateWindow {
        presentation: core::ptr::null(), control: data.as_ptr().cast(), id: 54, behind: HWND_TOP,
        owner, height: 14, width: 100, y: 140, x: 90, style: 0x8002_0000,
        text: core::ptr::null(), class: 0xffff_0008usize as *const u8, parent: HWND_DESKTOP,
    }) };
    if bar == 0 || standard(thread, bar, 0x3a, 0, 0) != 0x80
        || send(thread, bar, 0x1a3, 0, 0) != (110 << 16 | 10)
        || send(thread, bar, 0x1a2, 0, 0) != 60
        || send(thread, bar, 0x1a1, 200, 0) != 1 || send(thread, bar, 0x1a2, 0, 0) != 110
        || send(thread, bar, 0x1a0, 45, 50 << 16 | 5) != 1
        || send(thread, bar, 0x1a2, 0, 0) != 45 || send(thread, bar, 0x1a3, 0, 0) != (50 << 16 | 5)
        || send(thread, bar, 0x1a6, 100 << 16 | 100, 0) != 1 || enabled(thread, bar) != 0
        || send(thread, bar, 0x1a6, 100 << 16 | 20, 0) != 1 || enabled(thread, bar) != 1
        || send(thread, bar, 0x1a0, 60, 110 << 16 | 10) != 1
        || update(thread, bar) != 1
    {
        return Err(line!());
    }
    let mut message = Message::default();
    for (event, first, second, expected) in [
        (0x71, 7 << 16 | 3, 0, 1 << 16),
        (0x24, 10, 0, 1 << 16),
        (0x72, 7 << 16 | 3, 0, 7 << 16 | 1),
        (0x71, 7 << 16 | 48, 0, 0),
        (0x70, 7 << 16 | 95, 0, 5 << 16 | 110),
        (0x72, 7 << 16 | 95, 0, 6 << 16 | 110),
        (0x7a, 2, 0x18 << 16, 2 << 16),
    ] {
        send(thread, bar, event, first, second);
        let received = (api.peek)(thread, hab, Some(&mut message), owner, 0x32, 0x32, PM_REMOVE);
        if received != u32::from(expected != 0)
            || received != 0 && (message.param1 != 54 || message.param2 != expected)
        {
            let _ = write_all(1, b"native PMWIN scrollbar expected command, received, control, parameter");
            let mut digits = [0; 20];
            for value in [expected, received, message.param1, message.param2] {
                let _ = write_all(1, b" ");
                let _ = write_all(1, number(u64::from(value), &mut digits));
            }
            let _ = write_all(1, b"\n");
            return Err(line!());
        }
    }
    if send(thread, bar, 0x1a2, 0, 0) != 60 { return Err(line!()); }
    check_scrollbar_params(entry, api, thread, bar, owner)?;
    if destroy(thread, bar) != 1 { return Err(line!()); }
    Ok(())
}

#[inline(never)]
fn check_scrollbar_params(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, api: SendTest, thread: &mut Thread<'_>,
    bar: u32, owner: u32,
) -> Result<(), u32> {
    use dcpu32_win_user::pmwin::{WindowParams, WM_QUERYWINDOWPARAMS, WM_SETWINDOWPARAMS, WPM_CBCTLDATA, WPM_CTLDATA};
    let standard: WindowProc = unsafe { core::mem::transmute(entry(194, b"WINSCROLLBARWNDPROC2")?) };
    let send: SendWindow = unsafe { core::mem::transmute(entry(61, b"WINSENDMSG")?) };
    let destroy: DestroyWindow = unsafe { core::mem::transmute(entry(7, b"WINDESTROYWINDOW")?) };
    let mut params = WindowParams { status: WPM_CBCTLDATA, ..WindowParams::default() };
    let ptr = core::ptr::from_mut(&mut params) as usize;
    if standard(thread, bar, WM_QUERYWINDOWPARAMS, ptr, 0) != 1 || params.control_bytes != 10 {
        return Err(line!());
    }

    let mut short = [0xaau8; 6];
    params.status = WPM_CTLDATA;
    params.control_bytes = 5;
    params.control = short.as_mut_ptr().cast();
    if send(thread, bar, WM_QUERYWINDOWPARAMS as u16, ptr, 0) != 1 || params.control_bytes != 5
        || short != [10, 0, 0, 0, 10, 0xaa]
    {
        return Err(line!());
    }
    let mut data = [10i16, 0, -5, 30, 40];
    params.control = data.as_mut_ptr().cast();
    params.control_bytes = 8;
    if send(thread, bar, WM_SETWINDOWPARAMS as u16, ptr, 0) != 0
        || send(thread, bar, 0x1a2, 0, 0) != 60
    {
        return Err(line!());
    }
    params.control_bytes = 10;
    if send(thread, bar, WM_SETWINDOWPARAMS as u16, ptr, 0) != 1
        || send(thread, bar, WM_QUERYWINDOWPARAMS as u16, ptr, 0) != 1
        || data != [10, 0, 0, 30, 30]
    {
        return Err(line!());
    }

    let mut extended = [14i16, 0, 3, 83, 33, 12, 60];
    let extra = unsafe { (api.create_window)(thread, &CreateWindow {
        presentation: core::ptr::null(), control: extended.as_ptr().cast(), id: 55, behind: HWND_TOP,
        owner, height: 100, width: 14, y: 145, x: 90, style: 3,
        text: core::ptr::null(), class: 0xffff_0008usize as *const u8, parent: HWND_DESKTOP,
    }) };
    extended.fill(-1);
    params.control = extended.as_mut_ptr().cast();
    params.control_bytes = 14;
    if extra == 0 || send(thread, extra, WM_QUERYWINDOWPARAMS as u16, ptr, 0) != 1
        || params.control_bytes != 14 || extended != [14, 0, 3, 83, 33, 12, 60]
        || destroy(thread, extra) != 1
    {
        return Err(line!());
    }
    Ok(())
}

#[inline(never)]
fn check_buttons(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, api: SendTest,
    thread: &mut Thread<'_>, hab: u32,
) -> Result<(), u32> {
    use dcpu32_win_user::pmwin::{ButtonControlData, HWND_BOTTOM, WM_COMMAND, WM_HELP, WM_SYSCOMMAND, WS_TABSTOP};

    let standard: WindowProc = unsafe { core::mem::transmute(entry(182, b"WINBUTTONWNDPROC")?) };
    let second_entry: WindowProc = unsafe { core::mem::transmute(entry(193, b"WINBUTTONWNDPROC2")?) };
    let send: SendWindow = unsafe { core::mem::transmute(entry(61, b"WINSENDMSG")?) };
    let enable: EnableWindow = unsafe { core::mem::transmute(entry(11, b"WINENABLEWINDOW")?) };
    let destroy: DestroyWindow = unsafe { core::mem::transmute(entry(7, b"WINDESTROYWINDOW")?) };
    let style: extern "C" fn(&Thread<'_>, u32, i16) -> u32 =
        unsafe { core::mem::transmute(entry(31, b"WINQUERYWINDOWULONG")?) };
    let owner = api.new_object(thread);
    if owner == 0 { return Err(line!()); }
    let create = |thread: &mut Thread<'_>, id, style, control: *const ButtonControlData| unsafe {
        (api.create_window)(thread, &CreateWindow {
            presentation: core::ptr::null(), control: control.cast(), id, behind: HWND_BOTTOM,
            owner, height: 20, width: 52, y: 1, x: (id as i32 & 3) * 55,
            style, text: c"~Test".as_ptr().cast(), class: 0xffff_0003usize as *const u8, parent: owner,
        })
    };
    let empty = core::ptr::null();
    let checked = ButtonControlData {
        size: core::mem::size_of::<ButtonControlData>() as u16,
        check_state: 1, highlight_state: 1, image: 0,
    };
    let normal = create(thread, 40, 0, empty);
    let help = create(thread, 41, 0x0300, empty);
    let system = create(thread, 42, 0x0200, empty);
    let check = create(thread, 0x530, 2, &checked);
    let radio = create(thread, 0x531, 0x0001_0004, &checked);
    let second_radio = create(thread, 0x532, 4, empty);
    if [normal, help, system, check, radio, second_radio].contains(&0)
        || second_entry(thread, normal, 0x3a, 0, 0) != standard(thread, normal, 0x3a, 0, 0)
    {
        return Err(line!());
    }
    let mut message = Message::default();
    for (window, id, notification) in [(normal, 40, WM_COMMAND), (help, 41, WM_HELP), (system, 42, WM_SYSCOMMAND)] {
        if standard(thread, window, 0x120, 0, 0) != 0
            || (api.peek)(thread, hab, Some(&mut message), owner, notification as u16, notification as u16, PM_REMOVE) != 1
            || (message.id, message.param1, message.param2) != (notification, id, 1)
        {
            return Err(line!());
        }
    }
    if enable(thread, normal, 0) != 1 || send(thread, normal, 0x120, 1, 0) != 0
        || (api.peek)(thread, hab, Some(&mut message), owner, WM_COMMAND as u16, WM_COMMAND as u16, PM_REMOVE) != 0
        || send(thread, normal, 0x126, 1, 0) != 1 || send(thread, normal, 0x3a, 0, 0) != 0x12
        || send(thread, normal, 0x123, 1, 0) != 0 || send(thread, normal, 0x122, 0, 0) != 1
    {
        return Err(line!());
    }
    BUTTON_NOTICE.store(0, Relaxed);
    BUTTON_SOURCE.store(0, Relaxed);
    if send(thread, check, 0x124, 0, 0) != 1 || send(thread, check, 0x122, 0, 0) != 1
        || send(thread, check, 0x120, 1, 0) != 0 || send(thread, check, 0x124, 0, 0) != 0
        || BUTTON_NOTICE.load(Relaxed) != 0x10530 || BUTTON_SOURCE.load(Relaxed) != check
        || send(thread, check, 0x125, 1, 0) != 0 || send(thread, check, 0x124, 0, 0) != 1
        || style(thread, radio, -2) & WS_TABSTOP == 0 || send(thread, second_radio, 0x121, 0, 0) != 0
        || send(thread, second_radio, 0x120, 1, 0) != 0 || send(thread, radio, 0x124, 0, 0) != 0
        || style(thread, radio, -2) & WS_TABSTOP != 0 || style(thread, second_radio, -2) & WS_TABSTOP == 0
        || send(thread, radio, 0x121, 0, 0) != 1
        || BUTTON_NOTICE.load(Relaxed) != 0x10532 || BUTTON_SOURCE.load(Relaxed) != second_radio
        || send(thread, check, 0x126, 1, 0) != 0
    {
        return Err(line!());
    }
    let update: extern "C" fn(&mut Thread<'_>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(53, b"WINUPDATEWINDOW")?) };
    let user = unsafe { (api.create_window)(thread, &CreateWindow {
        parent: HWND_DESKTOP, owner, behind: HWND_TOP, id: 0x533, x: 90, y: 80, width: 40, height: 20,
        style: 0x8000_0007, class: 0xffff_0003usize as *const u8, text: core::ptr::null(),
        control: core::ptr::null(), presentation: core::ptr::null(),
    }) };
    if user == 0 { return Err(line!()); }
    BUTTON_PAINT_WINDOW.store(user, Relaxed);
    if update(thread, user) != 1 || BUTTON_PAINT.load(Relaxed) != 0x8000_0000
        || send(thread, user, 0x123, 1, 0) != 0 || BUTTON_PAINT.load(Relaxed) != 0x8000_0100
        || send(thread, user, 0x126, 1, 0) != 1 || BUTTON_PAINT.load(Relaxed) != 0x8100_0500
        || enable(thread, user, 0) != 1 || BUTTON_PAINT.load(Relaxed) != 0x8500_0700
        || destroy(thread, user) != 1
    {
        return Err(line!());
    }
    let bitmap_window = {
        use dcpu32_gpi::bitmap::{Bitmap, BitmapInfo};
        let pixels = [0x80, 0, 0, 0];
        let bitmap = Bitmap::new(BitmapInfo { width: 2, height: 1, bits: 1 }, &[], &pixels).map_err(|_| line!())?;
        let data = ButtonControlData { image: core::ptr::from_ref(&bitmap) as u32, ..checked };
        unsafe { (api.create_window)(thread, &CreateWindow {
            parent: HWND_DESKTOP, owner, behind: HWND_TOP, id: 0x534, x: 90, y: 80, width: -1, height: 20,
            style: 0x8000_4040, class: 0xffff_0003usize as *const u8, text: core::ptr::null(),
            control: core::ptr::from_ref(&data).cast(), presentation: core::ptr::null(),
        }) }
    };
    check_control_bitmap(entry, thread, bitmap_window)?;
    let notebook = create(thread, 43, 8, empty);
    check_button_autosize(entry, thread, send, help, notebook, bitmap_window)?;
    if destroy(thread, notebook) != 1 { return Err(line!()); }
    if destroy(thread, bitmap_window) != 1 || destroy(thread, owner) != 1 { return Err(line!()); }
    Ok(())
}

#[inline(never)]
fn check_button_autosize(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>,
    send: SendWindow, normal: u32, notebook: u32, bitmap: u32,
) -> Result<(), u32> {
    let query: extern "C" fn(&Thread<'_>, u32, Option<&mut WindowPos>) -> u32 =
        unsafe { core::mem::transmute(entry(10, b"WINQUERYWINDOWPOS")?) };
    let set_title: unsafe extern "C" fn(&mut Thread<'_>, u32, *const u8) -> u32 =
        unsafe { core::mem::transmute(entry(16, b"WINSETWINDOWTEXT")?) };
    let mut position = WindowPos::default();
    if query(thread, bitmap, Some(&mut position)) != 1 || position.width != 12 || position.height != 20
        || send(thread, normal, 0x128, 0, 0) != 0
        || notebook == 0 || send(thread, notebook, 0x128, 0, 0) != 1
        || query(thread, notebook, Some(&mut position)) != 1
    {
        return Err(line!());
    }
    let first = position;
    if unsafe { set_title(thread, notebook, c"~Longer notebook caption".as_ptr().cast()) } != 1
        || send(thread, notebook, 0x128, 0, 0) != 1
        || query(thread, notebook, Some(&mut position)) != 1
        || position.width <= first.width
        || (position.x, position.y, position.height) != (first.x, first.y, first.height)
    { return Err(line!()); }
    Ok(())
}

#[inline(never)]
fn check_control_bitmap(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>, window: u32,
) -> Result<(), u32> {
    use dcpu32_gpi::device::CachedWindowPs;

    let update: extern "C" fn(&mut Thread<'_>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(53, b"WINUPDATEWINDOW")?) };
    let query: extern "C" fn(&Thread<'_>, u32, Option<&mut WindowPos>) -> u32 =
        unsafe { core::mem::transmute(entry(10, b"WINQUERYWINDOWPOS")?) };
    let map: unsafe extern "C" fn(&Thread<'_>, u32, u32, *mut Point, i32) -> u32 =
        unsafe { core::mem::transmute(entry(36, b"WINMAPWINDOWPOINTS")?) };
    let get: extern "C" fn(u32, Option<&mut CachedWindowPs<'_>>) -> *mut () =
        unsafe { core::mem::transmute(entry(42, b"WINGETSCREENPS")?) };
    let release: extern "C" fn(*const (), Option<&mut CachedWindowPs<'_>>) -> u32 =
        unsafe { core::mem::transmute(entry(44, b"WINRELEASEPS")?) };
    let mut position = WindowPos::default();
    let invalidate: extern "C" fn(&mut Thread<'_>, u32, Option<&RectL>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(47, b"WININVALIDATERECT")?) };
    if window == 0 || query(thread, window, Some(&mut position)) != 1 { return Err(line!()); }
    if invalidate(thread, window, None, 0) != 1 { return Err(line!()); }
    if update(thread, window) != 1 { return Err(line!()); }
    let mut pixel = Point::new((position.width - 2) / 2, (position.height - 1) / 2);
    if unsafe { map(thread, window, HWND_DESKTOP, &mut pixel, 1) } != 1 { return Err(line!()); }
    let mut slot = cached_ps_storage();
    let screen = get(HWND_DESKTOP, Some(&mut slot));
    let ps = slot.presentation().ok_or(line!())?;
    let pair = (ps.pel_at(dcpu32_gpi::Point::new(pixel.x, pixel.y)),
        ps.pel_at(dcpu32_gpi::Point::new(pixel.x + 1, pixel.y)));
    if screen.is_null() || release(screen, Some(&mut slot)) != 1
        || !matches!(pair, (Ok(left), Ok(right)) if left != right)
    { return Err(line!()); }
    Ok(())
}

#[inline(never)]
fn check_message_box(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, api: SendTest, thread: &mut Thread<'_>,
    hab: u32,
) -> Result<(), u32> {
    use dcpu32_win_user::pmwin::{MessageHook, HK_HELP, HK_MSGFILTER, HMQ_CURRENT, MSGF_MESSAGEBOX, WM_COMMAND, WM_HELP};

    type Hook = extern "C" fn(&mut Thread<'_>, u32, u32, i32, Option<MessageHook>, u32) -> u32;
    type Find = extern "C" fn(&Thread<'_>, u32, u16) -> u32;
    type Query = extern "C" fn(&Thread<'_>, u32, u32) -> u32;
    struct Probe {
        find: Find, enabled: IsWindowEnabled, visible: IsWindowEnabled, sys_modal: Query, focus: Query,
        send: SendWindow, update: extern "C" fn(&Thread<'_>, u32, Option<&mut RectL>) -> u32,
        proc: WindowProc, owner: u32, code: u32, window: u32, observed: bool,
    }

    extern "C" fn filter(thread: &mut Thread<'_>, _: u32, msg: &mut Message, code: u32) -> u32 {
        if msg.id != 0x4ab || code != MSGF_MESSAGEBOX { return 0; }
        let probe = unsafe { &mut *(msg.param1 as *mut Probe) };
        probe.window = (probe.find)(thread, HWND_DESKTOP, 0x23a);
        let system = matches!(msg.param2, 0x0f | 0x100 | 0x200);
        let default = if system { 1 } else { 7 };
        let button = (probe.find)(thread, probe.window, default);
        probe.observed = probe.window != 0 && button != 0 && (probe.enabled)(thread, probe.owner) == 0
            && (probe.focus)(thread, HWND_DESKTOP, 0) == button
            && (probe.sys_modal)(thread, HWND_DESKTOP, 0) == if system { probe.window } else { 0 };
        if probe.observed && msg.param2 == 0x1e {
            let mut damage = RectL::EMPTY;
            (probe.send)(thread, probe.window, WM_PAINT as u16, 0, 0);
            (probe.send)(thread, button, WM_PAINT as u16, 0, 0);
            probe.observed = (probe.update)(thread, probe.window, Some(&mut damage)) == 0
                && (probe.update)(thread, button, Some(&mut damage)) == 0;
        }
        probe.code = code;
        msg.window = probe.window;
        if msg.param2 == 0x200 {
            probe.observed = probe.observed
                && (probe.proc)(thread, probe.window, dcpu32_win_user::pmwin::WM_INITDLG, button as usize, 0) == 0
                && (probe.proc)(thread, probe.window, WM_COMMAND, 2, 1) == 0
                && (probe.visible)(thread, probe.window) == 0;
            if probe.observed { return 1; }
            msg.id = WM_QUIT;
            return 0;
        }
        (msg.id, msg.param1, msg.param2) = match (probe.window, msg.param2) {
            (0, _) => (WM_QUIT, 0, 0),
            (_, 0x20) => (WM_HELP, 0, 3),
            (_, 0x100) => (WM_COMMAND, 8, 1),
            (_, key) => (dcpu32_win_user::pmwin::WM_CHAR, 2, key << 16),
        };
        0
    }

    let msgbox: unsafe extern "C" fn(&mut Thread<'_>, u32, u32, *const u8, *const u8, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(139, b"WINMESSAGEBOX")?) };
    let set: Hook = unsafe { core::mem::transmute(entry(109, b"WINSETHOOK")?) };
    let release: Hook = unsafe { core::mem::transmute(entry(110, b"WINRELEASEHOOK")?) };
    let set_help: HelpHookEntry = unsafe { core::mem::transmute(entry(109, b"WINSETHOOK")?) };
    let release_help: HelpHookEntry = unsafe { core::mem::transmute(entry(110, b"WINRELEASEHOOK")?) };
    let call_help: extern "C" fn(&mut Thread<'_>, i32, u32, u32, Option<&mut RectL>) -> u32 =
        unsafe { core::mem::transmute(entry(288, b"WINCALLHELPHOOK")?) };
    let destroy: DestroyWindow = unsafe { core::mem::transmute(entry(7, b"WINDESTROYWINDOW")?) };
    let show: extern "C" fn(&mut Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(13, b"WINSHOWWINDOW")?) };
    let owner = unsafe { (api.create_window)(thread, &CreateWindow {
        presentation: core::ptr::null(), control: 21_usize as *const _, id: 21, behind: HWND_TOP,
        owner: 0, height: 56, width: 64, y: 8, x: 8, style: 0,
        text: core::ptr::null(), class: c"ProbeWindow".as_ptr().cast(), parent: HWND_DESKTOP,
    }) };
    let mut probe = Probe {
        find: unsafe { core::mem::transmute(entry(19, b"WINWINDOWFROMID")?) },
        enabled: unsafe { core::mem::transmute(entry(12, b"WINISWINDOWENABLED")?) },
        visible: unsafe { core::mem::transmute(entry(15, b"WINISWINDOWVISIBLE")?) },
        sys_modal: unsafe { core::mem::transmute(entry(82, b"WINQUERYSYSMODALWINDOW")?) },
        focus: unsafe { core::mem::transmute(entry(78, b"WINQUERYFOCUS")?) },
        send: unsafe { core::mem::transmute(entry(61, b"WINSENDMSG")?) },
        update: unsafe { core::mem::transmute(entry(51, b"WINQUERYUPDATERECT")?) },
        proc: unsafe { core::mem::transmute(entry(187, b"WINMESSAGEBOXWNDPROC")?) },
        owner, code: 0, window: 0, observed: false,
    };
    if owner == 0 || (probe.proc)(thread, 0, dcpu32_win_user::pmwin::WM_INITDLG, 0, usize::MAX) != 0 {
        return Err(line!());
    }
    if show(thread, owner, 1) != 1 { return Err(line!()); }
    if set(thread, hab, HMQ_CURRENT, HK_MSGFILTER, Some(filter), 0) != 1 { return Err(line!()); }
    HELP_TRACE.store(0, Relaxed);
    if set_help(thread, hab, HMQ_CURRENT, HK_HELP, Some(help_spare), 0) != 1
        || set_help(thread, hab, HMQ_CURRENT, HK_HELP, Some(help_capture), 0) != 1
    {
        return Err(line!());
    }
    let mut bounds = RectL::new(15, 20, 45, 50);
    if call_help(thread, -4, 0x135, 0x26, Some(&mut bounds)) != 1 || bounds.right != 46
        || call_help(thread, -4, 0x246, 0x37, None) != 1 || HELP_TRACE.load(Relaxed) != 0x30
    {
        return Err(line!());
    }
    HELP_TRACE.store(0, Relaxed);
    for (style, help, key, answer, trace) in [
        (0x2114, 0x20, 0x1e, 7, 1),
        (0x7001, 0x100, 0x0f, 2, 3),
        (0x7001, 0x100, 0x200, 2, 3),
    ] {
        probe.observed = false;
        let probe_pointer = core::ptr::from_mut(&mut probe) as usize as u32;
        if (api.post)(thread, 0, 0x4ab, probe_pointer, help) != 1
            || (api.post)(thread, 0, 0x4ab, probe_pointer, key) != 1
        {
            return Err(line!());
        }
        let result = unsafe { msgbox(thread, HWND_DESKTOP, owner, c"Choose an option.\nSecond line.".as_ptr().cast(),
            core::ptr::null(), 0x23a, style) };
        if result != answer { return Err(line!()); }
        if !probe.observed || probe.code != MSGF_MESSAGEBOX || HELP_TRACE.load(Relaxed) != trace { return Err(line!()); }
        if (probe.enabled)(thread, owner) != 1 || (probe.sys_modal)(thread, HWND_DESKTOP, 0) != 0
            || (probe.find)(thread, HWND_DESKTOP, 0x23a) != 0 { return Err(line!()); }
    }
    if release_help(thread, hab, HMQ_CURRENT, HK_HELP, Some(help_capture), 0) != 1
        || release_help(thread, hab, HMQ_CURRENT, HK_HELP, Some(help_spare), 0) != 1
        || release(thread, hab, HMQ_CURRENT, HK_MSGFILTER, Some(filter), 0) != 1 || destroy(thread, owner) != 1
    {
        return Err(line!());
    }
    Ok(())
}

#[inline(never)]
fn check_send_hooks(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>, set: SendHookEntry,
    send: SendWindow, local: u32, remote: u32,
) -> Result<(), u32> {
    use dcpu32_win_user::pmwin::{HK_SENDMSG, HMQ_CURRENT};

    let release: SendHookEntry = unsafe { core::mem::transmute(entry(110, b"WINRELEASEHOOK")?) };
    let hab = thread.anchor();
    SEND_HOOK_CONTEXTS.store(0, Relaxed);
    if set(thread, hab, HMQ_CURRENT, HK_SENDMSG, Some(oldest_send_hook), 0) != 1
        || set(thread, hab, HMQ_CURRENT, HK_SENDMSG, Some(newest_send_hook), 0) != 1
        || send(thread, local, 0x48a, 8, 0) != 118 || SEND_HOOK_CONTEXTS.load(Relaxed) != 1
        || send(thread, remote, 0x48a, 8, 0) != 118 || SEND_HOOK_CONTEXTS.load(Relaxed) != 3
        || release(thread, hab, HMQ_CURRENT, HK_SENDMSG, Some(newest_send_hook), 0) != 1
        || send(thread, remote, 0x48a, 8, 0) != 0
        || release(thread, hab, HMQ_CURRENT, HK_SENDMSG, Some(oldest_send_hook), 0) != 1
    {
        return Err(line!());
    }
    Ok(())
}

#[inline(never)]
fn check_active_window(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>, hab: u32,
) -> Result<(), u32> {
    use dcpu32_win_user::pmwin::CreateStdWindow;
    let register: unsafe extern "C" fn(&Thread<'_>, u32, *const u8, Option<WindowProc>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(3, b"WINREGISTERCLASS")?) };
    let default = entry(178, b"WINDEFWINDOWPROC")?;
    let create: unsafe extern "C" fn(&mut Thread<'_>, &CreateStdWindow) -> u32 =
        unsafe { core::mem::transmute(entry(140, b"WINCREATESTDWINDOW")?) };
    let activate: extern "C" fn(&mut Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(79, b"WINSETACTIVEWINDOW")?) };
    let active: QueryFocus = unsafe { core::mem::transmute(entry(80, b"WINQUERYACTIVEWINDOW")?) };
    let active_thread: IsThreadActive = unsafe { core::mem::transmute(entry(83, b"WINISTHREADACTIVE")?) };
    let focus: QueryFocus = unsafe { core::mem::transmute(entry(78, b"WINQUERYFOCUS")?) };
    let set_focus: extern "C" fn(&mut Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(77, b"WINSETFOCUS")?) };
    let lock: LockWindow = unsafe { core::mem::transmute(entry(38, b"WINLOCKWINDOW")?) };
    let destroy: DestroyWindow = unsafe { core::mem::transmute(entry(7, b"WINDESTROYWINDOW")?) };
    let data: extern "C" fn(&Thread<'_>, u32, i16) -> u32 =
        unsafe { core::mem::transmute(entry(31, b"WINQUERYWINDOWULONG")?) };
    let relation: extern "C" fn(&Thread<'_>, u32, u16, u32) -> u32 =
        unsafe { core::mem::transmute(entry(25, b"WINQUERYWINDOW")?) };
    let name = c"ActiveClient".as_ptr().cast();
    DEFAULT_FOCUS_PROC.store(default as usize, Relaxed);
    if unsafe { register(thread, hab, name, Some(active_client_proc), 0, 0) } != 1 {
        return Err(line!());
    }

    let flags = 0;
    let new_frame = |thread: &mut Thread<'_>, client: &mut u32| unsafe {
        create(thread, &CreateStdWindow {
            parent: HWND_DESKTOP, style: 0, flags: &flags, client_class: name,
            title: core::ptr::null(), client_style: 0, module: 0, id: 21, client,
        })
    };
    let mut first_client = 0;
    let mut second_client = 0;
    let first = new_frame(thread, &mut first_client);
    let second = new_frame(thread, &mut second_client);
    ACTIVE_TRACE.store(0, Relaxed);
    if active_thread(thread, hab) != 0 || [first, second, first_client, second_client].contains(&0)
        || activate(thread, HWND_DESKTOP, first) != 1 || focus(thread, HWND_DESKTOP, 0) != first_client
        || active(thread, DESKTOP_WINDOW, 1) != first || lock(thread, first, 0) != first
        || relation(thread, HWND_DESKTOP, QW_TOP, 0) != first
        || data(thread, first, 24) != first_client || ACTIVE_TRACE.load(Relaxed) != 0x13
    {
        return Err(line!());
    }
    if active_thread(thread, 0) != 0 || active_thread(thread, hab) != 1 { return Err(line!()); }
    check_other_active_thread(entry, first, active_thread, active)?;
    if activate(thread, HWND_DESKTOP, second_client) != 1 || focus(thread, HWND_DESKTOP, 0) != second_client
        || active(thread, HWND_DESKTOP, 0) != second || ACTIVE_TRACE.load(Relaxed) != 0x134213
    {
        return Err(line!());
    }
    check_focus_change_flags(entry, thread, first, first_client, second, second_client)?;
    if set_focus(thread, HWND_DESKTOP, first) != 1 || data(thread, first, 24) != first
        || activate(thread, HWND_DESKTOP, second_client) != 1 || activate(thread, HWND_DESKTOP, first_client) != 1
        || focus(thread, HWND_DESKTOP, 0) != first || activate(thread, HWND_DESKTOP, HWND_OBJECT) != 0
    {
        return Err(line!());
    }
    let begin: extern "C" fn(&Thread<'_>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(276, b"WINSYSTEMSHUTDOWN")?) };
    let cancel: extern "C" fn(&mut Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(277, b"WINCANCELSHUTDOWN")?) };
    let peek: PeekMsg = unsafe { core::mem::transmute(entry(66, b"WINPEEKMSG")?) };
    let complete = dcpu32_user::ninep::pm_queue::WM_SHUTDOWN_COMPLETE;
    let mut message = Message::default();
    use dcpu32_win_user::pmwin::{HMQ_CURRENT, QW_BOTTOM};
    if begin(thread, hab) != 1 || cancel(thread, HMQ_CURRENT, 0) != 1
        || active(thread, HWND_DESKTOP, 0) != 0 || focus(thread, HWND_DESKTOP, 0) != 0
        || relation(thread, HWND_DESKTOP, QW_BOTTOM, 0) != first
        || peek(thread, hab, Some(&mut message), 0, complete, complete, PM_REMOVE) != 1
        || active_thread(thread, hab) != 0
        || destroy(thread, second) != 1 || destroy(thread, first) != 1
    {
        return Err(line!());
    }
    Ok(())
}

type IsThreadActive = extern "C" fn(&Thread<'_>, u32) -> u32;

struct ActiveThreadCheck {
    initialize: Initialize,
    create_queue: CreateQueue,
    destroy_queue: DestroyQueue,
    active_thread: IsThreadActive,
    query_active_window: QueryFocus,
    window: u32,
}

unsafe extern "C" fn other_active_thread(argument: *mut core::ffi::c_void) -> *mut core::ffi::c_void {
    let check = unsafe { &*argument.cast::<ActiveThreadCheck>() };
    let mut buffer = [];
    let mut thread = Thread::new(&mut buffer);
    let anchor = (check.initialize)(&mut thread, 0);
    let queue = (check.create_queue)(&mut thread, anchor, 2);
    let observed = queue != 0
        && (check.query_active_window)(&thread, HWND_DESKTOP, 0) == check.window
        && (check.active_thread)(&thread, anchor) == 0;
    let closed = (check.destroy_queue)(&mut thread, queue) == 1;
    core::ptr::without_provenance_mut(usize::from(!observed || !closed))
}

#[inline(never)]
fn check_other_active_thread(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, window: u32,
    active_thread: IsThreadActive, query_active_window: QueryFocus,
) -> Result<(), u32> {
    let mut check = ActiveThreadCheck {
        initialize: unsafe { core::mem::transmute(entry(246, b"WININITIALIZE")?) },
        create_queue: unsafe { core::mem::transmute(entry(58, b"WINCREATEMSGQUEUE")?) },
        destroy_queue: unsafe { core::mem::transmute(entry(59, b"WINDESTROYMSGQUEUE")?) },
        active_thread, query_active_window, window,
    };
    let mut worker = 0;
    let argument = core::ptr::from_mut(&mut check).cast();
    if unsafe { dcpu32_user::ffi::pthread_create(&mut worker, core::ptr::null(), other_active_thread, argument) } != 0
        || dcpu32_user::pthread::thread_join(worker) != Ok(0)
    {
        return Err(line!());
    }
    Ok(())
}

static DEFAULT_FOCUS_PROC: AtomicUsize = AtomicUsize::new(0);
static ACTIVE_TRACE: AtomicU32 = AtomicU32::new(0);
static SELECTION_TRACE: AtomicU32 = AtomicU32::new(0);
static FOCUS_CHANGE_PARAMS: AtomicU32 = AtomicU32::new(0);

extern "C" fn active_client_proc(thread: &mut Thread<'_>, hwnd: u32, id: u32, first: usize, second: usize) -> usize {
    use dcpu32_win_user::pmwin::{WM_ACTIVATE, WM_SETFOCUS, WM_SETSELECTION};
    let event = match id {
        WM_FOCUSCHANGE => {
            FOCUS_CHANGE_PARAMS.store(second as u32, Relaxed);
            let proc: WindowProc = unsafe { core::mem::transmute(DEFAULT_FOCUS_PROC.load(Relaxed)) };
            return proc(thread, hwnd, id, first, second);
        }
        WM_SETSELECTION => {
            let event = if first != 0 { 1 } else { 2 };
            SELECTION_TRACE.store((SELECTION_TRACE.load(Relaxed) << 4) | event, Relaxed);
            return 0;
        }
        WM_ACTIVATE => if first != 0 { 1 } else { 2 },
        WM_SETFOCUS => if second != 0 { 3 } else { 4 },
        _ => return window_proc(thread, hwnd, id, first, second),
    };
    ACTIVE_TRACE.store((ACTIVE_TRACE.load(Relaxed) << 4) | event, Relaxed);
    0
}

#[inline(never)]
fn check_focus_change_flags(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>,
    first: u32, first_client: u32, second: u32, second_client: u32,
) -> Result<(), u32> {
    use dcpu32_win_user::pmwin::{
        FC_NOBRINGTOTOP, FC_NOBRINGTOTOPFIRSTWINDOW, FC_NOLOSEACTIVE, FC_NOLOSEFOCUS,
        FC_NOLOSESELECTION, FC_NOSETACTIVE, FC_NOSETFOCUS, FC_NOSETSELECTION,
    };
    let change: extern "C" fn(&mut Thread<'_>, u32, u32, u16) -> u32 =
        unsafe { core::mem::transmute(entry(286, b"WINFOCUSCHANGE")?) };
    let active: QueryFocus = unsafe { core::mem::transmute(entry(80, b"WINQUERYACTIVEWINDOW")?) };
    let focus: QueryFocus = unsafe { core::mem::transmute(entry(78, b"WINQUERYFOCUS")?) };
    let relation: extern "C" fn(&Thread<'_>, u32, u16, u32) -> u32 =
        unsafe { core::mem::transmute(entry(25, b"WINQUERYWINDOW")?) };
    let set: SetWindowPos = unsafe { core::mem::transmute(entry(8, b"WINSETWINDOWPOS")?) };
    let cases = [
        (FC_NOSETFOCUS, 0x421, 0x21, second, second),
        (FC_NOLOSEFOCUS, 0x213, 0x21, second, second),
        (FC_NOSETACTIVE, 0x423, 0x21, 0, second),
        (FC_NOLOSEACTIVE, 0x413, 0x21, second, second),
        (FC_NOSETSELECTION, 0x4213, 0x2, second, second),
        (FC_NOLOSESELECTION, 0x4213, 0x1, second, second),
        (FC_NOSETACTIVE | FC_NOLOSEACTIVE | FC_NOBRINGTOTOP, 0x43, 0x21, first, first),
        (FC_NOBRINGTOTOPFIRSTWINDOW, 0x4213, 0x21, second, first),
        (0x0100, 0x4213, 0x21, second, second),
        (0x0200, 0, 0, first, first),
        (0x0400, 0, 0, first, first),
    ];
    for (flags, events, selection, active_frame, top) in cases {
        if change(thread, HWND_DESKTOP, first_client, 0) != 1
            || set(thread, &WindowPos { flags: SWP_ZORDER | SWP_NOADJUST, window: first, behind: HWND_TOP,
                ..WindowPos::default() }) != 1
        {
            return Err(line!());
        }
        ACTIVE_TRACE.store(0, Relaxed);
        SELECTION_TRACE.store(0, Relaxed);
        if change(thread, HWND_DESKTOP, second_client, flags) != 1
            || focus(thread, HWND_DESKTOP, 0) != second_client || active(thread, HWND_DESKTOP, 0) != active_frame
            || relation(thread, HWND_DESKTOP, QW_TOP, 0) != top || ACTIVE_TRACE.load(Relaxed) != events
            || SELECTION_TRACE.load(Relaxed) != selection
            || FOCUS_CHANGE_PARAMS.load(Relaxed) != (u32::from(flags & !0x0100) << 16 | 1)
        {
            return Err(line!());
        }
    }
    Ok(())
}

#[inline(never)]
fn check_frame_control_factory(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, api: SendTest, thread: &mut Thread<'_>,
) -> Result<(), u32> {
    use dcpu32_win_user::pmwin::{FrameCreateData, FID_SIZEBORDER, FID_SYSMENU, WC_FRAME};
    let create_controls: unsafe extern "C" fn(&mut Thread<'_>, u32, *const FrameCreateData, *const u8, u32) -> u32 =
        unsafe { core::mem::transmute(entry(141, b"WINCREATEFRAMECONTROLS")?) };
    let find: extern "C" fn(&Thread<'_>, u32, u16) -> u32 =
        unsafe { core::mem::transmute(entry(19, b"WINWINDOWFROMID")?) };
    let query: extern "C" fn(&Thread<'_>, u32, Option<&mut WindowPos>) -> u32 =
        unsafe { core::mem::transmute(entry(10, b"WINQUERYWINDOWPOS")?) };
    let format: unsafe extern "C" fn(&Thread<'_>, u32, *const RectL, *mut WindowPos, u16, *mut RectL) -> i16 =
        unsafe { core::mem::transmute(entry(142, b"WINFORMATFRAME")?) };
    let destroy: DestroyWindow = unsafe { core::mem::transmute(entry(7, b"WINDESTROYWINDOW")?) };

    let mut data = FrameCreateData { size: core::mem::size_of::<FrameCreateData>() as u16,
        flags: 0x49, module: 0, resource_id: 0 };
    let create = CreateWindow {
        presentation: core::ptr::null(), control: core::ptr::from_ref(&data).cast(), id: 76,
        behind: HWND_TOP, owner: 0, height: 100, width: 80, y: 0, x: 0, style: 0,
        text: c"Controls".as_ptr().cast(), class: WC_FRAME as usize as *const u8, parent: HWND_DESKTOP,
    };
    let frame = unsafe { (api.create_window)(thread, &create) };
    let border = find(thread, frame, FID_SIZEBORDER);
    let title = find(thread, frame, FID_SYSMENU + 1);
    let vertical = find(thread, frame, FID_SYSMENU + 4);
    let send: SendWindow = unsafe { core::mem::transmute(entry(61, b"WINSENDMSG")?) };
    let mut pos = WindowPos::default();
    if [frame, border, title, vertical].contains(&0) || border == frame
        || query(thread, title, Some(&mut pos)) != 1 || pos.width != 0 || pos.height != 0
        || send(thread, vertical, 0x1a0, 12, 31 << 16) != 1
        || send(thread, vertical, 0x1a2, 0, 0) != 12
        || find(thread, frame, FID_SYSMENU) != 0
    {
        return Err(line!());
    }
    let outer = RectL::new(0, 0, 80, 100);
    let mut bounds = RectL::EMPTY;
    if unsafe { format(thread, frame, &outer, &mut pos, 1, &mut bounds) } != 1
        || pos.window != border || bounds != RectL::new(4, 4, 60, 81) || destroy(thread, frame) != 1
    {
        return Err(line!());
    }

    let ordinary = api.new_object(thread);
    data.flags = 1;
    if ordinary == 0 || unsafe { create_controls(thread, ordinary, &data, c"Title".as_ptr().cast(), 0) } != 1 {
        return Err(line!());
    }
    let first = find(thread, ordinary, FID_SYSMENU + 1);
    if first == 0 || unsafe { create_controls(thread, ordinary, &data, core::ptr::null(), 0) } != 1
        || destroy(thread, first) != 1 || find(thread, ordinary, FID_SYSMENU + 1) == 0
    {
        return Err(line!());
    }
    data.size = 0;
    if unsafe { create_controls(thread, ordinary, &data, core::ptr::null(), 0) } != 0
        || unsafe { create_controls(thread, 0, core::ptr::null(), core::ptr::null(), 0) } != 0
        || destroy(thread, ordinary) != 1
    {
        return Err(line!());
    }
    Ok(())
}

#[inline(never)]
fn check_menu_construction(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>, hab: u32,
) -> Result<(), u32> {
    use dcpu32_user::{close, lseek, open_mode, unlink, O_CLOEXEC, O_CREAT, O_EXCL, O_RDWR, SEEK_CUR};
    use dcpu32_win_user::pmwin::{
        CreateStdWindow, FID_SYSMENU, FrameCreateData, MenuItemInfo, MM_ITEMIDFROMPOSITION, MM_ITEMPOSITIONFROMID,
        MM_QUERYITEM, MM_QUERYITEMATTR, MM_QUERYITEMCOUNT, MM_QUERYITEMTEXT, MM_QUERYITEMTEXTLENGTH,
        OBJECT_WINDOW, QW_OWNER, QW_PARENT, WC_MENU,
    };

    let standard: unsafe extern "C" fn(&mut Thread<'_>, &CreateStdWindow) -> u32 =
        unsafe { core::mem::transmute(entry(140, b"WINCREATESTDWINDOW")?) };
    let controls: unsafe extern "C" fn(&mut Thread<'_>, u32, *const FrameCreateData, *const u8, u32) -> u32 =
        unsafe { core::mem::transmute(entry(141, b"WINCREATEFRAMECONTROLS")?) };
    let query_class: unsafe extern "C" fn(&Thread<'_>, u32, *const u8, Option<&mut ClassInfo>) -> u32 =
        unsafe { core::mem::transmute(entry(5, b"WINQUERYCLASSINFO")?) };
    let create: unsafe extern "C" fn(&mut Thread<'_>, u32, *const u8, usize) -> u32 =
        unsafe { core::mem::transmute(entry(137, b"WINCREATEMENU")?) };
    let load: extern "C" fn(&mut Thread<'_>, u32, i32, u16) -> u32 =
        unsafe { core::mem::transmute(entry(136, b"WINLOADMENU")?) };
    let relation: extern "C" fn(&Thread<'_>, u32, u16, u32) -> u32 =
        unsafe { core::mem::transmute(entry(25, b"WINQUERYWINDOW")?) };
    let find: extern "C" fn(&Thread<'_>, u32, u16) -> u32 =
        unsafe { core::mem::transmute(entry(19, b"WINWINDOWFROMID")?) };
    let exists: extern "C" fn(&Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(21, b"WINISWINDOW")?) };
    let destroy: DestroyWindow = unsafe { core::mem::transmute(entry(7, b"WINDESTROYWINDOW")?) };
    let send_window: SendWindow = unsafe { core::mem::transmute(entry(61, b"WINSENDMSG")?) };
    let dispatch: extern "C" fn(&mut Thread<'_>, u32, Option<&Message>) -> usize =
        unsafe { core::mem::transmute(entry(68, b"WINDISPATCHMSG")?) };

    let template = [
        39, 0, 0, 0, 0x52, 0x03, 4, 0, 2, 0,
        0x11, 0, 1, 0, b'~', b'F', 0,
        18, 0, 0, 0, 0x52, 0x03, 4, 0, 1, 0,
        1, 0xf0, 100, 0, b'R', b'u', b'n', 0,
        4, 0, 0xff, 0xff,
    ];
    let no_controls = 0;
    let mut class = ClassInfo { style: 0, proc: None, window_data: 0 };
    if unsafe { query_class(thread, hab, WC_MENU as usize as *const u8, Some(&mut class)) } != 1
        || class.proc.is_none() || (class.style, class.window_data) != (0x0200_0014, 22)
    {
        return Err(line!());
    }
    let frame_input = CreateStdWindow {
        parent: HWND_DESKTOP, style: 0, flags: &no_controls, client_class: core::ptr::null(),
        title: core::ptr::null(), client_style: 0, module: 0, id: 76, client: core::ptr::null_mut(),
    };
    let frame = unsafe { standard(thread, &frame_input) };
    let menu = unsafe { create(thread, frame, template.as_ptr(), template.len()) };
    if menu == 0 || relation(thread, menu, QW_PARENT, 0) != frame || relation(thread, menu, QW_OWNER, 0) != frame
        || unsafe { create(thread, frame, template.as_ptr(), template.len() - 1) } != 0
        || unsafe { create(thread, HWND_DESKTOP, template.as_ptr(), template.len()) } != 0
    {
        return Err(line!());
    }

    let send = |thread: &mut Thread<'_>, hwnd, id, first, second| send_window(thread, hwnd, id as u16, first, second);
    let mut item = MenuItemInfo::default();
    if send(thread, menu, MM_QUERYITEMCOUNT, 0, 0) != 2
        || send(thread, menu, MM_ITEMIDFROMPOSITION, 0, 0) != 1
        || send(thread, menu, MM_ITEMIDFROMPOSITION, 2, 0) != usize::from(u16::MAX)
        || send(thread, menu, MM_QUERYITEM, 1, core::ptr::from_mut(&mut item) as usize) != 1
        || (item.position, item.style, item.attributes, item.id) != (0, 0x11, 0, 1)
    {
        return Err(line!());
    }
    let child = item.submenu;
    let mut text = [0xffu8; 4];
    let asynchronous = Message { window: menu, id: MM_QUERYITEM, param1: 1,
        param2: core::ptr::from_mut(&mut item) as u32, ..Message::default() };
    if child == 0 || relation(thread, child, QW_PARENT, 0) != OBJECT_WINDOW || relation(thread, child, QW_OWNER, 0) != menu
        || send(thread, child, MM_QUERYITEMCOUNT, 0, 0) != 1
        || send(thread, menu, MM_ITEMPOSITIONFROMID, 0x10064, 0) != 0
        || send(thread, menu, MM_QUERYITEMATTR, 0x10064, 0xf000) != 0xf000
        || send(thread, child, MM_QUERYITEMTEXTLENGTH, 100, 0) != 3
        || send(thread, child, MM_QUERYITEMTEXT, 0x30064, text.as_mut_ptr() as usize) != 2
        || &text != b"Run\xff"
        || send(thread, child, MM_QUERYITEMTEXT, 0x40064, text.as_mut_ptr() as usize) != 3
        || &text != b"Run\0"
        || dispatch(thread, hab, Some(&asynchronous)) != 0
    {
        return Err(line!());
    }
    check_menu_edits(entry, thread, hab, menu, child)?;
    if destroy(thread, menu) != 1 || exists(thread, hab, child) != 0 {
        return Err(line!());
    }

    let mut module = [0; 410];
    module[..2].copy_from_slice(b"MZ");
    module[60] = 64;
    module[64..66].copy_from_slice(b"NE");
    for (offset, value) in [(92, 3u16), (98, 64), (100, 88), (102, 100), (114, 4), (116, 3),
        (128, 11), (130, 39), (136, 14), (138, 18), (144, 16), (146, 154),
        (152, 3), (154, 200), (156, 3), (158, 201), (160, 2), (162, 1)]
    {
        module[offset..offset+2].copy_from_slice(&value.to_le_bytes());
    }
    module[118] = 1;
    module[176..215].copy_from_slice(&template);
    module[224..242].copy_from_slice(&[18, 0, 0, 0, 0, 0, 4, 0, 1, 0,
        2, 0, 7, 0, 0xff, 1, 0, 0]);
    let bitmap = &mut module[256..];
    bitmap[..26].copy_from_slice(&[
        b'B', b'M', 154, 0, 0, 0, 0, 0, 0, 0, 74, 0, 0, 0,
        12, 0, 0, 0, 8, 0, 20, 0, 1, 0, 4, 0,
    ]);
    bitmap[29..32].fill(255);
    bitmap[74..78].fill(0x10);
    let path = b"/tmp/pmwin-menu.ne";
    let fd = open_mode(path, O_RDWR | O_CREAT | O_EXCL | O_CLOEXEC, 0o600).map_err(|_| line!())?;
    let result = (|| {
        write_all(fd, &module).map_err(|_| line!())?;
        let loaded = load(thread, frame, fd, 200);
        if loaded == 0 || load(thread, frame, fd, 202) != 0 || lseek(fd, 0, SEEK_CUR) != Ok(module.len() as i64)
            || send(thread, loaded, MM_QUERYITEMCOUNT, 0, 0) != 2
        {
            return Err(line!());
        }
        let menu_flag = 4;
        let frame_data = FrameCreateData { size: core::mem::size_of::<FrameCreateData>() as u16,
            flags: menu_flag, module: 0, resource_id: 200 };
        if unsafe { controls(thread, frame, &frame_data, core::ptr::null(), fd as u32) } != 1 {
            return Err(line!());
        }
        let control_menu = find(thread, frame, FID_SYSMENU + 3);
        if send(thread, control_menu, MM_QUERYITEMCOUNT, 0, 0) != 2 {
            return Err(line!());
        }
        let with_menu = CreateStdWindow { flags: &menu_flag, module: fd as u32, id: 200, ..frame_input };
        let another_frame = unsafe { standard(thread, &with_menu) };
        let attached = find(thread, another_frame, FID_SYSMENU + 3);
        if attached == 0 || send(thread, attached, MM_QUERYITEMCOUNT, 0, 0) != 2
            || send(thread, attached, MM_QUERYITEM, 1, core::ptr::from_mut(&mut item) as usize) != 1
        {
            return Err(line!());
        }
        check_menu_paint(entry, thread, another_frame, attached)?;
        check_owner_menu_paint(entry, thread, hab, another_frame, attached)?;
        check_menu_tracking(entry, thread, hab, another_frame, attached, item.submenu)?;
        if destroy(thread, another_frame) != 1 || exists(thread, hab, item.submenu) != 0
            || destroy(thread, frame) != 1 || exists(thread, hab, loaded) != 0
        {
            return Err(line!());
        }
        let bitmap_frame = unsafe { standard(thread, &CreateStdWindow { id: 201, ..with_menu }) };
        let bitmap_menu = find(thread, bitmap_frame, FID_SYSMENU + 3);
        check_bitmap_menu_paint(entry, thread, bitmap_frame, bitmap_menu, fd)?;
        if destroy(thread, bitmap_frame) != 1 { return Err(line!()); }
        Ok(())
    })();
    let closed = close(fd);
    let removed = unlink(path);
    result?;
    if closed.is_err() || removed.is_err() { return Err(line!()); }
    Ok(())
}

#[inline(never)]
fn check_bitmap_menu_paint(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>,
    frame: u32, menu: u32, fd: i32,
) -> Result<(), u32> {
    use dcpu32_gpi::{device::CachedWindowPs, Point};
    use dcpu32_win_user::pmwin::SWP_SHOW;

    let set: extern "C" fn(&mut Thread<'_>, &WindowPos) -> u32 =
        unsafe { core::mem::transmute(entry(8, b"WINSETWINDOWPOS")?) };
    let position: extern "C" fn(&Thread<'_>, u32, Option<&mut WindowPos>) -> u32 =
        unsafe { core::mem::transmute(entry(10, b"WINQUERYWINDOWPOS")?) };
    let send: SendWindow = unsafe { core::mem::transmute(entry(61, b"WINSENDMSG")?) };
    let get: extern "C" fn(u32, u32, u32, Option<&mut CachedWindowPs<'_>>) -> *mut () =
        unsafe { core::mem::transmute(entry(279, b"WINGETCLIPPS")?) };
    let release: extern "C" fn(*const (), Option<&mut CachedWindowPs<'_>>) -> u32 =
        unsafe { core::mem::transmute(entry(44, b"WINRELEASEPS")?) };
    let frame_pos = WindowPos {
        flags: SWP_MOVE | SWP_SIZE | SWP_SHOW | SWP_ZORDER | SWP_NOADJUST,
        window: frame, x: 400, y: 25, width: 96, height: 100, behind: HWND_TOP, ..WindowPos::default()
    };
    let mut bar = WindowPos::default();
    if menu == 0 || set(thread, &frame_pos) != 1 || position(thread, menu, Some(&mut bar)) != 1
        || bar.height < 22
    {
        return Err(line!());
    }
    send(thread, menu, WM_PAINT as u16, 0, 0);
    let mut slot = cached_ps_storage();
    let hps = get(menu, 0, 0, Some(&mut slot));
    if hps.is_null() { return Err(line!()); }
    let ps = slot.presentation().ok_or(line!())?;
    let bottom = bar.height / 2 - 10;
    let pixels = (ps.pel_at(Point::new(4, bottom)), ps.pel_at(Point::new(4, bottom + 1)));
    let bitmap_drawing = check_draw_bitmap(entry, ps)
        .and_then(|()| check_load_bitmap(entry, thread, ps, fd))
        .and_then(|()| check_system_bitmap(entry, ps))
        .and_then(|()| check_draw_border(entry, thread, ps))
        .and_then(|()| check_draw_text(entry, thread, ps));
    if release(hps, Some(&mut slot)) != 1 || !matches!(pixels, (Ok(a), Ok(b)) if a != b) {
        return Err(line!());
    }
    bitmap_drawing?;
    check_application_menu_bitmaps(entry, thread, menu, bar.height)
}

#[inline(never)]
fn check_draw_border(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &Thread<'_>,
    ps: &mut dcpu32_gpi::Gpi<'_>,
) -> Result<(), u32> {
    use dcpu32_gpi::{Gpi, MixMode, Point, Rgb};
    use dcpu32_win_user::pmwin::{DB_AREAATTRS, DB_AREAMIXMODE, DB_DESTINVERT, DB_DLGBORDER,
        DB_INTERIOR, DB_PATCOPY, DB_PATINVERT, DB_STANDARD};

    let draw: extern "C" fn(&Thread<'_>, Option<&mut Gpi<'_>>, Option<&RectL>, i32, i32, i32, i32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(266, b"WINDRAWBORDER")?) };
    let last_error: extern "C" fn(&Thread<'_>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(243, b"WINGETLASTERROR")?) };
    let query: extern "C" fn(u32, i32, i32) -> i32 =
        unsafe { core::mem::transmute(entry(152, b"WINQUERYSYSCOLOR")?) };
    let rect = RectL::new(76, 2, 92, 18);
    let at = |ps: &Gpi<'_>, x, y| ps.pel_at(Point::new(x, y));
    let position = Point::new(7, 9);
    ps.set_pattern(0).map_err(|_| line!())?;
    ps.set_position(position).map_err(|_| line!())?;
    if draw(thread, Some(ps), Some(&rect), 2, 1, -2, -1, DB_PATCOPY | DB_INTERIOR | DB_STANDARD) != 1
        || at(ps, 76, 2) != Ok(Rgb::WHITE) || at(ps, 77, 3) != Ok(Rgb::WHITE)
        || at(ps, 78, 3) != Ok(Rgb::BLACK)
        || draw(thread, Some(ps), Some(&rect), 2, 1, i32::MAX, i32::MAX, DB_DESTINVERT) != 1
        || at(ps, 76, 2) != Ok(Rgb::BLACK) || at(ps, 77, 3) != Ok(Rgb::BLACK)
        || at(ps, 78, 3) != Ok(Rgb::BLACK)
    {
        return Err(line!());
    }

    ps.set_pattern(17).map_err(|_| line!())?;
    ps.set_pattern_ref_point(Point::new(0, 0)).map_err(|_| line!())?;
    ps.set_foreground(-2).map_err(|_| line!())?;
    ps.set_background(-1).map_err(|_| line!())?;
    ps.set_mix(MixMode::Xor).map_err(|_| line!())?;
    if draw(thread, Some(ps), Some(&rect), 1, 1, i32::MAX, i32::MAX, DB_AREAATTRS | DB_AREAMIXMODE) != 1
        || at(ps, 76, 2) != Ok(Rgb::WHITE) || at(ps, 77, 2) != Ok(Rgb::BLACK)
        || draw(thread, Some(ps), Some(&rect), 1, 1, -2, -1, DB_PATINVERT) != 1
        || at(ps, 76, 2) != Ok(Rgb::BLACK) || at(ps, 77, 2) != Ok(Rgb::BLACK)
        || at(ps, 78, 3) != Ok(Rgb::BLACK)
    {
        return Err(line!());
    }
    let active_color = ps.query_nearest_color(0, query(HWND_DESKTOP, -23, 0)).map_err(|_| line!())?;
    let inactive_color = ps.query_nearest_color(0, query(HWND_DESKTOP, -22, 0)).map_err(|_| line!())?;
    let active = draw(thread, Some(ps), Some(&rect), -1, -1, 0, -2, DB_DLGBORDER | DB_INTERIOR) == 1
        && at(ps, 80, 5) == Ok(active_color) && at(ps, 81, 7) == Ok(Rgb::WHITE);
    let inactive = draw(thread, Some(ps), Some(&rect), -1, -1, 0, -1, DB_DLGBORDER | DB_PATINVERT | DB_INTERIOR) == 1
        && at(ps, 80, 5) == Ok(inactive_color) && at(ps, 81, 7) == Ok(Rgb::BLACK);
    if !active || !inactive || ps.position() != position || ps.pattern() != 17 || ps.mix() != MixMode::Xor
        || (ps.foreground(), ps.background()) != (-2, -1)
        || draw(thread, Some(ps), Some(&rect), 1, 1, -2, -1, 0x8000) != 0
        || last_error(thread, thread.anchor()) != 0x0008_1019
        || draw(thread, Some(ps), Some(&rect), -1, 1, -2, -1, DB_PATCOPY) != 0
        || last_error(thread, thread.anchor()) != 0x0008_2068
    {
        return Err(line!());
    }
    Ok(())
}

#[inline(never)]
fn check_draw_text(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &Thread<'_>,
    ps: &mut dcpu32_gpi::Gpi<'_>,
) -> Result<(), u32> {
    use dcpu32_gpi::{Gpi, MixMode, Point, Rect, Rgb};
    use dcpu32_win_user::pmwin::{DT_CENTER, DT_ERASERECT, DT_HALFTONE, DT_MNEMONIC,
        DT_QUERYEXTENT, DT_TEXTATTRS, DT_VCENTER, DT_WORDBREAK};

    let draw: unsafe extern "C" fn(
        &Thread<'_>, Option<&mut Gpi<'_>>, i32, *const u8, Option<&mut RectL>, i32, i32, u32,
    ) -> i32 = unsafe { core::mem::transmute(entry(267, b"WINDRAWTEXT")?) };
    let last_error: extern "C" fn(&Thread<'_>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(243, b"WINGETLASTERROR")?) };
    let query: extern "C" fn(u32, i32, i32) -> i32 =
        unsafe { core::mem::transmute(entry(152, b"WINQUERYSYSCOLOR")?) };
    let run = |ps: &mut Gpi<'_>, text: &[u8], rect: &mut RectL, flags| {
        unsafe { draw(thread, Some(ps), -1, text.as_ptr(), Some(rect), -2, -1, flags) }
    };
    let mut bounds = RectL::new(0, 0, 40, 20);
    if run(ps, b"AB\0", &mut bounds, DT_QUERYEXTENT | DT_CENTER | DT_VCENTER) != 2
        || bounds != RectL::new(12, 3, 28, 17)
    {
        return Err(line!());
    }
    let mut bounds = RectL::new(0, 0, 10, 20);
    if run(ps, b"one   two\0", &mut bounds, DT_QUERYEXTENT | DT_WORDBREAK) != 6
        || bounds != RectL::new(0, 6, 24, 20)
    {
        return Err(line!());
    }
    let mut bounds = RectL::new(0, 0, 40, 20);
    if run(ps, b"~A~~B\rZ\0", &mut bounds, DT_QUERYEXTENT | DT_MNEMONIC) != 6
        || bounds != RectL::new(0, 6, 40, 20)
    {
        return Err(line!());
    }

    ps.set_mix(MixMode::Overwrite).map_err(|_| line!())?;
    ps.set_attrs(2, 1, 0, &(-2i32).to_le_bytes()).map_err(|_| line!())?;
    ps.fill_device_rectangle(Rect::new(60, 2, 92, 23), -1).map_err(|_| line!())?;
    let mut rect = RectL::new(60, 2, 68, 16);
    let saved = rect;
    let position = ps.position();
    let attrs = ps.formatted_text_colors();
    let mut empty_clip = RectL::new(60, 2, 68, 2);
    if run(ps, b"HH\0", &mut rect, 0) != 2 || rect != saved
        || run(ps, b"HH\0", &mut empty_clip, 0) != 2
        || ps.position() != position || ps.formatted_text_colors() != attrs
    {
        return Err(line!());
    }
    let mut half = RectL::new(76, 2, 84, 16);
    if run(ps, b"H\0", &mut half, DT_TEXTATTRS | DT_HALFTONE) != 1 {
        return Err(line!());
    }
    // Both pels are part of the upper left stroke of the Hercules 'H'.
    for (x, expected) in [(61, Rgb::WHITE), (62, Rgb::WHITE), (69, Rgb::BLACK),
        (77, Rgb::BLACK), (78, Rgb::WHITE)]
    {
        if ps.pel_at(Point::new(x, 13)) != Ok(expected) { return Err(line!()); }
    }
    let mut erased = RectL::new(60, 17, 64, 22);
    let blank = ps.query_nearest_color(0, query(HWND_DESKTOP, -20, 0)).map_err(|_| line!())?;
    if run(ps, b"\0", &mut erased, DT_ERASERECT) != 0
        || ps.pel_at(Point::new(63, 21)) != Ok(blank)
        || run(ps, b"A\0", &mut rect, 4) != 0 || last_error(thread, thread.anchor()) != 0x0008_1019
    {
        return Err(line!());
    }
    Ok(())
}

#[inline(never)]
fn check_application_menu_bitmaps(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>,
    menu: u32, original_height: i32,
) -> Result<(), u32> {
    use dcpu32_gpi::{bitmap::{delete_bitmap, Bitmap, BitmapInfo}, Rgb};
    use dcpu32_win_user::pmwin::{
        MenuItemInfo, MIS_BITMAP, MM_DELETEITEM, MM_INSERTITEM, MM_QUERYITEM, MM_SETITEM, MM_SETITEMHANDLE,
    };

    let send_window: SendWindow = unsafe { core::mem::transmute(entry(61, b"WINSENDMSG")?) };
    let post_window: PostWindow = unsafe { core::mem::transmute(entry(69, b"WINPOSTMSG")?) };
    let dispatch: extern "C" fn(&mut Thread<'_>, u32, Option<&Message>) -> usize =
        unsafe { core::mem::transmute(entry(68, b"WINDISPATCHMSG")?) };
    let position: extern "C" fn(&Thread<'_>, u32, Option<&mut WindowPos>) -> u32 =
        unsafe { core::mem::transmute(entry(10, b"WINQUERYWINDOWPOS")?) };
    let send = |thread: &mut Thread<'_>, id, first, second| send_window(thread, menu, id as u16, first, second);

    let mut palette = [Rgb::BLACK; 16];
    palette[1] = Rgb::WHITE;
    let mut first_pixels = [0; 96];
    first_pixels[0] = 0x10;
    let mut second_pixels = [0; 112];
    second_pixels[0] = 0x01;
    let make = |height, pixels| Bitmap::new(BitmapInfo { width: 2, height, bits: 4 }, &palette, pixels);
    let mut first = Some(make(24, &first_pixels).map_err(|_| line!())?);
    let mut second = Some(make(28, &second_pixels).map_err(|_| line!())?);
    let first_handle = core::ptr::from_ref(first.as_ref().unwrap()) as u32;
    let second_handle = core::ptr::from_ref(second.as_ref().unwrap()) as u32;
    let mut item = MenuItemInfo { position: -1, style: MIS_BITMAP, id: 471, handle: first_handle, ..MenuItemInfo::default() };
    if send(thread, MM_INSERTITEM, core::ptr::from_ref(&item) as usize, 0) != 1
        || send(thread, MM_QUERYITEM, 471, core::ptr::from_mut(&mut item) as usize) != 1
        || (item.position, item.handle) != (1, first_handle)
    {
        return Err(line!());
    }

    delete_bitmap(&mut first).map_err(|_| line!())?;
    item.attributes = 0x2000;
    if send(thread, MM_SETITEM, 0, core::ptr::from_ref(&item) as usize) != 1 {
        return Err(line!());
    }
    check_application_menu_pels(entry, thread, menu, 24, [Rgb::WHITE, Rgb::BLACK])?;

    let message = Message { window: menu, id: MM_SETITEMHANDLE, param1: 471, param2: second_handle, ..Message::default() };
    let anchor = thread.anchor();
    if post_window(thread, menu, MM_SETITEMHANDLE as u16, 471, second_handle) != 0
        || dispatch(thread, anchor, Some(&message)) != 0
        || send(thread, MM_QUERYITEM, 471, core::ptr::from_mut(&mut item) as usize) != 1
        || item.handle != first_handle
    {
        return Err(line!());
    }

    item.handle = second_handle;
    if send(thread, MM_SETITEM, 0, core::ptr::from_ref(&item) as usize) != 1 {
        return Err(line!());
    }
    delete_bitmap(&mut second).map_err(|_| line!())?;
    check_application_menu_pels(entry, thread, menu, 28, [Rgb::BLACK, Rgb::WHITE])?;

    let mut third_pixels = [0; 104];
    third_pixels[0] = 0x11;
    let mut third = Some(make(26, &third_pixels).map_err(|_| line!())?);
    let third_handle = core::ptr::from_ref(third.as_ref().unwrap()) as usize;
    if send(thread, MM_SETITEMHANDLE, 471, third_handle) != 1 {
        return Err(line!());
    }
    delete_bitmap(&mut third).map_err(|_| line!())?;
    check_application_menu_pels(entry, thread, menu, 26, [Rgb::WHITE, Rgb::WHITE])?;

    let mut bar = WindowPos::default();
    if send(thread, MM_SETITEMHANDLE, 471, 0) != 1
        || position(thread, menu, Some(&mut bar)) != 1 || bar.height != original_height
        || send(thread, MM_DELETEITEM, 471, 0) != 1
    {
        return Err(line!());
    }
    Ok(())
}

#[inline(never)]
fn check_application_menu_pels(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>,
    menu: u32, height: i32, expected: [dcpu32_gpi::Rgb; 2],
) -> Result<(), u32> {
    use dcpu32_gpi::{device::CachedWindowPs, Point};
    let position: extern "C" fn(&Thread<'_>, u32, Option<&mut WindowPos>) -> u32 =
        unsafe { core::mem::transmute(entry(10, b"WINQUERYWINDOWPOS")?) };
    let send: SendWindow = unsafe { core::mem::transmute(entry(61, b"WINSENDMSG")?) };
    let get: extern "C" fn(u32, u32, u32, Option<&mut CachedWindowPs<'_>>) -> *mut () =
        unsafe { core::mem::transmute(entry(279, b"WINGETCLIPPS")?) };
    let release: extern "C" fn(*const (), Option<&mut CachedWindowPs<'_>>) -> u32 =
        unsafe { core::mem::transmute(entry(44, b"WINRELEASEPS")?) };
    let mut bar = WindowPos::default();
    if position(thread, menu, Some(&mut bar)) != 1 || bar.height != height + 2 {
        return Err(line!());
    }
    send(thread, menu, WM_PAINT as u16, 0, 0);
    let mut slot = cached_ps_storage();
    let hps = get(menu, 0, 0, Some(&mut slot));
    if hps.is_null() { return Err(line!()); }
    let ps = slot.presentation().ok_or(line!())?;
    let bottom = bar.height / 2 - height / 2;
    let actual = [20, 21].map(|x| ps.pel_at(Point::new(x, bottom)));
    if release(hps, Some(&mut slot)) != 1 || actual != expected.map(Ok) {
        return Err(line!());
    }
    Ok(())
}

#[inline(never)]
fn check_system_bitmap(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, ps: &mut dcpu32_gpi::Gpi<'_>,
) -> Result<(), u32> {
    use dcpu32_gpi::{bitmap::{delete_bitmap, Bitmap, BitmapInfo, LoadBitmap}, Gpi, Point, Rgb};
    use dcpu32_win_user::{pmwin::{DBM_NORMAL, DESKTOP_WINDOW, SBMP_CHECKBOXES, SBMP_MENUCHECK}, Point as PmPoint};

    let get: extern "C" fn(u32, u16, &mut LoadBitmap<'_, '_>) -> u32 =
        unsafe { core::mem::transmute(entry(97, b"WINGETSYSBITMAP")?) };
    let draw: unsafe extern "C" fn(
        Option<&mut Gpi<'_>>, Option<&Bitmap<'_>>, Option<&RectL>, *const PmPoint, i32, i32, u32,
    ) -> u32 = unsafe { core::mem::transmute(entry(268, b"WINDRAWBITMAP")?) };
    let mut pixels = [0; 64];
    let mut palette = [Rgb::BLACK; 2];
    let mut bitmap = None;
    let mut output = LoadBitmap { storage: Some((&mut pixels, &mut palette)), slot: &mut bitmap };
    if get(0, SBMP_MENUCHECK, &mut output) != 0
        || get(HWND_DESKTOP, 14, &mut output) != 0
        || get(HWND_DESKTOP, SBMP_CHECKBOXES, &mut output) != 0
        || output.storage.is_none() || output.slot.is_some()
        || get(DESKTOP_WINDOW, SBMP_MENUCHECK, &mut output) != 1
        || output.storage.is_some()
    {
        return Err(line!());
    }
    let bit = bitmap.as_ref().ok_or(line!())?;
    let destination = PmPoint { x: 60, y: 2 };
    if bit.parameters() != (BitmapInfo { width: 16, height: 16, bits: 1 })
        || unsafe { draw(Some(ps), Some(bit), None, &destination, -1, -2, DBM_NORMAL) } != 1
        || ps.pel_at(Point::new(64, 11)) != Ok(Rgb::BLACK)
        || ps.pel_at(Point::new(60, 2)) != Ok(Rgb::WHITE)
    {
        return Err(line!());
    }
    delete_bitmap(&mut bitmap).map_err(|_| line!())
}

#[inline(never)]
fn check_load_bitmap(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &Thread<'_>,
    ps: &mut dcpu32_gpi::Gpi<'_>, fd: i32,
) -> Result<(), u32> {
    use dcpu32_gpi::{bitmap::{Bitmap, BitmapInfo, LoadBitmap}, Gpi, Point, Rgb};
    use dcpu32_user::{lseek, SEEK_CUR};
    use dcpu32_win_user::{pmwin::DBM_NORMAL, Point as PmPoint};

    let load: extern "C" fn(&Thread<'_>, Option<&Gpi<'_>>, i32, u16, i32, i32, &mut LoadBitmap<'_, '_>) -> u32 =
        unsafe { core::mem::transmute(entry(156, b"GPILOADBITMAP")?) };
    let last_error: extern "C" fn(&Thread<'_>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(243, b"WINGETLASTERROR")?) };
    let draw: unsafe extern "C" fn(
        Option<&mut Gpi<'_>>, Option<&Bitmap<'_>>, Option<&RectL>, *const PmPoint, i32, i32, u32,
    ) -> u32 = unsafe { core::mem::transmute(entry(268, b"WINDRAWBITMAP")?) };
    let offset = lseek(fd, 0, SEEK_CUR).map_err(|_| line!())?;
    let mut pixels = [0; 16];
    let mut palette = [Rgb::BLACK; 16];
    let mut bitmap = None;
    let mut record = LoadBitmap { storage: Some((&mut pixels, &mut palette)), slot: &mut bitmap };
    if load(thread, Some(ps), fd, 1, -1, 0, &mut record) != 0
        || last_error(thread, thread.anchor()) != 0x0008_2048
        || load(thread, Some(ps), fd, 999, 0, 0, &mut record) != 0
        || last_error(thread, thread.anchor()) != 0x0008_200a
        || load(thread, Some(ps), fd, 1, 0, 0, &mut record) != 0
        || record.slot.is_some() || record.storage.is_none()
        || load(thread, Some(ps), fd, 1, 16, 1, &mut record) != 1
        || record.storage.is_some() || lseek(fd, 0, SEEK_CUR) != Ok(offset)
    {
        return Err(line!());
    }

    let bitmap = bitmap.as_ref().ok_or(line!())?;
    let dest = PmPoint { x: 40, y: 4 };
    if bitmap.parameters() != (BitmapInfo { width: 16, height: 1, bits: 4 })
        || unsafe { draw(Some(ps), Some(bitmap), None, &dest, 0, 0, DBM_NORMAL) } != 1
        || ps.pel_at(Point::new(40, 4)) != Ok(Rgb::WHITE)
        || ps.pel_at(Point::new(41, 4)) != Ok(Rgb::WHITE)
        || ps.pel_at(Point::new(42, 4)) != Ok(Rgb::BLACK)
        || ps.pel_at(Point::new(43, 4)) != Ok(Rgb::BLACK)
    {
        return Err(line!());
    }
    Ok(())
}

#[inline(never)]
fn check_draw_bitmap(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, ps: &mut dcpu32_gpi::Gpi<'_>,
) -> Result<(), u32> {
    use dcpu32_gpi::{bitmap::{Bitmap, BitmapInfo}, Gpi, Point, Rect, Rgb};
    use dcpu32_win_user::Point as PmPoint;
    use dcpu32_win_user::pmwin::{DBM_HALFTONE, DBM_IMAGEATTRS, DBM_INVERT, DBM_NORMAL, DBM_STRETCH};

    let draw: unsafe extern "C" fn(
        Option<&mut Gpi<'_>>, Option<&Bitmap<'_>>, Option<&RectL>, *const PmPoint, i32, i32, u32,
    ) -> u32 = unsafe { core::mem::transmute(entry(268, b"WINDRAWBITMAP")?) };
    let bitmap = Bitmap::new(BitmapInfo { width: 2, height: 2, bits: 1 }, &[],
        &[0x80, 0, 0, 0, 0x40, 0, 0, 0]).map_err(|_| line!())?;
    let at = PmPoint { x: 25, y: 3 };
    let dest = RectL::new(30, 3, 34, 7);
    let source = RectL::new(0, 1, 2, 2);
    let saved_position = Point::new(8, 8);
    ps.set_position(saved_position).map_err(|_| line!())?;
    ps.set_foreground(-1).map_err(|_| line!())?;
    ps.set_background(-2).map_err(|_| line!())?;
    let sample = |ps: &Gpi<'_>, x, y| ps.pel_at(Point::new(x, y));
    if unsafe { draw(Some(ps), Some(&bitmap), None, &at, -2, -1, DBM_NORMAL) } != 1
        || sample(ps, 25, 3) != Ok(Rgb::WHITE) || sample(ps, 26, 3) != Ok(Rgb::BLACK)
        || sample(ps, 25, 4) != Ok(Rgb::BLACK) || sample(ps, 26, 4) != Ok(Rgb::WHITE)
    {
        return Err(line!());
    }

    let flags = DBM_STRETCH | DBM_IMAGEATTRS | DBM_INVERT;
    if unsafe { draw(Some(ps), Some(&bitmap), Some(&source), core::ptr::from_ref(&dest).cast(), 0, 0, flags) } != 1
        || sample(ps, 30, 3) != Ok(Rgb::BLACK) || sample(ps, 31, 6) != Ok(Rgb::BLACK)
        || sample(ps, 32, 3) != Ok(Rgb::WHITE) || sample(ps, 33, 6) != Ok(Rgb::WHITE)
    {
        return Err(line!());
    }

    let clip = ps.clip();
    ps.reset_clip(Rect::new(24, 2, 30, 4)).map_err(|_| line!())?;
    let halftone = unsafe { draw(Some(ps), Some(&bitmap), None, &at, -2, -1, DBM_HALFTONE) };
    ps.reset_clip(clip).map_err(|_| line!())?;
    if halftone != 1
        || sample(ps, 26, 3) != Ok(Rgb::WHITE) || sample(ps, 25, 4) != Ok(Rgb::BLACK)
        || unsafe { draw(Some(ps), Some(&bitmap), None, &at, -1, -2, 0x10) } != 0
        || unsafe { draw(Some(ps), Some(&bitmap), None, core::ptr::null(), -1, -2, 0) } != 0
        || ps.position() != saved_position || (ps.foreground(), ps.background()) != (-1, -2)
    {
        return Err(line!());
    }
    Ok(())
}

#[inline(never)]
fn check_menu_paint(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>,
    frame: u32, menu: u32,
) -> Result<(), u32> {
    use dcpu32_gpi::device::CachedWindowPs;
    use dcpu32_win_user::pmwin::SWP_SHOW;

    let set: extern "C" fn(&mut Thread<'_>, &WindowPos) -> u32 =
        unsafe { core::mem::transmute(entry(8, b"WINSETWINDOWPOS")?) };
    let position: extern "C" fn(&Thread<'_>, u32, Option<&mut WindowPos>) -> u32 =
        unsafe { core::mem::transmute(entry(10, b"WINQUERYWINDOWPOS")?) };
    let send: SendWindow = unsafe { core::mem::transmute(entry(61, b"WINSENDMSG")?) };
    let invalidate: extern "C" fn(&mut Thread<'_>, u32, Option<&RectL>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(47, b"WININVALIDATERECT")?) };
    let get: extern "C" fn(u32, u32, u32, Option<&mut CachedWindowPs<'_>>) -> *mut () =
        unsafe { core::mem::transmute(entry(279, b"WINGETCLIPPS")?) };
    let release: extern "C" fn(*const (), Option<&mut CachedWindowPs<'_>>) -> u32 =
        unsafe { core::mem::transmute(entry(44, b"WINRELEASEPS")?) };

    let mut slot = cached_ps_storage();
    let mut single_row = 0;
    for (width, rows) in [(96, 1), (18, 2)] {
        let frame_pos = WindowPos {
            flags: SWP_MOVE | SWP_SIZE | SWP_SHOW | SWP_ZORDER | SWP_NOADJUST,
            window: frame, x: 400, y: 25, width, height: 80, behind: HWND_TOP, ..WindowPos::default()
        };
        let mut bar = WindowPos::default();
        if set(thread, &frame_pos) != 1 || position(thread, menu, Some(&mut bar)) != 1
            || bar.width != width || bar.height < 12
        {
            return Err(line!());
        }
        if rows == 1 { single_row = bar.height; }
        if bar.height != rows * single_row || invalidate(thread, menu, None, 0) != 1 {
            return Err(line!());
        }
        send(thread, menu, WM_PAINT as u16, 0, 0);
        let hps = get(menu, 0, 0, Some(&mut slot));
        if hps.is_null() { return Err(line!()); }
        let ps = slot.presentation().ok_or(line!())?;
        let bottom = bar.height - single_row;
        let background = ps.pel_at(dcpu32_gpi::Point::new(0, bottom + 2)).map_err(|_| line!())?;
        let text_pixels = (bottom..bar.height).any(|y| (4..12).any(|x| {
            ps.pel_at(dcpu32_gpi::Point::new(x, y)).is_ok_and(|color| color != background)
        }));
        if release(hps, Some(&mut slot)) != 1 || !text_pixels {
            return Err(line!());
        }
    }
    Ok(())
}

#[inline(never)]
fn check_owner_menu_paint(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>,
    hab: u32, frame: u32, menu: u32,
) -> Result<(), u32> {
    use dcpu32_gpi::{device::CachedWindowPs, Gpi, Point, Rect, Rgb};
    use dcpu32_win_user::pmwin::{MenuItemInfo, OwnerItem, MM_DELETEITEM, MM_INSERTITEM, MM_QUERYITEMCOUNT,
        MM_SETITEMATTR, WM_DRAWITEM, WM_MEASUREITEM};

    let set: extern "C" fn(&mut Thread<'_>, &WindowPos) -> u32 =
        unsafe { core::mem::transmute(entry(8, b"WINSETWINDOWPOS")?) };
    let position: extern "C" fn(&Thread<'_>, u32, Option<&mut WindowPos>) -> u32 =
        unsafe { core::mem::transmute(entry(10, b"WINQUERYWINDOWPOS")?) };
    let send: SendWindow = unsafe { core::mem::transmute(entry(61, b"WINSENDMSG")?) };
    let dispatch: extern "C" fn(&mut Thread<'_>, u32, Option<&Message>) -> usize =
        unsafe { core::mem::transmute(entry(68, b"WINDISPATCHMSG")?) };
    let subclass: extern "C" fn(u32, Option<WindowProc>) -> Option<WindowProc> =
        unsafe { core::mem::transmute(entry(37, b"WINSUBCLASSWINDOW")?) };
    let invalidate: extern "C" fn(&mut Thread<'_>, u32, Option<&RectL>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(47, b"WININVALIDATERECT")?) };
    let get: extern "C" fn(u32, u32, u32, Option<&mut CachedWindowPs<'_>>) -> *mut () =
        unsafe { core::mem::transmute(entry(279, b"WINGETCLIPPS")?) };
    let release: extern "C" fn(*const (), Option<&mut CachedWindowPs<'_>>) -> u32 =
        unsafe { core::mem::transmute(entry(44, b"WINRELEASEPS")?) };

    static FRAME_PROC: AtomicUsize = AtomicUsize::new(0);
    static SEND: AtomicUsize = AtomicUsize::new(0);
    static MENU: AtomicU32 = AtomicU32::new(0);
    static MEASURED: AtomicU32 = AtomicU32::new(0);
    static DRAWN: AtomicU32 = AtomicU32::new(0);
    static TRANSITION: AtomicU32 = AtomicU32::new(0);
    extern "C" fn owner(thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize) -> usize {
        if matches!(message, WM_DRAWITEM | WM_MEASUREITEM) {
            let Some(item) = (unsafe { (second as *mut OwnerItem).as_mut() }) else { return 0; };
            if first != 0x8005 || item.window != MENU.load(Relaxed)
                || item.id != 7 || item.handle != 0x4567 || item.presentation_space.is_null()
            {
                return 0;
            }
            let send: SendWindow = unsafe { core::mem::transmute(SEND.load(Relaxed)) };
            if send(thread, item.window, MM_QUERYITEMCOUNT as u16, 0, 0) != 3 { return 0; }
            if message == WM_MEASUREITEM {
                item.rect.right = 22;
                MEASURED.fetch_add(1, Relaxed);
                return 24;
            }
            if item.rect.right - item.rect.left != 30 || item.rect.top - item.rect.bottom != 24 {
                return 0;
            }
            let ps = unsafe { &mut *item.presentation_space.cast::<Gpi<'_>>() };
            if ps.fill_device_rectangle(Rect::new(0, 0, 96, 80), -18).is_err() { return 0; }
            TRANSITION.store((u32::from(item.old_state) << 16) | u32::from(item.state), Relaxed);
            DRAWN.fetch_add(1, Relaxed);
            return 1;
        }
        let previous: WindowProc = unsafe { core::mem::transmute(FRAME_PROC.load(Relaxed)) };
        previous(thread, hwnd, message, first, second)
    }

    if set(thread, &WindowPos { flags: SWP_SIZE | SWP_NOADJUST,
        window: frame, width: 96, height: 80, ..WindowPos::default() }) != 1
    {
        return Err(line!());
    }
    let previous = subclass(frame, Some(owner)).ok_or(line!())?;
    FRAME_PROC.store(previous as usize, Relaxed);
    SEND.store(send as usize, Relaxed);
    MENU.store(menu, Relaxed);
    MEASURED.store(0, Relaxed);
    DRAWN.store(0, Relaxed);
    TRANSITION.store(0, Relaxed);
    let item = MenuItemInfo { position: 0, style: 8, id: 7, handle: 0x4567, ..MenuItemInfo::default() };
    if send(thread, menu, MM_INSERTITEM as u16, core::ptr::from_ref(&item) as usize, 0) != 0
        || MEASURED.load(Relaxed) != 1
    {
        return Err(line!());
    }
    let mut bar = WindowPos::default();
    if position(thread, menu, Some(&mut bar)) != 1 || (bar.width, bar.height) != (96, 24)
        || invalidate(thread, menu, None, 0) != 1
    {
        return Err(line!());
    }
    send(thread, menu, WM_PAINT as u16, 0, 0);
    let before = DRAWN.load(Relaxed);
    if before == 0 { return Err(line!()); }
    let outside = Message { window: frame, id: WM_DRAWITEM, param1: 0x8005, param2: 1, ..Message::default() };
    if dispatch(thread, hab, Some(&outside)) != 0 || DRAWN.load(Relaxed) != before {
        return Err(line!());
    }
    let mut slot = cached_ps_storage();
    let hps = get(menu, 0, 0, Some(&mut slot));
    let ps = slot.presentation().ok_or(line!())?;
    if hps.is_null() || ps.pel_at(Point::new(2, 2)) != Ok(Rgb::BLACK)
        || ps.pel_at(Point::new(31, 2)) != Ok(Rgb::WHITE) || release(hps, Some(&mut slot)) != 1
    {
        return Err(line!());
    }
    if send(thread, menu, MM_SETITEMATTR as u16, 7, 0x8000_8000) != 1 {
        return Err(line!());
    }
    send(thread, menu, WM_PAINT as u16, 0, 0);
    if DRAWN.load(Relaxed) <= before || TRANSITION.load(Relaxed) != 0x8000
        || send(thread, menu, MM_DELETEITEM as u16, 7, 0) != 2 || subclass(frame, Some(previous)).is_none()
    {
        return Err(line!());
    }
    Ok(())
}

#[inline(never)]
fn check_menu_tracking(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>,
    hab: u32, frame: u32, menu: u32, popup: u32,
) -> Result<(), u32> {
    use dcpu32_win_user::pmwin::{
        HK_HELP, HMQ_CURRENT, MM_ISITEMVALID, MM_QUERYSELITEMID, MM_SELECTITEM, MM_SETITEMATTR, MM_STARTMENUMODE, OBJECT_WINDOW, WM_CHAR,
        WM_COMMAND, WM_HELP, WM_INITMENU, WM_MENUSELECT,
    };

    let send: SendWindow = unsafe { core::mem::transmute(entry(61, b"WINSENDMSG")?) };
    let post: PostWindow = unsafe { core::mem::transmute(entry(69, b"WINPOSTMSG")?) };
    let get: GetMsg = unsafe { core::mem::transmute(entry(65, b"WINGETMSG")?) };
    let peek: PeekMsg = unsafe { core::mem::transmute(entry(66, b"WINPEEKMSG")?) };
    let dispatch: extern "C" fn(&mut Thread<'_>, u32, Option<&Message>) -> usize =
        unsafe { core::mem::transmute(entry(68, b"WINDISPATCHMSG")?) };
    let subclass: extern "C" fn(u32, Option<WindowProc>) -> Option<WindowProc> =
        unsafe { core::mem::transmute(entry(37, b"WINSUBCLASSWINDOW")?) };
    let focus: extern "C" fn(&mut Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(77, b"WINSETFOCUS")?) };
    let query_focus: extern "C" fn(&Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(78, b"WINQUERYFOCUS")?) };
    let capture: extern "C" fn(&Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(76, b"WINQUERYCAPTURE")?) };
    let relation: extern "C" fn(&Thread<'_>, u32, u16, u32) -> u32 =
        unsafe { core::mem::transmute(entry(25, b"WINQUERYWINDOW")?) };
    let visible: extern "C" fn(&Thread<'_>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(15, b"WINISWINDOWVISIBLE")?) };
    let position: extern "C" fn(&Thread<'_>, u32, Option<&mut WindowPos>) -> u32 =
        unsafe { core::mem::transmute(entry(10, b"WINQUERYWINDOWPOS")?) };
    let map: unsafe extern "C" fn(&Thread<'_>, u32, u32, *mut Point, i32) -> u32 =
        unsafe { core::mem::transmute(entry(36, b"WINMAPWINDOWPOINTS")?) };
    let set_help: HelpHookEntry = unsafe { core::mem::transmute(entry(109, b"WINSETHOOK")?) };
    let release_help: HelpHookEntry = unsafe { core::mem::transmute(entry(110, b"WINRELEASEHOOK")?) };

    static FRAME_PROC: AtomicUsize = AtomicUsize::new(0);
    static ALLOW: AtomicU32 = AtomicU32::new(0);
    static PROPOSED: AtomicU32 = AtomicU32::new(0);
    static MENU: AtomicU32 = AtomicU32::new(0);
    static POPUP: AtomicU32 = AtomicU32::new(0);
    static INIT_POPUP: AtomicU32 = AtomicU32::new(0);
    static SEND: AtomicUsize = AtomicUsize::new(0);
    extern "C" fn owner(thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize) -> usize {
        if message == WM_MENUSELECT {
            if first >> 16 != 0 { PROPOSED.store(first as u32 & 0xffff, Relaxed); }
            return ALLOW.load(Relaxed) as usize;
        }
        if message == WM_INITMENU && second as u32 == POPUP.load(Relaxed)
            && INIT_POPUP.fetch_add(1, Relaxed) == 0
        {
            let send: SendWindow = unsafe { core::mem::transmute(SEND.load(Relaxed)) };
            send(thread, MENU.load(Relaxed), MM_SELECTITEM as u16, 1, 1);
        }
        let previous: WindowProc = unsafe { core::mem::transmute(FRAME_PROC.load(Relaxed)) };
        previous(thread, hwnd, message, first, second)
    }

    let previous = subclass(frame, Some(owner)).ok_or(line!())?;
    FRAME_PROC.store(previous as usize, Relaxed);
    ALLOW.store(0, Relaxed);
    PROPOSED.store(0, Relaxed);
    MENU.store(menu, Relaxed);
    POPUP.store(popup, Relaxed);
    INIT_POPUP.store(0, Relaxed);
    SEND.store(send as usize, Relaxed);
    HELP_TRACE.store(0, Relaxed);
    let mut msg = Message::default();
    if focus(thread, HWND_DESKTOP, frame) != 1
        || set_help(thread, hab, HMQ_CURRENT, HK_HELP, Some(help_capture), 0) != 1
        || send(thread, frame, WM_HELP as u16, 0, 3) != 1 || HELP_TRACE.load(Relaxed) != 4
        || send(thread, popup, MM_SETITEMATTR as u16, 100, 0xc000) != 1
        || post(thread, menu, MM_STARTMENUMODE as u16, 0, 0) != 1
        || peek(thread, hab, Some(&mut msg), menu, MM_STARTMENUMODE as u16, MM_STARTMENUMODE as u16, PM_REMOVE) != 1
        || dispatch(thread, hab, Some(&msg)) != 1
        || query_focus(thread, HWND_DESKTOP, 0) != menu || capture(thread, HWND_DESKTOP, 0) != menu
        || send(thread, menu, MM_QUERYSELITEMID as u16, 0, 0) != 1
    {
        return Err(line!());
    }
    let command = |thread: &mut Thread<'_>, msg: &mut Message| {
        peek(thread, hab, Some(msg), frame, WM_COMMAND as u16, WM_COMMAND as u16, PM_REMOVE)
    };
    write_all(1, b"native PMWIN menu down key\n").map_err(|_| line!())?;
    if get(thread, hab, Some(&mut msg), menu, WM_CHAR as u16, WM_CHAR as u16) != 1
        || msg.param2 >> 16 != 0x18 || dispatch(thread, hab, Some(&msg)) != 1 || visible(thread, popup) != 1
        || INIT_POPUP.load(Relaxed) != 1
        || send(thread, popup, MM_QUERYSELITEMID as u16, 0, 0) != 100
        || send(thread, menu, MM_SETITEMATTR as u16, 1, 0x4000_4000) != 1
        || send(thread, menu, MM_ISITEMVALID as u16, 0x10064, 0) != 1
        || send(thread, menu, MM_SETITEMATTR as u16, 1, 0x4000) != 1
        || send(thread, menu, WM_CHAR as u16, 2, 0x08_0000) != 1
        || PROPOSED.load(Relaxed) != 100 || command(thread, &mut msg) != 0 || visible(thread, popup) != 1
    {
        return Err(line!());
    }
    peek(thread, hab, Some(&mut msg), menu, WM_CHAR as u16, WM_CHAR as u16, PM_REMOVE);
    write_all(1, b"native PMWIN menu help key\n").map_err(|_| line!())?;
    if get(thread, hab, Some(&mut msg), menu, WM_CHAR as u16, WM_CHAR as u16) != 1
        || msg.id != WM_HELP || dispatch(thread, hab, Some(&msg)) != 1 || HELP_TRACE.load(Relaxed) != 12
        || release_help(thread, hab, HMQ_CURRENT, HK_HELP, Some(help_capture), 0) != 1
    {
        return Err(line!());
    }
    ALLOW.store(1, Relaxed);
    if send(thread, menu, WM_CHAR as u16, 2, 0x08_0000) != 1 || command(thread, &mut msg) != 1
        || (msg.param1, msg.param2) != (100, 2) || visible(thread, popup) != 0
        || relation(thread, popup, QW_PARENT, 0) != OBJECT_WINDOW
        || query_focus(thread, HWND_DESKTOP, 0) != frame || capture(thread, HWND_DESKTOP, 0) != 0
    {
        return Err(line!());
    }

    let mut bar = WindowPos::default();
    let mut popup_pos = WindowPos::default();
    let params = |p: Point| usize::from(p.x as u16) | (usize::from(p.y as u16) << 16);
    if position(thread, menu, Some(&mut bar)) != 1
        || send(thread, menu, 0x71, params(Point::new(5, bar.height - 2)), 0) != 1
        || visible(thread, popup) != 1 || position(thread, popup, Some(&mut popup_pos)) != 1
    {
        return Err(line!());
    }
    let mut target = Point::new(2, popup_pos.height / 2);
    if unsafe { map(thread, popup, menu, &mut target, 1) } != 1
        || send(thread, menu, 0x70, params(target), 0) != 1 || command(thread, &mut msg) != 0
        || send(thread, menu, 0x72, params(target), 0) != 1 || command(thread, &mut msg) != 1
        || (msg.param1, msg.param2) != (100, 0x10002) || visible(thread, popup) != 0
        || capture(thread, HWND_DESKTOP, 0) != 0
    {
        return Err(line!());
    }
    if send(thread, frame, WM_CHAR as u16, 2, 0x29_0000) != 1
        || send(thread, menu, WM_CHAR as u16, 2, 0x18_0000) != 1 || visible(thread, popup) != 1
        || send(thread, menu, WM_CHAR as u16, 2, 0x0f_0000) != 1 || visible(thread, popup) != 0
        || capture(thread, HWND_DESKTOP, 0) != menu
        || send(thread, menu, WM_CHAR as u16, 2, 0x0f_0000) != 1
        || capture(thread, HWND_DESKTOP, 0) != 0 || query_focus(thread, HWND_DESKTOP, 0) != frame
        || command(thread, &mut msg) != 0 || subclass(frame, Some(previous)).is_none()
    {
        return Err(line!());
    }
    Ok(())
}

#[inline(never)]
fn check_menu_edits(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>,
    hab: u32, menu: u32, child: u32,
) -> Result<(), u32> {
    use dcpu32_win_user::pmwin::{
        MenuItemInfo, MM_DELETEITEM, MM_INSERTITEM, MM_ISITEMVALID, MM_QUERYITEM, MM_QUERYITEMATTR, MM_QUERYITEMCOUNT,
        MM_QUERYITEMTEXT, MM_REMOVEITEM, MM_SETITEM, MM_SETITEMATTR, MM_SETITEMHANDLE, MM_SETITEMTEXT,
        WC_MENU,
    };

    let send_window: SendWindow = unsafe { core::mem::transmute(entry(61, b"WINSENDMSG")?) };
    let standard: WindowProc = unsafe { core::mem::transmute(entry(185, b"MUWNDPROC")?) };
    let send = |thread: &mut Thread<'_>, window, msg, first, second| {
        send_window(thread, window, msg as u16, first, second)
    };
    let relation: extern "C" fn(&Thread<'_>, u32, u16, u32) -> u32 =
        unsafe { core::mem::transmute(entry(25, b"WINQUERYWINDOW")?) };
    let exists: extern "C" fn(&Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(21, b"WINISWINDOW")?) };
    let create: CreateHwnd = unsafe { core::mem::transmute(entry(6, b"WINCREATEWINDOW")?) };

    let mut definition = MenuItemInfo { position: -1, style: 1, id: 7, ..MenuItemInfo::default() };
    let label = c"~New".as_ptr() as usize;
    let definition_pointer = core::ptr::from_ref(&definition) as usize;
    if standard(thread, menu, MM_QUERYITEMCOUNT, 0, 0) != 2
        || standard(thread, menu, MM_ISITEMVALID, 0x10064, 0) != 0
        || standard(thread, menu, MM_INSERTITEM, definition_pointer, label) != 2
        || send(thread, menu, MM_INSERTITEM, definition_pointer, label) != 3
        || send(thread, menu, MM_SETITEMTEXT, 7, c"Changed".as_ptr() as usize) != 1
        || send(thread, menu, MM_SETITEMHANDLE, 7, 0x4444) != 1
        || send(thread, menu, MM_SETITEMATTR, 0x10064, 0x2000_6000) != 1
        || send(thread, menu, MM_QUERYITEMATTR, 0x10064, 0xf000) != 0xb000
        || standard(thread, menu, MM_ISITEMVALID, 0x10064, 0) != 1
        || standard(thread, menu, MM_ISITEMVALID, 100, 0) != 0
        || standard(thread, menu, MM_ISITEMVALID, 999, 1) != 0
        || standard(thread, menu, MM_SETITEMATTR, 1, 0x4000_4000) != 1
        || send(thread, menu, MM_ISITEMVALID, 0x10064, 0) != 0
        || send(thread, child, MM_ISITEMVALID, 100, 0) != 0
        || send(thread, menu, MM_SETITEMATTR, 1, 0x4000) != 1
    {
        return Err(line!());
    }

    let mut info = MenuItemInfo::default();
    let mut text = [0xffu8; 8];
    if send(thread, menu, MM_QUERYITEM, 7, core::ptr::from_mut(&mut info) as usize) != 1
        || (info.position, info.handle) != (2, 0x4444)
        || send(thread, menu, MM_QUERYITEMTEXT, 0x80007, text.as_mut_ptr() as usize) != 7
        || &text != b"Changed\0"
    {
        return Err(line!());
    }
    definition.position = 0;
    definition.handle = 0x1234;
    if send(thread, menu, MM_SETITEM, 0, core::ptr::from_ref(&definition) as usize) != 1
        || send(thread, menu, MM_QUERYITEM, 7, core::ptr::from_mut(&mut info) as usize) != 1
        || (info.position, info.handle) != (2, 0x1234)
        || send(thread, menu, MM_REMOVEITEM, 7, 0) != 3
        || send(thread, menu, MM_DELETEITEM, 7, 0) != 2
        || send(thread, menu, MM_DELETEITEM, 7, 0) != 2
    {
        return Err(line!());
    }

    let other = unsafe { create(thread, &CreateWindow {
        parent: HWND_OBJECT, owner: 0, class: WC_MENU as usize as *const u8,
        text: core::ptr::null(), style: 0, x: 0, y: 0, width: 0, height: 0, behind: HWND_TOP, id: 0,
        control: core::ptr::null(), presentation: core::ptr::null(),
    }) };
    let submenu = |hwnd, id| MenuItemInfo {
        position: -1, style: 0x11, id, submenu: hwnd, ..MenuItemInfo::default()
    };
    if other == 0 || send(thread, menu, MM_REMOVEITEM, 1, 0) != 1
        || exists(thread, hab, child) != 1 || relation(thread, child, QW_OWNER, 0) != 0
        || send(thread, child, MM_INSERTITEM, core::ptr::from_ref(&submenu(other, 8)) as usize, label) != 1
        || send(thread, other, MM_INSERTITEM, core::ptr::from_ref(&submenu(child, 9)) as usize, label) != usize::from(u16::MAX)
        || send(thread, menu, MM_INSERTITEM, core::ptr::from_ref(&submenu(child, 1)) as usize, label) != 1
        || relation(thread, child, QW_OWNER, 0) != menu
        || send(thread, menu, MM_DELETEITEM, 0x10008, 0) != 1 || exists(thread, hab, other) != 0
        || send(thread, menu, MM_DELETEITEM, 0x10064, 0) != 0
        || send(thread, menu, MM_QUERYITEMCOUNT, 0, 0) != 2
    {
        return Err(line!());
    }
    Ok(())
}

static DIALOG_TRACE: AtomicU32 = AtomicU32::new(0);
static DIALOG_ROOT: AtomicU32 = AtomicU32::new(0);
static DIALOG_FOCUS: AtomicU32 = AtomicU32::new(0);
static MODAL_OWNER: AtomicU32 = AtomicU32::new(0);
static MODAL_OWNER_DISABLED: AtomicU32 = AtomicU32::new(0);
static MODAL_UNRELATED: AtomicU32 = AtomicU32::new(0);
static MODAL_DEFAULT: AtomicUsize = AtomicUsize::new(0);
static MODAL_DISMISS: AtomicUsize = AtomicUsize::new(0);
static MODAL_IS_ENABLED: AtomicUsize = AtomicUsize::new(0);

type DismissDialog = extern "C" fn(&mut Thread<'_>, u32, u16) -> u32;
type CreateDialog = unsafe extern "C" fn(&mut Thread<'_>, u32, u32, Option<WindowProc>, *const u8, usize, usize) -> u32;

extern "C" fn dialog_probe_proc(_thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize) -> usize {
    use dcpu32_win_user::pmwin::{WM_CHAR, WM_INITDLG, WM_SUBSTITUTESTRING};

    match message {
        WM_SUBSTITUTESTRING if first == 0 && second == 0 => {
            DIALOG_ROOT.store(hwnd, Relaxed);
            DIALOG_TRACE.store(1, Relaxed);
            c"ready".as_ptr() as usize
        }
        WM_INITDLG if second == 0x1234 && DIALOG_TRACE.load(Relaxed) == 1 => {
            DIALOG_TRACE.store(2, Relaxed);
            DIALOG_FOCUS.store(first as u32, Relaxed);
            1
        }
        0x450 => {
            MODAL_UNRELATED.store(first as u32, Relaxed);
            0
        }
        WM_CHAR if MODAL_DEFAULT.load(Relaxed) != 0 => {
            let default: WindowProc = unsafe { core::mem::transmute(MODAL_DEFAULT.load(Relaxed)) };
            default(_thread, hwnd, message, first, second)
        }
        _ => 0,
    }
}

extern "C" fn modal_probe_proc(thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize) -> usize {
    use dcpu32_win_user::pmwin::{WM_COMMAND, WM_INITDLG, WM_SUBSTITUTESTRING};
    if message == WM_INITDLG && second == 0x4321 {
        let dismiss: DismissDialog = unsafe { core::mem::transmute(MODAL_DISMISS.load(Relaxed)) };
        return dismiss(thread, hwnd, 0x6789) as usize;
    }
    if matches!(message, WM_INITDLG | WM_SUBSTITUTESTRING) {
        return dialog_probe_proc(thread, hwnd, message, first, second);
    }
    if message == WM_COMMAND {
        let enabled: extern "C" fn(&Thread<'_>, u32) -> u32 =
            unsafe { core::mem::transmute(MODAL_IS_ENABLED.load(Relaxed)) };
        MODAL_OWNER_DISABLED.store(u32::from(enabled(thread, MODAL_OWNER.load(Relaxed)) == 0), Relaxed);
    }
    let default: WindowProc = unsafe { core::mem::transmute(MODAL_DEFAULT.load(Relaxed)) };
    default(thread, hwnd, message, first, second)
}

#[inline(never)]
fn check_modal_dialog(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, api: SendTest, thread: &mut Thread<'_>,
    hab: u32, owner: u32, template: &[u8],
) -> Result<(), u32> {
    use dcpu32_win_user::pmwin::{MessageFilterHook, DID_CANCEL, DID_ERROR, HK_MSGFILTER, HMQ_CURRENT,
        MSGF_DIALOGBOX, WM_COMMAND, WM_QUIT};

    extern "C" fn filter_dialog(_: &mut Thread<'_>, _: u32, message: &mut Message, code: u32) -> u32 {
        if code == MSGF_DIALOGBOX && message.id == 0x44f {
            message.id = 0x450;
        }
        0
    }

    type Hook = extern "C" fn(&mut Thread<'_>, u32, u32, i32, Option<MessageFilterHook>, u32) -> u32;
    let set_hook: Hook = unsafe { core::mem::transmute(entry(109, b"WINSETHOOK")?) };
    let release_hook: Hook = unsafe { core::mem::transmute(entry(110, b"WINRELEASEHOOK")?) };

    let create: CreateDialog = unsafe { core::mem::transmute(entry(123, b"WINCREATEDLG")?) };
    let process: extern "C" fn(&mut Thread<'_>, u32) -> u16 =
        unsafe { core::mem::transmute(entry(124, b"WINPROCESSDLG")?) };
    let dismiss: DismissDialog = unsafe { core::mem::transmute(entry(126, b"WINDISMISSDLG")?) };
    let enabled_addr = entry(12, b"WINISWINDOWENABLED")?;
    let enabled: extern "C" fn(&Thread<'_>, u32) -> u32 = unsafe { core::mem::transmute(enabled_addr) };
    let visible: extern "C" fn(&Thread<'_>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(15, b"WINISWINDOWVISIBLE")?) };
    let destroy: DestroyWindow = unsafe { core::mem::transmute(entry(7, b"WINDESTROYWINDOW")?) };
    MODAL_OWNER.store(owner, Relaxed);
    MODAL_OWNER_DISABLED.store(0, Relaxed);
    MODAL_UNRELATED.store(0, Relaxed);
    MODAL_DEFAULT.store(entry(179, b"WINDEFDLGPROC")? as usize, Relaxed);
    MODAL_DISMISS.store(dismiss as usize, Relaxed);
    MODAL_IS_ENABLED.store(enabled_addr as usize, Relaxed);
    let new_dialog = |thread: &mut Thread<'_>| unsafe {
        create(thread, HWND_DESKTOP, owner, Some(modal_probe_proc), template.as_ptr(), template.len(), 0x1234)
    };
    let dialog = new_dialog(thread);
    if dialog == 0 || set_hook(thread, hab, HMQ_CURRENT, HK_MSGFILTER, Some(filter_dialog), 0) != 1
        || (api.post)(thread, owner, 0x44f, 0x44, 0) != 1
        || (api.post)(thread, dialog, WM_COMMAND as u16, 0x1234, 1) != 1
        || process(thread, dialog) != 0x1234
        || release_hook(thread, hab, HMQ_CURRENT, HK_MSGFILTER, Some(filter_dialog), 0) != 1
        || visible(thread, dialog) != 0 || enabled(thread, owner) != 1
        || MODAL_OWNER_DISABLED.load(Relaxed) != 1 || MODAL_UNRELATED.load(Relaxed) != 0x44
        || process(thread, dialog) != 0x1234 || destroy(thread, dialog) != 1
    {
        return Err(line!());
    }

    let dialog = new_dialog(thread);
    if dialog == 0 || dismiss(thread, dialog, 0x4567) != 1 || process(thread, dialog) != 0x4567
        || visible(thread, dialog) != 0 || destroy(thread, dialog) != 1
    {
        return Err(line!());
    }

    let dialog = new_dialog(thread);
    let mut message = Message::default();
    if dialog == 0 || (api.post)(thread, 0, WM_QUIT as u16, 0x77, 0x88) != 1
        || process(thread, dialog) != DID_CANCEL || visible(thread, dialog) != 0
        || (api.peek)(thread, hab, Some(&mut message), 0, WM_QUIT as u16, WM_QUIT as u16, PM_REMOVE) != 1
        || (message.id, message.param1, message.param2) != (WM_QUIT, 0x77, 0x88)
        || enabled(thread, owner) != 1 || destroy(thread, dialog) != 1
        || process(thread, 0) != DID_ERROR || dismiss(thread, 0, 0) != 0
    {
        return Err(line!());
    }
    Ok(())
}

#[inline(never)]
fn check_dialog_keyboard(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, api: SendTest, thread: &mut Thread<'_>,
    hab: u32, dialog: u32, label: u32, button: u32,
) -> Result<(), u32> {
    use dcpu32_win_user::pmwin::{DID_CANCEL, WM_CHAR, WM_COMMAND, WM_MATCHMNEMONIC, WM_QUERYDLGCODE};

    let send: SendWindow = unsafe { core::mem::transmute(entry(61, b"WINSENDMSG")?) };
    let static_proc: WindowProc = unsafe { core::mem::transmute(entry(181, b"WINSTATICWNDPROC")?) };
    let second_entry: WindowProc = unsafe { core::mem::transmute(entry(192, b"WINSTATICWNDPROC2")?) };
    let focus: extern "C" fn(&mut Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(77, b"WINSETFOCUS")?) };
    let query: extern "C" fn(&Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(78, b"WINQUERYFOCUS")?) };
    let title: unsafe extern "C" fn(&mut Thread<'_>, u32, *const u8) -> u32 =
        unsafe { core::mem::transmute(entry(16, b"WINSETWINDOWTEXT")?) };
    MODAL_DEFAULT.store(entry(179, b"WINDEFDLGPROC")? as usize, Relaxed);
    if unsafe { title(thread, label, c"~Label".as_ptr().cast()) } != 1
        || static_proc(thread, label, WM_QUERYDLGCODE, 0, 0) != 8
        || second_entry(thread, label, WM_QUERYDLGCODE, 0, 0) != 8
        || static_proc(thread, label, WM_MATCHMNEMONIC, usize::from(b'l'), 0) != 1
        || send(thread, button, WM_MATCHMNEMONIC as u16, usize::from(b'o'), 0) != 1
        || send(thread, button, WM_MATCHMNEMONIC as u16, usize::from(b'p'), 0) != 0
    {
        return Err(line!());
    }

    let mut message = Message::default();
    let mut command = |thread: &mut Thread<'_>| {
        let found = (api.peek)(thread, hab, Some(&mut message), dialog, WM_COMMAND as u16, WM_COMMAND as u16, PM_REMOVE);
        (found == 1).then_some(message.param1)
    };
    if focus(thread, HWND_DESKTOP, dialog) != 1
        || send(thread, dialog, WM_CHAR as u16, 1, usize::from(b'O')) != 1
        || query(thread, HWND_DESKTOP, 0) != button || command(thread).is_some()
        || send(thread, button, WM_CHAR as u16, 0x41, usize::from(b'o')) != 0
        || command(thread).is_some()
        || send(thread, button, WM_CHAR as u16, 1, usize::from(b'o')) != 1
        || command(thread) != Some(14)
    {
        return Err(line!());
    }
    if focus(thread, HWND_DESKTOP, dialog) != 1
        || send(thread, dialog, WM_CHAR as u16, 1, usize::from(b'l')) != 1
        || query(thread, HWND_DESKTOP, 0) != button
        || send(thread, button, WM_CHAR as u16, 2, 0x001e_0000) != 1
        || command(thread) != Some(14)
        || send(thread, button, WM_CHAR as u16, 2, 0x000f_0000) != 1
        || command(thread) != Some(u32::from(DID_CANCEL))
    {
        return Err(line!());
    }
    check_dialog_navigation(entry, api, thread, dialog, button)?;
    Ok(())
}

#[inline(never)]
fn check_dialog_navigation(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, api: SendTest, thread: &mut Thread<'_>,
    dialog: u32, push: u32,
) -> Result<(), u32> {
    use dcpu32_win_user::pmwin::{ButtonControlData, HWND_BOTTOM, WM_CHAR, WS_TABSTOP};

    let send: SendWindow = unsafe { core::mem::transmute(entry(61, b"WINSENDMSG")?) };
    let query: extern "C" fn(&Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(78, b"WINQUERYFOCUS")?) };
    let style: extern "C" fn(&Thread<'_>, u32, i16) -> u32 =
        unsafe { core::mem::transmute(entry(31, b"WINQUERYWINDOWULONG")?) };
    let enable: EnableWindow = unsafe { core::mem::transmute(entry(11, b"WINENABLEWINDOW")?) };
    let destroy: DestroyWindow = unsafe { core::mem::transmute(entry(7, b"WINDESTROYWINDOW")?) };
    let checked = ButtonControlData {
        size: core::mem::size_of::<ButtonControlData>() as u16,
        check_state: 1, highlight_state: 0, image: 0,
    };
    let make = |thread: &mut Thread<'_>, id, style, control: *const ButtonControlData| unsafe {
        (api.create_window)(thread, &CreateWindow {
            presentation: core::ptr::null(), control: control.cast(), id, behind: HWND_BOTTOM,
            owner: dialog, height: 12, width: 40, y: 48, x: (id as i32 & 7) * 24,
            style, text: c"Option".as_ptr().cast(), class: 0xffff_0003usize as *const u8, parent: dialog,
        })
    };
    let none = core::ptr::null();
    let disabled = make(thread, 40, 0xc003_0000, none);
    let hidden = make(thread, 41, WS_TABSTOP, none);
    let first = make(thread, 42, 0x8001_0004, &checked);
    let second = make(thread, 43, 0x8000_0004, none);
    let no_select = make(thread, 44, 0x8000_2004, none);
    let windows = [disabled, hidden, first, second, no_select];
    if windows.contains(&0) { return Err(line!()); }

    let key = |thread: &mut Thread<'_>, from, virtual_key: usize, expected| {
        send(thread, from, WM_CHAR as u16, 2, virtual_key << 16) == 1
            && query(thread, HWND_DESKTOP, 0) == expected
    };
    let selected = |thread: &mut Thread<'_>, hwnd, expected| {
        send(thread, hwnd, 0x124, 0, 0) == usize::from(expected)
            && (style(thread, hwnd, -2) & WS_TABSTOP != 0) == expected
    };
    if !key(thread, push, 0x06, first) || !key(thread, first, 0x06, push)
        || !key(thread, push, 0x07, first)
    { return Err(line!()); }
    if !key(thread, first, 0x17, second) || !selected(thread, second, true) || !selected(thread, first, false)
        || !key(thread, second, 0x18, no_select)
        || !selected(thread, no_select, false) || !selected(thread, second, true)
        || !key(thread, no_select, 0x17, first) || !selected(thread, first, true)
        || !key(thread, first, 0x15, no_select)
    { return Err(line!()); }
    if enable(thread, second, 0) != 1 || !key(thread, no_select, 0x16, first) || !selected(thread, first, true) {
        return Err(line!());
    }

    for window in windows {
        if destroy(thread, window) != 1 { return Err(line!()); }
    }
    Ok(())
}

#[inline(never)]
fn check_dialog_construction(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, api: SendTest, thread: &mut Thread<'_>, hab: u32,
) -> Result<(), u32> {
    use dcpu32_user::{close, lseek, open_mode, unlink, O_CLOEXEC, O_CREAT, O_EXCL, O_RDWR, SEEK_CUR, SEEK_SET};
    use dcpu32_win_user::pmwin::WM_COMMAND;

    type LoadDialog = extern "C" fn(&mut Thread<'_>, u32, u32, Option<WindowProc>, i32, u16, usize) -> u32;
    let create: CreateDialog = unsafe { core::mem::transmute(entry(123, b"WINCREATEDLG")?) };
    let load: LoadDialog = unsafe { core::mem::transmute(entry(122, b"WINLOADDLG")?) };
    let find: extern "C" fn(&Thread<'_>, u32, u16) -> u32 =
        unsafe { core::mem::transmute(entry(19, b"WINWINDOWFROMID")?) };
    let destroy: DestroyWindow = unsafe { core::mem::transmute(entry(7, b"WINDESTROYWINDOW")?) };
    let text: unsafe extern "C" fn(&mut Thread<'_>, u32, i16, *mut u8) -> i16 =
        unsafe { core::mem::transmute(entry(17, b"WINQUERYWINDOWTEXT")?) };
    let send: SendWindow = unsafe { core::mem::transmute(entry(61, b"WINSENDMSG")?) };

    let mut template = [0; 126];
    let word = |bytes: &mut [u8], offset: usize, value: u16| {
        bytes[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
    };
    for (offset, value) in [(0, 126), (4, 850), (6, 14), (8, 1), (10, u16::MAX),
        (16, 2), (20, 1), (30, 12), (32, 12), (34, 120), (36, 56), (38, 200),
        (50, 5), (52, 4), (54, 104), (60, 6), (62, 32), (64, 55), (66, 12), (68, 13),
        (80, 3), (82, 2), (84, 109), (90, 6), (92, 8), (94, 38), (96, 12), (98, 14),
        (102, 116), (116, 10), (120, 1),
    ] {
        word(&mut template, offset, value);
    }
    template[26..30].copy_from_slice(&0x8000_0000_u32.to_le_bytes());
    template[56..60].copy_from_slice(&0x8000_0001_u32.to_le_bytes());
    template[86..90].copy_from_slice(&0x8002_0000_u32.to_le_bytes());
    template[104..108].copy_from_slice(b"[%0]");
    template[109..111].copy_from_slice(b"~O");

    DIALOG_TRACE.store(0, Relaxed);
    let dialog = unsafe { create(thread, HWND_DESKTOP, 0, Some(dialog_probe_proc), template.as_ptr(), template.len(), 0x1234) };
    if dialog == 0 { return Err(line!()); }
    let label = find(thread, dialog, 13);
    let button = find(thread, dialog, 14);
    let mut caption = [0; 16];
    let visible: extern "C" fn(&Thread<'_>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(15, b"WINISWINDOWVISIBLE")?) };
    if visible(thread, dialog) != 1 || label == 0 || button == 0 || DIALOG_FOCUS.load(Relaxed) != button || DIALOG_TRACE.load(Relaxed) != 2
        || send(thread, button, 0x122, 0, 0) != 1
        || unsafe { text(thread, label, 16, caption.as_mut_ptr()) } != 7 || &caption[..8] != b"[ready]\0"
    {
        return Err(line!());
    }
    send(thread, button, 0x72, 0, 0);
    let mut message = Message::default();
    if (api.peek)(thread, hab, Some(&mut message), dialog, WM_COMMAND as u16, WM_COMMAND as u16, PM_REMOVE) != 1
        || message.param1 != 14
    {
        return Err(line!());
    }
    check_dialog_keyboard(entry, api, thread, hab, dialog, label, button)?;
    check_modal_dialog(entry, api, thread, hab, dialog, &template)?;
    if destroy(thread, dialog) != 1 { return Err(line!()); }

    let mut module = [0; 356];
    module[..2].copy_from_slice(b"MZ");
    module[60] = 64;
    module[64..66].copy_from_slice(b"NE");
    for (offset, value) in [(28, 2), (34, 64), (36, 80), (38, 88), (50, 4), (52, 2)] {
        word(&mut module, 64 + offset, value);
    }
    module[64 + 54] = 1;
    word(&mut module, 128, 10);
    word(&mut module, 130, 126);
    for (offset, value) in [(136, 20), (138, 36), (144, 4), (146, 200), (148, 2), (150, 1)] {
        word(&mut module, offset, value);
    }
    module[160..286].copy_from_slice(&template);
    // Allow the button to paint independently of the test dialog procedure.
    module[186..190].copy_from_slice(&0xa000_0000_u32.to_le_bytes());
    module[246..250].copy_from_slice(&0x8002_4040_u32.to_le_bytes());
    word(&mut module, 254, u16::MAX);
    module[269..271].copy_from_slice(b"#1");
    module[320..346].copy_from_slice(&[
        b'B', b'M', 36, 0, 0, 0, 0, 0, 0, 0, 32, 0, 0, 0,
        12, 0, 0, 0, 2, 0, 1, 0, 1, 0, 1, 0,
    ]);
    module[349..352].fill(255);
    module[352] = 0x80;
    let path = b"/tmp/pmwin-dialog.ne";
    let fd = open_mode(path, O_RDWR | O_CREAT | O_EXCL | O_CLOEXEC, 0o600).map_err(|_| line!())?;
    let result = (|| {
        write_all(fd, &module).map_err(|_| line!())?;
        let loaded = load(thread, HWND_DESKTOP, 0, Some(dialog_probe_proc), fd, 200, 0x1234);
        if loaded == 0 || find(thread, loaded, 13) == 0 || DIALOG_TRACE.load(Relaxed) != 2
            || send(thread, find(thread, loaded, 14), 0x122, 0, 0) != 1
        {
            return Err(line!());
        }
        check_control_bitmap(entry, thread, find(thread, loaded, 14))?;
        let dialog_box: extern "C" fn(&mut Thread<'_>, u32, u32, Option<WindowProc>, i32, u16, usize) -> u16 =
            unsafe { core::mem::transmute(entry(125, b"WINDLGBOX")?) };
        let is_window: extern "C" fn(&Thread<'_>, u32, u32) -> u32 =
            unsafe { core::mem::transmute(entry(21, b"WINISWINDOW")?) };
        if dialog_box(thread, HWND_DESKTOP, 0, Some(modal_probe_proc), fd, 200, 0x4321) != 0x6789
            || is_window(thread, hab, DIALOG_ROOT.load(Relaxed)) != 0
            || dialog_box(thread, HWND_DESKTOP, 0, None, fd, 201, 0) != u16::MAX
        {
            return Err(line!());
        }
        if load(thread, HWND_DESKTOP, 0, None, fd, 201, 0) != 0
            || lseek(fd, 0, SEEK_CUR) != Ok(module.len() as i64) || destroy(thread, loaded) != 1
        {
            return Err(line!());
        }
        word(&mut module, 240, 5);
        word(&mut module, 242, 3);
        module[246..250].copy_from_slice(&0x8000_0004_u32.to_le_bytes());
        word(&mut module, 254, 38);
        module[269..272].copy_from_slice(&[0xff, 1, 0]);
        if lseek(fd, 0, SEEK_SET) != Ok(0) { return Err(line!()); }
        write_all(fd, &module).map_err(|_| line!())?;
        let loaded = load(thread, HWND_DESKTOP, 0, Some(dialog_probe_proc), fd, 200, 0x1234);
        let bitmap = find(thread, loaded, 14);
        if loaded == 0 || bitmap == 0 { return Err(line!()); }
        if (api.post)(thread, bitmap, WM_CREATE as u16, 0, 0) != 0 { return Err(line!()); }
        let handle = send(thread, bitmap, 0x101, 0, 0) as *const dcpu32_gpi::bitmap::Bitmap<'_>;
        let info = unsafe { handle.as_ref() }.ok_or(line!())?.parameters();
        if (info.width, info.height) != (2, 1) || lseek(fd, 0, SEEK_CUR) != Ok(module.len() as i64) {
            return Err(line!());
        }
        check_control_bitmap(entry, thread, bitmap)?;
        if destroy(thread, loaded) != 1 { return Err(line!()); }
        word(&mut module, 242, 2);
        if lseek(fd, 0, SEEK_SET) != Ok(0) { return Err(line!()); }
        write_all(fd, &module).map_err(|_| line!())?;
        if load(thread, HWND_DESKTOP, 0, Some(dialog_probe_proc), fd, 200, 0x1234) != 0 {
            return Err(line!());
        }
        module[269..271].copy_from_slice(b"#1");
        module[246..250].copy_from_slice(&0x8000_0003_u32.to_le_bytes());
        word(&mut module, 148, 1);
        let image = &mut module[320..];
        image.fill(0);
        image[..2].copy_from_slice(b"IC");
        image[2] = 36;
        image[10] = 28;
        image[14..22].copy_from_slice(&[4, 0, 2, 0, 1, 0, 1, 0]);
        image[25..28].fill(255);
        image[28] = 0x80;
        if lseek(fd, 0, SEEK_SET) != Ok(0) { return Err(line!()); }
        write_all(fd, &module).map_err(|_| line!())?;
        let loaded = load(thread, HWND_DESKTOP, 0, Some(dialog_probe_proc), fd, 200, 0x1234);
        if loaded == 0 { return Err(line!()); }
        let icon = send(thread, find(thread, loaded, 14), 0x101, 0, 0) as u32;
        let pointer_info: extern "C" fn(u32, Option<&mut dcpu32_win_user::pmwin::PointerImage>) -> u32 =
            unsafe { core::mem::transmute(entry(90, b"WINQUERYPOINTERINFO")?) };
        let mut output = dcpu32_win_user::pmwin::PointerImage::default();
        if icon == 0 || pointer_info(icon, Some(&mut output)) != 1 || destroy(thread, loaded) != 1
            || pointer_info(icon, Some(&mut output)) != 0
        {
            return Err(line!());
        }
        Ok(())
    })();
    let closed = close(fd);
    let removed = unlink(path);
    result?;
    if closed.is_err() || removed.is_err() { return Err(line!()); }

    word(&mut template, 80, 127);
    DIALOG_TRACE.store(0, Relaxed);
    if unsafe { create(thread, HWND_DESKTOP, 0, Some(dialog_probe_proc), template.as_ptr(), template.len(), 0x1234) } != 0
        || DIALOG_TRACE.load(Relaxed) != 1
    {
        return Err(line!());
    }
    let is_window: extern "C" fn(&Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(21, b"WINISWINDOW")?) };
    if is_window(thread, hab, DIALOG_ROOT.load(Relaxed)) != 0 { return Err(line!()); }

    word(&mut template, 50, 6);
    word(&mut template, 80, 3);
    template[56..60].copy_from_slice(&0x8002_0014_u32.to_le_bytes());
    template[104..108].copy_from_slice(b"ABCD");
    let dialog = unsafe { create(thread, HWND_DESKTOP, 0, None, template.as_ptr(), template.len(), 0) };
    if dialog == 0 { return Err(line!()); }
    let field = find(thread, dialog, 13);
    let button = find(thread, dialog, 14);
    let focus: extern "C" fn(&mut Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(77, b"WINSETFOCUS")?) };
    let focused: extern "C" fn(&Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(78, b"WINQUERYFOCUS")?) };
    if field == 0 || button == 0 || focus(thread, HWND_DESKTOP, field) != 1
        || send(thread, field, 0x143, 5, 0) != 1 || send(thread, field, 0x142, 0x0004_0004, 0) != 1
        || send(thread, field, dcpu32_win_user::pmwin::WM_CHAR as u16, 1, b'E' as usize) != 1
        || focused(thread, HWND_DESKTOP, 0) != button || destroy(thread, dialog) != 1
    {
        return Err(line!());
    }
    Ok(())
}

#[inline(never)]
fn check_standard_window(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, api: SendTest, thread: &mut Thread<'_>, hab: u32,
) -> Result<(), u32> {
    use dcpu32_win_user::pmwin::{CreateStdWindow, FID_CLIENT, FID_SYSMENU};
    let create: unsafe extern "C" fn(&mut Thread<'_>, &CreateStdWindow) -> u32 =
        unsafe { core::mem::transmute(entry(140, b"WINCREATESTDWINDOW")?) };
    let find: extern "C" fn(&Thread<'_>, u32, u16) -> u32 =
        unsafe { core::mem::transmute(entry(19, b"WINWINDOWFROMID")?) };
    let query: extern "C" fn(&Thread<'_>, u32, Option<&mut WindowPos>) -> u32 =
        unsafe { core::mem::transmute(entry(10, b"WINQUERYWINDOWPOS")?) };
    let text: unsafe extern "C" fn(&mut Thread<'_>, u32, i16, *mut u8) -> i16 =
        unsafe { core::mem::transmute(entry(17, b"WINQUERYWINDOWTEXT")?) };
    let set: SetWindowPos = unsafe { core::mem::transmute(entry(8, b"WINSETWINDOWPOS")?) };
    let destroy: DestroyWindow = unsafe { core::mem::transmute(entry(7, b"WINDESTROYWINDOW")?) };

    let flags = 0xc9;
    let mut client = 0;
    let mut request = CreateStdWindow {
        parent: HWND_DESKTOP, style: 0, flags: &flags, client_class: c"ProbeWindow".as_ptr().cast(),
        title: c"Standard".as_ptr().cast(), client_style: 0, module: 0, id: 73, client: &mut client,
    };
    let frame = unsafe { create(thread, &request) };
    let title = find(thread, frame, FID_SYSMENU + 1);
    let vertical = find(thread, frame, FID_SYSMENU + 4);
    let horizontal = find(thread, frame, FID_SYSMENU + 5);
    if frame == 0 || ![title, vertical, horizontal, client].iter().all(|&window| window != 0)
        || find(thread, frame, FID_CLIENT) != client || find(thread, HWND_DESKTOP, 73) != frame
        || find(thread, frame, FID_SYSMENU) != 0
    {
        return Err(line!());
    }
    check_accel_translation(entry, thread, hab, frame, client)?;
    let mut caption = [0; 9];
    if unsafe { text(thread, frame, 9, caption.as_mut_ptr()) } != 8 || &caption != b"Standard\0" {
        return Err(line!());
    }
    if set(thread, &WindowPos { flags: SWP_SIZE | SWP_NOADJUST, width: 80, height: 100, window: frame,
        ..WindowPos::default() }) != 1
    {
        return Err(line!());
    }
    let mut bounds = WindowPos::default();
    if query(thread, client, Some(&mut bounds)) != 1
        || (bounds.x, bounds.y, bounds.width, bounds.height) != (4, 18, 56, 63)
    {
        return Err(line!());
    }
    check_frame_update(entry, thread, frame, client, horizontal)?;
    check_frame_layout_messages(entry, thread, frame, client)?;
    check_flash_window(entry, api, thread, hab, frame, title)?;
    check_frame_max_position(entry, thread, frame, client)?;
    check_frame_state_changes(entry, thread, hab, frame)?;
    check_standard_frame_resources(entry, thread)?;
    check_default_window_messages(entry, thread, frame)?;
    check_main_window_order(entry, thread)?;
    check_owned_frame_placement(entry, thread)?;
    check_foreign_process_windows(entry, thread)?;
    check_saved_frame_positions(entry, thread, hab)?;
    check_frame_min_position(entry, thread, hab, frame, client)?;
    check_titlebar(entry, api, thread, hab, frame, title)?;
    check_queued_accelerators(entry, api, thread, hab, frame, client)?;
    if destroy(thread, frame) != 1 || find(thread, HWND_DESKTOP, 73) != 0 { return Err(line!()); }

    request.client_class = c"MissingClient".as_ptr().cast();
    client = u32::MAX;
    if unsafe { create(thread, &request) } != 0 || client != 0 || find(thread, HWND_DESKTOP, 73) != 0 {
        return Err(line!());
    }
    request.client_class = core::ptr::null();
    let frame = unsafe { create(thread, &request) };
    if frame == 0 || client != 0 || find(thread, frame, FID_CLIENT) != 0 || destroy(thread, frame) != 1 {
        return Err(line!());
    }
    Ok(())
}

#[inline(never)]
fn check_titlebar(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, api: SendTest, thread: &mut Thread<'_>,
    hab: u32, frame: u32, title: u32,
) -> Result<(), u32> {
    use dcpu32_win_user::Point;
    use dcpu32_win_user::pmwin::{SWP_MAXIMIZE, SWP_RESTORE, TBM_QUERYHILITE, TBM_SETHILITE,
        WC_TITLEBAR, WM_ACTIVATE, WM_CHAR, WM_QUERYWINDOWPARAMS, WM_SYSCOMMAND, WPM_CBCTLDATA, WindowParams};
    let standard: WindowProc = unsafe { core::mem::transmute(entry(188, b"WINTITLEBARWNDPROC")?) };
    let send: SendWindow = unsafe { core::mem::transmute(entry(61, b"WINSENDMSG")?) };
    let post: PostWindow = unsafe { core::mem::transmute(entry(69, b"WINPOSTMSG")?) };
    let query: extern "C" fn(&Thread<'_>, u32, Option<&mut WindowPos>) -> u32 =
        unsafe { core::mem::transmute(entry(10, b"WINQUERYWINDOWPOS")?) };
    let text: unsafe extern "C" fn(&mut Thread<'_>, u32, i16, *mut u8) -> i16 =
        unsafe { core::mem::transmute(entry(17, b"WINQUERYWINDOWTEXT")?) };
    let set_text: unsafe extern "C" fn(&mut Thread<'_>, u32, *const u8) -> u32 =
        unsafe { core::mem::transmute(entry(16, b"WINSETWINDOWTEXT")?) };
    let dispatch: extern "C" fn(&mut Thread<'_>, u32, Option<&Message>) -> usize =
        unsafe { core::mem::transmute(entry(68, b"WINDISPATCHMSG")?) };
    let destroy: DestroyWindow = unsafe { core::mem::transmute(entry(7, b"WINDESTROYWINDOW")?) };
    let pointer: extern "C" fn(&Thread<'_>, u32, Option<&mut Point>) -> u32 =
        unsafe { core::mem::transmute(entry(96, b"WINQUERYPOINTERPOS")?) };
    let warp: extern "C" fn(&Thread<'_>, u32, i16, i16) -> u32 =
        unsafe { core::mem::transmute(entry(95, b"WINSETPOINTERPOS")?) };

    let standalone = unsafe { (api.create_window)(thread, &CreateWindow {
        presentation: core::ptr::null(), control: core::ptr::null(), id: 56, behind: HWND_TOP,
        owner: 0, height: 15, width: 80, y: 120, x: 90, style: 0,
        text: c"Initial".as_ptr().cast(), class: WC_TITLEBAR as usize as *const u8, parent: HWND_DESKTOP,
    }) };
    let mut buffer = [0; 8];
    let mut params = WindowParams { status: WPM_CBCTLDATA, control_bytes: 17, ..WindowParams::default() };
    let params_ptr = core::ptr::from_mut(&mut params) as usize;
    if standalone == 0 || unsafe { text(thread, standalone, 8, buffer.as_mut_ptr()) } != 7
        || &buffer != b"Initial\0" || unsafe { set_text(thread, standalone, c"Changed".as_ptr().cast()) } != 1
        || unsafe { text(thread, standalone, 8, buffer.as_mut_ptr()) } != 7 || &buffer != b"Changed\0"
        || standard(thread, standalone, TBM_QUERYHILITE, 0, 0) != 0
        || standard(thread, standalone, TBM_SETHILITE, 1, 0) != 1
        || send(thread, standalone, TBM_QUERYHILITE as u16, 0, 0) != 1
        || standard(thread, standalone, WM_QUERYWINDOWPARAMS, params_ptr, 0) != 1 || params.control_bytes != 0
        || destroy(thread, standalone) != 1
    {
        return Err(line!());
    }
    send(thread, frame, WM_ACTIVATE as u16, 1, 0);
    if send(thread, title, TBM_QUERYHILITE as u16, 0, 0) != 1 { return Err(line!()); }
    send(thread, frame, WM_ACTIVATE as u16, 0, 0);
    if send(thread, title, TBM_QUERYHILITE as u16, 0, 0) != 0 { return Err(line!()); }

    let mut position = WindowPos::default();
    let mut message = Message::default();
    for (command, state) in [(4, SWP_MAXIMIZE), (9, SWP_RESTORE)] {
        send(thread, title, 0x73, 0, 0);
        if (api.peek)(thread, hab, Some(&mut message), frame, WM_SYSCOMMAND as u16, WM_SYSCOMMAND as u16, PM_REMOVE) != 1
            || (message.window, message.param1, message.param2) != (frame, command, 1 << 16)
        {
            return Err(line!());
        }
        dispatch(thread, hab, Some(&message));
        if query(thread, frame, Some(&mut position)) != 1 || position.flags & state == 0 { return Err(line!()); }
    }

    let mut original = Point::new(0, 0);
    if pointer(thread, HWND_DESKTOP, Some(&mut original)) != 1 || warp(thread, HWND_DESKTOP, 250, 150) != 1 {
        return Err(line!());
    }
    while (api.peek)(thread, hab, Some(&mut message), 0, 0x70, 0x70, PM_REMOVE) != 0 {}
    if post(thread, title, WM_CHAR as u16, 2, 0x17 << 16) != 1
        || post(thread, title, WM_CHAR as u16, 2, 0x08 << 16) != 1
        || send(thread, title, 0x71, 0, 0) != 1
    {
        return Err(line!());
    }
    let mut moved = WindowPos::default();
    if query(thread, frame, Some(&mut moved)) != 1 || moved.x != position.x + 8 || moved.y != position.y
        || warp(thread, HWND_DESKTOP, original.x as i16, original.y as i16) != 1
    {
        return Err(line!());
    }
    // Pointer warps enqueue motion in the same two-slot queue used by the accelerator probe.
    while (api.peek)(thread, hab, Some(&mut message), 0, 0x70, 0x70, PM_REMOVE) != 0 {}
    Ok(())
}

extern "C" fn veto_track(_: &mut Thread<'_>, _: u32, _: u32, _: usize, _: usize) -> usize { 0 }

extern "C" fn sizing_pointer_owner(
    _: &mut Thread<'_>, _: u32, message: u32, first: usize, second: usize,
) -> usize {
    use dcpu32_user::ninep::pm_queue::pointer::SYSTEM_POINTER;
    use dcpu32_win_user::pmwin::{SPTR_ARROW, SPTR_WAIT, WM_CONTROLPOINTER};
    if message == WM_CONTROLPOINTER && first == 57 && second == (SYSTEM_POINTER | SPTR_ARROW as u32) as usize {
        (SYSTEM_POINTER | SPTR_WAIT as u32) as usize
    } else {
        0
    }
}

#[inline(never)]
fn check_size_border(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, api: SendTest, thread: &mut Thread<'_>,
    hab: u32,
) -> Result<(), u32> {
    use dcpu32_win_user::{pmwin::{
        FrameCreateData, FID_SIZEBORDER, SPTR_ARROW, SPTR_SIZEWE, SPTR_WAIT, SWP_MOVE, SWP_SHOW, SWP_SIZE,
        TF_BOTTOM, TF_LEFT, TF_RIGHT, TrackInfo, WC_FRAME, WM_CHAR, WM_CONTROLPOINTER, WM_QUERYTRACKINFO, WM_TRACKFRAME,
    }, Point};
    let standard: WindowProc = unsafe { core::mem::transmute(entry(189, b"WINSIZEWNDPROC")?) };
    let send: SendWindow = unsafe { core::mem::transmute(entry(61, b"WINSENDMSG")?) };
    let post: PostWindow = unsafe { core::mem::transmute(entry(69, b"WINPOSTMSG")?) };
    let set: SetWindowPos = unsafe { core::mem::transmute(entry(8, b"WINSETWINDOWPOS")?) };
    let query: extern "C" fn(&Thread<'_>, u32, Option<&mut WindowPos>) -> u32 =
        unsafe { core::mem::transmute(entry(10, b"WINQUERYWINDOWPOS")?) };
    let find: extern "C" fn(&Thread<'_>, u32, u16) -> u32 =
        unsafe { core::mem::transmute(entry(19, b"WINWINDOWFROMID")?) };
    let destroy: DestroyWindow = unsafe { core::mem::transmute(entry(7, b"WINDESTROYWINDOW")?) };
    let subclass: extern "C" fn(u32, Option<WindowProc>) -> Option<WindowProc> =
        unsafe { core::mem::transmute(entry(37, b"WINSUBCLASSWINDOW")?) };
    let dispatch: extern "C" fn(&mut Thread<'_>, u32, Option<&Message>) -> usize =
        unsafe { core::mem::transmute(entry(68, b"WINDISPATCHMSG")?) };
    let pointer: extern "C" fn(&Thread<'_>, u32, Option<&mut Point>) -> u32 =
        unsafe { core::mem::transmute(entry(96, b"WINQUERYPOINTERPOS")?) };
    let warp: extern "C" fn(&Thread<'_>, u32, i16, i16) -> u32 =
        unsafe { core::mem::transmute(entry(95, b"WINSETPOINTERPOS")?) };
    let get_pointer: extern "C" fn(u32) -> u32 =
        unsafe { core::mem::transmute(entry(93, b"WINQUERYPOINTER")?) };
    let set_pointer: extern "C" fn(u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(92, b"WINSETPOINTER")?) };
    let system_pointer: extern "C" fn(u32, i16, u32) -> u32 =
        unsafe { core::mem::transmute(entry(91, b"WINQUERYSYSPOINTER")?) };
    let default_proc: WindowProc = unsafe { core::mem::transmute(entry(178, b"WINDEFWINDOWPROC")?) };

    let data = FrameCreateData { size: core::mem::size_of::<FrameCreateData>() as u16,
        flags: 8, module: 0, resource_id: 0 };
    let frame = unsafe { (api.create_window)(thread, &CreateWindow {
        presentation: core::ptr::null(), control: core::ptr::from_ref(&data).cast(), id: 76,
        behind: HWND_TOP, owner: 0, height: 0, width: 0, y: 145, x: 335, style: 0,
        text: core::ptr::null(), class: WC_FRAME as usize as *const u8, parent: HWND_DESKTOP,
    }) };
    let mut old_pointer = Point::new(0, 0);
    if frame == 0 || pointer(thread, HWND_DESKTOP, Some(&mut old_pointer)) != 1
        || set(thread, &WindowPos { flags: SWP_MOVE | SWP_SIZE | SWP_SHOW, window: frame,
            x: 335, y: 145, width: 100, height: 100, ..WindowPos::default() }) != 1
    {
        return Err(line!());
    }
    let old_shape = get_pointer(HWND_DESKTOP);
    let border = find(thread, frame, FID_SIZEBORDER);
    let mut info = TrackInfo::default();
    let mut thickness = Point::new(0, 0);
    if border == 0 || standard(thread, border, 0x1c2, core::ptr::from_mut(&mut thickness) as usize, 0) != 1
        || thickness.x <= 0 || thickness.y <= 0
        || standard(thread, border, 0x0c, 50 << 16 | 50, 0) as i32 != -1
        || standard(thread, border, 0x0c, 0, 0) != (TF_BOTTOM | TF_LEFT) as usize
        || standard(thread, border, 0x0c, 45 << 16 | 99, 0) != TF_RIGHT as usize
        || send(thread, frame, WM_QUERYTRACKINFO as u16, TF_RIGHT as usize, core::ptr::from_mut(&mut info) as usize) != 1
        || info.track != RectL::new(335, 145, 435, 245) || info.flags != TF_RIGHT
    {
        return Err(line!());
    }
    let Some(frame_proc) = subclass(frame, Some(veto_track)) else { return Err(line!()); };
    if frame_proc(thread, frame, WM_TRACKFRAME, TF_RIGHT as usize, 0) != 0
        || subclass(frame, Some(frame_proc)).is_none()
    {
        return Err(line!());
    }
    let mut message = Message::default();
    while (api.peek)(thread, hab, Some(&mut message), 0, 0x70, 0x70, PM_REMOVE) != 0 {}
    write_all(1, b"native PMWIN sizing border\n").map_err(|_| line!())?;
    if (api.get)(thread, hab, Some(&mut message), border, 0x70, 0x70) != 1
        || (message.window, message.param1, message.param2 as u16) != (border, 45 << 16 | 99, TF_RIGHT as u16)
    {
        return Err(line!());
    }
    dispatch(thread, hab, Some(&message));
    if get_pointer(HWND_DESKTOP) != system_pointer(HWND_DESKTOP, SPTR_SIZEWE, 0)
        || post(thread, border, WM_CHAR as u16, 2, 0x17 << 16) != 1
        || post(thread, border, WM_CHAR as u16, 2, 0x08 << 16) != 1
        || send(thread, border, 0x71, message.param1 as usize, message.param2 as usize) != 1
    {
        return Err(line!());
    }
    let mut sized = WindowPos::default();
    if query(thread, frame, Some(&mut sized)) != 1
        || (sized.x, sized.y, sized.width, sized.height) != (335, 145, 108, 100)
    {
        return Err(line!());
    }
    let owner = api.new_object(thread);
    let client = unsafe { (api.create_window)(thread, &CreateWindow {
        presentation: core::ptr::null(), control: core::ptr::null(), id: 57, behind: HWND_TOP,
        owner, height: 45, width: 50, y: 20, x: 20, style: 0x8000_0000,
        text: core::ptr::null(), class: 0xffff_0005usize as *const u8, parent: frame,
    }) };
    while (api.peek)(thread, hab, Some(&mut message), 0, 0x70, 0x70, PM_REMOVE) != 0 {}
    if owner == 0 || client == 0 { return Err(line!()); }
    write_all(1, b"native PMWIN sizing client\n").map_err(|_| line!())?;
    if (api.get)(thread, hab, Some(&mut message), client, 0x70, 0x70) != 1
        || (message.window, message.param1) != (client, 20 << 16 | 15)
    {
        return Err(line!());
    }
    dispatch(thread, hab, Some(&message));
    let arrow = system_pointer(HWND_DESKTOP, SPTR_ARROW, 0);
    if get_pointer(HWND_DESKTOP) != arrow
        || default_proc(thread, owner, WM_CONTROLPOINTER, 57, arrow as usize) != arrow as usize
        || subclass(owner, Some(sizing_pointer_owner)).is_none()
    {
        return Err(line!());
    }
    send(thread, client, 0x70, message.param1 as usize, 0);
    let wait = system_pointer(HWND_DESKTOP, SPTR_WAIT, 0);
    if get_pointer(HWND_DESKTOP) != wait || destroy(thread, frame) != 1 || destroy(thread, owner) != 1 {
        return Err(line!());
    }
    check_desktop_procedure(entry, thread, get_pointer, set_pointer, arrow, wait)?;
    if warp(thread, HWND_DESKTOP, old_pointer.x as i16, old_pointer.y as i16) != 1
        || set_pointer(HWND_DESKTOP, old_shape) != 1
    {
        return Err(line!());
    }
    while (api.peek)(thread, hab, Some(&mut message), 0, 0x70, 0x70, PM_REMOVE) != 0 {}
    Ok(())
}

#[inline(never)]
fn check_desktop_procedure(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>,
    get_pointer: extern "C" fn(u32) -> u32, set_pointer: extern "C" fn(u32, u32) -> u32,
    arrow: u32, wait: u32,
) -> Result<(), u32> {
    use dcpu32_gpi::{device::CachedWindowPs, Gpi, Point as Pel, Rgb};
    use dcpu32_user::{ninep::pm_queue::WM_MOUSEMOVE, time::{nanosleep, Timespec}};
    use dcpu32_win_user::pmwin::WM_CONTROLPOINTER;

    let first: WindowProc = unsafe { core::mem::transmute(entry(186, b"WINDESKTOPWNDPROC")?) };
    let second: WindowProc = unsafe { core::mem::transmute(entry(195, b"WINDESKTOPWNDPROC2")?) };
    let send: SendWindow = unsafe { core::mem::transmute(entry(61, b"WINSENDMSG")?) };
    let query_position: extern "C" fn(&Thread<'_>, u32, Option<&mut Point>) -> u32 =
        unsafe { core::mem::transmute(entry(96, b"WINQUERYPOINTERPOS")?) };
    let invalidate: extern "C" fn(&mut Thread<'_>, u32, Option<&RectL>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(47, b"WININVALIDATERECT")?) };
    let query_damage: extern "C" fn(&Thread<'_>, u32, Option<&mut RectL>) -> u32 =
        unsafe { core::mem::transmute(entry(51, b"WINQUERYUPDATERECT")?) };
    let validate: extern "C" fn(&Thread<'_>, u32, Option<&RectL>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(49, b"WINVALIDATERECT")?) };
    let get_screen: extern "C" fn(u32, Option<&mut CachedWindowPs<'_>>) -> *mut () =
        unsafe { core::mem::transmute(entry(42, b"WINGETSCREENPS")?) };
    let release_screen: extern "C" fn(*const (), Option<&mut CachedWindowPs<'_>>) -> u32 =
        unsafe { core::mem::transmute(entry(44, b"WINRELEASEPS")?) };
    let fill: extern "C" fn(Option<&mut Gpi<'_>>, Option<&RectL>, i32) -> u32 =
        unsafe { core::mem::transmute(entry(173, b"WINFILLRECT")?) };
    let damage = RectL::new(694, 324, 706, 336);
    let marked = RectL::new(692, 324, 708, 336);
    let mut slot = cached_ps_storage();
    let hps = get_screen(HWND_DESKTOP, Some(&mut slot));
    let ps = slot.presentation().ok_or(line!())?;
    if hps.is_null() || fill(Some(&mut *ps), Some(&marked), -24) != 1 { return Err(line!()); }
    let background = ps.pel_at(Pel::new(700, 330)).map_err(|_| line!())?;
    let (mark, color) = if background == Rgb::BLACK { (Rgb::WHITE, -2) } else { (Rgb::BLACK, -1) };
    if fill(Some(&mut *ps), Some(&marked), color) != 1 || release_screen(hps, Some(&mut slot)) != 1 {
        return Err(line!());
    }
    let mut bounds = RectL::EMPTY;
    if validate(thread, HWND_DESKTOP, None, 0) != 1
        || invalidate(thread, HWND_DESKTOP, Some(&damage), 0) != 1
        || query_damage(thread, HWND_DESKTOP, Some(&mut bounds)) != 1 || bounds != damage
        || send(thread, DESKTOP_WINDOW, WM_PAINT as u16, 0, 0) != 0
        || query_damage(thread, HWND_DESKTOP, Some(&mut bounds)) != 0
        || set_pointer(HWND_DESKTOP, wait) != 1
        || first(thread, DESKTOP_WINDOW, 0x71, 0, 0) != 0 || get_pointer(HWND_DESKTOP) != wait
        || first(thread, DESKTOP_WINDOW, u32::from(WM_MOUSEMOVE), 0, 0) != 0
        || get_pointer(HWND_DESKTOP) != arrow
        || second(thread, HWND_DESKTOP, WM_CONTROLPOINTER, 0, wait as usize) != wait as usize
        || set_pointer(HWND_DESKTOP, wait) != 1
    {
        return Err(line!());
    }
    let hps = get_screen(HWND_DESKTOP, Some(&mut slot));
    let ps = slot.presentation().ok_or(line!())?;
    if hps.is_null() || ps.pel_at(Pel::new(700, 330)) != Ok(background)
        || ps.pel_at(Pel::new(693, 330)) != Ok(mark)
        || fill(Some(&mut *ps), Some(&marked), -24) != 1 || release_screen(hps, Some(&mut slot)) != 1
    {
        return Err(line!());
    }
    write_all(1, b"native PMWIN desktop motion\n").map_err(|_| line!())?;
    let mut position = Point::default();
    for _ in 0..100 {
        if query_position(thread, HWND_DESKTOP, Some(&mut position)) == 1
            && position == Point::new(700, 330) && get_pointer(HWND_DESKTOP) == arrow
        {
            return Ok(());
        }
        nanosleep(Timespec::new(0, 5_000_000), None).map_err(|_| line!())?;
    }
    Err(line!())
}

extern "C" fn suppress_frame_state(
    _: &mut Thread<'_>, _: u32, message: u32, _: usize, _: usize,
) -> usize {
    usize::from(message == dcpu32_win_user::pmwin::WM_MINMAXFRAME)
}

#[inline(never)]
fn check_frame_state_changes(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>,
    hab: u32, frame: u32,
) -> Result<(), u32> {
    use dcpu32_user::ninep::{HGC_HEIGHT, HGC_WIDTH};
    use dcpu32_win_user::pmwin::{CreateStdWindow, SWP_MAXIMIZE, SWP_RESTORE};
    let set: SetWindowPos = unsafe { core::mem::transmute(entry(8, b"WINSETWINDOWPOS")?) };
    let batch: unsafe extern "C" fn(&mut Thread<'_>, u32, *const WindowPos, u16) -> u32 =
        unsafe { core::mem::transmute(entry(9, b"WINSETMULTWINDOWPOS")?) };
    let query: extern "C" fn(&Thread<'_>, u32, Option<&mut WindowPos>) -> u32 =
        unsafe { core::mem::transmute(entry(10, b"WINQUERYWINDOWPOS")?) };
    let word: extern "C" fn(&Thread<'_>, u32, i16) -> u16 =
        unsafe { core::mem::transmute(entry(29, b"WINQUERYWINDOWUSHORT")?) };
    let data: extern "C" fn(&Thread<'_>, u32, i16) -> u32 =
        unsafe { core::mem::transmute(entry(31, b"WINQUERYWINDOWULONG")?) };
    let subclass: extern "C" fn(u32, Option<WindowProc>) -> Option<WindowProc> =
        unsafe { core::mem::transmute(entry(37, b"WINSUBCLASSWINDOW")?) };
    let create: unsafe extern "C" fn(&mut Thread<'_>, &CreateStdWindow) -> u32 =
        unsafe { core::mem::transmute(entry(140, b"WINCREATESTDWINDOW")?) };
    let destroy: DestroyWindow = unsafe { core::mem::transmute(entry(7, b"WINDESTROYWINDOW")?) };
    const WS_MAXIMIZED: u32 = 0x0080_0000;
    let sibling = unsafe { create(thread, &CreateStdWindow {
        parent: HWND_DESKTOP, style: 0, flags: &0, client_class: core::ptr::null(),
        title: core::ptr::null(), client_style: 0, module: 0, id: 76, client: core::ptr::null_mut(),
    }) };
    let maximize = WindowPos {
        window: frame, flags: SWP_MAXIMIZE | SWP_MOVE | SWP_SIZE | SWP_NOADJUST,
        x: 84, y: 90, width: 160, height: 120, ..WindowPos::default()
    };
    let invalid = WindowPos { window: sibling, flags: SWP_ZORDER | SWP_NOADJUST, behind: u32::MAX,
        ..WindowPos::default() };
    let mut before = WindowPos::default();
    let mut after = WindowPos::default();
    if sibling == 0 || query(thread, frame, Some(&mut before)) != 1
        || unsafe { batch(thread, hab, [maximize, invalid].as_ptr(), 2) } != 0
        || query(thread, frame, Some(&mut after)) != 1 || after != before
        || data(thread, frame, -2) & WS_MAXIMIZED != 0 || word(thread, frame, 12) != 0
    {
        return Err(line!());
    }
    let Some(previous) = subclass(frame, Some(suppress_frame_state)) else { return Err(line!()); };
    if set(thread, &maximize) != 1 || query(thread, frame, Some(&mut after)) != 1 || after != before
        || subclass(frame, Some(previous)).is_none()
        || set(thread, &maximize) != 1 || query(thread, frame, Some(&mut after)) != 1
        || (after.x, after.y, after.width, after.height) != (-4, -4, HGC_WIDTH as i32 + 8, HGC_HEIGHT as i32 + 8)
        || after.flags & SWP_MAXIMIZE == 0 || data(thread, frame, -2) & WS_MAXIMIZED == 0
        || [12, 14, 16, 18].map(|index| word(thread, frame, index)) != [84, 90, 160, 120]
    {
        return Err(line!());
    }
    let restore = WindowPos { window: frame, flags: SWP_RESTORE | SWP_MOVE | SWP_NOADJUST,
        x: 52, y: 70, ..WindowPos::default() };
    let maximize_sibling = WindowPos { window: sibling, flags: SWP_MAXIMIZE | SWP_NOADJUST, ..WindowPos::default() };
    if unsafe { batch(thread, hab, [restore, maximize_sibling].as_ptr(), 2) } != 1
        || query(thread, frame, Some(&mut after)) != 1
        || (after.x, after.y, after.width, after.height) != (52, 70, 160, 120)
        || after.flags & SWP_RESTORE == 0 || data(thread, frame, -2) & WS_MAXIMIZED != 0
        || query(thread, sibling, Some(&mut after)) != 1
        || (after.x, after.y, after.width, after.height) != (0, 0, HGC_WIDTH as i32, HGC_HEIGHT as i32)
        || data(thread, sibling, -2) & WS_MAXIMIZED == 0
        || set(thread, &WindowPos { window: sibling, flags: SWP_RESTORE | SWP_NOADJUST, ..WindowPos::default() }) != 1
        || query(thread, sibling, Some(&mut after)) != 1
        || (after.x, after.y, after.width, after.height) != (0, 0, 0, 0)
        || destroy(thread, sibling) != 1
    {
        return Err(line!());
    }
    Ok(())
}

type SaveWindowPos = unsafe extern "C" fn(&mut Thread<'_>, u32, *const WindowPos, u16) -> u32;
static FRAME_SAVE: AtomicUsize = AtomicUsize::new(0);
static FRAME_SAVE_PROC: AtomicUsize = AtomicUsize::new(0);
static FRAME_SAVE_TARGET: AtomicUsize = AtomicUsize::new(0);
static FRAME_SAVE_HANDLE: AtomicUsize = AtomicUsize::new(0);

extern "C" fn save_owned_positions(thread: &mut Thread<'_>, hwnd: u32, msg: u32, first: usize, second: usize) -> usize {
    if msg == dcpu32_win_user::pmwin::WM_ADJUSTFRAMEPOS {
        let save: SaveWindowPos = unsafe { core::mem::transmute(FRAME_SAVE.load(Relaxed)) };
        let request = unsafe { (first as *const WindowPos).read() };
        let positions = [WindowPos {
            window: FRAME_SAVE_TARGET.load(Relaxed) as u32, flags: SWP_MOVE,
            x: request.x + 6, y: request.y + 9, ..WindowPos::default()
        }];
        if unsafe { save(thread, second as u32, core::ptr::null(), 0) } == 1
            && unsafe { save(thread, second as u32, positions.as_ptr(), 1) } == 1
            && unsafe { save(thread, second as u32, positions.as_ptr(), 1) } == 0
        {
            FRAME_SAVE_HANDLE.store(second, Relaxed);
        }
    }
    let previous: WindowProc = unsafe { core::mem::transmute(FRAME_SAVE_PROC.load(Relaxed)) };
    previous(thread, hwnd, msg, first, second)
}

#[inline(never)]
fn check_saved_frame_positions(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>, hab: u32,
) -> Result<(), u32> {
    let save: SaveWindowPos = unsafe { core::mem::transmute(entry(285, b"WINSAVEWINDOWPOS")?) };
    let terminate_system: extern "C" fn() -> u32 = unsafe { core::mem::transmute(entry(272, b"WINTERMINATESYSTEM")?) };
    let profiler_control: extern "C" fn(u32) = unsafe { core::mem::transmute(entry(509, b"WINPROFCONTROL")?) };
    if terminate_system() != 1 || terminate_system() != 1 { return Err(line!()); }
    profiler_control(0);
    profiler_control(u32::MAX);
    let create: unsafe extern "C" fn(&mut Thread<'_>, &CreateWindow) -> u32 =
        unsafe { core::mem::transmute(entry(6, b"WINCREATEWINDOW")?) };
    let set: SetWindowPos = unsafe { core::mem::transmute(entry(8, b"WINSETWINDOWPOS")?) };
    let batch: unsafe extern "C" fn(&mut Thread<'_>, u32, *const WindowPos, u16) -> u32 =
        unsafe { core::mem::transmute(entry(9, b"WINSETMULTWINDOWPOS")?) };
    let query: extern "C" fn(&Thread<'_>, u32, Option<&mut WindowPos>) -> u32 =
        unsafe { core::mem::transmute(entry(10, b"WINQUERYWINDOWPOS")?) };
    let subclass: extern "C" fn(u32, Option<WindowProc>) -> Option<WindowProc> =
        unsafe { core::mem::transmute(entry(37, b"WINSUBCLASSWINDOW")?) };
    let destroy: DestroyWindow = unsafe { core::mem::transmute(entry(7, b"WINDESTROYWINDOW")?) };

    let make = |owner| CreateWindow {
        presentation: core::ptr::null(), control: core::ptr::null(), id: 740 + u32::from(owner != 0),
        behind: HWND_TOP, owner, height: 10, width: 10, y: 0, x: 0, style: 0,
        text: core::ptr::null(), class: dcpu32_win_user::pmwin::WC_FRAME as *const u8, parent: HWND_DESKTOP,
    };
    let frame = unsafe { create(thread, &make(0)) };
    let owned = unsafe { create(thread, &make(frame)) };
    if frame == 0 || owned == 0 || unsafe { save(thread, 0, core::ptr::null(), 0) } != 0 {
        return Err(line!());
    }
    FRAME_SAVE.store(save as usize, Relaxed);
    FRAME_SAVE_TARGET.store(owned as usize, Relaxed);
    let previous = subclass(frame, Some(save_owned_positions)).ok_or(line!())?;
    FRAME_SAVE_PROC.store(previous as usize, Relaxed);
    let requested = WindowPos { window: frame, flags: SWP_MOVE, x: 130, y: 70, ..WindowPos::default() };
    let mut position = WindowPos::default();
    if set(thread, &requested) != 1 || query(thread, owned, Some(&mut position)) != 1
        || (position.x, position.y) != (136, 79)
        || FRAME_SAVE_HANDLE.load(Relaxed) == 0
        || unsafe { save(thread, FRAME_SAVE_HANDLE.load(Relaxed) as u32, core::ptr::null(), 0) } != 0
    { return Err(line!()); }

    let moved = WindowPos { x: 155, y: 95, ..requested };
    if unsafe { batch(thread, hab, &moved, 1) } != 1 || query(thread, owned, Some(&mut position)) != 1
        || (position.x, position.y) != (161, 104)
    { return Err(line!()); }
    FRAME_SAVE_TARGET.store(0, Relaxed);
    let rejected = WindowPos { x: 41, y: 44, ..moved };
    if set(thread, &rejected) != 0 || query(thread, frame, Some(&mut position)) != 1
        || (position.x, position.y) != (155, 95)
        || subclass(frame, Some(previous)).is_none() || destroy(thread, owned) != 1 || destroy(thread, frame) != 1
    { return Err(line!()); }
    Ok(())
}

#[inline(never)]
fn check_frame_min_position(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>,
    hab: u32, frame: u32, client: u32,
) -> Result<(), u32> {
    use dcpu32_win_user::pmwin::{CreateStdWindow, SWP_MINIMIZE, SWP_RESTORE};
    const FCF_TITLEBAR: u32 = 1;
    let get: extern "C" fn(&Thread<'_>, u32, Option<&mut WindowPos>, Option<&Point>) -> u32 =
        unsafe { core::mem::transmute(entry(146, b"WINGETMINPOSITION")?) };
    let query: extern "C" fn(&Thread<'_>, u32, Option<&mut WindowPos>) -> u32 =
        unsafe { core::mem::transmute(entry(10, b"WINQUERYWINDOWPOS")?) };
    let word: extern "C" fn(&Thread<'_>, u32, i16) -> u16 =
        unsafe { core::mem::transmute(entry(29, b"WINQUERYWINDOWUSHORT")?) };
    let data: extern "C" fn(&Thread<'_>, u32, i16) -> u32 =
        unsafe { core::mem::transmute(entry(31, b"WINQUERYWINDOWULONG")?) };
    let create: unsafe extern "C" fn(&mut Thread<'_>, &CreateStdWindow) -> u32 =
        unsafe { core::mem::transmute(entry(140, b"WINCREATESTDWINDOW")?) };
    let destroy: DestroyWindow = unsafe { core::mem::transmute(entry(7, b"WINDESTROYWINDOW")?) };
    let set: SetWindowPos = unsafe { core::mem::transmute(entry(8, b"WINSETWINDOWPOS")?) };
    let batch: unsafe extern "C" fn(&mut Thread<'_>, u32, *const WindowPos, u16) -> u32 =
        unsafe { core::mem::transmute(entry(9, b"WINSETMULTWINDOWPOS")?) };
    let visible: extern "C" fn(&Thread<'_>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(15, b"WINISWINDOWVISIBLE")?) };
    let subclass: extern "C" fn(u32, Option<WindowProc>) -> Option<WindowProc> =
        unsafe { core::mem::transmute(entry(37, b"WINSUBCLASSWINDOW")?) };
    let sibling = unsafe { create(thread, &CreateStdWindow {
        parent: HWND_DESKTOP, style: 0x8000_0000, flags: &FCF_TITLEBAR, client_class: core::ptr::null(),
        title: c"Sibling".as_ptr().cast(), client_style: 0, module: 0, id: 75, client: core::ptr::null_mut(),
    }) };
    let mut before = WindowPos::default();
    let initial = WindowPos { flags: SWP_NOADJUST, behind: HWND_TOP, window: frame, reserved: [31, 32],
        ..WindowPos::default() };
    let mut output = initial;
    let point = Point::new(147, 100);
    if sibling == 0 || query(thread, frame, Some(&mut before)) != 1
        || get(thread, frame, None, Some(&point)) != 0
        || get(thread, 0, Some(&mut output), None) != 0 || output != initial
        || get(thread, frame, Some(&mut output), Some(&point)) != 1
        || output != (WindowPos {
            x: 155, y: 114, width: 32, height: 32,
            flags: SWP_NOADJUST | SWP_MOVE | SWP_SIZE, ..initial
        })
        || (word(thread, frame, 20), word(thread, frame, 22)) != (155, 114)
        || data(thread, frame, -2) & 0x0100_0000 == 0
        || get(thread, sibling, Some(&mut output), Some(&point)) != 1
        || (output.x, output.y, output.width, output.height) != (204, 114, 32, 32)
    {
        return Err(line!());
    }
    let mut after = WindowPos::default();
    if query(thread, frame, Some(&mut after)) != 1 || after != before { return Err(line!()); }
    let placements = [frame, sibling].map(|window| WindowPos {
        window, flags: SWP_MINIMIZE | SWP_NOADJUST, ..WindowPos::default()
    });
    let Some(previous) = subclass(frame, Some(observe_minimize)) else { return Err(line!()); };
    MINIMIZE_ORIGINAL.store(previous as usize, Relaxed);
    MINIMIZE_PREVIEW.store(0, Relaxed);
    if visible(thread, client) != 1 || unsafe { batch(thread, hab, placements.as_ptr(), 2) } != 1
        || MINIMIZE_PREVIEW.load(Relaxed) != (155 | (114 << 16))
        || subclass(frame, Some(previous)).is_none()
        || query(thread, frame, Some(&mut after)) != 1 || after.flags & SWP_MINIMIZE == 0
        || (after.x, after.y, after.width, after.height) != (155, 114, 32, 32)
        || visible(thread, frame) != 1 || visible(thread, client) != 0
    {
        return Err(line!());
    }
    let caption = find_icon_caption(entry, thread, frame)?;
    let sibling_caption = find_icon_caption(entry, thread, sibling)?;
    let caption_position = check_icon_text(entry, thread, caption, after)?;
    check_minimized_paint(entry, thread, frame, Point::new(after.x, after.y), caption_position)?;
    let is_window: extern "C" fn(&Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(21, b"WINISWINDOW")?) };
    let set_text: unsafe extern "C" fn(&mut Thread<'_>, u32, *const u8) -> u32 =
        unsafe { core::mem::transmute(entry(16, b"WINSETWINDOWTEXT")?) };
    let mut previous_caption = WindowPos::default();
    let mut shorter_caption = WindowPos::default();
    if query(thread, sibling_caption, Some(&mut previous_caption)) != 1
        || unsafe { set_text(thread, sibling, c"Short".as_ptr().cast()) } != 1
        || query(thread, sibling_caption, Some(&mut shorter_caption)) != 1
        || shorter_caption.width >= previous_caption.width
    {
        return Err(line!());
    }
    if query(thread, sibling, Some(&mut after)) != 1 || after.flags & SWP_MINIMIZE == 0
        || (after.x, after.y, after.width, after.height) != (204, 114, 32, 32)
        || set(thread, &WindowPos { window: frame, flags: SWP_RESTORE | SWP_NOADJUST, ..WindowPos::default() }) != 1
        || query(thread, frame, Some(&mut after)) != 1 || after != before || visible(thread, client) != 1
        || visible(thread, caption) != 0
        || destroy(thread, sibling) != 1 || is_window(thread, hab, sibling_caption) != 0
    {
        return Err(line!());
    }
    Ok(())
}

fn find_icon_caption(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &Thread<'_>, frame: u32,
) -> Result<u32, u32> {
    use dcpu32_win_user::pmwin::{QW_OWNER, WINDOW_CAPACITY};
    type Enumerate = extern "C" fn(&Thread<'_>, u32) -> u32;
    let begin: Enumerate = unsafe { core::mem::transmute(entry(32, b"WINBEGINENUMWINDOWS")?) };
    let next: Enumerate = unsafe { core::mem::transmute(entry(33, b"WINGETNEXTWINDOW")?) };
    let end: Enumerate = unsafe { core::mem::transmute(entry(34, b"WINENDENUMWINDOWS")?) };
    let query: extern "C" fn(&Thread<'_>, u32, u16, u32) -> u32 =
        unsafe { core::mem::transmute(entry(25, b"WINQUERYWINDOW")?) };
    let class: unsafe extern "C" fn(&Thread<'_>, u32, i16, *mut u8) -> u32 =
        unsafe { core::mem::transmute(entry(4, b"WINQUERYCLASSNAME")?) };
    let lock: LockWindow = unsafe { core::mem::transmute(entry(38, b"WINLOCKWINDOW")?) };
    let enumeration = begin(thread, HWND_DESKTOP);
    if enumeration == 0 { return Err(line!()); }
    let mut caption = 0;
    for _ in 0..WINDOW_CAPACITY {
        let hwnd = next(thread, enumeration);
        if hwnd == 0 { break; }
        let mut name = [0; 7];
        let matches = query(thread, hwnd, QW_OWNER, 0) == frame
            && unsafe { class(thread, hwnd, 7, name.as_mut_ptr()) } == 6
            && &name == b"#32765\0";
        if lock(thread, hwnd, 0) != hwnd {
            end(thread, enumeration);
            return Err(line!());
        }
        if matches {
            caption = hwnd;
            break;
        }
    }
    if end(thread, enumeration) == 0 || caption == 0 { Err(line!()) } else { Ok(caption) }
}

#[inline(never)]
fn check_icon_text(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>, caption: u32,
    icon: WindowPos,
) -> Result<WindowPos, u32> {
    use dcpu32_win_user::pmwin::{SWP_HIDE, SWP_MINIMIZE, SWP_MOVE, SWP_SHOW, SWP_SIZE};
    let standard: WindowProc = unsafe { core::mem::transmute(entry(196, b"WINICONTEXTWNDPROC")?) };
    let query: extern "C" fn(&Thread<'_>, u32, Option<&mut WindowPos>) -> u32 =
        unsafe { core::mem::transmute(entry(10, b"WINQUERYWINDOWPOS")?) };
    let mut bounds = WindowPos::default();
    let mut output = WindowPos::default();
    if query(thread, caption, Some(&mut bounds)) != 1 || bounds.flags & SWP_SHOW == 0
        || bounds.width <= icon.width || bounds.y + bounds.height != icon.y
        || (bounds.x + bounds.width / 2 - icon.x - icon.width / 2).abs() > 1
        || standard(thread, caption, 0x52, core::ptr::from_mut(&mut output) as usize,
            core::ptr::from_ref(&icon) as usize) != 1
        || output.window != caption || output.flags & (SWP_MOVE | SWP_SIZE | SWP_SHOW) != (SWP_MOVE | SWP_SIZE | SWP_SHOW)
        || (output.x, output.y, output.width, output.height) != (bounds.x, bounds.y, bounds.width, bounds.height)
    {
        return Err(line!());
    }
    let invalid = WindowPos { flags: 0, ..icon };
    if icon.flags & SWP_MINIMIZE == 0
        || standard(thread, caption, 0x52, core::ptr::from_mut(&mut output) as usize,
            core::ptr::from_ref(&invalid) as usize) != 1
        || output.flags != SWP_HIDE
        || standard(thread, caption, 0x71, 0, 0) != 1
        || standard(thread, caption, 0x74, 0, 0) != 1
        || standard(thread, caption, 0x77, 0, 0) != 1
        || standard(thread, 0, 0x71, 0, 0) != 0
    {
        return Err(line!());
    }
    Ok(bounds)
}

static MINIMIZE_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static MINIMIZE_PREVIEW: AtomicU32 = AtomicU32::new(0);

extern "C" fn observe_minimize(
    thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize,
) -> usize {
    use dcpu32_win_user::pmwin::{SWP_MINIMIZE, WM_MINMAXFRAME};
    if message == WM_MINMAXFRAME && first != 0 {
        let position = unsafe { &*(first as *const WindowPos) };
        if position.flags & SWP_MINIMIZE != 0 && (position.width, position.height) == (32, 32) {
            MINIMIZE_PREVIEW.store(u32::from(position.x as u16) | (u32::from(position.y as u16) << 16), Relaxed);
        }
    }
    let original: WindowProc = unsafe { core::mem::transmute(MINIMIZE_ORIGINAL.load(Relaxed)) };
    original(thread, hwnd, message, first, second)
}

#[inline(never)]
fn check_minimized_paint(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>,
    frame: u32, origin: Point, caption: WindowPos,
) -> Result<(), u32> {
    use dcpu32_gpi::device::CachedWindowPs;
    let get: extern "C" fn(u32, Option<&mut CachedWindowPs<'_>>) -> *mut () =
        unsafe { core::mem::transmute(entry(42, b"WINGETSCREENPS")?) };
    let release: extern "C" fn(*const (), Option<&mut CachedWindowPs<'_>>) -> u32 =
        unsafe { core::mem::transmute(entry(44, b"WINRELEASEPS")?) };
    let update: extern "C" fn(&mut Thread<'_>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(53, b"WINUPDATEWINDOW")?) };
    let flash: extern "C" fn(&mut Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(144, b"WINFLASHWINDOW")?) };
    let mut slot = cached_ps_storage();
    let mut pixels = || {
        let screen = get(HWND_DESKTOP, Some(&mut slot));
        let ps = slot.presentation().ok_or(line!())?;
        let samples = [(caption.x + 2, caption.y + 2), (origin.x + 8, origin.y + 18), (origin.x + 12, origin.y + 18)].map(|(x, y)| {
            ps.pel_at(dcpu32_gpi::Point::new(x, y))
        });
        if screen.is_null() || release(screen, Some(&mut slot)) != 1 || samples.iter().any(Result::is_err) {
            return Err(line!());
        }
        Ok(samples)
    };
    // Placement may already have painted controls with WS_SYNCPAINT.
    update(thread, frame);
    update(thread, caption.window);
    let before = pixels()?;
    if before[1] == before[2] || flash(thread, frame, 1) != 1 || update(thread, caption.window) != 1 {
        return Err(line!());
    }
    let during = pixels()?;
    if during[0] == before[0] { return Err(line!()); }
    if during[1..] != before[1..] { return Err(line!()); }
    if flash(thread, frame, 0) != 1 { return Err(line!()); }
    if update(thread, caption.window) != 1 { return Err(line!()); }
    if pixels()? != before { return Err(line!()); }
    use dcpu32_gpi::{bitmap::{Bitmap, BitmapInfo}, Gpi};
    use dcpu32_win_user::pmwin::{DP_NORMAL, WM_QUERYICON, WM_SETICON};
    let send: SendWindow = unsafe { core::mem::transmute(entry(61, b"WINSENDMSG")?) };
    let create: extern "C" fn(u32, Option<&Bitmap<'_>>, u32, i16, i16) -> u32 =
        unsafe { core::mem::transmute(entry(88, b"WINCREATEPOINTER")?) };
    let destroy: extern "C" fn(u32) -> u32 = unsafe { core::mem::transmute(entry(89, b"WINDESTROYPOINTER")?) };
    let draw: extern "C" fn(Option<&mut Gpi<'_>>, i16, i16, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(177, b"WINDRAWPOINTER")?) };
    let icon = {
        let bitmap = Bitmap::new(BitmapInfo { width: 4, height: 2, bits: 1 }, &[],
            &[0, 0, 0, 0, 0x80, 0, 0, 0]).map_err(|_| line!())?;
        if create(frame, Some(&bitmap), 0, 0, 0) != 0 || create(HWND_DESKTOP, None, 0, 0, 0) != 0 {
            return Err(line!());
        }
        create(HWND_DESKTOP, Some(&bitmap), 0, 0, 0)
    };
    if icon == 0 || destroy(icon) != 1 { return Err(line!()); }
    let icon = load_test_icon(entry)?;
    if icon == 0 || send(thread, frame, WM_QUERYICON as u16, 0, 0) != 0
        || send(thread, frame, WM_SETICON as u16, icon as usize, 0) != 1
        || send(thread, frame, WM_QUERYICON as u16, 0, 0) != icon as usize
        || update(thread, frame) != 1
    {
        return Err(line!());
    }
    let custom = pixels()?;
    if custom[0] != before[0] || custom[1] != before[2] || custom[2] != before[1] {
        return Err(line!());
    }
    drop(pixels);
    let screen = get(HWND_DESKTOP, Some(&mut slot));
    let ps = slot.presentation().ok_or(line!())?;
    if screen.is_null() || draw(Some(ps), origin.x as i16, origin.y as i16, icon, DP_NORMAL) != 1
        || ps.pel_at(dcpu32_gpi::Point::new(origin.x, origin.y)) != before[2]
        || release(screen, Some(&mut slot)) != 1
    {
        return Err(line!());
    }
    if destroy(icon) != 1 || destroy(icon) != 0
        || send(thread, frame, WM_QUERYICON as u16, 0, 0) != 0
        || send(thread, frame, WM_SETICON as u16, icon as usize, 0) != 0
        || send(thread, frame, WM_SETICON as u16, 0, 0) != 1
        || update(thread, frame) != 1
    {
        return Err(line!());
    }
    let system = check_system_pointer(entry, frame)?;
    if send(thread, frame, WM_SETICON as u16, system as usize, 0) != 1
        || send(thread, frame, WM_QUERYICON as u16, 0, 0) != system as usize
        || update(thread, frame) != 1
    {
        return Err(line!());
    }
    let screen = get(HWND_DESKTOP, Some(&mut slot));
    let ps = slot.presentation().ok_or(line!())?;
    let border = ps.pel_at(dcpu32_gpi::Point::new(origin.x + 10, origin.y + 14));
    let outline = ps.pel_at(dcpu32_gpi::Point::new(origin.x + 10, origin.y + 13));
    if screen.is_null() || release(screen, Some(&mut slot)) != 1
        || border != Ok(dcpu32_gpi::Rgb::new(0, 0, 0))
        || outline != Ok(dcpu32_gpi::Rgb::new(255, 255, 255))
        || send(thread, frame, WM_SETICON as u16, 0, 0) != 1
    {
        return Err(line!());
    }
    Ok(())
}

#[inline(never)]
fn check_system_pointer(entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, frame: u32) -> Result<u32, u32> {
    use dcpu32_win_user::pmwin::{PointerImage, SPTR_APPICON, SPTR_ARROW};
    let system: extern "C" fn(u32, i16, u32) -> u32 =
        unsafe { core::mem::transmute(entry(91, b"WINQUERYSYSPOINTER")?) };
    let info: extern "C" fn(u32, Option<&mut PointerImage>) -> u32 =
        unsafe { core::mem::transmute(entry(90, b"WINQUERYPOINTERINFO")?) };
    let destroy: extern "C" fn(u32) -> u32 =
        unsafe { core::mem::transmute(entry(89, b"WINDESTROYPOINTER")?) };
    let arrow = system(HWND_DESKTOP, SPTR_ARROW, 0);
    let icon = system(HWND_DESKTOP, SPTR_APPICON, 0);
    let copy = system(DESKTOP_WINDOW, SPTR_ARROW, 1);
    let mut original = PointerImage::default();
    let mut duplicate = PointerImage::default();
    if arrow == 0 || icon == 0 || icon == arrow || copy == 0 || copy == arrow
        || system(DESKTOP_WINDOW, SPTR_ARROW, 0) != arrow
        || system(HWND_DESKTOP, -1, 0) != 0 || system(HWND_DESKTOP, 15, 1) != 0
        || system(frame, SPTR_ARROW, 0) != 0
        || destroy(arrow) != 0 || destroy(icon) != 0
        || info(arrow, Some(&mut original)) != 1 || info(copy, Some(&mut duplicate)) != 1
        || !original.pointer_size || !duplicate.pointer_size || original.hotspot != duplicate.hotspot
    {
        return Err(line!());
    }
    let original_bitmap = original.bitmap().ok_or(line!())?;
    let duplicate_bitmap = duplicate.bitmap().ok_or(line!())?;
    if original_bitmap.monochrome_rows() != duplicate_bitmap.monochrome_rows()
        || destroy(copy) != 1 || info(copy, Some(&mut duplicate)) != 0
        || info(icon, Some(&mut duplicate)) != 1 || duplicate.pointer_size
    {
        return Err(line!());
    }
    Ok(icon)
}

#[inline(never)]
fn check_accel_translation(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>,
    anchor: u32, frame: u32, client: u32,
) -> Result<(), u32> {
    use dcpu32_win_user::pmwin::{WM_CHAR, WM_COMMAND, WM_HELP, WM_SYSCOMMAND};
    let create: unsafe extern "C" fn(&Thread<'_>, u32, *const u8) -> u32 =
        unsafe { core::mem::transmute(entry(103, b"WINCREATEACCELTABLE")?) };
    let destroy: extern "C" fn(u32) -> u32 =
        unsafe { core::mem::transmute(entry(104, b"WINDESTROYACCELTABLE")?) };
    let translate: extern "C" fn(&Thread<'_>, u32, u32, u32, Option<&mut Message>) -> u32 =
        unsafe { core::mem::transmute(entry(105, b"WINTRANSLATEACCEL")?) };
    let set: extern "C" fn(&mut Thread<'_>, u32, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(106, b"WINSETACCELTABLE")?) };
    let query: extern "C" fn(&mut Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(107, b"WINQUERYACCELTABLE")?) };
    let input: [u16; 20] = [
        6, 437, 1, 0x78, 0x101, 9, 0x78, 0x102, 0x112, 0x21, 0x103,
        4, 0x2d, 0x104, 0x41, 0x6c, 0x105, 0x201, 0x68, 0x106,
    ];
    let table = unsafe { create(thread, anchor, input.as_ptr().cast()) };
    if table == 0 || query(thread, anchor, frame) != 0 || query(thread, anchor, 0) != 0
        || set(thread, anchor, table, frame) != 1 || set(thread, anchor, table, 0) != 1
        || query(thread, anchor, frame) != table || query(thread, anchor, 0) != table
        || set(thread, 0, 0, frame) != 0 || query(thread, 0, frame) != 0
    {
        return Err(line!());
    }
    for (flags, detail, expected) in [
        (0x0001, 0x78, Some((WM_COMMAND, 0x101))),
        (0x0001, 0x58, None),
        (0x0009, 0x78, Some((WM_COMMAND, 0x102))),
        (0x0011, 0x78, None),
        (0x0041, 0x78, None),
        (0x0081, 0x78, Some((WM_COMMAND, 0x101))),
        (0x0012, 0x21 << 16, Some((WM_SYSCOMMAND, 0x103))),
        (0x2d00_0004, 0, Some((WM_COMMAND, 0x104))),
        (0x0141, 0x6c, Some((WM_COMMAND, 0x105))),
        (0x0041, 0x6c, None),
        (0x0001, 0x68, Some((WM_HELP, 0x106))),
    ] {
        let before = Message { window: client, id: WM_CHAR, param1: flags | 0x10000, param2: detail,
            time: 123, x: -8, y: 9 };
        let mut message = before;
        let result = translate(thread, anchor, frame, table, Some(&mut message));
        if result != u32::from(expected.is_some()) || message != expected.map_or(before, |(id, command)| {
            Message { window: frame, id, param1: command, param2: 3, ..before }
        }) {
            return Err(line!());
        }
    }
    let mut stale = Message { window: client, id: WM_CHAR, param1: 1, param2: 0x78, ..Message::default() };
    if destroy(table) != 1 || query(thread, anchor, frame) != table || query(thread, anchor, 0) != table
        || translate(thread, anchor, frame, table, Some(&mut stale)) != 0 || stale.window != client
        || set(thread, anchor, 0, frame) != 1 || set(thread, anchor, 0, 0) != 1
        || query(thread, anchor, frame) != 0 || query(thread, anchor, 0) != 0
    {
        return Err(line!());
    }
    Ok(())
}

#[inline(never)]
fn check_queued_accelerators(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, api: SendTest, thread: &mut Thread<'_>,
    anchor: u32, frame: u32, client: u32,
) -> Result<(), u32> {
    use dcpu32_win_user::pmwin::{WM_CHAR, WM_COMMAND};
    let create: unsafe extern "C" fn(&Thread<'_>, u32, *const u8) -> u32 =
        unsafe { core::mem::transmute(entry(103, b"WINCREATEACCELTABLE")?) };
    let destroy: extern "C" fn(u32) -> u32 =
        unsafe { core::mem::transmute(entry(104, b"WINDESTROYACCELTABLE")?) };
    let set_table: extern "C" fn(&mut Thread<'_>, u32, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(106, b"WINSETACCELTABLE")?) };
    let set_focus: extern "C" fn(&mut Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(77, b"WINSETFOCUS")?) };
    let query_focus: QueryFocus = unsafe { core::mem::transmute(entry(78, b"WINQUERYFOCUS")?) };
    let activate: extern "C" fn(&mut Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(79, b"WINSETACTIVEWINDOW")?) };
    let query_active: QueryFocus = unsafe { core::mem::transmute(entry(80, b"WINQUERYACTIVEWINDOW")?) };
    let dispatch: extern "C" fn(&mut Thread<'_>, u32, Option<&Message>) -> usize =
        unsafe { core::mem::transmute(entry(68, b"WINDISPATCHMSG")?) };
    DEFAULT_FOCUS_PROC.store(entry(178, b"WINDEFWINDOWPROC")? as usize, Relaxed);

    let frame_data = [1u16, 437, 1, 0x78, 0x301];
    let queue_data = [3u16, 437, 1, 0x78, 0x201, 0x11, 0x79, 0x202, 0x41, 0x78, 0x203];
    let frame_table = unsafe { create(thread, anchor, frame_data.as_ptr().cast()) };
    let queue_table = unsafe { create(thread, anchor, queue_data.as_ptr().cast()) };
    let old_focus = query_focus(thread, HWND_DESKTOP, 0);
    ACCEL_TEST_CLIENT.store(client, Relaxed);
    ACCEL_COMMAND.store(0, Relaxed);
    if frame_table == 0 || queue_table == 0 || set_table(thread, anchor, frame_table, frame) != 1
        || set_table(thread, anchor, queue_table, 0) != 1
        || activate(thread, HWND_DESKTOP, frame) != 1
        || set_focus(thread, HWND_DESKTOP, client) != 1 || query_focus(thread, HWND_DESKTOP, 0) != client
        || query_active(thread, HWND_DESKTOP, 0) != frame
    {
        return Err(line!());
    }

    let key_id = WM_CHAR as u16;
    let mut message = Message::default();
    if (api.post)(thread, client, key_id, 0x2d01_0005, 0x78) != 1
        || (api.get)(thread, anchor, Some(&mut message), client, key_id, key_id) != 1
        || (message.window, message.id, message.param1, message.param2) != (client, WM_CHAR, 0x2d01_0005, 0x78)
    {
        return Err(line!());
    }

    write_all(1, b"native PMWIN accelerator x\n").map_err(|_| line!())?;
    let mut preview = Message::default();
    loop {
        if (api.peek)(thread, anchor, Some(&mut preview), client, key_id, key_id, 0) != 0 { break; }
        dcpu32_user::process::sched_yield().map_err(|_| line!())?;
    }
    if (preview.window, preview.id, preview.param1, preview.param2) != (frame, WM_COMMAND, 0x301, 3)
        || (api.peek)(thread, anchor, Some(&mut message), client, key_id, key_id, 0) != 1 || message != preview
        || (api.get)(thread, anchor, Some(&mut message), client, key_id, key_id) != 1 || message != preview
        || dispatch(thread, anchor, Some(&message)) != 1 || ACCEL_COMMAND.load(Relaxed) != 0x301
        || (api.get)(thread, anchor, Some(&mut message), client, key_id, key_id) != 1
        || (message.window, message.id, message.param1, message.param2) != (frame, WM_COMMAND, 0x203, 3)
    {
        return Err(line!());
    }

    write_all(1, b"native PMWIN accelerator y\n").map_err(|_| line!())?;
    if (api.get)(thread, anchor, Some(&mut message), client, key_id, key_id) != 1
        || (message.window, message.id, message.param1, message.param2) != (frame, WM_COMMAND, 0x202, 3)
        || (api.get)(thread, anchor, Some(&mut message), client, key_id, key_id) != 1
        || (message.window, message.id, message.param1 & 0x51, message.param2) != (client, WM_CHAR, 0x50, 0x79)
    {
        return Err(line!());
    }

    write_all(1, b"native PMWIN accelerator z\n").map_err(|_| line!())?;
    if (api.get)(thread, anchor, Some(&mut message), client, key_id, key_id) != 1
        || (message.window, message.id, message.param1, message.param2) != (client, WM_COMMAND, 0x401, 3)
        || (api.get)(thread, anchor, Some(&mut message), client, key_id, key_id) != 1
        || (message.window, message.id, message.param1 & 0x40) != (client, WM_CHAR, 0x40)
        || set_table(thread, anchor, 0, frame) != 1 || set_table(thread, anchor, 0, 0) != 1
        || destroy(frame_table) != 1 || destroy(queue_table) != 1
        || set_focus(thread, HWND_DESKTOP, old_focus) != 1
    {
        return Err(line!());
    }
    ACCEL_TEST_CLIENT.store(0, Relaxed);
    Ok(())
}

#[inline(never)]
fn check_accel_tables(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &Thread<'_>, anchor: u32,
) -> Result<(), u32> {
    use dcpu32_user::{close, lseek, open_mode, unlink, O_CLOEXEC, O_CREAT, O_EXCL, O_RDWR, SEEK_CUR};
    use core::ptr::{null, null_mut};

    let load: extern "C" fn(&Thread<'_>, u32, i32, u16) -> u32 =
        unsafe { core::mem::transmute(entry(102, b"WINLOADACCELTABLE")?) };
    let create: unsafe extern "C" fn(&Thread<'_>, u32, *const u8) -> u32 =
        unsafe { core::mem::transmute(entry(103, b"WINCREATEACCELTABLE")?) };
    let destroy: extern "C" fn(u32) -> u32 =
        unsafe { core::mem::transmute(entry(104, b"WINDESTROYACCELTABLE")?) };
    let copy: unsafe extern "C" fn(u32, *mut u8, u16) -> u16 =
        unsafe { core::mem::transmute(entry(108, b"WINCOPYACCELTABLE")?) };
    let original = [2, 0, 0xb5, 1, 0x12, 0, 0x21, 0, 0, 5, 9, 0, 0x78, 0, 1, 5];
    let mut input = original;
    let handle = unsafe { create(thread, anchor, input.as_ptr()) };
    input.fill(0);
    let empty = unsafe { create(thread, anchor, input.as_ptr()) };
    if handle == 0 || empty == 0 || handle == empty
        || unsafe { create(thread, 0, original.as_ptr()) } != 0
        || unsafe { create(thread, anchor, null()) } != 0
        || unsafe { create(thread, anchor, [0xffu8; 4].as_ptr()) } != 0
        || unsafe { copy(empty, null_mut(), 0) } != 4
        || destroy(empty) != 1
        || unsafe { copy(handle, null_mut(), 0) } != 16
    {
        return Err(line!());
    }
    for limit in [0u16, 1, 3, 4, 5, 9, 10, 15, 16, 24] {
        let mut output = [0xee; 24];
        let count = usize::from(unsafe { copy(handle, output.as_mut_ptr(), limit) });
        if count != usize::from(limit.min(16)) || output[..count] != original[..count]
            || output[count..].iter().any(|&byte| byte != 0xee)
        {
            return Err(line!());
        }
    }
    if destroy(handle) != 1 || destroy(handle) != 0 || unsafe { copy(handle, null_mut(), 0) } != 0 {
        return Err(line!());
    }

    // One RT_ACCELTABLE segment in an OS/2 NE file.
    let mut module = [0; 160];
    module[..2].copy_from_slice(b"MZ");
    module[60] = 64;
    module[64..66].copy_from_slice(b"NE");
    module[64 + 28] = 1;
    module[64 + 34] = 64;
    module[64 + 36] = 72;
    module[64 + 38] = 76;
    module[64 + 50] = 4;
    module[64 + 52] = 1;
    module[64 + 54] = 1;
    module[128..132].copy_from_slice(&[9, 0, 16, 0]);
    module[136..140].copy_from_slice(&[8, 0, 7, 0]);
    module[144..].copy_from_slice(&original);

    let path = b"/tmp/pmwin-accelerator.ne";
    let fd = open_mode(path, O_RDWR | O_CREAT | O_EXCL | O_CLOEXEC, 0o600).map_err(|_| line!())?;
    let result = (|| {
        write_all(fd, &module).map_err(|_| line!())?;
        if load(thread, anchor, fd, 8) != 0 || load(thread, 0, fd, 7) != 0 { return Err(line!()); }
        let loaded = load(thread, anchor, fd, 7);
        if loaded == 0 || loaded == handle || lseek(fd, 0, SEEK_CUR) != Ok(module.len() as i64) {
            return Err(line!());
        }
        Ok(loaded)
    })();
    let closed = close(fd);
    let removed = unlink(path);
    let loaded = result?;
    if closed.is_err() || removed.is_err() { return Err(line!()); }
    let mut output = [0; 16];
    if unsafe { copy(loaded, output.as_mut_ptr(), 16) } != 16 || output != original || destroy(loaded) != 1 {
        return Err(line!());
    }
    Ok(())
}

type SubstituteStrings = unsafe extern "C" fn(&mut Thread<'_>, u32, *const u8, i16, *mut u8) -> i16;

#[inline(never)]
fn check_substitute_strings(substitute: SubstituteStrings, thread: &mut Thread<'_>, hwnd: u32, remote: bool) -> Result<(), u32> {
    let source = c"a%0b%1c%2d%%e%qf%".as_ptr().cast();
    let expected: &[u8] = if remote { b"aremote%1bc%2d%e%qf%\0" } else { b"alocal%1bc%2d%e%qf%\0" };
    let mut output = [b'!'; 32];
    let length = unsafe { substitute(thread, hwnd, source, 32, output.as_mut_ptr()) };
    if length as usize + 1 != expected.len() || &output[..expected.len()] != expected
        || output[expected.len()..].iter().any(|&byte| byte != b'!')
    {
        return Err(line!());
    }
    output.fill(b'!');
    if unsafe { substitute(thread, hwnd, source, 5, output.as_mut_ptr()) } != 4
        || output[..4] != expected[..4] || output[4..6] != [0, b'!']
        || unsafe { substitute(thread, hwnd, source, 1, output.as_mut_ptr()) } != 0
        || output[0] != 0
        || unsafe { substitute(thread, hwnd, source, 0, output.as_mut_ptr().add(5)) } != 0
        || output[5] != b'!'
    {
        return Err(line!());
    }
    Ok(())
}

#[inline(never)]
fn check_detailed_error(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &Thread<'_>, anchor: u32,
    query_position: extern "C" fn(&Thread<'_>, u32, Option<&mut WindowPos>) -> u32,
) -> Result<(), u32> {
    use dcpu32_win_user::pmwin::ErrorInfo;
    let set: SetLastError = unsafe { core::mem::transmute(entry(242, b"WINSETLASTERROR")?) };
    let get: GetLastError = unsafe { core::mem::transmute(entry(243, b"WINGETLASTERROR")?) };
    let details: extern "C" fn(&Thread<'_>, u32) -> *mut ErrorInfo =
        unsafe { core::mem::transmute(entry(244, b"WINGETERRORINFO")?) };
    let free: extern "C" fn(&Thread<'_>, *const ErrorInfo) -> u32 =
        unsafe { core::mem::transmute(entry(245, b"WINFREEERRORINFO")?) };
    if !details(thread, anchor).is_null() || free(thread, core::ptr::null()) != 0 {
        return Err(line!());
    }
    set(thread, anchor, 0x0002_1003);
    if !details(thread, anchor).is_null() || get(thread, anchor) != 0x0002_1003 {
        return Err(line!());
    }
    let mut position = WindowPos::default();
    if query_position(thread, 0, Some(&mut position)) != 0 { return Err(line!()); }
    let first = details(thread, anchor);
    if get(thread, anchor) != 0x0008_1001 || get(thread, 0) != 0 {
        return Err(line!());
    }
    set(thread, 0, 0x0002_1003);
    let second = details(thread, 0);
    if first.is_null() || second.is_null() || first == second || get(thread, anchor) != 0x0002_1003 {
        return Err(line!());
    }
    let info = unsafe { *first };
    if info != (ErrorInfo { fixed_bytes: 20, error: 0x0008_1001, detail_count: 3, message_offsets: 24, binary_data: 20 })
        || unsafe { *second } != info
    {
        return Err(line!());
    }
    let base = first.cast::<u8>();
    let offsets = unsafe { base.add(info.message_offsets as usize).cast::<u16>() };
    let binary_bytes = unsafe { base.add(info.binary_data as usize).cast::<u32>().read() };
    let messages = [
        c"WIN00001E The window handle is invalid.",
        c"WinQueryWindowPos could not find this window.",
        c"Use the handle of an existing window.",
    ];
    for (index, expected) in messages.into_iter().enumerate() {
        let offset = unsafe { offsets.add(index).read() } as usize;
        if unsafe { core::ffi::CStr::from_ptr(base.add(offset).cast()) } != expected {
            return Err(line!());
        }
    }
    let foreign = Thread::new(&mut []);
    if binary_bytes != 0 || !details(&foreign, anchor).is_null() || free(&foreign, first) != 0
        || free(thread, first) != 1 || free(thread, first) != 0
        || unsafe { *second } != info || free(thread, second) != 1
    {
        return Err(line!());
    }
    Ok(())
}

#[inline(never)]
fn check_system_controls(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, hwnd: u32, thread: &Thread<'_>,
) -> Result<(), u32> {
    let switch: extern "C" fn(u32) -> u32 =
        unsafe { core::mem::transmute(entry(198, b"WINSCREENSWITCH")?) };
    let hung: extern "C" fn(Option<&mut u32>, Option<&mut u32>) -> u32 =
        unsafe { core::mem::transmute(entry(200, b"WINQUERYHUNGPROCESS")?) };
    let retain: extern "C" fn(usize) -> u32 =
        unsafe { core::mem::transmute(entry(259, b"LOADMODULEHANDLE")?) };
    let initialize: extern "C" fn() -> u32 =
        unsafe { core::mem::transmute(entry(271, b"WININITIALIZESYSTEM")?) };
    let lock: extern "C" fn(u32) -> u32 =
        unsafe { core::mem::transmute(entry(273, b"WINLOCKSTARTINPUT")?) };
    let query: extern "C" fn(&Thread<'_>, u32, Option<&mut WindowPos>) -> u32 =
        unsafe { core::mem::transmute(entry(10, b"WINQUERYWINDOWPOS")?) };

    let (mut owner, mut tid) = (u32::MAX, u32::MAX);
    let mut before = WindowPos::default();
    let mut after = WindowPos::default();
    let pid = dcpu32_user::getpid().map_err(|_| line!())?;
    if initialize() != 1 { return Err(line!()); }
    if initialize() != 0 { return Err(line!()); }
    if query(thread, hwnd, Some(&mut before)) != 1 { return Err(line!()); }
    if switch(1) != 1 { return Err(line!()); }
    if switch(0) != 1 { return Err(line!()); }
    if query(thread, hwnd, Some(&mut after)) != 1 || after != before { return Err(line!()); }
    if lock(0) != 0 || lock(pid) != 1 { return Err(line!()); }
    if lock(pid) != 0 || lock(0) != 1 || lock(0) != 0 { return Err(line!()); }
    if hung(Some(&mut owner), Some(&mut tid)) != 0 || (owner, tid) != (0, 0) { return Err(line!()); }

    use dcpu32_user::ffi::{dlclose, dlopen, dlsym};
    let handle = unsafe { dlopen(c"/native/libfixture.so".as_ptr(), 2) };
    if handle.is_null() || retain(0) != dcpu32_user::EBADF || retain(handle.addr()) != 0
        || dlclose(handle) != 0
        || unsafe { dlsym(handle, c"library_hook".as_ptr()) }.is_null()
        || dlclose(handle) != 0 || retain(handle.addr()) != dcpu32_user::EBADF
    { return Err(line!()); }
    Ok(())
}

type FsrCall = unsafe extern "C" fn(*const dcpu32_win_user::pmwin::FsrSemaphoreHandle) -> u32;
type FsrCheck = unsafe extern "C" fn(*const dcpu32_win_user::pmwin::FsrSemaphoreHandle) -> u64;

struct FsrProbe {
    enter: FsrCall,
    leave: FsrCall,
    exit: FsrCall,
    check: FsrCheck,
    owner: u64,
    get_register: extern "C" fn(u16) -> u32,
    set_register: extern "C" fn(u16, u32) -> u32,
    register: u16,
    nonblocking: dcpu32_programs::FsrSemaphore,
    blocking: dcpu32_programs::FsrSemaphore,
    waiting: AtomicUsize,
}

unsafe extern "C" fn fsr_probe_worker(argument: *mut core::ffi::c_void) -> *mut core::ffi::c_void {
    let probe = unsafe { &*argument.cast::<FsrProbe>() };
    let nonblocking = probe.nonblocking.as_handle();
    let blocking = probe.blocking.as_handle();
    let transferred = unsafe {
        (probe.check)(nonblocking) == probe.owner && (probe.enter)(nonblocking) == 121
            && (probe.leave)(nonblocking) == dcpu32_user::EPERM
            && (probe.exit)(nonblocking) == 0 && (probe.check)(nonblocking) == u64::MAX
    };
    probe.waiting.store(1, core::sync::atomic::Ordering::Release);
    let isolated = (probe.get_register)(probe.register) == 0
        && (probe.set_register)(probe.register, 0x11ac_41de) == 0
        && (probe.get_register)(probe.register) == 0x11ac_41de;
    let waited = unsafe {
        (probe.enter)(blocking) == 0 && (probe.check)(blocking) == 0
            && (probe.leave)(blocking) == 0
    };
    probe.waiting.store(2, core::sync::atomic::Ordering::Release);
    core::ptr::without_provenance_mut(usize::from(!transferred || !isolated || !waited))
}

#[inline(never)]
fn check_fsr_semaphores(entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>) -> Result<(), u32> {
    use core::sync::atomic::Ordering::Acquire;
    let allocate_registers: extern "C" fn(u16) -> u16 =
        unsafe { core::mem::transmute(entry(255, b"AABALLOCREG")?) };
    let register = allocate_registers(2);
    if register == 0 || allocate_registers(3) != register + 2 { return Err(line!()); }
    let mut probe = FsrProbe {
        enter: unsafe { core::mem::transmute(entry(251, b"FSRSEMENTER")?) },
        leave: unsafe { core::mem::transmute(entry(252, b"FSRSEMLEAVE")?) },
        exit: unsafe { core::mem::transmute(entry(253, b"FSRSEMEXIT")?) },
        check: unsafe { core::mem::transmute(entry(254, b"FSRSEMCHECK")?) },
        get_register: unsafe { core::mem::transmute(entry(256, b"AABGETREG")?) },
        set_register: unsafe { core::mem::transmute(entry(257, b"AABSETREG")?) },
        register,
        owner: u64::from(dcpu32_user::pthread::thread_self()),
        nonblocking: dcpu32_programs::FsrSemaphore::new(false),
        blocking: dcpu32_programs::FsrSemaphore::new(true),
        waiting: AtomicUsize::new(0),
    };
    if (probe.get_register)(register) != 0 || (probe.set_register)(register, 0xcafe_beef) != 0
        || (probe.set_register)(register, 0x91e2_b775) != 0xcafe_beef || allocate_registers(1) != 0
    { return Err(line!()); }
    let nonblocking = probe.nonblocking.as_handle();
    let blocking = probe.blocking.as_handle();
    if unsafe {
        (probe.check)(blocking) != u64::MAX || (probe.enter)(nonblocking) != 0
            || (probe.enter)(nonblocking) != 0 || (probe.enter)(blocking) != 0
            || (probe.enter)(blocking) != 0 || (probe.leave)(blocking) != 0
            || (probe.check)(blocking) != 0
    } { return Err(line!()); }

    let mut tid = 0;
    let argument = core::ptr::from_mut(&mut probe).cast();
    if unsafe { dcpu32_user::ffi::pthread_create(&mut tid, core::ptr::null(), fsr_probe_worker, argument) } != 0 {
        return Err(line!());
    }
    while probe.waiting.load(Acquire) == 0 { let _ = dcpu32_user::process::sched_yield(); }
    let _ = dcpu32_user::process::sched_yield();
    let still_waiting = probe.waiting.load(Acquire) == 1;
    let released = unsafe { (probe.leave)(probe.blocking.as_handle()) };
    let joined = dcpu32_user::pthread::thread_join(tid);
    if !still_waiting || released != 0 || joined != Ok(0)
        || (probe.get_register)(register) != 0x91e2_b775
        || (probe.get_register)(register + 1) != 0
        || unsafe { (probe.check)(probe.blocking.as_handle()) } != u64::MAX
    { return Err(line!()); }
    Ok(())
}

#[inline(never)]
fn check_local_heap(entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>) -> Result<(), u32> {
    use dcpu32_win_user::pmwin::{HeapOptions, NativeHeap, HEAP_MOVEABLE, HEAP_VALIDATE_SIZE};

    let create: extern "C" fn(&HeapOptions, &mut Option<NativeHeap>) -> u32 =
        unsafe { core::mem::transmute(entry(225, b"WINCREATEHEAP")?) };
    let destroy: extern "C" fn(&mut Option<NativeHeap>) -> u32 =
        unsafe { core::mem::transmute(entry(226, b"WINDESTROYHEAP")?) };
    let available: extern "C" fn(Option<&mut NativeHeap>, u32, usize) -> usize =
        unsafe { core::mem::transmute(entry(227, b"WINAVAILMEM")?) };
    let allocate: extern "C" fn(Option<&mut NativeHeap>, usize) -> u32 =
        unsafe { core::mem::transmute(entry(228, b"WINALLOCMEM")?) };
    let resize: extern "C" fn(Option<&mut NativeHeap>, u32, usize, usize) -> u32 =
        unsafe { core::mem::transmute(entry(229, b"WINREALLOCMEM")?) };
    let release: extern "C" fn(Option<&mut NativeHeap>, u32, usize) -> u32 =
        unsafe { core::mem::transmute(entry(230, b"WINFREEMEM")?) };
    let base: extern "C" fn(Option<&mut NativeHeap>) -> *mut u8 =
        unsafe { core::mem::transmute(entry(231, b"WINLOCKHEAP")?) };

    let mut slot = None;
    let options = HeapOptions { initial: 4096, limit: 8192, growth: 512, flags: 0 };
    if create(&options, &mut slot) != 1 || create(&options, &mut slot) != 0
        || available(slot.as_mut(), 0, usize::MAX) != 4096 || available(None, 0, 0) != usize::MAX
    {
        return Err(line!());
    }
    let heap = slot.as_mut().ok_or(line!())?;
    let origin = base(Some(heap));
    let block = allocate(Some(heap), 8);
    let extent = heap.payload_range(block).ok_or(line!())?;
    if origin.is_null() || origin.addr() % 4 != 0 || available(Some(heap), 0, 0) != 4088 {
        return Err(line!());
    }
    unsafe { origin.add(extent.start).cast::<u16>().write(0x96a3) };
    let changed = resize(Some(heap), block, 8, 72);
    let grown = heap.payload_range(changed).ok_or(line!())?;
    let locked = base(Some(heap));
    if locked != origin || grown.start == extent.start || heap.payload_range(block).is_some()
        || unsafe { locked.add(grown.start).cast::<u16>().read() } != 0x96a3
        || release(Some(heap), changed, 71) != changed || release(Some(heap), changed, 72) != 0
        || available(Some(heap), 1, 0) != 4096
    {
        return Err(line!());
    }
    let large = allocate(Some(heap), 6000);
    if large == 0 || base(Some(heap)) != origin || allocate(Some(heap), 8192) != 0
        || destroy(&mut slot) != 0 || destroy(&mut slot) == 0 || !base(slot.as_mut()).is_null()
    {
        return Err(line!());
    }

    let options = HeapOptions { initial: 48, limit: 48, growth: 0, flags: HEAP_MOVEABLE | HEAP_VALIDATE_SIZE };
    if create(&options, &mut slot) != 1 { return Err(line!()); }
    let heap = slot.as_mut().ok_or(line!())?;
    let first = allocate(Some(heap), 8);
    let second = allocate(Some(heap), 8);
    let last = allocate(Some(heap), 24);
    let before = heap.payload_range(second).ok_or(line!())?;
    heap.bytes()[before.clone()].copy_from_slice(b"movable!");
    if last == 0 || release(Some(heap), first, 8) != 0 || available(Some(heap), 0, 0) != 8
        || available(Some(heap), 1, 0) != 16
    {
        return Err(line!());
    }
    let after = heap.payload_range(second).ok_or(line!())?;
    if before.start == after.start || &heap.bytes()[after] != b"movable!" || destroy(&mut slot) != 0 {
        return Err(line!());
    }
    Ok(())
}

#[inline(never)]
fn check_msg_semaphore_wait(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>, anchor: u32, hwnd: u32,
) -> Result<(), u32> {
    use dcpu32_user::{close, pipe2, read, waitpid, EBADF, EINVAL, ETIMEDOUT, O_CLOEXEC};
    use dcpu32_user::signal::{kill, SIGKILL};
    use dcpu32_win_user::pmwin::{MsgSemaphoreWait, PM_REMOVE};

    const UNBLOCK: u16 = 0x4a9;
    const POSTED: u16 = 0x491;
    const REPLY: usize = 0x5a77;
    extern "C" fn unblock(_: &mut Thread<'_>, _: u32, id: u32, fd: usize, _: usize) -> usize {
        if id == u32::from(UNBLOCK) && write_all(fd as i32, b"W").is_ok() { REPLY } else { 0 }
    }

    let one: extern "C" fn(&mut Thread<'_>, i32, i32) -> u32 =
        unsafe { core::mem::transmute(entry(274, b"WINMSGSEMWAIT")?) };
    let many: extern "C" fn(&mut Thread<'_>, &MsgSemaphoreWait<'_>, &mut u16) -> u32 =
        unsafe { core::mem::transmute(entry(275, b"WINMSGMUXSEMWAIT")?) };
    let initialize: extern "C" fn(&mut Thread<'_>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(246, b"WININITIALIZE")?) };
    let create: extern "C" fn(&mut Thread<'_>, u32, i32) -> u32 =
        unsafe { core::mem::transmute(entry(58, b"WINCREATEMSGQUEUE")?) };
    let post_window: extern "C" fn(&mut Thread<'_>, u32, u16, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(69, b"WINPOSTMSG")?) };
    let peek: extern "C" fn(&mut Thread<'_>, u32, Option<&mut Message>, u32, u16, u16, u32) -> u32 =
        unsafe { core::mem::transmute(entry(66, b"WINPEEKMSG")?) };
    let send_window: extern "C" fn(&mut Thread<'_>, u32, u16, usize, usize) -> usize =
        unsafe { core::mem::transmute(entry(61, b"WINSENDMSG")?) };
    let subclass: extern "C" fn(u32, Option<WindowProc>) -> Option<WindowProc> =
        unsafe { core::mem::transmute(entry(37, b"WINSUBCLASSWINDOW")?) };
    let (idle, idle_writer) = pipe2(O_CLOEXEC).map_err(|_| line!())?;
    let (signal, signal_writer) = match pipe2(O_CLOEXEC) {
        Ok(pipe) => pipe,
        Err(_) => {
            let _ = close(idle);
            let _ = close(idle_writer);
            return Err(line!());
        }
    };
    let result = (|| {
        let mut index = u16::MAX;
        if one(thread, -1, 0) != EBADF || one(thread, idle, 0) != ETIMEDOUT
            || many(thread, &MsgSemaphoreWait { descriptors: &[], timeout_ms: 0 }, &mut index) != EINVAL
            || index != u16::MAX || post_window(thread, hwnd, POSTED, 7, 9) != 1
        {
            return Err(line!());
        }
        let previous = subclass(hwnd, Some(unblock)).ok_or(line!())?;
        let waited = (|| {
            let child = dcpu32_user::fork().map_err(|_| line!())?;
            if child == 0 {
                let mut queue_storage = [];
                let mut sender = Thread::new(&mut queue_storage);
                let child_anchor = initialize(&mut sender, 0);
                let queue = create(&mut sender, child_anchor, 2);
                dcpu32_user::exit(i32::from(queue == 0
                    || send_window(&mut sender, hwnd, UNBLOCK, signal_writer as usize, 0) != REPLY));
            }
            let request = MsgSemaphoreWait { descriptors: &[idle, signal], timeout_ms: 5000 };
            if many(thread, &request, &mut index) != 0 || index != 1 {
                let _ = kill(child, SIGKILL);
                let _ = waitpid(child, 0);
                return Err(line!());
            }
            if waitpid(child, 0) != Ok((child, 0)) { return Err(line!()); }
            let mut ready = [0; 1];
            let mut posted = Message::default();
            if one(thread, signal, 0) != 0 || read(signal, &mut ready) != Ok(1) || ready != *b"W"
                || one(thread, signal, 0) != ETIMEDOUT
                || peek(thread, anchor, Some(&mut posted), hwnd, POSTED, POSTED, PM_REMOVE) != 1
                || (posted.id, posted.param1, posted.param2) != (u32::from(POSTED), 7, 9)
            {
                return Err(line!());
            }
            Ok(())
        })();
        if subclass(hwnd, Some(previous)).is_none() { return Err(line!()); }
        waited
    })();
    for fd in [idle, idle_writer, signal, signal_writer] { let _ = close(fd); }
    result
}

#[inline(never)]
fn check_scan_tables(entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>) -> Result<(), u32> {
    use dcpu32_user::{close, lseek, open_mode, unlink, O_CLOEXEC, O_CREAT, O_EXCL, O_RDWR, SEEK_CUR};
    use dcpu32_win_user::pmwin::{KeyboardLayout, KeyboardScanTable};

    type Load = extern "C" fn(i32, u16, u16, u16, &mut Option<KeyboardScanTable>) -> i32;
    type Set = for<'a> extern "C" fn(
        &mut KeyboardLayout<'a>, u16, Option<&'a KeyboardScanTable>, &mut Option<&'a KeyboardScanTable>,
    ) -> i32;
    type Query = for<'a> extern "C" fn(&KeyboardLayout<'a>, u16, &mut Option<&'a KeyboardScanTable>) -> i32;
    let load: Load = unsafe { core::mem::transmute(entry(202, b"WINLOADVKEYGLYPHXLATETBL")?) };
    let set: Set = unsafe { core::mem::transmute(entry(204, b"WINSETVKEYGLYPHXLATETBL")?) };
    let query: Query = unsafe { core::mem::transmute(entry(206, b"WINQUERYVKEYGLYPHXLATETBL")?) };
    let scan: extern "C" fn(&KeyboardLayout<'_>, u16) -> u16 =
        unsafe { core::mem::transmute(entry(209, b"WINVKEYTOSCANID")?) };

    let mut module = [0; 180];
    module[..2].copy_from_slice(b"MZ");
    module[60] = 64;
    module[64..66].copy_from_slice(b"NE");
    module[64 + 28] = 1;
    module[64 + 34] = 64;
    module[64 + 36] = 72;
    module[64 + 38] = 76;
    module[64 + 50] = 4;
    module[64 + 52] = 1;
    module[64 + 54] = 1;
    module[128..132].copy_from_slice(&[9, 0, 36, 0]);
    module[136..140].copy_from_slice(&[12, 0, 1, 1]);
    let data = &mut module[144..];
    data[..6].copy_from_slice(&[22, 0, b'X', b'G', 1, 0]);
    data[8] = 1;
    data[18..24].copy_from_slice(&[1, 0, 22, 0, 24, 0]);
    data[24..].copy_from_slice(&[2, 0, 10, 11, 77, 0, 78, 0, 20, 20, 79, 0]);

    let path = b"/tmp/pmwin-keys.ne";
    let fd = open_mode(path, O_RDWR | O_CREAT | O_EXCL | O_CLOEXEC, 0o600).map_err(|_| line!())?;
    let result = (|| {
        write_all(fd, &module).map_err(|_| line!())?;
        let mut loaded = None;
        let mut glyph = None;
        if load(fd, 1, 1, 1, &mut loaded) != 1
            || load(fd, 1, 1, 0, &mut loaded) != 0
            || load(-1, u16::MAX, u16::MAX, 0, &mut glyph) != 1
            || lseek(fd, 0, SEEK_CUR) != Ok(module.len() as i64)
        {
            return Err(line!());
        }
        let custom = loaded.as_ref().ok_or(line!())?;
        let mut layout = KeyboardLayout::default();
        let mut previous = None;
        let mut found = None;
        if scan(&layout, 32) != 59 || scan(&layout, u16::MAX) != 53
            || set(&mut layout, 1, glyph.as_ref(), &mut previous) != -1 || previous.is_some()
            || set(&mut layout, 1, Some(custom), &mut previous) != 1
            || query(&layout, 1, &mut found) != 1
            || found.is_none_or(|found| !core::ptr::eq(custom, found))
            || query(&layout, 2, &mut found) != -1
            || scan(&layout, 77) != 10 || scan(&layout, 78) != 11 || scan(&layout, 79) != 20
            || scan(&layout, 32) != 20
        {
            return Err(line!());
        }
        let system = previous;
        if set(&mut layout, 1, None, &mut previous) != 1
            || query(&layout, 1, &mut found) != 1 || found.is_some() || scan(&layout, 32) != 0
            || set(&mut layout, 1, system, &mut previous) != 1 || previous.is_some()
            || scan(&layout, 32) != 59
        {
            return Err(line!());
        }
        Ok(())
    })();
    let closed = close(fd).map_err(|_| line!());
    let removed = unlink(path).map_err(|_| line!());
    result.and(closed).and(removed)
}

#[inline(never)]
fn check_character_tables(entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>) -> Result<(), u32> {
    use dcpu32_user::{close, lseek, open_mode, unlink, O_CLOEXEC, O_CREAT, O_EXCL, O_RDWR, SEEK_CUR};
    use dcpu32_win_user::pmwin::KeyboardCharacterTable;

    type Load = extern "C" fn(i32, u16, &mut Option<KeyboardCharacterTable>) -> i32;
    type Set = for<'a> extern "C" fn(
        &mut Option<&'a KeyboardCharacterTable>, Option<&'a KeyboardCharacterTable>,
    ) -> Option<&'a KeyboardCharacterTable>;
    type Query = for<'a> extern "C" fn(&Option<&'a KeyboardCharacterTable>) -> Option<&'a KeyboardCharacterTable>;
    let load: Load = unsafe { core::mem::transmute(entry(203, b"WINLOADCHARXLATETBL")?) };
    let set: Set = unsafe { core::mem::transmute(entry(205, b"WINSETCHARXLATETBL")?) };
    let query: Query = unsafe { core::mem::transmute(entry(207, b"WINQUERYCHARXLATETBL")?) };

    let mut system = None;
    if load(-1, 0, &mut system) != 1 || load(-1, u16::MAX, &mut system) != 0 {
        return Err(line!());
    }
    let system = system.as_ref().ok_or(line!())?;
    if system.code_page() != 437 || system.character(65) != Some(65)
        || system.character(239) != Some(39) || system.character(189).is_some()
    {
        return Err(line!());
    }

    let mut module = [0; 166];
    module[..2].copy_from_slice(b"MZ");
    module[60] = 64;
    module[64..66].copy_from_slice(b"NE");
    module[64 + 28] = 1;
    module[64 + 34] = 64;
    module[64 + 36] = 72;
    module[64 + 38] = 76;
    module[64 + 50] = 4;
    module[64 + 52] = 1;
    module[64 + 54] = 1;
    module[128..132].copy_from_slice(&[9, 0, 22, 0]);
    module[136..140].copy_from_slice(&[14, 0, 0x52, 3]);
    module[144..].copy_from_slice(&[
        14, 0, b'X', b'C', 0x52, 3, 1, 0, 14, 0, 0, 0, 0, 0,
        65, 0, 66, 0, 0x21, 0, 0x3f, 0,
    ]);

    let path = b"/tmp/pmwin-characters.ne";
    let fd = open_mode(path, O_RDWR | O_CREAT | O_EXCL | O_CLOEXEC, 0o600).map_err(|_| line!())?;
    let result = (|| {
        write_all(fd, &module).map_err(|_| line!())?;
        let mut loaded = None;
        if load(fd, 850, &mut loaded) != 1 || load(fd, 437, &mut loaded) != 0
            || lseek(fd, 0, SEEK_CUR) != Ok(module.len() as i64)
        {
            return Err(line!());
        }
        let custom = loaded.as_ref().ok_or(line!())?;
        if custom.code_page() != 850 || custom.character(65) != Some(0x21)
            || custom.character(66) != Some(0x3f) || custom.character(67).is_some()
        {
            return Err(line!());
        }
        let mut selected = Some(system);
        if set(&mut selected, Some(custom)).is_none_or(|old| !core::ptr::eq(old, system))
            || query(&selected).is_none_or(|table| !core::ptr::eq(table, custom))
            || set(&mut selected, None).is_none_or(|old| !core::ptr::eq(old, custom))
            || query(&selected).is_some() || set(&mut selected, Some(system)).is_some()
        {
            return Err(line!());
        }
        Ok(())
    })();
    let closed = close(fd).map_err(|_| line!());
    let removed = unlink(path).map_err(|_| line!());
    result.and(closed).and(removed)
}

#[inline(never)]
fn check_key_translation(entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>) -> Result<(), u32> {
    use dcpu32_win_user::pmwin::{
        KeyComposition, KeyboardCharacterTable, KeyboardComposition, KeyboardDeadKey, KeyboardLayout,
        KeyboardTranslation, WM_CHAR,
    };

    let translate: extern "C" fn(
        &mut KeyboardTranslation, &KeyboardLayout<'_>, &KeyboardCharacterTable, &KeyboardComposition<'_>, &mut Message,
    ) -> u32 = unsafe { core::mem::transmute(entry(208, b"WINVKEYGLYPHCHARXLATE")?) };
    let mut state = KeyboardTranslation::default();
    let layout = KeyboardLayout::default();
    let charset = KeyboardCharacterTable::system(850, |byte| byte);
    let no_dead_keys = KeyboardComposition { dead_keys: &[] };
    let acute = KeyboardComposition { dead_keys: &[KeyboardDeadKey {
        glyph: 39, accent: 39, combinations: &[KeyComposition { glyph: 97, combined: 160 }],
    }] };
    for (scan, input, flags, character, virtual_key, status, composition) in [
        (0x1e, 4, 5, 97, 0, 1, &no_dead_keys),
        (0x2a, 4, 6, 0, 9, 1, &no_dead_keys),
        (0x1e, 12, 13, 65, 0, 1, &no_dead_keys),
        (0x2a, 68, 70, 0, 9, 1, &no_dead_keys),
        (0x3b, 4, 6, 0, 32, 1, &no_dead_keys),
        (0x1e, 68, 68, 0, 0, 0, &no_dead_keys),
        (0x28, 4, 0x205, 39, 0, 1, &acute),
        (0x1e, 4, 0x405, 160, 0, 1, &acute),
        (0x28, 4, 0x205, 39, 0, 1, &acute),
        (0x2d, 4, 0x805, 120, 0, 1, &acute),
    ] {
        let header = scan << 24 | 1 << 16;
        let mut message = Message { id: WM_CHAR, param1: header | input, ..Message::default() };
        if translate(&mut state, &layout, &charset, composition, &mut message) != status
            || message.param1 != header | flags || message.param2 != virtual_key << 16 | character
        {
            return Err(line!());
        }
    }
    Ok(())
}

#[inline(never)]
fn check_text_resources(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &Thread<'_>, anchor: u32,
) -> Result<(), u32> {
    use dcpu32_user::{close, lseek, open_mode, unlink, O_CLOEXEC, O_CREAT, O_EXCL, O_RDWR, SEEK_CUR};

    type Load = unsafe extern "C" fn(&Thread<'_>, u32, i32, u16, i16, *mut u8) -> i16;
    let string: Load = unsafe { core::mem::transmute(entry(157, b"WINLOADSTRING")?) };
    let message: Load = unsafe { core::mem::transmute(entry(158, b"WINLOADMESSAGE")?) };

    // Two resource types with the same block ID, followed by a truncated block.
    let mut module = [0; 245];
    module[..2].copy_from_slice(b"MZ");
    module[60] = 64;
    module[64..66].copy_from_slice(b"NE");
    module[64 + 28] = 3;
    module[64 + 34] = 64;
    module[64 + 36] = 88;
    module[64 + 38] = 100;
    module[64 + 50] = 4;
    module[64 + 52] = 3;
    module[64 + 54] = 1;
    for (index, (sector, size, kind, id)) in [(11, 32, 5, 2), (13, 32, 10, 2), (15, 5, 5, 3)].into_iter().enumerate() {
        let segment = 128 + index * 8;
        module[segment..segment + 4].copy_from_slice(&[sector, 0, size, 0]);
        let resource = 152 + index * 4;
        module[resource..resource + 4].copy_from_slice(&[kind, 0, id, 0]);
    }
    let strings = b"\x52\x03\0\x05alpha";
    let messages = b"\x52\x03\0\x08Message!\x03x\x82y\x04abc\0";
    module[176..176 + strings.len()].copy_from_slice(strings);
    module[208..208 + messages.len()].copy_from_slice(messages);
    module[240..].copy_from_slice(&[0x52, 3, 10, b'x', b'y']);

    let path = b"/tmp/pmwin-text.ne";
    let fd = open_mode(path, O_RDWR | O_CREAT | O_EXCL | O_CLOEXEC, 0o600).map_err(|_| line!())?;
    let result = (|| {
        write_all(fd, &module).map_err(|_| line!())?;
        let cases: [(Load, u16, i16, i16, &[u8]); 11] = [
            (string, 17, 12, 5, b"alpha\0"),
            (string, 17, 4, 3, b"alp\0"),
            (string, 17, 1, 0, b"\0"),
            (string, 17, 0, 0, b""),
            (string, 17, -1, 0, b""),
            (string, 16, 12, 0, b"\0"),
            (string, 32, 12, 0, b""),
            (string, 48, 12, 0, b""),
            (message, 17, 12, 8, b"Message!\0"),
            (message, 18, 12, 3, b"x\x82y\0"),
            (message, 19, 12, 4, b"abc\0\0"),
        ];
        for (load, id, limit, count, expected) in cases {
            let mut output = [0xee; 12];
            if unsafe { load(thread, anchor, fd, id, limit, output.as_mut_ptr()) } != count
                || &output[..expected.len()] != expected || output[expected.len()..].iter().any(|&byte| byte != 0xee)
            {
                return Err(line!());
            }
        }
        if unsafe { string(thread, anchor, fd, 17, 1, core::ptr::null_mut()) } != 0
            || lseek(fd, 0, SEEK_CUR) != Ok(module.len() as i64)
        {
            return Err(line!());
        }
        Ok(())
    })();
    let closed = close(fd);
    let removed = unlink(path);
    result?;
    if closed.is_err() || removed.is_err() { return Err(line!()); }
    Ok(())
}

#[inline(never)]
fn check_standard_frame_resources(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>,
) -> Result<(), u32> {
    use dcpu32_user::{close, lseek, open_mode, unlink, O_CLOEXEC, O_CREAT, O_EXCL, O_RDWR, SEEK_CUR};
    use dcpu32_win_user::pmwin::{CreateStdWindow, FrameCreateData, PointerImage, WM_QUERYICON};

    const FLAGS: u32 = 0xc000;
    const ID: u16 = 7;
    let create: unsafe extern "C" fn(&mut Thread<'_>, &CreateStdWindow) -> u32 =
        unsafe { core::mem::transmute(entry(140, b"WINCREATESTDWINDOW")?) };
    let controls: unsafe extern "C" fn(&mut Thread<'_>, u32, *const FrameCreateData, *const u8, u32) -> u32 =
        unsafe { core::mem::transmute(entry(141, b"WINCREATEFRAMECONTROLS")?) };
    let send: SendWindow = unsafe { core::mem::transmute(entry(61, b"WINSENDMSG")?) };
    let query: extern "C" fn(&mut Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(107, b"WINQUERYACCELTABLE")?) };
    let info: extern "C" fn(u32, Option<&mut PointerImage>) -> u32 =
        unsafe { core::mem::transmute(entry(90, b"WINQUERYPOINTERINFO")?) };
    let copy: unsafe extern "C" fn(u32, *mut u8, u16) -> u16 =
        unsafe { core::mem::transmute(entry(108, b"WINCOPYACCELTABLE")?) };
    let destroy: DestroyWindow = unsafe { core::mem::transmute(entry(7, b"WINDESTROYWINDOW")?) };

    let table = [1, 0, 0xb5, 1, 0x12, 0, 0x21, 0, 0, 5];
    let mut module = [0; 218];
    module[..2].copy_from_slice(b"MZ");
    module[60] = 64;
    module[64..66].copy_from_slice(b"NE");
    module[64 + 28] = 2;
    module[64 + 34] = 64;
    module[64 + 36] = 80;
    module[64 + 38] = 88;
    module[64 + 50] = 4;
    module[64 + 52] = 2;
    module[64 + 54] = 1;
    module[128..132].copy_from_slice(&[10, 0, 36, 0]);
    module[136..140].copy_from_slice(&[13, 0, 10, 0]);
    module[144..152].copy_from_slice(&[1, 0, ID as u8, 0, 8, 0, ID as u8, 0]);
    let icon = &mut module[160..196];
    icon[..2].copy_from_slice(b"IC");
    icon[2] = 36;
    icon[6..10].copy_from_slice(&[2, 0, 1, 0]);
    icon[10] = 28;
    icon[14..22].copy_from_slice(&[4, 0, 2, 0, 1, 0, 1, 0]);
    icon[25..28].fill(255);
    icon[28] = 0x80;
    module[208..].copy_from_slice(&table);

    let path = b"/tmp/pmwin-frame-assets.ne";
    let fd = open_mode(path, O_RDWR | O_CREAT | O_EXCL | O_CLOEXEC, 0o600).map_err(|_| line!())?;
    let result = (|| {
        write_all(fd, &module).map_err(|_| line!())?;
        let spec = CreateStdWindow {
            parent: HWND_DESKTOP, style: 0, flags: &FLAGS, client_class: core::ptr::null(),
            title: core::ptr::null(), client_style: 0, module: fd as u32, id: ID, client: core::ptr::null_mut(),
        };
        let empty = unsafe { create(thread, &CreateStdWindow { id: ID + 1, ..spec }) };
        let frame = unsafe { create(thread, &spec) };
        let anchor = thread.anchor();
        if empty == 0 || frame == 0 || send(thread, empty, WM_QUERYICON as u16, 0, 0) != 0
            || query(thread, anchor, empty) != 0 || destroy(thread, empty) != 1
        { return Err(line!()); }

        let icon = send(thread, frame, WM_QUERYICON as u16, 0, 0) as u32;
        let accel = query(thread, anchor, frame);
        let mut info_buffer = PointerImage::default();
        let mut copied = [0; 10];
        if info(icon, Some(&mut info_buffer)) != 1 || unsafe { copy(accel, copied.as_mut_ptr(), 10) } != 10
            || copied != table || lseek(fd, 0, SEEK_CUR) != Ok(module.len() as i64)
        { return Err(line!()); }

        let replace = FrameCreateData {
            size: core::mem::size_of::<FrameCreateData>() as u16, flags: FLAGS, module: 0, resource_id: ID,
        };
        if unsafe { controls(thread, frame, &replace, core::ptr::null(), fd as u32) } != 1 {
            return Err(line!());
        }
        let new_icon = send(thread, frame, WM_QUERYICON as u16, 0, 0) as u32;
        let new_accel = query(thread, anchor, frame);
        if new_icon == icon || new_accel == accel || info(icon, Some(&mut info_buffer)) != 0
            || unsafe { copy(accel, core::ptr::null_mut(), 0) } != 0
            || info(new_icon, Some(&mut info_buffer)) != 1 || unsafe { copy(new_accel, core::ptr::null_mut(), 0) } != 10
            || destroy(thread, frame) != 1 || info(new_icon, Some(&mut info_buffer)) != 0
            || unsafe { copy(new_accel, core::ptr::null_mut(), 0) } != 0
        { return Err(line!()); }
        Ok(())
    })();
    let closed = close(fd).map_err(|_| line!());
    let removed = unlink(path).map_err(|_| line!());
    result.and(closed).and(removed)
}

#[inline(never)]
fn check_main_window_order(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>,
) -> Result<(), u32> {
    use dcpu32_win_user::pmwin::{CreateStdWindow, QW_NEXTTOP, QW_PREVTOP, SWP_SHOW};

    let create: unsafe extern "C" fn(&mut Thread<'_>, &CreateStdWindow) -> u32 =
        unsafe { core::mem::transmute(entry(140, b"WINCREATESTDWINDOW")?) };
    let query: extern "C" fn(&Thread<'_>, u32, u16, u32) -> u32 =
        unsafe { core::mem::transmute(entry(25, b"WINQUERYWINDOW")?) };
    let lock: LockWindow = unsafe { core::mem::transmute(entry(38, b"WINLOCKWINDOW")?) };
    let count: QueryLockCount = unsafe { core::mem::transmute(entry(39, b"WINQUERYWINDOWLOCKCOUNT")?) };
    let destroy: DestroyWindow = unsafe { core::mem::transmute(entry(7, b"WINDESTROYWINDOW")?) };
    let set_pos: SetWindowPos = unsafe { core::mem::transmute(entry(8, b"WINSETWINDOWPOS")?) };
    let show: extern "C" fn(&mut Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(13, b"WINSHOWWINDOW")?) };
    let enable: EnableWindow = unsafe { core::mem::transmute(entry(11, b"WINENABLEWINDOW")?) };
    let spec = CreateStdWindow {
        parent: HWND_DESKTOP, style: 0, flags: &0, client_class: core::ptr::null(),
        title: core::ptr::null(), client_style: 0, module: 0, id: 0, client: core::ptr::null_mut(),
    };
    let mut frames = [0; 3];
    for frame in &mut frames {
        *frame = unsafe { create(thread, &spec) };
        let pos = WindowPos {
            flags: SWP_SHOW | SWP_ZORDER | SWP_MOVE | SWP_SIZE, x: 10, y: 10,
            width: 80, height: 50, behind: HWND_TOP, window: *frame, ..WindowPos::default()
        };
        if *frame == 0 || set_pos(thread, &pos) != 1 { return Err(line!()); }
    }
    let [first, second, third] = frames;
    if query(thread, HWND_DESKTOP, QW_NEXTTOP, 0) != third { return Err(line!()); }
    if query(thread, third, QW_NEXTTOP, 1) != second || count(thread, second) != 1 { return Err(line!()); }
    if lock(thread, second, 0) != second || count(thread, second) != 0 { return Err(line!()); }
    if query(thread, second, QW_NEXTTOP, 0) != first
        || query(thread, first, QW_PREVTOP, 0) != second
        || query(thread, second, QW_PREVTOP, 0) != third
    { return Err(line!()); }
    if show(thread, second, 0) != 1 || query(thread, third, QW_NEXTTOP, 0) != first { return Err(line!()); }
    if show(thread, second, 1) != 1 || enable(thread, second, 0) != 1
        || query(thread, third, QW_NEXTTOP, 0) != first
    { return Err(line!()); }
    for frame in frames {
        if destroy(thread, frame) != 1 { return Err(line!()); }
    }
    Ok(())
}

struct OwnedFrameReceiver {
    initialize: Initialize,
    create_queue: CreateQueue,
    destroy_queue: DestroyQueue,
    get: GetMsg,
    query: extern "C" fn(&Thread<'_>, u32, Option<&mut WindowPos>) -> u32,
    rebind: extern "C" fn(&Thread<'_>, u32, i16, u32) -> u32,
    report: i32,
    window: u32,
    source: u32,
}

const FRAME_MOVE_COMPLETE: u16 = 0x1702;

unsafe extern "C" fn receive_owned_frame(argument: *mut core::ffi::c_void) -> *mut core::ffi::c_void {
    let probe = unsafe { Box::from_raw(argument.cast::<OwnedFrameReceiver>()) };
    let result = (|| {
        let mut thread = Thread::new(&mut []);
        let hab = (probe.initialize)(&mut thread, 0);
        let queue = (probe.create_queue)(&mut thread, hab, 3);
        write_all(probe.report, &queue.to_le_bytes()).map_err(|_| line!())?;
        if queue == 0 { return Err(line!()); }
        let mut message = Message::default();
        if (probe.get)(&mut thread, hab, Some(&mut message), 0, FRAME_MOVE_COMPLETE, FRAME_MOVE_COMPLETE) != 1 {
            return Err(line!());
        }
        let mut position = WindowPos::default();
        let correct = (probe.query)(&thread, probe.window, Some(&mut position)) == 1
            && (position.x, position.y, position.width, position.height) == (195, 134, 74, 55);
        if (probe.rebind)(&thread, probe.window, dcpu32_win_user::pmwin::QWL_HMQ, probe.source) != 1
            || (probe.destroy_queue)(&mut thread, queue) != 1 || !correct
        {
            return Err(line!());
        }
        Ok(())
    })();
    core::ptr::without_provenance_mut(result.err().unwrap_or(0) as usize)
}

#[inline(never)]
fn check_foreign_process_windows(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>,
) -> Result<(), u32> {
    use dcpu32_user::{close, exit, fork, pipe, read, waitpid};
    use dcpu32_win_user::pmwin::{QWL_HMQ, WC_FRAME};

    const FINISH: u16 = 0x1703;
    const REPARENT_AT: i32 = 101;
    type Reparent = extern "C" fn(&Thread<'_>, u32, u32, u32) -> u32;
    static SET_PARENT: AtomicUsize = AtomicUsize::new(0);
    static FRAME_PROC: AtomicUsize = AtomicUsize::new(0);
    static ALTERNATE_PARENT: AtomicU32 = AtomicU32::new(0);

    extern "C" fn procedure(thread: &mut Thread<'_>, hwnd: u32, id: u32, first: usize, second: usize) -> usize {
        if id == dcpu32_win_user::pmwin::WM_ADJUSTWINDOWPOS && thread.in_send_message() && first != 0
            && unsafe { (*(first as *const WindowPos)).x } == REPARENT_AT
        {
            let set_parent: Reparent = unsafe { core::mem::transmute(SET_PARENT.load(Relaxed)) };
            set_parent(thread, hwnd, ALTERNATE_PARENT.load(Relaxed), 0);
        }
        let frame: WindowProc = unsafe { core::mem::transmute(FRAME_PROC.load(Relaxed)) };
        frame(thread, hwnd, id, first, second)
    }
    let initialize: Initialize = unsafe { core::mem::transmute(entry(246, b"WININITIALIZE")?) };
    let create_queue: CreateQueue = unsafe { core::mem::transmute(entry(58, b"WINCREATEMSGQUEUE")?) };
    let create: CreateHwnd = unsafe { core::mem::transmute(entry(6, b"WINCREATEWINDOW")?) };
    let destroy: DestroyWindow = unsafe { core::mem::transmute(entry(7, b"WINDESTROYWINDOW")?) };
    let get: extern "C" fn(&mut Thread<'_>, u32, Option<&mut Message>, u32, u16, u16) -> u32 =
        unsafe { core::mem::transmute(entry(65, b"WINGETMSG")?) };
    let post: extern "C" fn(&mut Thread<'_>, u32, u16, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(69, b"WINPOSTMSG")?) };
    let set: SetWindowPos = unsafe { core::mem::transmute(entry(8, b"WINSETWINDOWPOS")?) };
    let multi: unsafe extern "C" fn(&mut Thread<'_>, u32, *const WindowPos, u16) -> u32 =
        unsafe { core::mem::transmute(entry(9, b"WINSETMULTWINDOWPOS")?) };
    let subclass: extern "C" fn(u32, Option<WindowProc>) -> Option<WindowProc> =
        unsafe { core::mem::transmute(entry(37, b"WINSUBCLASSWINDOW")?) };
    let reparent: Reparent = unsafe { core::mem::transmute(entry(23, b"WINSETPARENT")?) };
    SET_PARENT.store(reparent as usize, Relaxed);
    let query: extern "C" fn(&Thread<'_>, u32, Option<&mut WindowPos>) -> u32 =
        unsafe { core::mem::transmute(entry(10, b"WINQUERYWINDOWPOS")?) };
    let relation: extern "C" fn(&Thread<'_>, u32, u16, u32) -> u32 =
        unsafe { core::mem::transmute(entry(25, b"WINQUERYWINDOW")?) };
    let queue_for: extern "C" fn(&Thread<'_>, u32, i16) -> u32 =
        unsafe { core::mem::transmute(entry(31, b"WINQUERYWINDOWULONG")?) };

    let process_for: extern "C" fn(&Thread<'_>, u32, Option<&mut u32>, Option<&mut u32>) -> u32 =
        unsafe { core::mem::transmute(entry(27, b"WINQUERYWINDOWPROCESS")?) };
    let caller = dcpu32_user::getpid().map_err(|_| line!())?;
    let queue = thread.current_queue((caller, dcpu32_user::pthread::thread_self())).ok_or(line!())?;

    let spec = CreateWindow {
        parent: HWND_DESKTOP, class: WC_FRAME as usize as *const u8, text: core::ptr::null(),
        style: 0, x: 30, y: 40, width: 70, height: 50, owner: 0, behind: HWND_TOP, id: 0,
        control: core::ptr::null(), presentation: core::ptr::null(),
    };
    let (reader, writer) = pipe().map_err(|_| line!())?;
    let pid = fork().map_err(|_| line!())?;
    if pid == 0 {
        let _ = close(reader);
        let mut storage = [];
        let mut receiver = Thread::new(&mut storage);
        let anchor = initialize(&mut receiver, 0);
        let queue = create_queue(&mut receiver, anchor, 8);
        let foreign = if queue == 0 { 0 } else { unsafe { create(&mut receiver, &spec) } };
        let alternate = if foreign == 0 { 0 } else { unsafe { create(&mut receiver, &spec) } };
        if alternate == 0 { exit(1); }
        let Some(old) = subclass(foreign, Some(procedure)) else { exit(1); };
        FRAME_PROC.store(old as usize, Relaxed);
        ALTERNATE_PARENT.store(alternate, Relaxed);
        if write_all(writer, &foreign.to_le_bytes()).is_err() || close(writer).is_err() {
            exit(1);
        }
        let passed = get(&mut receiver, anchor, Some(&mut Message::default()), foreign, FINISH, FINISH) == 1
            && destroy(&mut receiver, foreign) == 1;
        exit(i32::from(!passed));
    }
    close(writer).map_err(|_| line!())?;
    let mut handle = [0; 4];
    let received = read(reader, &mut handle) == Ok(handle.len());
    close(reader).map_err(|_| line!())?;
    let foreign = u32::from_le_bytes(handle);
    if !received || foreign == 0 {
        let _ = waitpid(pid, 0);
        return Err(line!());
    }

    let checked = (|| {
        let request = WindowPos {
            flags: SWP_MOVE | SWP_SIZE, x: 42, y: 51, width: 83, height: 61,
            window: foreign, ..WindowPos::default()
        };
        let mut process = 0;
        if process_for(thread, foreign, Some(&mut process), None) != 1 || process != pid as u32 {
            return Err(line!());
        }
        let mut actual = WindowPos::default();
        if set(thread, &request) != 1 || query(thread, foreign, Some(&mut actual)) != 1
            || (actual.x, actual.y, actual.width, actual.height) != (42, 51, 83, 61)
        { return Err(line!()); }

        let child = unsafe { create(thread, &CreateWindow { parent: foreign, ..spec }) };
        let owned = unsafe { create(thread, &CreateWindow { owner: foreign, ..spec }) };
        if child == 0 || owned == 0 || relation(thread, child, QW_PARENT, 0) != foreign
            || relation(thread, owned, QW_OWNER, 0) != foreign
            || queue_for(thread, child, QWL_HMQ) != queue || queue_for(thread, owned, QWL_HMQ) != queue
            || destroy(thread, child) != 1
        { return Err(line!()); }

        let peer = unsafe { create(thread, &spec) };
        let request = [
            WindowPos { flags: SWP_MOVE, x: 51, y: 58, window: foreign, ..WindowPos::default() },
            WindowPos { flags: SWP_MOVE, x: 70, y: 83, window: peer, ..WindowPos::default() },
        ];
        let query_xy = |thread: &Thread<'_>, hwnd| {
            let mut position = WindowPos::default();
            (query(thread, hwnd, Some(&mut position)) == 1).then_some((position.x, position.y))
        };
        let anchor = thread.anchor();
        if peer == 0 || unsafe { multi(thread, anchor, request.as_ptr(), request.len() as u16) } != 1
            || query_xy(thread, foreign) != Some((51, 58)) || query_xy(thread, peer) != Some((70, 83))
            || query_xy(thread, owned) != Some((39, 47)) || destroy(thread, owned) != 1
        { return Err(line!()); }

        let changed_parent = [
            WindowPos { x: 99, ..request[1] },
            WindowPos { x: REPARENT_AT, ..request[0] },
        ];
        if unsafe { multi(thread, anchor, changed_parent.as_ptr(), changed_parent.len() as u16) } != 0
            || query_xy(thread, peer) != Some((70, 83)) || query_xy(thread, foreign) != Some((51, 58))
            || relation(thread, foreign, QW_PARENT, 0) == DESKTOP_WINDOW
            || destroy(thread, peer) != 1
        { return Err(line!()); }
        Ok(())
    })();
    if post(thread, foreign, FINISH, 0, 0) != 1 || waitpid(pid, 0) != Ok((pid, 0)) { return Err(line!()); }
    checked
}

#[inline(never)]
fn check_owned_frame_placement(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>,
) -> Result<(), u32> {
    use dcpu32_win_user::pmwin::{
        CreateStdWindow, FI_ACTIVATEOK, FI_FRAME, FI_NOMOVEWITHOWNER, FI_OWNERHIDE,
        FS_NOMOVEWITHOWNER, SWP_MINIMIZE, SWP_RESTORE, SWP_SHOW, WM_BUTTON1DOWN, WM_OWNERPOSCHANGE, WM_QUERYFRAMEINFO,
    };

    static FRAME_PROC: AtomicUsize = AtomicUsize::new(0);
    static MOVE_NOTICE: AtomicU32 = AtomicU32::new(0);
    static REMOTE_NOTICE: AtomicU32 = AtomicU32::new(0);
    static REMOTE_COMMIT: AtomicU32 = AtomicU32::new(0);
    extern "C" fn owned_frame(
        thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize,
    ) -> usize {
        let frame: WindowProc = unsafe { core::mem::transmute(FRAME_PROC.load(Relaxed)) };
        let result = frame(thread, hwnd, message, first, second);
        if message == WM_OWNERPOSCHANGE && first != 0 && second != 0 {
            let position = unsafe { &mut *(first as *mut WindowPos) };
            let owner = unsafe { &*(second as *const WindowPos) };
            if position.window == hwnd && owner.flags & SWP_MOVE != 0 && position.flags & SWP_MOVE != 0 {
                MOVE_NOTICE.fetch_add(1, Relaxed);
                if thread.in_send_message() { REMOTE_NOTICE.store(dcpu32_user::pthread::thread_self(), Relaxed); }
                position.x += 5;
            }
        }
        if message == dcpu32_win_user::pmwin::WM_WINDOWPOSCHANGED && thread.in_send_message() {
            let positions = unsafe { &*(first as *const [WindowPos; 2]) };
            if positions[0].window == hwnd && positions[0].x - positions[1].x == 15 {
                REMOTE_COMMIT.store(dcpu32_user::pthread::thread_self(), Relaxed);
            }
        }
        result
    }

    let create: unsafe extern "C" fn(&mut Thread<'_>, &CreateStdWindow) -> u32 =
        unsafe { core::mem::transmute(entry(140, b"WINCREATESTDWINDOW")?) };
    let set_owner: extern "C" fn(&Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(24, b"WINSETOWNER")?) };
    let query: extern "C" fn(&Thread<'_>, u32, Option<&mut WindowPos>) -> u32 =
        unsafe { core::mem::transmute(entry(10, b"WINQUERYWINDOWPOS")?) };
    let set: SetWindowPos = unsafe { core::mem::transmute(entry(8, b"WINSETWINDOWPOS")?) };
    let multi: unsafe extern "C" fn(&mut Thread<'_>, u32, *const WindowPos, u16) -> u32 =
        unsafe { core::mem::transmute(entry(9, b"WINSETMULTWINDOWPOS")?) };
    let show: extern "C" fn(&mut Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(13, b"WINSHOWWINDOW")?) };
    let activate: extern "C" fn(&mut Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(79, b"WINSETACTIVEWINDOW")?) };
    let active: QueryFocus = unsafe { core::mem::transmute(entry(80, b"WINQUERYACTIVEWINDOW")?) };
    let visible: extern "C" fn(&Thread<'_>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(15, b"WINISWINDOWVISIBLE")?) };
    let enable: EnableWindow = unsafe { core::mem::transmute(entry(11, b"WINENABLEWINDOW")?) };
    let set_bits: extern "C" fn(&Thread<'_>, u32, i16, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(278, b"WINSETWINDOWBITS")?) };
    let subclass: extern "C" fn(u32, Option<WindowProc>) -> Option<WindowProc> =
        unsafe { core::mem::transmute(entry(37, b"WINSUBCLASSWINDOW")?) };
    let send: SendWindow = unsafe { core::mem::transmute(entry(61, b"WINSENDMSG")?) };
    let destroy: DestroyWindow = unsafe { core::mem::transmute(entry(7, b"WINDESTROYWINDOW")?) };
    let lock_count: QueryLockCount = unsafe { core::mem::transmute(entry(39, b"WINQUERYWINDOWLOCKCOUNT")?) };
    let spec = CreateStdWindow {
        parent: HWND_DESKTOP, style: 0, flags: &0, client_class: core::ptr::null(),
        title: core::ptr::null(), client_style: 0, module: 0, id: 0, client: core::ptr::null_mut(),
    };
    let mut frames = [0; 3];
    for (hwnd, [x, y, width, height]) in frames.iter_mut().zip([[20, 40, 100, 80], [150, 100, 70, 50], [280, 160, 60, 30]]) {
        *hwnd = unsafe { create(thread, &spec) };
        if *hwnd == 0 || set(thread, &WindowPos {
            flags: SWP_MOVE | SWP_SIZE | SWP_SHOW, x, y, width, height, window: *hwnd, ..WindowPos::default()
        }) != 1 { return Err(line!()); }
    }
    let [first, second, third] = frames;
    let info = |thread: &mut Thread<'_>, frame| send(thread, frame, WM_QUERYFRAMEINFO as u16, 0, 0) as u32;
    if set_owner(thread, second, first) != 1 || set_owner(thread, third, second) != 1
        || info(thread, second) != FI_FRAME | FI_OWNERHIDE | FI_ACTIVATEOK
        || enable(thread, second, 0) != 1 || info(thread, second) != FI_FRAME | FI_OWNERHIDE
        || enable(thread, second, 1) != 1
    { return Err(line!()); }
    let old = subclass(second, Some(owned_frame)).ok_or(line!())?;
    FRAME_PROC.store(old as usize, Relaxed);
    MOVE_NOTICE.store(0, Relaxed);
    let location = |thread: &Thread<'_>, hwnd| {
        let mut pos = WindowPos::default();
        (query(thread, hwnd, Some(&mut pos)) == 1).then_some((pos.x, pos.y))
    };
    let change = WindowPos { flags: SWP_MOVE | SWP_SIZE, x: 28, y: 49, width: 100, height: 94,
        window: first, ..WindowPos::default() };
    if set(thread, &change) != 1 || location(thread, second) != Some((163, 123))
        || location(thread, third) != Some((288, 183)) || MOVE_NOTICE.load(Relaxed) != 1
        || frames.into_iter().any(|frame| lock_count(thread, frame) != 0)
    { return Err(line!()); }
    if set_bits(thread, third, -2, FS_NOMOVEWITHOWNER, FS_NOMOVEWITHOWNER) != 1
        || info(thread, third) != FI_FRAME | FI_OWNERHIDE | FI_ACTIVATEOK | FI_NOMOVEWITHOWNER
    { return Err(line!()); }
    let anchor = thread.anchor();
    let movement = WindowPos { flags: SWP_MOVE, x: 32, ..change };
    if unsafe { multi(thread, anchor, &movement, 1) } != 1 || location(thread, second) != Some((172, 123))
        || location(thread, third) != Some((288, 183)) || MOVE_NOTICE.load(Relaxed) != 2
    { return Err(line!()); }
    if show(thread, second, 0) != 1 || show(thread, first, 0) != 1
        || visible(thread, second) != 0 || visible(thread, third) != 0
        || show(thread, first, 1) != 1 || visible(thread, second) != 1 || visible(thread, third) != 1
    { return Err(line!()); }
    if set(thread, &WindowPos { flags: SWP_MINIMIZE, window: first, ..WindowPos::default() }) != 1
        || visible(thread, second) != 0 || visible(thread, third) != 0
        || set(thread, &WindowPos { flags: SWP_RESTORE, window: first, ..WindowPos::default() }) != 1
        || visible(thread, second) != 1 || visible(thread, third) != 1 || location(thread, second) != Some((172, 123))
    { return Err(line!()); }
    let previous_active = active(thread, HWND_DESKTOP, 0);
    use dcpu32_win_user::pmwin::{SWP_ACTIVATE, SWP_DEACTIVATE, HWND_BOTTOM, QW_BOTTOM};
    let order: extern "C" fn(&Thread<'_>, u32, u16, u32) -> u32 =
        unsafe { core::mem::transmute(entry(25, b"WINQUERYWINDOW")?) };
    if show(thread, first, 0) != 1
        || set(thread, &WindowPos { flags: SWP_ACTIVATE | SWP_DEACTIVATE, window: first, ..WindowPos::default() }) != 1
        || active(thread, HWND_DESKTOP, 0) != first || visible(thread, first) != 1
        || set(thread, &WindowPos { flags: SWP_DEACTIVATE, window: first, ..WindowPos::default() }) != 1
        || active(thread, HWND_DESKTOP, 0) == first || order(thread, HWND_DESKTOP, QW_BOTTOM, 0) != first
        || set(thread, &WindowPos {
            flags: SWP_ACTIVATE | SWP_ZORDER, window: first, behind: HWND_BOTTOM, ..WindowPos::default()
        }) != 1 || active(thread, HWND_DESKTOP, 0) != first || order(thread, HWND_DESKTOP, QW_BOTTOM, 0) != first
    { return Err(line!()); }
    if activate(thread, HWND_DESKTOP, first) != 1
        || send(thread, second, WM_BUTTON1DOWN as u16, 0x0007_0003, 0) != 0
        || active(thread, HWND_DESKTOP, 0) != second
    { return Err(line!()); }
    let rebind: extern "C" fn(&Thread<'_>, u32, i16, u32) -> u32 =
        unsafe { core::mem::transmute(entry(30, b"WINSETWINDOWULONG")?) };
    let queue_of: extern "C" fn(&Thread<'_>, u32, i16) -> u32 =
        unsafe { core::mem::transmute(entry(31, b"WINQUERYWINDOWULONG")?) };
    let post: extern "C" fn(&mut Thread<'_>, u32, u16, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(69, b"WINPOSTMSG")?) };
    let (report, reports) = dcpu32_user::pipe().map_err(|_| line!())?;
    let probe = Box::new(OwnedFrameReceiver {
        initialize: unsafe { core::mem::transmute(entry(246, b"WININITIALIZE")?) },
        create_queue: unsafe { core::mem::transmute(entry(58, b"WINCREATEMSGQUEUE")?) },
        destroy_queue: unsafe { core::mem::transmute(entry(59, b"WINDESTROYMSGQUEUE")?) },
        get: unsafe { core::mem::transmute(entry(65, b"WINGETMSG")?) },
        query, rebind, report: reports, window: second,
        source: queue_of(thread, second, dcpu32_win_user::pmwin::QWL_HMQ),
    });
    let mut worker = 0;
    let context = Box::into_raw(probe);
    if unsafe { dcpu32_user::ffi::pthread_create(&mut worker, core::ptr::null(), receive_owned_frame, context.cast()) } != 0 {
        drop(unsafe { Box::from_raw(context) });
        return Err(line!());
    }
    let mut bytes = [0; 4];
    if dcpu32_user::read(report, &mut bytes) != Ok(4) { return Err(line!()); }
    let target = u32::from_le_bytes(bytes);
    if target == 0 || rebind(thread, second, dcpu32_win_user::pmwin::QWL_HMQ, target) != 1 { return Err(line!()); }
    let moved = set(thread, &WindowPos { flags: SWP_MOVE, x: 42, y: 52, ..change });
    let relative: extern "C" fn(&Thread<'_>, u32, u16, u32) -> u32 =
        unsafe { core::mem::transmute(entry(25, b"WINQUERYWINDOW")?) };
    let create_child: unsafe extern "C" fn(&mut Thread<'_>, &CreateWindow) -> u32 =
        unsafe { core::mem::transmute(entry(6, b"WINCREATEWINDOW")?) };
    let spec = CreateWindow {
        parent: second, class: 0xffff_0005usize as *const u8,
        text: core::ptr::null(), style: 0, x: 2, y: 3, width: 20, height: 10, owner: second,
        behind: dcpu32_win_user::pmwin::HWND_TOP, id: 0x77aa,
        control: core::ptr::null(), presentation: core::ptr::null(),
    };
    let child = unsafe { create_child(thread, &spec) };
    let sibling = unsafe { create_child(thread, &CreateWindow { behind: child, id: 0x77ab, ..spec }) };
    let child_routed = child != 0 && relative(thread, child, dcpu32_win_user::pmwin::QW_PARENT, 0) == second
        && relative(thread, child, dcpu32_win_user::pmwin::QW_OWNER, 0) == second
        && queue_of(thread, child, dcpu32_win_user::pmwin::QWL_HMQ) == queue_of(thread, first, dcpu32_win_user::pmwin::QWL_HMQ)
        && sibling != 0 && relative(thread, sibling, dcpu32_win_user::pmwin::QW_PREV, 0) == child
        && unsafe { create_child(thread, &CreateWindow { behind: first, id: 0x77ac, ..spec }) } == 0
        && destroy(thread, sibling) == 1 && destroy(thread, child) == 1;
    let mut position = WindowPos::default();
    let previous = relative(thread, second, dcpu32_win_user::pmwin::QW_PREV, 0);
    let expected = if previous == 0 { dcpu32_win_user::pmwin::HWND_TOP } else { previous };
    let remote_query_matches = query(thread, second, Some(&mut position)) == 1
        && (position.x, position.y, position.width, position.height) == (187, 126, 70, 50)
        && (position.window, position.behind, position.reserved) == (second, expected, [0; 2]);
    let query_rect: extern "C" fn(&Thread<'_>, u32, Option<&mut RectL>) -> u32 =
        unsafe { core::mem::transmute(entry(26, b"WINQUERYWINDOWRECT")?) };
    let mut bounds = RectL::default();
    let rects_match = query_rect(thread, second, Some(&mut bounds)) == 1 && bounds == RectL::new(0, 0, 70, 50)
        && query_rect(thread, HWND_DESKTOP, Some(&mut bounds)) == 1 && bounds == RectL::new(0, 0, 720, 348);
    let direct = WindowPos {
        window: second, flags: SWP_MOVE | SWP_SIZE, x: 193, y: 133, width: 72, height: 53, ..WindowPos::default()
    };
    let direct_moved = set(thread, &direct) == 1
        && set(thread, &WindowPos { width: -1, ..direct }) == 0;
    let separate = set_owner(thread, second, 0) == 1;
    let mut batch = [
        WindowPos { flags: SWP_MOVE, x: 50, y: 60, ..change },
        WindowPos { x: 195, y: 134, width: -1, height: 55, ..direct },
    ];
    let old_root = location(thread, first);
    let rejected_atomically = unsafe { multi(thread, anchor, batch.as_ptr(), 2) } == 0
        && location(thread, first) == old_root && location(thread, second) == Some((193, 133));
    batch[1].width = 74;
    let mixed_moved = unsafe { multi(thread, anchor, batch.as_ptr(), 2) } == 1
        && location(thread, first) == Some((50, 60)) && location(thread, second) == Some((195, 134));
    if post(thread, second, FRAME_MOVE_COMPLETE, 0, 0) != 1 { return Err(line!()); }
    match dcpu32_user::pthread::thread_join(worker) {
        Ok(0) => (),
        Ok(check) => return Err(check),
        Err(_) => return Err(line!()),
    }
    for fd in [report, reports] { dcpu32_user::close(fd).map_err(|_| line!())?; }
    if moved != 1 || !direct_moved || !remote_query_matches || !rects_match
        || !separate || !rejected_atomically || !mixed_moved || !child_routed
        || REMOTE_NOTICE.load(Relaxed) != worker || REMOTE_COMMIT.load(Relaxed) != worker
        || location(thread, third) != Some((288, 183))
    { return Err(line!()); }
    for frame in frames.into_iter().rev() {
        if destroy(thread, frame) != 1 { return Err(line!()); }
    }
    if previous_active != 0 && activate(thread, HWND_DESKTOP, previous_active) != 1 { return Err(line!()); }
    Ok(())
}

#[inline(never)]
fn check_default_window_messages(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>, frame: u32,
) -> Result<(), u32> {
    use dcpu32_win_user::pmwin::{WindowParams, WM_CALCVALIDRECTS, WM_CLOSE, WM_QUERYWINDOWPARAMS, WM_QUIT};
    let default: WindowProc = unsafe { core::mem::transmute(entry(178, b"WINDEFWINDOWPROC")?) };
    let peek: PeekMsg = unsafe { core::mem::transmute(entry(66, b"WINPEEKMSG")?) };
    let mut buffer = [0x69; 4];
    let mut parameters = WindowParams {
        status: 0xffff, text_length: 12, text: buffer.as_mut_ptr(), presentation_bytes: 20,
        presentation: core::ptr::null_mut(), control_bytes: 17, control: core::ptr::null_mut(),
    };
    let data = core::ptr::from_mut(&mut parameters) as usize;
    if default(thread, frame, WM_CALCVALIDRECTS, 0, 0) != 9
        || default(thread, 0, WM_CALCVALIDRECTS, 0, 0) != 0
        || default(thread, frame, WM_QUERYWINDOWPARAMS, data, 0) != 0
        || (parameters.text_length, parameters.presentation_bytes, parameters.control_bytes) != (0, 0, 0)
        || parameters.status != 0xffff || buffer != [0x69; 4]
        || default(thread, frame, WM_CLOSE, 0, 0) != 0
    { return Err(line!()); }

    let mut message = Message::default();
    let anchor = thread.anchor();
    if peek(thread, anchor, Some(&mut message), frame, WM_QUIT as u16, WM_QUIT as u16, PM_REMOVE) != 1
        || (message.id, message.window) != (WM_QUIT, frame)
    { return Err(line!()); }
    Ok(())
}

#[inline(never)]
fn load_test_icon(entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>) -> Result<u32, u32> {
    use dcpu32_user::{close, lseek, open_mode, unlink, O_CLOEXEC, O_CREAT, O_EXCL, O_RDWR, SEEK_CUR};
    use dcpu32_win_user::pmwin::PointerImage;
    let load: extern "C" fn(u32, i32, u16) -> u32 =
        unsafe { core::mem::transmute(entry(87, b"WINLOADPOINTER")?) };
    let info: extern "C" fn(u32, Option<&mut PointerImage>) -> u32 =
        unsafe { core::mem::transmute(entry(90, b"WINQUERYPOINTERINFO")?) };
    let destroy: extern "C" fn(u32) -> u32 =
        unsafe { core::mem::transmute(entry(89, b"WINDESTROYPOINTER")?) };

    // One RT_POINTER segment, sector 9, using the early IC header.
    let mut module = [0; 180];
    module[..2].copy_from_slice(b"MZ");
    module[60] = 64;
    module[64..66].copy_from_slice(b"NE");
    module[64 + 28] = 1;
    module[64 + 34] = 64;
    module[64 + 36] = 72;
    module[64 + 38] = 76;
    module[64 + 50] = 4;
    module[64 + 52] = 1;
    module[64 + 54] = 1;
    module[128..132].copy_from_slice(&[9, 0, 36, 0]);
    module[136..140].copy_from_slice(&[1, 0, 7, 0]);
    let resource = &mut module[144..];
    resource[..2].copy_from_slice(b"IC");
    resource[2] = 36;
    resource[6..10].copy_from_slice(&[2, 0, 1, 0]);
    resource[10] = 28;
    resource[14..22].copy_from_slice(&[4, 0, 2, 0, 1, 0, 1, 0]);
    resource[25..28].fill(255);
    resource[28] = 0x80;

    let path = b"/tmp/pmwin-pointer.ne";
    let fd = open_mode(path, O_RDWR | O_CREAT | O_EXCL | O_CLOEXEC, 0o600).map_err(|_| line!())?;
    let result = (|| {
        write_all(fd, &module).map_err(|_| line!())?;
        if load(HWND_DESKTOP, fd, 8) != 0 { return Err(line!()); }
        let icon = load(HWND_DESKTOP, fd, 7);
        let temporary = load(HWND_DESKTOP, fd, 7);
        if icon == 0 || temporary == 0 || temporary == icon
            || lseek(fd, 0, SEEK_CUR) != Ok(module.len() as i64)
        {
            return Err(line!());
        }
        Ok((icon, temporary))
    })();
    let closed = close(fd);
    let removed = unlink(path);
    let (icon, temporary) = result?;
    if closed.is_err() || removed.is_err() { return Err(line!()); }
    let mut output = PointerImage::default();
    if info(temporary, None) != 0 || info(temporary, Some(&mut output)) != 1 || destroy(temporary) != 1
        || info(temporary, Some(&mut output)) != 0 || output.hotspot != dcpu32_gpi::Point::new(2, 1)
        || output.pointer_size
    {
        return Err(line!());
    }
    let bitmap = output.bitmap().ok_or(line!())?;
    let (bits, stride) = bitmap.monochrome_rows().ok_or(line!())?;
    if bitmap.parameters().width != 32 || bitmap.parameters().height != 64 || stride != 4
        || bits[..128].iter().any(|&byte| byte != 0) || bits[128..132] != [255, 0, 0, 0]
    {
        return Err(line!());
    }
    Ok(icon)
}

#[inline(never)]
fn check_frame_max_position(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>,
    frame: u32, parent: u32,
) -> Result<(), u32> {
    use dcpu32_user::ninep::{HGC_HEIGHT, HGC_WIDTH};
    use dcpu32_win_user::pmwin::CreateStdWindow;
    let get: extern "C" fn(&Thread<'_>, u32, Option<&mut WindowPos>) -> u32 =
        unsafe { core::mem::transmute(entry(147, b"WINGETMAXPOSITION")?) };
    let query: extern "C" fn(&Thread<'_>, u32, Option<&mut WindowPos>) -> u32 =
        unsafe { core::mem::transmute(entry(10, b"WINQUERYWINDOWPOS")?) };
    let create: unsafe extern "C" fn(&mut Thread<'_>, &CreateStdWindow) -> u32 =
        unsafe { core::mem::transmute(entry(140, b"WINCREATESTDWINDOW")?) };
    let destroy: DestroyWindow = unsafe { core::mem::transmute(entry(7, b"WINDESTROYWINDOW")?) };
    let initial = WindowPos {
        flags: SWP_NOADJUST, height: 7, width: 9, y: 1, x: 2,
        behind: HWND_TOP, window: frame, reserved: [31, 32],
    };
    let mut output = initial;
    let mut before = WindowPos::default();
    if query(thread, frame, Some(&mut before)) != 1
        || get(thread, frame, None) != 0
        || get(thread, 0, Some(&mut output)) != 0
        || get(thread, parent, Some(&mut output)) != 0
        || output != initial
        || get(thread, frame, Some(&mut output)) != 1
        || output != (WindowPos {
            flags: SWP_NOADJUST | SWP_MOVE | SWP_SIZE,
            x: -4, y: -4, width: HGC_WIDTH as i32 + 8, height: HGC_HEIGHT as i32 + 8, ..initial
        })
    {
        return Err(line!());
    }
    let mut after = WindowPos::default();
    if query(thread, frame, Some(&mut after)) != 1 || after != before { return Err(line!()); }

    let nested = unsafe { create(thread, &CreateStdWindow {
        parent, style: 0, flags: &0x08, client_class: core::ptr::null(),
        title: core::ptr::null(), client_style: 0, module: 0, id: 74, client: core::ptr::null_mut(),
    }) };
    if nested == 0 || query(thread, parent, Some(&mut before)) != 1
        || get(thread, nested, Some(&mut output)) != 1
        || (output.x, output.y, output.width, output.height) != (-4, -4, before.width + 8, before.height + 8)
        || destroy(thread, nested) != 1
    {
        return Err(line!());
    }
    Ok(())
}

extern "C" fn flash_probe_proc(
    _: &mut Thread<'_>, _: u32, message: u32, first: usize, second: usize,
) -> usize {
    use dcpu32_win_user::pmwin::WM_FLASHWINDOW;
    if message == WM_FLASHWINDOW && second == 0 { 0x40 + first } else { 0 }
}

#[inline(never)]
fn check_flash_window(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, api: SendTest, thread: &mut Thread<'_>,
    hab: u32, frame: u32, title: u32,
) -> Result<(), u32> {
    use dcpu32_gpi::device::CachedWindowPs;
    use dcpu32_win_user::pmwin::SWP_SHOW;
    let flash: extern "C" fn(&mut Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(144, b"WINFLASHWINDOW")?) };
    let subclass: extern "C" fn(u32, Option<WindowProc>) -> Option<WindowProc> =
        unsafe { core::mem::transmute(entry(37, b"WINSUBCLASSWINDOW")?) };
    let set: SetWindowPos = unsafe { core::mem::transmute(entry(8, b"WINSETWINDOWPOS")?) };
    let update: extern "C" fn(&mut Thread<'_>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(53, b"WINUPDATEWINDOW")?) };
    let dispatch: extern "C" fn(&mut Thread<'_>, u32, Option<&Message>) -> usize =
        unsafe { core::mem::transmute(entry(68, b"WINDISPATCHMSG")?) };
    let query: extern "C" fn(&Thread<'_>, u32, Option<&mut WindowPos>) -> u32 =
        unsafe { core::mem::transmute(entry(10, b"WINQUERYWINDOWPOS")?) };
    let get: extern "C" fn(u32, Option<&mut CachedWindowPs<'_>>) -> *mut () =
        unsafe { core::mem::transmute(entry(42, b"WINGETSCREENPS")?) };
    let release: extern "C" fn(*const (), Option<&mut CachedWindowPs<'_>>) -> u32 =
        unsafe { core::mem::transmute(entry(44, b"WINRELEASEPS")?) };
    let stop: extern "C" fn(&Thread<'_>, u32, u32, u16) -> u32 =
        unsafe { core::mem::transmute(entry(85, b"WINSTOPTIMER")?) };
    let Some(previous) = subclass(frame, Some(flash_probe_proc)) else { return Err(line!()); };
    if flash(thread, 0, 1) != 0 || flash(thread, frame, u32::MAX) != 0x41
        || flash(thread, frame, 0) != 0x40 || subclass(frame, Some(previous)).is_none()
    {
        return Err(line!());
    }

    if set(thread, &WindowPos { flags: SWP_SHOW | SWP_ZORDER, window: frame, behind: HWND_TOP,
        ..WindowPos::default() }) != 1
    {
        return Err(line!());
    }
    update(thread, frame);
    let mut bounds = WindowPos::default();
    if query(thread, title, Some(&mut bounds)) != 1 { return Err(line!()); }
    let mut slot = cached_ps_storage();
    let sample = dcpu32_gpi::Point::new(bounds.x + 1, bounds.y + 1);
    let mut pixel = || {
        let screen = get(HWND_DESKTOP, Some(&mut slot));
        let result = slot.presentation().ok_or(line!())?.pel_at(sample).map_err(|_| line!());
        if screen.is_null() || release(screen, Some(&mut slot)) != 1 { return Err(line!()); }
        result
    };
    let normal = pixel()?;
    if flash(thread, frame, 1) != 1 || flash(thread, frame, 1) != 1
        || update(thread, title) != 1 || pixel()? == normal
    {
        return Err(line!());
    }
    let mut message = Message::default();
    let timer = WM_TIMER as u16;
    if (api.get)(thread, hab, Some(&mut message), frame, timer, timer) != 1
        || (message.window, message.id, message.param1) != (frame, WM_TIMER, 0xfffd)
    {
        return Err(line!());
    }
    dispatch(thread, hab, Some(&message));
    if update(thread, title) != 1 || pixel()? != normal { return Err(line!()); }
    dispatch(thread, hab, Some(&message));
    if update(thread, title) != 1 || pixel()? == normal
        || flash(thread, frame, 0) != 1 || update(thread, title) != 1 || pixel()? != normal
        || stop(thread, hab, frame, 0xfffd) != 0
    {
        return Err(line!());
    }
    dispatch(thread, hab, Some(&message));
    if pixel()? != normal { return Err(line!()); }
    Ok(())
}

#[inline(never)]
fn check_frame_update(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>,
    frame: u32, client: u32, horizontal: u32,
) -> Result<(), u32> {
    use dcpu32_win_user::pmwin::{FrameCreateData, FID_SYSMENU, WM_QUERYBORDERSIZE, WM_UPDATEFRAME};

    let frame_proc: WindowProc = unsafe { core::mem::transmute(entry(180, b"WINFRAMEWNDPROC")?) };
    let send: SendWindow = unsafe { core::mem::transmute(entry(61, b"WINSENDMSG")?) };
    let destroy: DestroyWindow = unsafe { core::mem::transmute(entry(7, b"WINDESTROYWINDOW")?) };
    let find: extern "C" fn(&Thread<'_>, u32, u16) -> u32 =
        unsafe { core::mem::transmute(entry(19, b"WINWINDOWFROMID")?) };
    let query: extern "C" fn(&Thread<'_>, u32, Option<&mut WindowPos>) -> u32 =
        unsafe { core::mem::transmute(entry(10, b"WINQUERYWINDOWPOS")?) };
    let create_controls: unsafe extern "C" fn(&mut Thread<'_>, u32, *const FrameCreateData, *const u8, u32) -> u32 =
        unsafe { core::mem::transmute(entry(141, b"WINCREATEFRAMECONTROLS")?) };
    const HORIZONTAL_SCROLL: usize = 0x80;

    let mut border = Point::default();
    if frame_proc(thread, frame, WM_QUERYBORDERSIZE, core::ptr::from_mut(&mut border) as usize, 0) != 1
        || border != Point::new(4, 4)
        || frame_proc(thread, frame, WM_QUERYBORDERSIZE, 0, 0) != 0
        || destroy(thread, horizontal) != 1
        || send(thread, frame, WM_UPDATEFRAME as u16, HORIZONTAL_SCROLL, 0) != 1
    {
        return Err(line!());
    }

    let mut bounds = WindowPos::default();
    if query(thread, client, Some(&mut bounds)) != 1
        || (bounds.x, bounds.y, bounds.width, bounds.height) != (4, 4, 56, 77)
    {
        return Err(line!());
    }
    let data = FrameCreateData { size: core::mem::size_of::<FrameCreateData>() as u16,
        flags: HORIZONTAL_SCROLL as u32, module: 0, resource_id: 0 };
    if unsafe { create_controls(thread, frame, &data, core::ptr::null(), 0) } != 1 {
        return Err(line!());
    }
    let horizontal = find(thread, frame, FID_SYSMENU + 5);
    if horizontal == 0 || query(thread, horizontal, Some(&mut bounds)) != 1
        || (bounds.width, bounds.height) != (0, 0)
        || frame_proc(thread, frame, WM_UPDATEFRAME, HORIZONTAL_SCROLL, 0) != 1
        || query(thread, horizontal, Some(&mut bounds)) != 1
        || (bounds.x, bounds.y, bounds.width, bounds.height) != (3, 3, 58, 15)
        || query(thread, client, Some(&mut bounds)) != 1
        || (bounds.x, bounds.y, bounds.width, bounds.height) != (4, 18, 56, 63)
    {
        return Err(line!());
    }
    Ok(())
}

extern "C" fn client_layout(thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize) -> usize {
    if message == dcpu32_win_user::pmwin::WM_FORMATFRAME {
        unsafe {
            (first as *mut WindowPos).write(WindowPos {
                x: 7, y: 8, width: 41, height: 42, window: hwnd,
                flags: SWP_MOVE | SWP_SIZE | SWP_NOADJUST, ..WindowPos::default()
            });
        }
        return 1;
    }
    window_proc(thread, hwnd, message, first, second)
}

#[inline(never)]
fn check_frame_layout_messages(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>, frame: u32, client: u32,
) -> Result<(), u32> {
    use dcpu32_win_user::pmwin::{STANDARD_FRAME_CONTROL_CAPACITY, WM_FORMATFRAME, WM_QUERYFRAMECTLCOUNT};

    let send: SendWindow = unsafe { core::mem::transmute(entry(61, b"WINSENDMSG")?) };
    let subclass: extern "C" fn(u32, Option<WindowProc>) -> Option<WindowProc> =
        unsafe { core::mem::transmute(entry(37, b"WINSUBCLASSWINDOW")?) };
    let set: SetWindowPos = unsafe { core::mem::transmute(entry(8, b"WINSETWINDOWPOS")?) };
    let query: extern "C" fn(&Thread<'_>, u32, Option<&mut WindowPos>) -> u32 =
        unsafe { core::mem::transmute(entry(10, b"WINQUERYWINDOWPOS")?) };
    let capacity = send(thread, frame, WM_QUERYFRAMECTLCOUNT as u16, 0, 0);
    if capacity != STANDARD_FRAME_CONTROL_CAPACITY { return Err(line!()); }

    let sentinel = WindowPos { window: u32::MAX, ..WindowPos::default() };
    let mut positions = [sentinel; STANDARD_FRAME_CONTROL_CAPACITY + 1];
    let mut rect = RectL::new(10, 20, 90, 120);
    let count = send(thread, frame, WM_FORMATFRAME as u16, positions.as_mut_ptr() as usize,
        core::ptr::from_mut(&mut rect) as usize);
    if count != 5 || positions[count..].iter().any(|&position| position != sentinel)
        || (positions[4].window, positions[4].x, positions[4].y) != (client, 14, 38)
        || (positions[4].width, positions[4].height) != (56, 63) || rect != RectL::new(10, 20, 90, 120)
    {
        return Err(line!());
    }
    let Some(previous) = subclass(client, Some(client_layout)) else { return Err(line!()); };
    let mut position = WindowPos::default();
    if set(thread, &WindowPos { flags: SWP_SIZE | SWP_NOADJUST, width: 90, height: 110, window: frame,
        ..WindowPos::default() }) != 1
        || query(thread, client, Some(&mut position)) != 1
        || (position.x, position.y, position.width, position.height) != (7, 8, 41, 42)
        || subclass(client, Some(previous)).is_none()
    {
        return Err(line!());
    }
    Ok(())
}

#[inline(never)]
fn check_frame_format(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, api: SendTest, thread: &mut Thread<'_>,
) -> Result<(), u32> {
    let format: unsafe extern "C" fn(&Thread<'_>, u32, *const RectL, *mut WindowPos, u16, *mut RectL) -> i16 =
        unsafe { core::mem::transmute(entry(142, b"WINFORMATFRAME")?) };
    let destroy: DestroyWindow = unsafe { core::mem::transmute(entry(7, b"WINDESTROYWINDOW")?) };
    let frame = api.new_object(thread);
    if frame == 0 { return Err(line!()); }
    let controls = [0x8003, 0x8006, 0x8007, 0x8008].map(|id| unsafe {
        (api.create_window)(thread, &CreateWindow {
            presentation: core::ptr::null(), control: id as usize as *const _, id, behind: HWND_TOP,
            owner: 0, height: 0, width: 0, y: 0, x: 0, style: 0, text: core::ptr::null(),
            class: c"ProbeWindow".as_ptr().cast(), parent: frame,
        })
    });
    if controls.contains(&0) { return Err(line!()); }
    let bounds = RectL::new(10, 20, 90, 120);
    let expected = RectL::new(14, 38, 70, 101);
    let mut client = RectL::EMPTY;
    let mut records = [WindowPos::default(); 5];
    if unsafe { format(thread, frame, &bounds, records.as_mut_ptr(), 5, &mut client) } != 4
        || client != expected || records[4] != WindowPos::default()
    {
        return Err(line!());
    }
    for (record, (hwnd, (x, y, width, height))) in records.iter().zip(
        controls.into_iter().zip([(14, 101, 72, 15), (70, 37, 17, 65), (13, 23, 58, 15), (14, 38, 56, 63)]),
    ) {
        if (record.window, record.flags, record.behind, record.reserved) != (hwnd, 0x4b, 0, [0; 2])
            || (record.x, record.y, record.width, record.height) != (x, y, width, height)
        {
            return Err(line!());
        }
    }
    client = RectL::EMPTY;
    let mut partial = [WindowPos::default(); 3];
    if unsafe { format(thread, frame, &bounds, partial.as_mut_ptr(), 2, &mut client) } != 2
        || partial[..2] != records[..2] || partial[2] != WindowPos::default() || client != expected
    {
        return Err(line!());
    }
    client = RectL::EMPTY;
    if unsafe { format(thread, frame, &bounds, core::ptr::null_mut(), 0, &mut client) } != 0 || client != expected
        || unsafe { format(thread, 0, &bounds, records.as_mut_ptr(), 5, &mut client) } != 0 || client != expected
        || destroy(thread, frame) != 1
    {
        return Err(line!());
    }
    Ok(())
}

#[inline(never)]
fn check_frame_class(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, api: SendTest, thread: &mut Thread<'_>,
    hab: u32,
) -> Result<(), u32> {
    use dcpu32_win_user::pmwin::{ClassInfo, WC_FRAME};
    let query: unsafe extern "C" fn(&Thread<'_>, u32, *const u8, Option<&mut ClassInfo>) -> u32 =
        unsafe { core::mem::transmute(entry(5, b"WINQUERYCLASSINFO")?) };
    let class_name: unsafe extern "C" fn(&Thread<'_>, u32, i16, *mut u8) -> u32 =
        unsafe { core::mem::transmute(entry(4, b"WINQUERYCLASSNAME")?) };
    let calc: extern "C" fn(&mut Thread<'_>, u32, Option<&mut RectL>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(143, b"WINCALCFRAMERECT")?) };
    let destroy: DestroyWindow = unsafe { core::mem::transmute(entry(7, b"WINDESTROYWINDOW")?) };
    let inputs = [
        (WC_FRAME as usize as *const u8, 0, RectL::new(16, 24, 88, 101), RectL::new(4, 16, 92, 139)),
        (c"#1".as_ptr().cast(), 0x110, RectL::new(15, 25, 85, 100), RectL::new(5, 15, 95, 140)),
    ];
    for (class, style, client, outer) in inputs {
        let mut info = ClassInfo::default();
        if unsafe { query(thread, hab, class, Some(&mut info)) } != 1
            || info.proc.is_none() || info.style != 0x1200_0038 || info.window_data != 74
        {
            return Err(line!());
        }
        let hwnd = unsafe { (api.create_window)(thread, &CreateWindow {
            presentation: core::ptr::null(), control: core::ptr::null(), id: 21, behind: HWND_TOP,
            owner: 0, height: 100, width: 100, y: 8, x: 8, style, text: c"Frame".as_ptr().cast(),
            class, parent: HWND_DESKTOP,
        }) };
        let mut name = [0; 3];
        let mut rect = RectL::new(10, 20, 90, 120);
        if hwnd == 0 || unsafe { class_name(thread, hwnd, 3, name.as_mut_ptr()) } != 2 || &name != b"#1\0"
            || calc(thread, hwnd, Some(&mut rect), 1) != 1 || rect != client
        {
            return Err(line!());
        }
        rect = RectL::new(10, 20, 90, 120);
        if calc(thread, hwnd, Some(&mut rect), 0) != 1 || rect != outer || destroy(thread, hwnd) != 1 {
            return Err(line!());
        }
    }
    Ok(())
}

#[inline(never)]
fn check_calc_frame_rect(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>,
    local: u32, remote: u32,
) -> Result<(), u32> {
    let calc: extern "C" fn(&mut Thread<'_>, u32, Option<&mut RectL>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(143, b"WINCALCFRAMERECT")?) };
    let initial = RectL::new(80_000, -100, 90_000, 30);
    for window in [local, remote] {
        for flag in [0, 1, 2] {
            let mut rect = initial;
            if calc(thread, window, Some(&mut rect), flag) != u32::from(flag != 2)
                || rect != RectL::new(80_007, -100, 90_013, 30)
            {
                return Err(line!());
            }
        }
    }
    let mut invalid = initial;
    if calc(thread, 0, Some(&mut invalid), 1) != 0 || invalid != initial
        || calc(thread, local, None, 1) != 0
    {
        return Err(line!());
    }
    Ok(())
}

type LockVisRegions = extern "C" fn(&mut Thread<'_>, u32, u32) -> u32;
type SetWindowPos = extern "C" fn(&mut Thread<'_>, &WindowPos) -> u32;

struct VisibilityTest {
    api: SendTest,
    set_pos: SetWindowPos,
    lock: LockVisRegions,
    phase: AtomicU32,
}

unsafe extern "C" fn visibility_waiter(arg: *mut core::ffi::c_void) -> *mut core::ffi::c_void {
    let test = unsafe { &*arg.cast::<VisibilityTest>() };
    let mut buffer = [];
    let mut thread = Thread::new(&mut buffer);
    let (_, _, hwnd) = test.api.create_object(&mut thread);
    if hwnd == 0 || (test.lock)(&mut thread, HWND_DESKTOP, 0) != 0 {
        test.phase.store(3, Release);
        return 1_usize as *mut _;
    }
    test.phase.store(1, Release);
    let result = (test.set_pos)(&mut thread, &WindowPos {
        flags: SWP_MOVE | SWP_NOADJUST, window: hwnd, x: 37, y: 29, ..WindowPos::default()
    });
    test.phase.store(2, Release);
    usize::from(result != 1) as *mut _
}

#[inline(never)]
fn check_visibility_lock(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, api: SendTest,
    thread: &mut Thread<'_>, hwnd: u32,
) -> Result<(), u32> {
    let lock: LockVisRegions = unsafe { core::mem::transmute(entry(56, b"WINLOCKVISREGIONS")?) };
    let set_pos: SetWindowPos = unsafe { core::mem::transmute(entry(8, b"WINSETWINDOWPOS")?) };
    if lock(thread, 0, 1) != 0 || lock(thread, HWND_DESKTOP, 0) != 0
        || lock(thread, HWND_DESKTOP, 1) != 1 || lock(thread, DESKTOP_WINDOW, 1) != 1
    {
        return Err(line!());
    }
    let own = WindowPos {
        flags: SWP_MOVE | SWP_NOADJUST, window: hwnd, x: 10, y: 11, ..WindowPos::default()
    };
    let owner_moved = set_pos(thread, &own) == 1;
    let mut test = VisibilityTest { api, set_pos, lock, phase: AtomicU32::new(0) };
    let mut waiter = 0;
    let arg = (&mut test as *mut VisibilityTest).cast();
    if unsafe { dcpu32_user::ffi::pthread_create(&mut waiter, core::ptr::null(), visibility_waiter, arg) } != 0 {
        lock(thread, HWND_DESKTOP, 0);
        lock(thread, HWND_DESKTOP, 0);
        return Err(line!());
    }
    let delay = dcpu32_user::time::Timespec::new(0, 5_000_000);
    let pause = || dcpu32_user::time::nanosleep(delay, None).is_ok();
    for _ in 0..50 {
        if test.phase.load(Acquire) != 0 || !pause() { break; }
    }
    let waiting = pause() && test.phase.load(Acquire) == 1;
    let partial = lock(thread, HWND_DESKTOP, 0) == 1;
    let still_waiting = pause() && test.phase.load(Acquire) == 1;
    let released = lock(thread, HWND_DESKTOP, 0) == 1;
    let joined = dcpu32_user::pthread::thread_join(waiter);
    if !(owner_moved && waiting && partial && still_waiting && released) || joined != Ok(0) {
        return Err(line!());
    }
    Ok(())
}

static MESSAGE_CONTROL_TRACE: AtomicU32 = AtomicU32::new(0);

extern "C" fn message_interest_policy(
    thread: &mut Thread<'_>, anchor: u32, context: i32, window: u32, class_name: *const u8,
    class: u32, control: i32, success: &mut u32,
) -> u32 {
    use dcpu32_win_user::pmwin::{MCHK_MSGINTEREST, SMI_INTEREST, WM_SHOW};
    if thread.anchor() == anchor && context == MCHK_MSGINTEREST && window != 0 && class_name.is_null()
        && class == WM_SHOW && control == SMI_INTEREST
    {
        MESSAGE_CONTROL_TRACE.fetch_or(1, Relaxed);
        *success = 1;
        return 1;
    }
    0
}

extern "C" fn reject_interest_reset(
    _: &mut Thread<'_>, _: u32, _: i32, _: u32, _: *const u8, _: u32, control: i32, success: &mut u32,
) -> u32 {
    use dcpu32_win_user::pmwin::SMI_RESET;
    if control == SMI_RESET {
        MESSAGE_CONTROL_TRACE.fetch_or(2, Relaxed);
        *success = 0;
        return 1;
    }
    0
}

#[inline(never)]
fn check_message_interest(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>, queue: u32, window: u32,
) -> Result<(), u32> {
    use dcpu32_win_user::pmwin::{HookProcedure, MessageControlHook, HK_MSGCONTROL, SMI_INTEREST, SMI_RESET, WM_SHOW};
    type Hook = unsafe extern "C" fn(&mut Thread<'_>, u32, u32, i32, Option<HookProcedure>, u32) -> u32;
    let set_hook: Hook = unsafe { core::mem::transmute(entry(109, b"WINSETHOOK")?) };
    let release_hook: Hook = unsafe { core::mem::transmute(entry(110, b"WINRELEASEHOOK")?) };
    let interest: extern "C" fn(&mut Thread<'_>, u32, u32, i32) -> u32 =
        unsafe { core::mem::transmute(entry(74, b"WINSETMSGINTEREST")?) };
    let anchor = thread.anchor();
    let policy = unsafe { core::mem::transmute::<MessageControlHook, HookProcedure>(message_interest_policy) };
    let reject = unsafe { core::mem::transmute::<MessageControlHook, HookProcedure>(reject_interest_reset) };
    MESSAGE_CONTROL_TRACE.store(0, Relaxed);
    if interest(thread, window, WM_SHOW, SMI_INTEREST) != 0
        || unsafe { set_hook(thread, anchor, queue, HK_MSGCONTROL, Some(policy), 0) } != 1
        || unsafe { set_hook(thread, anchor, queue, HK_MSGCONTROL, Some(reject), 0) } != 1
        || interest(thread, window, WM_SHOW, SMI_INTEREST) != 1
        || interest(thread, window, WM_SHOW, SMI_RESET) != 0
        || MESSAGE_CONTROL_TRACE.load(Relaxed) != 3
        || interest(thread, 0, WM_SHOW, SMI_INTEREST) != 0
        || thread.take_last_error() != 0x0008_1001
        || unsafe { release_hook(thread, anchor, queue, HK_MSGCONTROL, Some(reject), 0) } != 1
        || unsafe { release_hook(thread, anchor, queue, HK_MSGCONTROL, Some(policy), 0) } != 1
        || interest(thread, window, WM_SHOW, SMI_INTEREST) != 0
    {
        return Err(line!());
    }
    Ok(())
}

#[inline(never)]
fn check_shutdown(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>, queue: u32,
) -> Result<(), u32> {
    use dcpu32_user::ninep::pm_queue::WM_SHUTDOWN_COMPLETE;
    use dcpu32_win_user::pmwin::{HMQ_CURRENT, WM_QUIT};
    let begin: extern "C" fn(&Thread<'_>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(276, b"WINSYSTEMSHUTDOWN")?) };
    let cancel: extern "C" fn(&mut Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(277, b"WINCANCELSHUTDOWN")?) };
    let post: extern "C" fn(&mut Thread<'_>, u32, u16, u32, u32, &PostStamp) -> u32 =
        unsafe { core::mem::transmute(entry(70, b"WINPOSTQUEUEMSG")?) };
    let peek: PeekMsg = unsafe { core::mem::transmute(entry(66, b"WINPEEKMSG")?) };
    let get: GetMsg = unsafe { core::mem::transmute(entry(65, b"WINGETMSG")?) };
    let anchor = thread.anchor();
    let mut message = Message::default();
    let quit = WM_QUIT as u16;
    let complete = WM_SHUTDOWN_COMPLETE;
    if begin(thread, 0) != 0 || thread.take_last_error() != 0x0008_104a
        || cancel(thread, 0, 0) != 0 || thread.take_last_error() != 0x0008_1002
        || post(thread, queue, quit, 41, 42, &PostStamp::default()) != 1
        || begin(thread, anchor) != 1
        || cancel(thread, HMQ_CURRENT, 0) != 1
        || peek(thread, anchor, Some(&mut message), 0, quit, quit, PM_REMOVE) != 1
        || (message.id, message.param1, message.param2) != (WM_QUIT, 41, 42)
        || peek(thread, anchor, Some(&mut message), 0, quit, quit, PM_REMOVE) != 0
        || peek(thread, anchor, Some(&mut message), 0, complete, complete, PM_REMOVE) != 1
        || begin(thread, anchor) != 1
        || get(thread, anchor, Some(&mut message), 0, quit, quit) != 0
        || (message.window, message.id, message.param1, message.param2) != (0, WM_QUIT, 0, 0)
        || cancel(thread, queue, 1) != 1
        || peek(thread, anchor, Some(&mut message), 0, complete, complete, PM_REMOVE) != 1
        || begin(thread, anchor) != 1
        || peek(thread, anchor, Some(&mut message), 0, quit, quit, PM_REMOVE) != 0
        || peek(thread, anchor, Some(&mut message), 0, complete, complete, PM_REMOVE) != 1
        || cancel(thread, queue, 0) != 1
    {
        return Err(line!());
    }
    Ok(())
}

fn check_code_pages(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &Thread<'_>, queue: u32,
) -> Result<(), u32> {
    let process: extern "C" fn() -> u32 =
        unsafe { core::mem::transmute(entry(210, b"WINQUERYPROCESSCP")?) };
    let set: extern "C" fn(&Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(215, b"WINSETCP")?) };
    let query: extern "C" fn(&Thread<'_>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(216, b"WINQUERYCP")?) };
    let list: unsafe extern "C" fn(&Thread<'_>, u32, u32, *mut u32) -> u32 =
        unsafe { core::mem::transmute(entry(217, b"WINQUERYCPLIST")?) };
    let translate: unsafe extern "C" fn(&Thread<'_>, u32, u32, *const u8, u32, u32, *mut u8) -> u32 =
        unsafe { core::mem::transmute(entry(218, b"WINCPTRANSLATESTRING")?) };
    let translate_char: extern "C" fn(&Thread<'_>, u32, u32, u8, u32) -> u8 =
        unsafe { core::mem::transmute(entry(219, b"WINCPTRANSLATECHAR")?) };
    let anchor = thread.anchor();
    let mut pages = [0; 3];
    if process() != 437 || query(thread, queue) != 437
        || set(thread, queue, 850) != 1
        || query(thread, dcpu32_win_user::pmwin::HMQ_CURRENT) != 850 || process() != 437
        || set(thread, queue, 500) != 0 || thread.take_last_error() != 0x0008_100a
        || query(thread, queue) != 850 || set(thread, queue, 437) != 1
        || unsafe { list(thread, anchor, 2, pages.as_mut_ptr()) } != 7 || pages != [437, 850, 0]
        || translate_char(thread, anchor, 437, 0x9b, 850) != 0xbd
        || translate_char(thread, anchor, 437, b'A', 500) != 0xc1
        || translate_char(thread, anchor, 0, b'A', 500) != 0
        || thread.take_last_error() != 0x0008_101d
    {
        return Err(line!());
    }
    let source = [0x9b, 0xe0, 0];
    let mut output = [0xab; 4];
    if unsafe { translate(thread, anchor, 437, source.as_ptr(), 850, 2, output.as_mut_ptr()) } != 0
        || thread.take_last_error() != 0x0008_1003 || output != [0xab; 4]
        || unsafe { translate(thread, anchor, 437, source.as_ptr(), 850, 3, output.as_mut_ptr()) } != 1
        || output != [0xbd, 0xff, 0, 0xab]
    {
        return Err(line!());
    }
    Ok(())
}

fn check_country_strings(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &Thread<'_>,
) -> Result<(), u32> {
    let compare: unsafe extern "C" fn(&Thread<'_>, u32, u32, u32, *const u8, *const u8, u32) -> u32 =
        unsafe { core::mem::transmute(entry(220, b"WINCOMPARESTRINGS")?) };
    let upper: unsafe extern "C" fn(&Thread<'_>, u32, u32, u32, *mut u8) -> u32 =
        unsafe { core::mem::transmute(entry(221, b"WINUPPER")?) };
    let upper_char: extern "C" fn(&Thread<'_>, u32, u32, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(222, b"WINUPPERCHAR")?) };
    let next: unsafe extern "C" fn(&Thread<'_>, u32, u32, u32, *const u8) -> *const u8 =
        unsafe { core::mem::transmute(entry(223, b"WINNEXTCHAR")?) };
    let prev: unsafe extern "C" fn(&Thread<'_>, u32, u32, u32, *const u8, *const u8) -> *const u8 =
        unsafe { core::mem::transmute(entry(224, b"WINPREVCHAR")?) };
    let anchor = thread.anchor();
    let e = b"e\0".as_ptr();
    let acute = b"\x82\0".as_ptr();
    let umlaut = b"\x84\0".as_ptr();
    let z = b"Z\0".as_ptr();
    let mut text = [b'e', 0x82, 0, b'e'];
    let start = b"E\x90\0x".as_ptr();
    let second = start.wrapping_add(1);
    let nul = start.wrapping_add(2);
    let beyond = start.wrapping_add(3);
    if unsafe { compare(thread, anchor, 0, 0, e, acute, 0) } != 1
        || unsafe { compare(thread, anchor, 850, 1, umlaut, z, 0) } != 2
        || unsafe { compare(thread, anchor, 850, 46, umlaut, z, 0) } != 3
        || unsafe { compare(thread, anchor, 850, u32::MAX, e, acute, 0) } != 0
        || thread.take_last_error() != 0x0008_1003
        || upper_char(thread, anchor, 850, 46, 0x82) != 0x90
        || unsafe { upper(thread, anchor, 0, 0, text.as_mut_ptr()) } != 2
        || text != [b'E', b'E', 0, b'e']
        || unsafe { next(thread, anchor, 0, 0, start) } != second
        || unsafe { next(thread, anchor, 0, 0, second) } != nul
        || unsafe { next(thread, anchor, 0, 0, nul) } != nul
        || unsafe { prev(thread, anchor, 850, 0, start, nul) } != second
        || unsafe { prev(thread, anchor, 850, 0, start, start) } != start
        || !unsafe { prev(thread, anchor, 850, 0, start, beyond) }.is_null()
        || thread.take_last_error() != 0x0008_165a
    {
        return Err(line!());
    }
    Ok(())
}

fn check_queue_info(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &Thread<'_>, queue: u32, owner: u32,
) -> Result<(), u32> {
    use dcpu32_win_user::pmwin::{HMQ_CURRENT, QueueInfo};

    let query: unsafe extern "C" fn(&Thread<'_>, u32, *mut QueueInfo, u16) -> u32 =
        unsafe { core::mem::transmute(entry(287, b"WINQUERYQUEUEINFO")?) };
    let pid = dcpu32_user::getpid().map_err(|_| line!())?;
    let size = core::mem::size_of::<QueueInfo>();
    let expected = QueueInfo { size: size as u32, process: pid, thread: owner, capacity: 2, reserved: 0 };
    let mut info = QueueInfo::default();
    if queue == HMQ_CURRENT
        || unsafe { query(thread, queue, &mut info, u16::MAX) } != 1 || info != expected
        || unsafe { query(thread, queue, core::ptr::null_mut(), 0) } != 1
        || unsafe { query(thread, 0, &mut info, size as u16) } != 0 || info != expected
    {
        return Err(line!());
    }
    let mut bytes = [0x55; 4];
    if unsafe { query(thread, queue, bytes.as_mut_ptr().cast(), 3) } != 1
        || bytes != [size as u8, 0, 0x55, 0x55]
    {
        return Err(line!());
    }
    let mut unused = [];
    let unbound = Thread::new(&mut unused);
    if unsafe { query(&unbound, HMQ_CURRENT, &mut info, size as u16) } != 0 || info != expected
        || unsafe { query(&unbound, queue, &mut info, size as u16) } != 1 || info != expected
        || unsafe { query(thread, HMQ_CURRENT, &mut info, size as u16) } != 1
        || info.thread != dcpu32_user::pthread::thread_self()
    {
        return Err(line!());
    }
    Ok(())
}

fn check_window_metadata(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &Thread<'_>,
    local: u32, remote: u32, receiver: u32,
) -> Result<(), u32> {
    let proc: extern "C" fn(&Thread<'_>, u32, Option<&mut u32>, Option<&mut u32>) -> u32 =
        unsafe { core::mem::transmute(entry(27, b"WINQUERYWINDOWPROCESS")?) };
    let class: unsafe extern "C" fn(&Thread<'_>, u32, i16, *mut u8) -> u32 =
        unsafe { core::mem::transmute(entry(4, b"WINQUERYCLASSNAME")?) };
    let set_owner: extern "C" fn(&Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(24, b"WINSETOWNER")?) };
    let (mut pid, mut tid) = (0, 0);
    if proc(thread, remote, Some(&mut pid), Some(&mut tid)) != 1
        || dcpu32_user::getpid() != Ok(pid) || tid != receiver
        || proc(thread, local, None, Some(&mut tid)) != 1 || tid != dcpu32_user::pthread::thread_self()
        || proc(thread, remote, None, None) != 1
        || proc(thread, 0, Some(&mut pid), Some(&mut tid)) != 0
        || dcpu32_user::getpid() != Ok(pid) || tid != dcpu32_user::pthread::thread_self()
        || proc(thread, HWND_DESKTOP, Some(&mut pid), Some(&mut tid)) != 1
        || pid == 0 || dcpu32_user::getpid() == Ok(pid) || tid != 1
        || set_owner(thread, local, remote) != 0
    {
        return Err(line!());
    }
    let desktop_owner = (pid, tid);
    if proc(thread, HWND_OBJECT, Some(&mut pid), Some(&mut tid)) != 1 || (pid, tid) != desktop_owner {
        return Err(line!());
    }

    let mut name = [b'!'; 16];
    if unsafe { class(thread, remote, 5, name.as_mut_ptr()) } != 4 || &name[..6] != b"Prob\0!"
        || unsafe { class(thread, remote, 1, name.as_mut_ptr()) } != 0 || name[0] != 0
        || unsafe { class(thread, remote, 0, name.as_mut_ptr()) } != 11 || &name[..12] != b"ProbeWindow\0"
        || unsafe { class(thread, 0, 16, name.as_mut_ptr()) } != 0 || &name[..12] != b"ProbeWindow\0"
        || unsafe { class(thread, HWND_OBJECT, 16, name.as_mut_ptr()) } != 6 || &name[..7] != b"#32766\0"
    {
        return Err(line!());
    }
    Ok(())
}

fn check_window_state(
    entry: impl Fn(u16, &[u8]) -> Result<*const u8, u32>, api: SendTest, thread: &mut Thread<'_>, hab: u32,
) -> Result<(), u32> {
    let set_pos: extern "C" fn(&mut Thread<'_>, &WindowPos) -> u32 =
        unsafe { core::mem::transmute(entry(8, b"WINSETWINDOWPOS")?) };
    let query_pos: extern "C" fn(&Thread<'_>, u32, Option<&mut WindowPos>) -> u32 =
        unsafe { core::mem::transmute(entry(10, b"WINQUERYWINDOWPOS")?) };
    let show: extern "C" fn(&mut Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(13, b"WINSHOWWINDOW")?) };
    let visible: extern "C" fn(&Thread<'_>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(15, b"WINISWINDOWVISIBLE")?) };
    let query_rect: extern "C" fn(&Thread<'_>, u32, Option<&mut RectL>) -> u32 =
        unsafe { core::mem::transmute(entry(26, b"WINQUERYWINDOWRECT")?) };
    let invalidate: extern "C" fn(&mut Thread<'_>, u32, Option<&RectL>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(47, b"WININVALIDATERECT")?) };
    let validate: extern "C" fn(&Thread<'_>, u32, Option<&RectL>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(49, b"WINVALIDATERECT")?) };
    let query_update: extern "C" fn(&Thread<'_>, u32, Option<&mut RectL>) -> u32 =
        unsafe { core::mem::transmute(entry(51, b"WINQUERYUPDATERECT")?) };
    let destroy: DestroyWindow = unsafe { core::mem::transmute(entry(7, b"WINDESTROYWINDOW")?) };

    let new_window = |thread: &mut Thread<'_>, parent, id: u32, owner| unsafe {
        (api.create_window)(thread, &CreateWindow {
            presentation: core::ptr::null(), control: id as usize as *const _, id, behind: HWND_TOP,
            owner, height: 20, width: 30, y: 8, x: -5, style: 0,
            text: c"Position test".as_ptr().cast(), class: c"ProbeWindow".as_ptr().cast(), parent,
        })
    };
    // The test window procedure checks a zero style during WM_CREATE.
    let root = new_window(thread, HWND_DESKTOP, 31, 0);
    let child = new_window(thread, root, 31, 0);
    if root == 0 || child == 0 || show(thread, child, 1) != 1
        || visible(thread, HWND_DESKTOP) != 1 || visible(thread, root) != 0 || visible(thread, child) != 0
    {
        return Err(line!());
    }

    POSITION_TRACE.store(0, Relaxed);
    if show(thread, root, 1) != 1 || visible(thread, child) != 1
        || show(thread, root, 1) != 1 || POSITION_TRACE.load(Relaxed) != 0x12
    {
        return Err(line!());
    }
    check_desktop_colors(&entry, thread)?;
    let paint = WM_PAINT as u16;
    let mut message = Message::default();
    let mut rect = RectL::EMPTY;
    if (api.get)(thread, hab, Some(&mut message), root, paint, paint) != 1 || message.window != root
        || query_update(thread, root, Some(&mut rect)) != 1 || rect != RectL::new(0, 0, 30, 20)
        || validate(thread, root, None, 0) != 1
        || (api.peek)(thread, hab, Some(&mut message), child, paint, paint, PM_REMOVE) != 1
        || message.window != child || validate(thread, child, None, 0) != 1
    {
        return Err(line!());
    }
    POSITION_TRACE.store(0, Relaxed);
    let mut pos = WindowPos {
        flags: SWP_MOVE | SWP_SIZE | SWP_NOADJUST, width: 50, height: 60, x: 20, y: 30, window: root,
        ..WindowPos::default()
    };
    if set_pos(thread, &pos) != 1 || POSITION_TRACE.load(Relaxed) != 0x13
        || query_pos(thread, root, Some(&mut pos)) != 1
        || (pos.x, pos.y, pos.width, pos.height) != (20, 30, 50, 60)
        || query_rect(thread, root, Some(&mut rect)) != 1 || rect != RectL::new(0, 0, 50, 60)
        || validate(thread, root, None, 0) != 1
    {
        return Err(line!());
    }
    check_window_surface(&entry, api, thread, hab, root, (20, 30), b"native PMWIN surface visible\n")?;
    let dc_api = WindowDcApi::load(&entry)?;
    check_window_dc_gpi(dc_api.open, root)?;
    check_window_scroll(&entry, thread, dc_api.open, root)?;
    let grandchild = new_window(thread, child, 32, 0);
    for (window, x, y, width, height) in [(child, 4, 5, 12, 10), (grandchild, 2, 1, 6, 6)] {
        let pos = WindowPos {
            flags: SWP_MOVE | SWP_SIZE | SWP_NOADJUST, window, x, y, width, height, ..WindowPos::default()
        };
        if window == 0 || set_pos(thread, &pos) != 1 || show(thread, window, 1) != 1 {
            return Err(line!());
        }
    }
    check_window_queries(&entry, thread, root, child, grandchild)?;
    check_broadcast(&entry, api, thread, hab, root, child, grandchild)?;
    check_window_enabled(&entry, thread, root, Some(child))?;
    check_window_update(&entry, thread, root, child, visible)?;
    check_window_focus(&entry, thread, child, grandchild)?;
    check_physical_input_switch(&entry, thread, grandchild)?;
    check_system_modal(&entry, thread, root, child)?;
    check_pointer_capture(&entry, thread, root, child)?;
    check_pointer_position(&entry, thread)?;
    check_pointer_visibility(&entry, thread)?;
    let sister = new_window(thread, root, 31, child);
    if sister == 0 { return Err(line!()); }
    check_window_data(&entry, thread, sister, query_pos, show, visible)?;
    check_window_relations(
        &entry, thread, root, child, sister, set_pos, destroy, |thread| new_window(thread, root, 33, 0),
    )?;
    check_dialog_item_enum(&entry, thread, destroy, |thread, parent, id| new_window(thread, parent, u32::from(id), 0))?;
    check_mult_window_pos(&entry, thread, hab, destroy, |thread, parent, id| new_window(thread, parent, id, 0))?;
    check_window_reparent(&entry, thread, destroy, |thread, parent, id| new_window(thread, parent, id, 0))?;
    check_update_window(&entry, thread, root, child, grandchild, invalidate, validate)?;
    check_window_lock(&entry, thread, root, grandchild, destroy)?;
    if validate(thread, root, None, 1) != 1 {
        return Err(line!());
    }
    let child_pos = WindowPos {
        flags: SWP_MOVE | SWP_SIZE | SWP_NOADJUST, width: 50, height: 60, x: -1, y: 0, window: child,
        ..WindowPos::default()
    };
    if set_pos(thread, &child_pos) != 1 { return Err(line!()); }
    if validate(thread, root, None, 1) != 1
        || invalidate(thread, root, Some(&RectL::new(0, 0, 3, 2)), 1) != 1
        || query_update(thread, child, Some(&mut rect)) != 1 || rect != RectL::new(1, 0, 4, 2)
        || validate(thread, root, None, 1) != 1
        || query_update(thread, child, Some(&mut rect)) != 0 || rect != RectL::EMPTY
    {
        return Err(line!());
    }
    check_window_surface(&entry, api, thread, hab, child, (19, 30), b"native PMWIN child surface visible\n")?;
    check_window_dc_gpi(dc_api.open, child)?;
    check_window_dc_overdraw(&entry, thread, dc_api.open, root, child)?;
    check_engine_regions(&entry, dc_api.open, root, child)?;
    check_engine_clip(&entry, dc_api.open, child)?;
    check_engine_text(&entry)?;
    check_engine_bitmap(&entry)?;
    check_engine_blits(&entry)?;
    check_engine_fill(&entry)?;
    check_legacy_debug(&entry)?;
    check_sync_program(&entry)?;
    check_engine_dc(&entry, dc_api.open, child)?;
    check_engine_origin(&entry, dc_api.open, child)?;
    check_scroll_children(&entry, thread, root, child)?;
    let move_child = |thread: &mut Thread<'_>, x, flags| set_pos(thread, &WindowPos {
        flags: SWP_MOVE | SWP_NOADJUST | flags, x, window: child, ..WindowPos::default()
    });
    if move_child(thread, 4, 0) != 1
        || query_update(thread, root, Some(&mut rect)) != 1 || rect != RectL::new(0, 0, 5, 60)
        || query_update(thread, child, Some(&mut rect)) != 1 || rect != RectL::new(0, 0, 1, 60)
        || validate(thread, root, None, 1) != 1
    {
        return Err(line!());
    }
    if move_child(thread, 6, SWP_NOREDRAW) != 1
        || query_update(thread, root, Some(&mut rect)) != 0 || rect != RectL::EMPTY
        || query_update(thread, child, Some(&mut rect)) != 0 || rect != RectL::EMPTY
        || show(thread, child, 0) != 1
        || (api.peek)(thread, hab, Some(&mut message), root, paint, paint, PM_REMOVE) != 1
        || message.window != root
        || query_update(thread, root, Some(&mut rect)) != 1 || rect != RectL::new(6, 0, 50, 60)
        || validate(thread, root, None, 1) != 1
    {
        return Err(line!());
    }
    if show(thread, child, 1) != 1 || validate(thread, root, None, 1) != 1
        || destroy(thread, child) != 1
        || query_update(thread, root, Some(&mut rect)) != 1 || rect != RectL::new(6, 0, 50, 60)
        || validate(thread, root, None, 0) != 1
    {
        return Err(line!());
    }
    if invalidate(thread, root, Some(&RectL::new(-3, 5, 10, 70)), 0) != 1
        || invalidate(thread, root, Some(&RectL::new(8, 2, 20, 8)), 0) != 1
        || query_update(thread, root, Some(&mut rect)) != 1 || rect != RectL::new(0, 2, 20, 60)
        || show(thread, root, 0) != 1 || visible(thread, child) != 0
        || (api.peek)(thread, hab, Some(&mut message), root, paint, paint, PM_REMOVE) != 0
        || destroy(thread, root) != 1
        || show(thread, child, 1) != 0
    {
        return Err(line!());
    }
    let dc_window = new_window(thread, HWND_DESKTOP, 31, 0);
    check_window_dc_handles(dc_api, thread, dc_window, destroy)?;
    check_text_cursor(&entry, thread)?;
    let hidden = unsafe {
        (api.create_window)(thread, &CreateWindow {
            presentation: core::ptr::null(), control: 33usize as *const _, id: 33, behind: HWND_TOP,
            owner: 0, height: 0, width: 0, y: 0, x: 0, style: 0,
            text: c"Unpositioned".as_ptr().cast(), class: c"probewindow".as_ptr().cast(), parent: HWND_DESKTOP,
        })
    };
    let mut hidden_pos = WindowPos::default();
    if query_pos(thread, hidden, Some(&mut hidden_pos)) != 1
        || [hidden_pos.x, hidden_pos.y, hidden_pos.width, hidden_pos.height] != [0; 4]
    {
        return Err(line!());
    }
    check_root_and_hidden_paint(&entry, thread, hidden)?;
    if destroy(thread, hidden) != 1 { return Err(line!()); }
    let parent = new_window(thread, HWND_DESKTOP, 31, 0);
    let child = new_window(thread, parent, 32, 0);
    check_cached_window_ps(&entry, dc_api, thread, parent, child)?;
    check_tracking_filters(&entry, thread)
}

static INPUT_PEEKS: AtomicU32 = AtomicU32::new(0);
static INPUT_REMOVALS: AtomicU32 = AtomicU32::new(0);

extern "C" fn input_hook(_: &mut Thread<'_>, _: u32, message: &mut Message, flags: u32) -> u32 {
    use dcpu32_win_user::pmwin::{PM_NOREMOVE, WM_QUIT};

    match (message.id, flags) {
        (0x480, PM_NOREMOVE) => {
            message.id = 0x482;
            message.param1 += 16;
            u32::from(INPUT_PEEKS.fetch_add(1, Relaxed) == 0)
        }
        (0x480, PM_REMOVE) => {
            INPUT_REMOVALS.fetch_add(1, Relaxed);
            1
        }
        (0x481 | WM_QUIT, PM_REMOVE) => {
            message.param1 += 16;
            0
        }
        _ => 0,
    }
}

#[inline(never)]
fn check_input_hook(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>, queue: u32,
) -> Result<(), u32> {
    use dcpu32_win_user::pmwin::{MessageHook, HK_INPUT, HMQ_CURRENT, PM_NOREMOVE, WM_QUIT};

    type Hook = extern "C" fn(&mut Thread<'_>, u32, u32, i32, Option<MessageHook>, u32) -> u32;
    let set: Hook = unsafe { core::mem::transmute(entry(109, b"WINSETHOOK")?) };
    let release: Hook = unsafe { core::mem::transmute(entry(110, b"WINRELEASEHOOK")?) };
    let post: extern "C" fn(&mut Thread<'_>, u32, u16, u32, u32, &PostStamp) -> u32 =
        unsafe { core::mem::transmute(entry(70, b"WINPOSTQUEUEMSG")?) };
    let peek: PeekMsg = unsafe { core::mem::transmute(entry(66, b"WINPEEKMSG")?) };
    let get: GetMsg = unsafe { core::mem::transmute(entry(65, b"WINGETMSG")?) };
    let wait: extern "C" fn(&mut Thread<'_>, u32, u16, u16) -> u32 =
        unsafe { core::mem::transmute(entry(67, b"WINWAITMSG")?) };
    let anchor = thread.anchor();
    let stamp = PostStamp::default();
    let mut message = Message::default();
    INPUT_PEEKS.store(0, Relaxed);
    INPUT_REMOVALS.store(0, Relaxed);
    if set(thread, anchor, queue, HK_INPUT, Some(input_hook), 0) != 1
        || post(thread, queue, 0x480, 1, 0, &stamp) != 1
        || post(thread, queue, 0x481, 2, 0, &stamp) != 1
        || wait(thread, anchor, 0x480, 0x480) != 1
        || INPUT_PEEKS.load(Relaxed) != 0 || INPUT_REMOVALS.load(Relaxed) != 0
        || peek(thread, anchor, Some(&mut message), 0, 0x480, 0x480, PM_NOREMOVE) != 1
        || message.id != 0x482 || message.param1 != 17 || INPUT_PEEKS.load(Relaxed) != 2
    {
        return Err(line!());
    }
    if get(thread, anchor, Some(&mut message), 0, 0x480, 0x481) != 1
        || message.id != 0x481 || message.param1 != 18 || INPUT_REMOVALS.load(Relaxed) != 1
        || peek(thread, anchor, Some(&mut message), 0, 0x480, 0x481, PM_REMOVE) != 0
        || post(thread, queue, WM_QUIT as u16, 3, 0, &stamp) != 1
        || get(thread, anchor, Some(&mut message), 0, 0, 0) != 0
        || message.id != WM_QUIT || message.param1 != 19
        || release(thread, anchor, HMQ_CURRENT, HK_INPUT, Some(input_hook), 0) != 1
        || post(thread, queue, 0x480, 1, 0, &stamp) != 1
        || peek(thread, anchor, Some(&mut message), 0, 0x480, 0x480, PM_REMOVE) != 1
        || message.id != 0x480 || message.param1 != 1 || INPUT_REMOVALS.load(Relaxed) != 1
    {
        return Err(line!());
    }
    Ok(())
}

static TRACK_FILTER_KEYS: AtomicU32 = AtomicU32::new(0);

extern "C" fn first_message_filter(_: &mut Thread<'_>, _: u32, message: &mut Message, code: u32) -> u32 {
    if matches!(code, 0x500 | 0x501) {
        message.param1 = message.param1 * 10 + 1;
    }
    0
}

extern "C" fn last_message_filter(_: &mut Thread<'_>, _: u32, message: &mut Message, code: u32) -> u32 {
    use dcpu32_win_user::pmwin::{MSGF_TRACK, WM_CHAR};

    if code == MSGF_TRACK && message.id == WM_CHAR && message.param1 & 0x42 == 2 {
        match message.param2 >> 16 {
            0x17 => { TRACK_FILTER_KEYS.fetch_or(1, Relaxed); }
            0x08 => { TRACK_FILTER_KEYS.fetch_or(2, Relaxed); }
            0x0f => { TRACK_FILTER_KEYS.fetch_or(4, Relaxed); }
            _ => {}
        }
    }
    if matches!(code, 0x500 | 0x501) {
        message.param1 = message.param1 * 10 + 2;
    }
    u32::from(code == 0x501)
}

#[inline(never)]
fn check_tracking_filters(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>,
) -> Result<(), u32> {
    use dcpu32_win_user::pmwin::{MessageFilterHook, HK_MSGFILTER, HMQ_CURRENT};

    type Hook = extern "C" fn(&mut Thread<'_>, u32, u32, i32, Option<MessageFilterHook>, u32) -> u32;
    let set: Hook = unsafe { core::mem::transmute(entry(109, b"WINSETHOOK")?) };
    let release: Hook = unsafe { core::mem::transmute(entry(110, b"WINRELEASEHOOK")?) };
    let call: extern "C" fn(&mut Thread<'_>, u32, Option<&mut Message>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(73, b"WINCALLMSGFILTER")?) };
    let anchor = thread.anchor();
    let mut message = Message::default();
    if call(thread, anchor, Some(&mut message), 0x500) != 0
        || set(thread, anchor, HMQ_CURRENT, HK_MSGFILTER, Some(first_message_filter), 0) != 1
        || set(thread, anchor, HMQ_CURRENT, HK_MSGFILTER, Some(last_message_filter), 0) != 1
        || call(thread, anchor, Some(&mut message), 0x500) != 0 || message.param1 != 21
    {
        return Err(line!());
    }
    message.param1 = 0;
    if call(thread, anchor, Some(&mut message), 0x501) != 1 || message.param1 != 2 {
        return Err(line!());
    }
    TRACK_FILTER_KEYS.store(0, Relaxed);
    check_track_rect(entry, thread)?;
    if TRACK_FILTER_KEYS.load(Relaxed) != 7
        || release(thread, anchor, HMQ_CURRENT, HK_MSGFILTER, Some(last_message_filter), 0) != 1
        || release(thread, anchor, HMQ_CURRENT, HK_MSGFILTER, Some(last_message_filter), 0) != 0
    {
        return Err(line!());
    }
    message.param1 = 0;
    if call(thread, anchor, Some(&mut message), 0x501) != 0 || message.param1 != 1
        || release(thread, anchor, HMQ_CURRENT, HK_MSGFILTER, Some(first_message_filter), 0) != 1
    {
        return Err(line!());
    }
    Ok(())
}

#[inline(never)]
fn check_track_rect(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>,
) -> Result<(), u32> {
    use dcpu32_gpi::{device::CachedWindowPs, Gpi, Rect};
    use dcpu32_win_user::{pmwin::{TrackInfo, SV_TRACKRECTLEVEL, TF_ALLINBOUNDARY, TF_MOVE, TF_RIGHT,
        TF_SETPOINTERPOS, TF_VALIDATETRACKRECT, WM_CHAR}, Point};

    let track: extern "C" fn(&mut Thread<'_>, u32, Option<&Gpi<'_>>, Option<&mut TrackInfo>) -> u32 =
        unsafe { core::mem::transmute(entry(154, b"WINTRACKRECT")?) };
    let show: extern "C" fn(u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(155, b"WINSHOWTRACKRECT")?) };
    let get: extern "C" fn(u32, Option<&mut CachedWindowPs<'_>>) -> *mut () =
        unsafe { core::mem::transmute(entry(42, b"WINGETSCREENPS")?) };
    let release: extern "C" fn(*const (), Option<&mut CachedWindowPs<'_>>) -> u32 =
        unsafe { core::mem::transmute(entry(44, b"WINRELEASEPS")?) };
    let query: extern "C" fn(u32, i16) -> i32 =
        unsafe { core::mem::transmute(entry(149, b"WINQUERYSYSVALUE")?) };
    let post: extern "C" fn(&mut Thread<'_>, u32, u16, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(69, b"WINPOSTMSG")?) };

    let mut info = TrackInfo {
        border: Point::new(1, 1),
        keyboard: Point::new(5, 6),
        track: RectL::new(480, 120, 504, 144),
        boundary: RectL::new(540, 100, 640, 200),
        minimum: Point::new(12, 12),
        maximum: Point::new(60, 60),
        flags: TF_MOVE | TF_ALLINBOUNDARY | TF_VALIDATETRACKRECT,
        ..TrackInfo::default()
    };
    if track(thread, HWND_DESKTOP, None, Some(&mut info)) != 1
        || info.track != RectL::new(540, 120, 564, 144)
        || show(HWND_DESKTOP, 1) != 0 || query(HWND_DESKTOP, SV_TRACKRECTLEVEL) != 0
    {
        return Err(line!());
    }

    let mut slot = cached_ps_storage();
    let hps = get(HWND_DESKTOP, Some(&mut slot));
    if hps.is_null() { return Err(line!()); }
    let ps = slot.presentation().ok_or(line!())?;
    ps.fill_device_rectangle(Rect::new(535, 115, 576, 150), -1).map_err(|_| line!())?;
    info.flags = TF_MOVE | TF_ALLINBOUNDARY | TF_SETPOINTERPOS;
    write_all(1, b"native PMWIN track ready\n").map_err(|_| line!())?;
    let accepted = track(thread, HWND_DESKTOP, Some(ps), Some(&mut info));
    if release(hps, Some(&mut slot)) != 1 || accepted != 1
        || info.track != RectL::new(545, 120, 569, 144)
        || show(HWND_DESKTOP, 0) != 0 || query(HWND_DESKTOP, SV_TRACKRECTLEVEL) != 0
    {
        return Err(line!());
    }
    info.track = RectL::new(540, 120, 564, 144);
    info.flags = TF_RIGHT | TF_ALLINBOUNDARY | TF_SETPOINTERPOS;
    write_all(1, b"native PMWIN track mouse\n").map_err(|_| line!())?;
    if track(thread, HWND_DESKTOP, None, Some(&mut info)) != 1
        || info.track != RectL::new(540, 120, 571, 144)
        || post(thread, 0, WM_CHAR as u16, 2, 0x0f << 16) != 1
        || track(thread, HWND_DESKTOP, None, Some(&mut info)) != 0
        || show(HWND_DESKTOP, 1) != 0 || query(HWND_DESKTOP, SV_TRACKRECTLEVEL) != 0
    {
        return Err(line!());
    }
    write_all(1, b"native PMWIN track complete\n").map_err(|_| line!())?;
    Ok(())
}

fn check_pointer_capture(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &Thread<'_>, root: u32, child: u32,
) -> Result<(), u32> {
    use dcpu32_win_user::pmwin::HWND_THREADCAPTURE;

    let set: extern "C" fn(&Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(75, b"WINSETCAPTURE")?) };
    let query: extern "C" fn(&Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(76, b"WINQUERYCAPTURE")?) };
    let lock: LockWindow = unsafe { core::mem::transmute(entry(38, b"WINLOCKWINDOW")?) };
    let count: QueryLockCount = unsafe { core::mem::transmute(entry(39, b"WINQUERYWINDOWLOCKCOUNT")?) };
    if query(thread, HWND_DESKTOP, 0) != 0
        || set(thread, HWND_OBJECT, root) != 0
        || set(thread, HWND_DESKTOP, child) != 1
        || set(thread, HWND_DESKTOP, root) != 0
        || query(thread, DESKTOP_WINDOW, 1) != child
        || count(thread, child) != 1 || lock(thread, child, 0) != child
        || set(thread, HWND_DESKTOP, 0) != 1
        || set(thread, HWND_DESKTOP, HWND_THREADCAPTURE) != 1
        || query(thread, HWND_DESKTOP, 1) != 0
        || set(thread, HWND_DESKTOP, 0) != 1
    {
        return Err(line!());
    }
    Ok(())
}

fn check_system_modal(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &Thread<'_>, root: u32, child: u32,
) -> Result<(), u32> {
    let set: extern "C" fn(&Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(81, b"WINSETSYSMODALWINDOW")?) };
    let query: extern "C" fn(&Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(82, b"WINQUERYSYSMODALWINDOW")?) };
    let lock: LockWindow = unsafe { core::mem::transmute(entry(38, b"WINLOCKWINDOW")?) };
    let count: QueryLockCount = unsafe { core::mem::transmute(entry(39, b"WINQUERYWINDOWLOCKCOUNT")?) };
    if query(thread, HWND_DESKTOP, 0) != 0
        || set(thread, HWND_OBJECT, root) != 0
        || set(thread, HWND_DESKTOP, child) != 1
        || query(thread, DESKTOP_WINDOW, 1) != child
        || count(thread, child) != 1 || lock(thread, child, 0) != child
        || set(thread, DESKTOP_WINDOW, root) != 1
        || set(thread, HWND_DESKTOP, u32::MAX) != 0
        || query(thread, HWND_DESKTOP, 0) != root
        || set(thread, HWND_DESKTOP, 0) != 1
        || query(thread, DESKTOP_WINDOW, 0) != 0
    {
        return Err(line!());
    }
    Ok(())
}

fn check_broadcast(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, api: SendTest, thread: &mut Thread<'_>,
    hab: u32, root: u32, child: u32, grandchild: u32,
) -> Result<(), u32> {
    use dcpu32_win_user::pmwin::{BMSG_DESCENDANTS, BMSG_FRAMEONLY, BMSG_POST, BMSG_POSTQUEUE, BMSG_SEND};
    let broadcast: extern "C" fn(&mut Thread<'_>, u32, u16, u32, u32, u16) -> u32 =
        unsafe { core::mem::transmute(entry(63, b"WINBROADCASTMSG")?) };
    BROADCAST_COUNT.store(0, Relaxed);
    if broadcast(thread, root, 0x0409, 19, 31, BMSG_SEND) != 1
        || BROADCAST_COUNT.load(Relaxed) != 1
        || broadcast(thread, root, 0x0409, 19, 31, BMSG_SEND | BMSG_FRAMEONLY) != 1
        || BROADCAST_COUNT.load(Relaxed) != 1
        || broadcast(thread, root, 0x040a, 19, 31, BMSG_POST | BMSG_DESCENDANTS) != 1
    {
        return Err(line!());
    }
    let mut message = Message::default();
    for hwnd in [child, grandchild] {
        if (api.peek)(thread, hab, Some(&mut message), 0, 0x040a, 0x040a, PM_REMOVE) != 1
            || (message.window, message.param1, message.param2) != (hwnd, 19, 31)
        {
            return Err(line!());
        }
    }
    if broadcast(thread, root, 0x040b, 23, 45, BMSG_POSTQUEUE) != 1
        || (api.peek)(thread, hab, Some(&mut message), 0, 0x040b, 0x040b, PM_REMOVE) != 1
        || (message.window, message.param1, message.param2) != (0, 23, 45)
    {
        return Err(line!());
    }
    Ok(())
}

static QUERY_HIT_COORDS: AtomicUsize = AtomicUsize::new(0);

extern "C" fn query_transparent_hit(
    _: &mut Thread<'_>, _: u32, message: u32, first: usize, _: usize,
) -> usize {
    if message != dcpu32_user::ninep::pm_queue::WM_HITTEST { return 0; }
    QUERY_HIT_COORDS.store(first, Relaxed);
    dcpu32_user::ninep::pm_queue::HT_TRANSPARENT as usize
}

#[inline(never)]
fn check_transparent_point_query(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>, root: u32,
    foreground: u32, expected: u32,
) -> Result<(), u32> {
    use dcpu32_user::ninep::pm_queue::CS_HITTEST;
    let register: unsafe extern "C" fn(&Thread<'_>, u32, *const u8, Option<WindowProc>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(3, b"WINREGISTERCLASS")?) };
    let create: unsafe extern "C" fn(&mut Thread<'_>, &CreateWindow) -> u32 =
        unsafe { core::mem::transmute(entry(6, b"WINCREATEWINDOW")?) };
    let hit: extern "C" fn(&mut Thread<'_>, u32, Option<&Point>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(35, b"WINWINDOWFROMPOINT")?) };
    let destroy: DestroyWindow = unsafe { core::mem::transmute(entry(7, b"WINDESTROYWINDOW")?) };
    let lock: LockWindow = unsafe { core::mem::transmute(entry(38, b"WINLOCKWINDOW")?) };
    let count: QueryLockCount = unsafe { core::mem::transmute(entry(39, b"WINQUERYWINDOWLOCKCOUNT")?) };
    let class = c"ProbeTransparentPoint".as_ptr().cast();
    if unsafe { register(thread, thread.anchor(), class, Some(query_transparent_hit), CS_HITTEST, 0) } != 1 {
        return Err(line!());
    }
    let overlay = unsafe { create(thread, &CreateWindow {
        presentation: core::ptr::null(), control: core::ptr::null(), id: 739,
        behind: HWND_TOP, owner: 0, height: 12, width: 12, y: 4, x: 5, style: 0x8000_0000,
        text: core::ptr::null(), class, parent: root,
    }) };
    let point = Point::new(7, 7);
    QUERY_HIT_COORDS.store(0, Relaxed);
    if overlay == 0 || hit(thread, root, Some(&point), 0, 0) != overlay
        || QUERY_HIT_COORDS.load(Relaxed) != 0
        || hit(thread, root, Some(&point), 1, 1) != expected
        || QUERY_HIT_COORDS.load(Relaxed) != 0x0003_0002 || count(thread, overlay) != 0
        || count(thread, expected) != 1 || lock(thread, expected, 0) != expected
        || destroy(thread, overlay) != 1 || hit(thread, root, Some(&point), 0, 0) != foreground
    { return Err(line!()); }
    Ok(())
}

fn check_window_queries(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>,
    root: u32, child: u32, grandchild: u32,
) -> Result<(), u32> {
    let is_window: extern "C" fn(&Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(21, b"WINISWINDOW")?) };
    let is_child: extern "C" fn(&Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(22, b"WINISCHILD")?) };
    let hit: extern "C" fn(&mut Thread<'_>, u32, Option<&Point>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(35, b"WINWINDOWFROMPOINT")?) };
    let map: unsafe extern "C" fn(&Thread<'_>, u32, u32, *mut Point, i32) -> u32 =
        unsafe { core::mem::transmute(entry(36, b"WINMAPWINDOWPOINTS")?) };
    let show: extern "C" fn(&mut Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(13, b"WINSHOWWINDOW")?) };
    let mut messages = [];
    let mut unbound = Thread::new(&mut messages);

    if is_window(&unbound, 0, root) != 1 || is_window(thread, 0, 0) != 0
        || is_child(thread, child, child) != 1 || is_child(&unbound, grandchild, root) != 1
        || is_child(thread, root, child) != 0 || is_child(thread, child, HWND_DESKTOP) != 1
    {
        return Err(line!());
    }
    let mut points = [Point::new(1, 2), Point::new(65_537, 32_767)];
    if unsafe { map(&unbound, grandchild, root, points.as_mut_ptr(), 2) } != 1
        || points != [Point::new(7, 8), Point::new(7, -32_763)]
        || unsafe { map(thread, root, 0, points.as_mut_ptr(), 1) } != 1
        || points[0] != Point::new(27, 38)
    {
        return Err(line!());
    }
    if hit(thread, root, Some(&Point::new(7, 7)), 0, 0) != child { return Err(line!()); }
    check_transparent_point_query(entry, thread, root, child, grandchild)?;
    if hit(&mut unbound, root, Some(&Point::new(7, 7)), 1, 0) != grandchild { return Err(line!()); }
    if hit(thread, root, Some(&Point::new(38, 55)), 1, 0) != root { return Err(line!()); }
    if hit(thread, root, Some(&Point::new(60, 55)), 1, 0) != 0 { return Err(line!()); }
    if hit(thread, root, Some(&Point::new(16, 7)), 1, 0) != root { return Err(line!()); }
    if show(thread, root, 0) != 1 { return Err(line!()); }
    if hit(thread, root, Some(&Point::new(7, 7)), 1, 0) != 0 { return Err(line!()); }
    if unsafe { map(thread, 0, grandchild, points.as_mut_ptr(), 1) } != 1 { return Err(line!()); }
    if points[0] != Point::new(1, 2) { return Err(line!()); }
    if show(thread, root, 1) != 1 { return Err(line!()); }
    Ok(())
}

type LockWindow = extern "C" fn(&Thread<'_>, u32, u32) -> u32;
type QueryLockCount = extern "C" fn(&Thread<'_>, u32) -> u32;
type IsWindowEnabled = extern "C" fn(&Thread<'_>, u32) -> u32;
type EnableWindow = extern "C" fn(&mut Thread<'_>, u32, u32) -> u32;
type QueryFocus = extern "C" fn(&Thread<'_>, u32, u32) -> u32;

fn check_window_focus(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>,
    first: u32, second: u32,
) -> Result<(), u32> {
    let set_focus: extern "C" fn(&mut Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(77, b"WINSETFOCUS")?) };
    let query: QueryFocus = unsafe { core::mem::transmute(entry(78, b"WINQUERYFOCUS")?) };
    let lock: LockWindow = unsafe { core::mem::transmute(entry(38, b"WINLOCKWINDOW")?) };
    let count: QueryLockCount = unsafe { core::mem::transmute(entry(39, b"WINQUERYWINDOWLOCKCOUNT")?) };
    FOCUS_QUERY.store(query as usize, Release);
    FOCUS_TRACE.store(0, Relaxed);
    let mut buffer = [];
    let unbound = Thread::new(&mut buffer);
    if query(&unbound, HWND_DESKTOP, 0) != 0 || set_focus(thread, HWND_OBJECT, first) != 0
        || set_focus(thread, DESKTOP_WINDOW, first) != 1 || set_focus(thread, HWND_DESKTOP, first) != 1
        || FOCUS_TRACE.load(Acquire) != 1 || FOCUS_PEER.load(Relaxed) != 0
        || query(&unbound, HWND_DESKTOP, 1) != first || count(thread, first) != 1 || lock(thread, first, 0) != first
        || set_focus(thread, HWND_DESKTOP, second) != 1 || query(thread, HWND_DESKTOP, 0) != second
        || FOCUS_TRACE.load(Acquire) != 0x121 || FOCUS_PEER.load(Relaxed) != first
    {
        return Err(line!());
    }
    Ok(())
}

#[inline(never)]
fn check_physical_input_switch(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>, window: u32,
) -> Result<(), u32> {
    let enable: extern "C" fn(&Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(214, b"WINENABLEPHYSINPUT")?) };
    let enabled: extern "C" fn(&Thread<'_>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(264, b"WINISPHYSINPUTENABLED")?) };
    let raw_key: extern "C" fn(u32, i16) -> i16 =
        unsafe { core::mem::transmute(entry(212, b"WINGETPHYSKEYSTATE")?) };
    let pointer: extern "C" fn(&Thread<'_>, u32, Option<&mut Point>) -> u32 =
        unsafe { core::mem::transmute(entry(96, b"WINQUERYPOINTERPOS")?) };
    let move_pointer: extern "C" fn(&Thread<'_>, u32, i16, i16) -> u32 =
        unsafe { core::mem::transmute(entry(95, b"WINSETPOINTERPOS")?) };
    let peek: PeekMsg = unsafe { core::mem::transmute(entry(66, b"WINPEEKMSG")?) };
    let post: PostWindow = unsafe { core::mem::transmute(entry(69, b"WINPOSTMSG")?) };
    let anchor = thread.anchor();
    let mut message = Message::default();
    while peek(thread, anchor, Some(&mut message), 0, 0x70, 0x7a, PM_REMOVE) != 0 {}
    let mut initial_pointer = Point::new(0, 0);
    if pointer(thread, HWND_DESKTOP, Some(&mut initial_pointer)) != 1
        || enabled(thread, HWND_DESKTOP) != 1
        || enable(thread, HWND_OBJECT, 0) != 0
        || thread.take_last_error() != 0x0008_1001
        || enable(thread, HWND_DESKTOP, 0) != 1
        || enabled(thread, DESKTOP_WINDOW) != 0
        || enable(thread, DESKTOP_WINDOW, 0) != 0
    {
        return Err(line!());
    }

    write_all(1, b"native PMWIN disabled hardware input\n").map_err(|_| line!())?;
    let mut key_arrived = false;
    let mut key_released = false;
    let mut point = Point::new(0, 0);
    for _ in 0..128 {
        let scan_state = raw_key(HWND_DESKTOP, 0x30) as u16;
        key_arrived |= scan_state & 1 != 0;
        key_released = key_arrived && scan_state & 0x8000 == 0;
        if pointer(thread, HWND_DESKTOP, Some(&mut point)) == 1 && point == Point::new(28, 39) && key_released {
            break;
        }
    }
    if !key_released || point != Point::new(28, 39)
        || peek(thread, anchor, Some(&mut message), 0, 0x70, 0x7a, PM_REMOVE) != 0
        || post(thread, window, 0x0601, 0x12, 0x34) != 1
        || peek(thread, anchor, Some(&mut message), window, 0x0601, 0x0601, PM_REMOVE) != 1
        || (message.param1, message.param2) != (0x12, 0x34)
        || move_pointer(thread, HWND_DESKTOP, initial_pointer.x as i16, initial_pointer.y as i16) != 1
        || enable(thread, DESKTOP_WINDOW, 1) != 0
        || enabled(thread, HWND_DESKTOP) != 1
    {
        return Err(line!());
    }
    while peek(thread, anchor, Some(&mut message), 0, 0x70, 0x7a, PM_REMOVE) != 0 {}
    Ok(())
}

fn check_pointer_position(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &Thread<'_>,
) -> Result<(), u32> {
    let set: extern "C" fn(&Thread<'_>, u32, i16, i16) -> u32 =
        unsafe { core::mem::transmute(entry(95, b"WINSETPOINTERPOS")?) };
    let query: extern "C" fn(&Thread<'_>, u32, Option<&mut Point>) -> u32 =
        unsafe { core::mem::transmute(entry(96, b"WINQUERYPOINTERPOS")?) };
    let mut buffer = [];
    let unbound = Thread::new(&mut buffer);
    let mut initial = Point::new(0, 0);
    let mut point = Point::new(-1, -1);
    if query(thread, HWND_DESKTOP, Some(&mut initial)) != 1
        || query(thread, HWND_DESKTOP, None) != 0
        || query(thread, 0, Some(&mut point)) != 0 || point != Point::new(-1, -1)
        || set(thread, HWND_OBJECT, 1, 2) != 0
        || set(thread, DESKTOP_WINDOW, 11, 17) != 1
        || query(&unbound, HWND_DESKTOP, Some(&mut point)) != 1 || point != Point::new(11, 17)
        || set(thread, HWND_DESKTOP, -1, -9) != 1
        || query(thread, DESKTOP_WINDOW, Some(&mut point)) != 1 || point != Point::new(0, 0)
        || set(thread, HWND_DESKTOP, initial.x as i16, initial.y as i16) != 1
    {
        return Err(line!());
    }
    Ok(())
}

#[inline(never)]
fn check_pointer_visibility(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &Thread<'_>,
) -> Result<(), u32> {
    use dcpu32_gpi::bitmap::{Bitmap, BitmapInfo};
    use dcpu32_win_user::pmwin::{PointerImage, SPTR_ARROW};
    let show: extern "C" fn(u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(94, b"WINSHOWPOINTER")?) };
    let set_pointer: extern "C" fn(u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(92, b"WINSETPOINTER")?) };
    let current: extern "C" fn(u32) -> u32 =
        unsafe { core::mem::transmute(entry(93, b"WINQUERYPOINTER")?) };
    let system_pointer: extern "C" fn(u32, i16, u32) -> u32 =
        unsafe { core::mem::transmute(entry(91, b"WINQUERYSYSPOINTER")?) };
    let create: extern "C" fn(u32, Option<&Bitmap<'_>>, u32, i16, i16) -> u32 =
        unsafe { core::mem::transmute(entry(88, b"WINCREATEPOINTER")?) };
    let info: extern "C" fn(u32, Option<&mut PointerImage>) -> u32 =
        unsafe { core::mem::transmute(entry(90, b"WINQUERYPOINTERINFO")?) };
    let destroy: extern "C" fn(u32) -> u32 =
        unsafe { core::mem::transmute(entry(89, b"WINDESTROYPOINTER")?) };
    let system: extern "C" fn(u32, i16) -> i32 =
        unsafe { core::mem::transmute(entry(149, b"WINQUERYSYSVALUE")?) };
    let position: extern "C" fn(&Thread<'_>, u32, i16, i16) -> u32 =
        unsafe { core::mem::transmute(entry(95, b"WINSETPOINTERPOS")?) };
    let query: extern "C" fn(&Thread<'_>, u32, Option<&mut Point>) -> u32 =
        unsafe { core::mem::transmute(entry(96, b"WINQUERYPOINTERPOS")?) };
    let level = || system(HWND_DESKTOP, 44);
    let arrow = system_pointer(HWND_DESKTOP, SPTR_ARROW, 0);
    let mut previous = Point::default();
    if query(thread, HWND_DESKTOP, Some(&mut previous)) != 1
        || arrow == 0 || current(DESKTOP_WINDOW) != arrow || current(HWND_OBJECT) != 0
        || set_pointer(HWND_OBJECT, 0) != 0 || set_pointer(HWND_DESKTOP, u32::MAX) != 0
        || level() != 0 || show(HWND_OBJECT, 0) != 0 || show(HWND_DESKTOP, 1) != 0 || level() != 0
        || show(DESKTOP_WINDOW, 0) != 1 || show(HWND_DESKTOP, 0) != 1 || level() != 2
        || show(HWND_DESKTOP, 1) != 1 || level() != 1
        || position(thread, HWND_DESKTOP, 580, 100) != 1
    {
        return Err(line!());
    }
    write_all(1, b"native PMWIN pointer hidden\n").map_err(|_| line!())?;
    if show(HWND_DESKTOP, 1) != 1 || level() != 0 { return Err(line!()); }
    write_all(1, b"native PMWIN pointer visible\n").map_err(|_| line!())?;
    if position(thread, HWND_DESKTOP, 630, 100) != 1 { return Err(line!()); }
    write_all(1, b"native PMWIN pointer moved\n").map_err(|_| line!())?;
    let bitmap = Bitmap::new(BitmapInfo { width: 4, height: 2, bits: 1 }, &[],
        &[0, 0, 0, 0, 0xf0, 0, 0, 0]).map_err(|_| line!())?;
    let custom = create(HWND_DESKTOP, Some(&bitmap), 1, 4, 26);
    let mut image = PointerImage::default();
    if custom == 0 || set_pointer(DESKTOP_WINDOW, custom) != 1 || current(HWND_DESKTOP) != custom
        || info(custom, Some(&mut image)) != 1 || image.hotspot != dcpu32_gpi::Point::new(4, 26)
        || destroy(custom) != 1 || current(HWND_DESKTOP) != custom
        || info(custom, Some(&mut image)) != 0
    {
        return Err(line!());
    }
    write_all(1, b"native PMWIN pointer custom\n").map_err(|_| line!())?;
    let engine_pointer: extern "C" fn(Option<&Bitmap<'_>>, Option<&Point>) -> i32 =
        unsafe { core::mem::transmute(entry(543, b"ENGSETPOINTER")?) };
    if engine_pointer(Some(&bitmap), None) != 0
        || engine_pointer(Some(&bitmap), Some(&Point::new(8, 26))) != 1
        || current(HWND_DESKTOP) != custom || level() != 0
    {
        return Err(line!());
    }
    write_all(1, b"native PMWIN engine pointer moved hotspot\n").map_err(|_| line!())?;
    if engine_pointer(None, None) != 1 || current(HWND_DESKTOP) != custom || level() != 0 {
        return Err(line!());
    }
    write_all(1, b"native PMWIN engine pointer cleared\n").map_err(|_| line!())?;
    if set_pointer(HWND_DESKTOP, 0) != 1 || show(HWND_DESKTOP, 1) != 0
        || current(HWND_DESKTOP) != 0 || level() != 0
        || info(custom, Some(&mut image)) != 0 || set_pointer(HWND_DESKTOP, custom) != 0
    {
        return Err(line!());
    }
    write_all(1, b"native PMWIN pointer restored\n").map_err(|_| line!())?;
    if show(HWND_DESKTOP, 0) != 1 || level() != 1 || set_pointer(HWND_DESKTOP, arrow) != 1
        || current(HWND_DESKTOP) != arrow || position(thread, HWND_DESKTOP, previous.x as i16, previous.y as i16) != 1
    {
        return Err(line!());
    }
    Ok(())
}

fn check_window_update(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &Thread<'_>,
    root: u32, child: u32, visible: extern "C" fn(&Thread<'_>, u32) -> u32,
) -> Result<(), u32> {
    let toggle: extern "C" fn(&Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(14, b"WINENABLEWINDOWUPDATE")?) };
    let enabled: IsWindowEnabled = unsafe { core::mem::transmute(entry(12, b"WINISWINDOWENABLED")?) };
    let update: extern "C" fn(&Thread<'_>, u32, Option<&mut RectL>) -> u32 =
        unsafe { core::mem::transmute(entry(51, b"WINQUERYUPDATERECT")?) };
    let events = POSITION_TRACE.load(Relaxed);
    let mut rect = RectL::EMPTY;
    if toggle(thread, 0, 1) != 0 || toggle(thread, root, 0) != 1
        || visible(thread, root) != 0 || visible(thread, child) != 0 || enabled(thread, root) != 1
        || toggle(thread, root, 1) != 1 || visible(thread, root) != 1 || visible(thread, child) != 1
        || update(thread, root, Some(&mut rect)) != 1 || rect != RectL::new(0, 0, 50, 60)
        || toggle(thread, HWND_DESKTOP, 0) != 1 || visible(thread, root) != 0
        || toggle(thread, HWND_DESKTOP, 1) != 1 || visible(thread, root) != 1
        || POSITION_TRACE.load(Relaxed) != events
    {
        return Err(line!());
    }
    Ok(())
}

fn check_window_enabled(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>,
    hwnd: u32, child: Option<u32>,
) -> Result<(), u32> {
    let enable: EnableWindow = unsafe { core::mem::transmute(entry(11, b"WINENABLEWINDOW")?) };
    let enabled: IsWindowEnabled = unsafe { core::mem::transmute(entry(12, b"WINISWINDOWENABLED")?) };
    let style: extern "C" fn(&Thread<'_>, u32, i16) -> u32 =
        unsafe { core::mem::transmute(entry(31, b"WINQUERYWINDOWULONG")?) };
    ENABLE_QUERY.store(enabled as usize, Release);
    ENABLE_TRACE.store(0, Relaxed);
    let mut buffer = [];
    let unbound = Thread::new(&mut buffer);
    let original = style(&unbound, hwnd, -2);
    if enabled(&unbound, hwnd) != 1 || enabled(&unbound, 0) != 0
        || enabled(&unbound, HWND_OBJECT) != 1 || enable(thread, 0, 1) != 0
        || enable(thread, hwnd, 0) != 1 || enabled(&unbound, hwnd) != 0
        || style(thread, hwnd, -2) != (original | 0x4000_0000)
        || enable(thread, hwnd, 0) != 1 || ENABLE_TRACE.load(Acquire) != 1
        || child.is_some_and(|child| enabled(thread, child) != 1)
        || enable(thread, hwnd, 1) != 1 || enabled(thread, hwnd) != 1
        || style(thread, hwnd, -2) != original || ENABLE_TRACE.load(Acquire) != 0x12
    {
        return Err(line!());
    }
    if child.is_some() {
        for root in [HWND_DESKTOP, HWND_OBJECT] {
            if enable(thread, root, 0) != 1 || enabled(thread, root) != 0
                || enable(thread, root, 1) != 1 || enabled(thread, root) != 1
                || ENABLE_TRACE.load(Acquire) != 0x12
            {
                return Err(line!());
            }
        }
    }
    Ok(())
}

fn check_window_data(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>, hwnd: u32,
    query_pos: extern "C" fn(&Thread<'_>, u32, Option<&mut WindowPos>) -> u32,
    show: extern "C" fn(&mut Thread<'_>, u32, u32) -> u32,
    visible: extern "C" fn(&Thread<'_>, u32) -> u32,
) -> Result<(), u32> {
    let set_short: extern "C" fn(&Thread<'_>, u32, i16, u16) -> u32 =
        unsafe { core::mem::transmute(entry(28, b"WINSETWINDOWUSHORT")?) };
    let get_short: extern "C" fn(&Thread<'_>, u32, i16) -> u16 =
        unsafe { core::mem::transmute(entry(29, b"WINQUERYWINDOWUSHORT")?) };
    let set_long: extern "C" fn(&Thread<'_>, u32, i16, u32) -> u32 =
        unsafe { core::mem::transmute(entry(30, b"WINSETWINDOWULONG")?) };
    let get_long: extern "C" fn(&Thread<'_>, u32, i16) -> u32 =
        unsafe { core::mem::transmute(entry(31, b"WINQUERYWINDOWULONG")?) };
    let set_bits: extern "C" fn(&Thread<'_>, u32, i16, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(278, b"WINSETWINDOWBITS")?) };
    if get_short(thread, hwnd, -1) != 31 || get_long(thread, hwnd, 0) != 0
        || set_short(thread, hwnd, 1, 0x1234) != 1 || get_long(thread, hwnd, 0) != 0x0012_3400
        || set_long(thread, hwnd, 4, 0x7654_3210) != 1 || get_long(thread, hwnd, 5) != 0
        || set_short(thread, hwnd, 7, 0xffff) != 0 || get_long(thread, hwnd, 4) != 0x7654_3210
        || set_bits(thread, hwnd, 4, 0xabcd_0000, 0xff00_ff00) != 1
        || get_long(thread, hwnd, 4) != 0xab54_0010 || get_long(thread, hwnd, -4) == 0
    {
        return Err(line!());
    }
    use dcpu32_win_user::pmwin::QWP_PFNWP;
    let query_ptr: extern "C" fn(&Thread<'_>, u32, i16) -> *mut core::ffi::c_void =
        unsafe { core::mem::transmute(entry(269, b"WINQUERYWINDOWPTR")?) };
    let set_ptr: unsafe extern "C" fn(&Thread<'_>, u32, i16, *const core::ffi::c_void) -> u32 =
        unsafe { core::mem::transmute(entry(270, b"WINSETWINDOWPTR")?) };
    let send: extern "C" fn(&mut Thread<'_>, u32, u16, usize, usize) -> usize =
        unsafe { core::mem::transmute(entry(61, b"WINSENDMSG")?) };
    let original = query_ptr(thread, hwnd, QWP_PFNWP);
    let replacement = replacement_proc as *const core::ffi::c_void;
    let data = 0x1234_5678usize as *const core::ffi::c_void;
    if original as usize != window_proc as WindowProc as usize
        || unsafe { set_ptr(thread, hwnd, 1, data) } != 1
        || query_ptr(thread, hwnd, 1) != data.cast_mut() || get_long(thread, hwnd, 1) != 0x1234_5678
        || unsafe { set_ptr(thread, hwnd, 5, data) } != 0 || !query_ptr(thread, hwnd, 5).is_null()
        || unsafe { set_ptr(thread, hwnd, QWP_PFNWP, replacement) } != 1
        || query_ptr(thread, hwnd, QWP_PFNWP) != replacement.cast_mut()
        || send(thread, hwnd, 0x0490, 0, 0) != 42
        || unsafe { set_ptr(thread, hwnd, QWP_PFNWP, original) } != 1
        || query_ptr(thread, hwnd, QWP_PFNWP) != original
        || send(thread, hwnd, 0x0490, 0, 0) != 0
    {
        return Err(line!());
    }
    let map_dialog: unsafe extern "C" fn(&Thread<'_>, u32, *mut Point, u16, u32) -> u32 =
        unsafe { core::mem::transmute(entry(130, b"WINMAPDLGPOINTS")?) };
    let input = [Point::new(1, 1), Point::new(3, 5), Point::new(-1, -1), Point::new(-3, -3)];
    let mut points = input;
    if unsafe { map_dialog(thread, 0, points.as_mut_ptr(), 4, 1) } != 0 || points != input
        || unsafe { map_dialog(thread, hwnd, points.as_mut_ptr(), 4, 1) } != 1
        || points != [Point::new(2, 1), Point::new(6, 5), Point::new(-1, 0), Point::new(-5, -2)]
    {
        return Err(line!());
    }
    points = input;
    if unsafe { map_dialog(thread, HWND_DESKTOP, points.as_mut_ptr(), 4, 0) } != 1
        || points != [Point::new(1, 1), Point::new(2, 5), Point::new(0, 0), Point::new(-1, -2)]
        || unsafe { map_dialog(thread, hwnd, core::ptr::null_mut(), 0, 1) } != 1
    {
        return Err(line!());
    }
    let mut overflow = [Point::new(3, 5), Point::new(i16::MAX as i32, 0)];
    let saved = overflow;
    if unsafe { map_dialog(thread, hwnd, overflow.as_mut_ptr(), 2, 1) } != 0 || overflow != saved {
        return Err(line!());
    }
    let mut position = WindowPos::default();
    let initial_style = get_long(thread, hwnd, -2);
    if set_long(thread, hwnd, -2, initial_style | 0x8000_0000) != 1 || visible(thread, hwnd) != 1
        || query_pos(thread, hwnd, Some(&mut position)) != 1 || position.flags & 8 == 0
        || set_bits(thread, hwnd, -2, 0, 0x8000_0000) != 1 || visible(thread, hwnd) != 0
        || show(thread, hwnd, 1) != 1 || get_long(thread, hwnd, -2) != (initial_style | 0x8000_0000)
        || show(thread, hwnd, 0) != 1 || get_long(thread, hwnd, -2) != initial_style
    {
        return Err(line!());
    }
    Ok(())
}

fn check_window_reparent(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>,
    destroy: DestroyWindow, create: impl Fn(&mut Thread<'_>, u32, u32) -> u32,
) -> Result<(), u32> {
    let set_parent: extern "C" fn(&Thread<'_>, u32, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(23, b"WINSETPARENT")?) };
    let query: extern "C" fn(&Thread<'_>, u32, u16, u32) -> u32 =
        unsafe { core::mem::transmute(entry(25, b"WINQUERYWINDOW")?) };
    let position: extern "C" fn(&Thread<'_>, u32, Option<&mut WindowPos>) -> u32 =
        unsafe { core::mem::transmute(entry(10, b"WINQUERYWINDOWPOS")?) };
    let is_window: IsWindow = unsafe { core::mem::transmute(entry(21, b"WINISWINDOW")?) };
    let first = create(thread, HWND_OBJECT, 31);
    let child = create(thread, first, 32);
    let second = create(thread, HWND_OBJECT, 33);
    let sibling = create(thread, second, 34);
    if [first, child, second, sibling].contains(&0) { return Err(line!()); }
    let mut old = WindowPos::default();
    let mut current = WindowPos::default();
    if position(thread, child, Some(&mut old)) != 1
        || set_parent(thread, child, second, 0) != 1 || query(thread, second, QW_TOP, 0) != child
        || query(thread, first, QW_TOP, 0) != 0 || set_parent(thread, sibling, second, 0) != 1
        || query(thread, second, QW_TOP, 0) != child
        || set_parent(thread, second, child, 0) != 0 || set_parent(thread, child, 0, 0) != 0
        || set_parent(thread, child, HWND_DESKTOP, 1) != 1 || query(thread, child, QW_PARENT, 0) != DESKTOP_WINDOW
        || set_parent(thread, child, second, 0) != 1 || query(thread, child, QW_PARENT, 0) != second
        || position(thread, child, Some(&mut current)) != 1
        || (current.x, current.y, current.width, current.height) != (old.x, old.y, old.width, old.height)
        || destroy(thread, second) != 1 || is_window(thread, 0, child) != 0 || is_window(thread, 0, sibling) != 0
        || destroy(thread, first) != 1
    {
        return Err(line!());
    }
    Ok(())
}

extern "C" fn update_probe_proc(
    thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize,
) -> usize {
    if message != WM_PAINT { return window_proc(thread, hwnd, message, first, second); }
    let delivery = (hwnd & 0x7f) | if thread.in_send_message() { 0x80 } else { 0 };
    UPDATE_PAINT_TRACE.store((UPDATE_PAINT_TRACE.load(Relaxed) << 8) | delivery, Relaxed);
    let address = UPDATE_VALIDATE.load(Relaxed);
    if address != 0 {
        let validate: extern "C" fn(&Thread<'_>, u32, Option<&RectL>, u32) -> u32 =
            unsafe { core::mem::transmute(address) };
        validate(thread, hwnd, None, 0);
    }
    0
}

fn check_update_window(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>,
    root: u32, child: u32, grandchild: u32,
    invalidate: extern "C" fn(&mut Thread<'_>, u32, Option<&RectL>, u32) -> u32,
    validate: extern "C" fn(&Thread<'_>, u32, Option<&RectL>, u32) -> u32,
) -> Result<(), u32> {
    let invalidate_region: extern "C" fn(&mut Thread<'_>, u32, Option<&dcpu32_gpi::region::RegionHandle>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(48, b"WININVALIDATEREGION")?) };
    let update: extern "C" fn(&mut Thread<'_>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(53, b"WINUPDATEWINDOW")?) };
    let subclass: extern "C" fn(u32, Option<WindowProc>) -> Option<WindowProc> =
        unsafe { core::mem::transmute(entry(37, b"WINSUBCLASSWINDOW")?) };
    let style: extern "C" fn(&Thread<'_>, u32, i16) -> u32 =
        unsafe { core::mem::transmute(entry(31, b"WINQUERYWINDOWULONG")?) };
    let set_bits: extern "C" fn(&Thread<'_>, u32, i16, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(278, b"WINSETWINDOWBITS")?) };
    let query_update: extern "C" fn(&Thread<'_>, u32, Option<&mut RectL>) -> u32 =
        unsafe { core::mem::transmute(entry(51, b"WINQUERYUPDATERECT")?) };
    const WS_CLIPCHILDREN: u32 = 0x2000_0000;
    let original = [root, child].map(|hwnd| (hwnd, style(thread, hwnd, -2)));
    for (hwnd, _) in original {
        if set_bits(thread, hwnd, -2, 0, WS_CLIPCHILDREN) != 1 { return Err(line!()); }
    }
    for hwnd in [root, child, grandchild] {
        if subclass(hwnd, Some(update_probe_proc)).is_none() { return Err(line!()); }
    }
    if validate(thread, root, None, 1) != 1 || invalidate(thread, root, None, 1) != 1 {
        return Err(line!());
    }
    UPDATE_PAINT_TRACE.store(0, Relaxed);
    UPDATE_VALIDATE.store(0, Relaxed);
    if update(thread, child) != 0 { return Err(line!()); }
    if update(thread, root) != 1 { return Err(line!()); }
    if UPDATE_PAINT_TRACE.load(Relaxed) != (root & 0x7f) { return Err(line!()); }
    UPDATE_VALIDATE.store(validate as usize, Relaxed);
    UPDATE_PAINT_TRACE.store(0, Relaxed);
    let order = ((root & 0x7f) << 16) | ((child & 0x7f) << 8) | (grandchild & 0x7f);
    if update(thread, root) != 1 { return Err(line!()); }
    if UPDATE_PAINT_TRACE.load(Relaxed) != order { return Err(line!()); }
    if update(thread, root) != 0 || update(thread, HWND_OBJECT) != 0 || update(thread, 0) != 0 {
        return Err(line!());
    }
    UPDATE_PAINT_TRACE.store(0, Relaxed);
    if invalidate(thread, child, None, 0) != 1 || update(thread, root) != 1
        || UPDATE_PAINT_TRACE.load(Relaxed) != (child & 0x7f)
    {
        return Err(line!());
    }
    for (hwnd, previous) in original {
        if set_bits(thread, hwnd, -2, previous & WS_CLIPCHILDREN, WS_CLIPCHILDREN) != 1 {
            return Err(line!());
        }
    }
    UPDATE_PAINT_TRACE.store(0, Relaxed);
    let mut bounds = RectL::EMPTY;
    if style(thread, root, -2) & WS_CLIPCHILDREN == 0
        || invalidate(thread, root, None, 1) != 1 || update(thread, child) != 1
        || UPDATE_PAINT_TRACE.load(Relaxed) != (order & 0xffff)
        || query_update(thread, root, Some(&mut bounds)) != 1
        || validate(thread, root, None, 1) != 1
    {
        return Err(line!());
    }
    const WS_SYNCPAINT: u32 = 0x0200_0000;
    UPDATE_PAINT_TRACE.store(0, Relaxed);
    if set_bits(thread, child, -2, WS_SYNCPAINT, WS_SYNCPAINT) != 1
        || invalidate_region(thread, root, None, 1) != 1
        || UPDATE_PAINT_TRACE.load(Relaxed) != (child & 0x7f)
        || query_update(thread, child, Some(&mut bounds)) != 0
        || query_update(thread, root, Some(&mut bounds)) != 1
        || validate(thread, root, None, 1) != 1
        || set_bits(thread, root, -2, 0, WS_CLIPCHILDREN) != 1
    {
        return Err(line!());
    }
    UPDATE_PAINT_TRACE.store(0, Relaxed);
    if invalidate_region(thread, root, None, 1) != 1
        || UPDATE_PAINT_TRACE.load(Relaxed) != 0
        || query_update(thread, child, Some(&mut bounds)) != 1
        || validate(thread, root, None, 1) != 1
        || set_bits(thread, root, -2, WS_CLIPCHILDREN, WS_CLIPCHILDREN) != 1
        || set_bits(thread, child, -2, 0, WS_SYNCPAINT) != 1
    {
        return Err(line!());
    }
    for hwnd in [root, child, grandchild] { subclass(hwnd, Some(window_proc)); }
    UPDATE_VALIDATE.store(0, Relaxed);
    Ok(())
}

fn check_mult_window_pos(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>,
    anchor: u32, destroy: DestroyWindow, create: impl Fn(&mut Thread<'_>, u32, u32) -> u32,
) -> Result<(), u32> {
    let move_batch: unsafe extern "C" fn(&mut Thread<'_>, u32, *const WindowPos, u16) -> u32 =
        unsafe { core::mem::transmute(entry(9, b"WINSETMULTWINDOWPOS")?) };
    let query: extern "C" fn(&Thread<'_>, u32, Option<&mut WindowPos>) -> u32 =
        unsafe { core::mem::transmute(entry(10, b"WINQUERYWINDOWPOS")?) };
    let parent = create(thread, HWND_OBJECT, 31);
    if parent == 0 { return Err(line!()); }
    let a = create(thread, parent, 40);
    let b = create(thread, parent, 41);
    let nested = create(thread, a, 42);
    if [a, b, nested].contains(&0) { return Err(line!()); }
    let moved = |window, x, y| WindowPos {
        window, x, y, flags: SWP_MOVE | SWP_NOADJUST, ..WindowPos::default()
    };
    BATCH_NOTICE_WINDOW.store(a, Relaxed);
    BATCH_OTHER_WINDOW.store(b, Relaxed);
    BATCH_QUERY_POSITION.store(query as usize, Relaxed);
    BATCH_OTHER_X.store(0, Relaxed);
    let pair = [moved(a, 53, -12), moved(b, 71, 16)];
    let result = unsafe { move_batch(thread, anchor, pair.as_ptr(), pair.len() as u16) };
    BATCH_NOTICE_WINDOW.store(0, Relaxed);
    let mut position = WindowPos::default();
    if result != 1 || BATCH_OTHER_X.load(Relaxed) != 71
        || query(thread, a, Some(&mut position)) != 1 || (position.x, position.y) != (53, -12)
    {
        return Err(line!());
    }
    for other in [nested, 0] {
        let invalid = [moved(a, 88, 90), moved(other, 81, 73)];
        if unsafe { move_batch(thread, anchor, invalid.as_ptr(), invalid.len() as u16) } != 0
            || query(thread, a, Some(&mut position)) != 1 || (position.x, position.y) != (53, -12)
        {
            return Err(line!());
        }
    }
    let repeated = [moved(a, 88, 90), WindowPos {
        window: a, width: 65, height: 35, flags: SWP_SIZE | SWP_NOADJUST, ..WindowPos::default()
    }];
    if unsafe { move_batch(thread, anchor, repeated.as_ptr(), repeated.len() as u16) } != 1
        || query(thread, a, Some(&mut position)) != 1 || (position.x, position.y, position.width, position.height) != (53, -12, 65, 35)
        || unsafe { move_batch(thread, anchor, core::ptr::null(), 0) } != 1
        || unsafe { move_batch(thread, 0, core::ptr::null(), 0) } != 0
    {
        return Err(line!());
    }
    let mut large = [moved(a, 95, 94); 129];
    large[128] = moved(nested, 9, 8);
    if unsafe { move_batch(thread, anchor, large.as_ptr(), large.len() as u16) } != 0
        || query(thread, a, Some(&mut position)) != 1 || (position.x, position.y) != (53, -12)
    {
        return Err(line!());
    }
    large[128] = moved(a, 95, 94);
    if unsafe { move_batch(thread, anchor, large.as_ptr(), large.len() as u16) } != 1
        || query(thread, a, Some(&mut position)) != 1 || (position.x, position.y) != (95, 94)
        || destroy(thread, parent) != 1
    {
        return Err(line!());
    }
    Ok(())
}

fn check_dialog_item_enum(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>,
    destroy: DestroyWindow, create: impl Fn(&mut Thread<'_>, u32, u16) -> u32,
) -> Result<(), u32> {
    let enumerate: extern "C" fn(&Thread<'_>, u32, u32, u16, u32) -> u32 =
        unsafe { core::mem::transmute(entry(133, b"WINENUMDLGITEM")?) };
    let set_style: extern "C" fn(&Thread<'_>, u32, i16, u32) -> u32 =
        unsafe { core::mem::transmute(entry(30, b"WINSETWINDOWULONG")?) };
    let lock: LockWindow = unsafe { core::mem::transmute(entry(38, b"WINLOCKWINDOW")?) };
    let count: QueryLockCount = unsafe { core::mem::transmute(entry(39, b"WINQUERYWINDOWLOCKCOUNT")?) };
    let dialog = create(thread, HWND_OBJECT, 31);
    if dialog == 0 { return Err(line!()); }
    let mut items = [0; 5];
    for (index, (item, style)) in items.iter_mut().zip([
        0x8003_0000, 0x8000_0000, 0x8003_0000, 0xc002_0000, 0x0002_0000,
    ]).enumerate() {
        *item = create(thread, dialog, 34 + index as u16);
        if *item == 0 || set_style(thread, *item, -2, style) != 1 { return Err(line!()); }
    }
    let [a, b, c, d, e] = items;
    let nested = create(thread, a, 39);
    if nested == 0 { return Err(line!()); }
    let mut unused = [];
    let unbound = Thread::new(&mut unused);
    for (child, code, expected) in [(0, 0, c), (0, 1, a), (a, 2, c), (a, 3, c), (b, 4, c),
        (b, 5, b), (b, 6, c), (a, 7, a), (c, 5, b), (nested, 2, c), (d, 2, c),
        (0, 2, 0), (a, 8, 0), (HWND_OBJECT, 2, 0),
    ] {
        if enumerate(&unbound, dialog, child, code, 0) != expected { return Err(line!()); }
    }
    if enumerate(thread, dialog, a, 2, 1) != c || count(thread, c) != 1 || lock(thread, c, 0) != c
        || count(thread, c) != 0 || set_style(thread, e, -2, 0x0001_0000) != 1
        || set_style(thread, c, -2, 0x4000_0000) != 1 || set_style(thread, d, -2, 0x8000_0000) != 1
        || enumerate(thread, dialog, d, 4, 0) != e || enumerate(thread, dialog, d, 6, 0) != b
        || set_style(thread, a, -2, 0x4003_0000) != 1 || set_style(thread, b, -2, 0x4000_0000) != 1
        || set_style(thread, d, -2, 0xc000_0000) != 1
        || enumerate(thread, dialog, d, 6, 0) != d || enumerate(thread, dialog, a, 2, 0) != a
        || destroy(thread, dialog) != 1
    {
        return Err(line!());
    }
    Ok(())
}

fn check_window_relations(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>,
    parent: u32, child: u32, sister: u32, set_pos: extern "C" fn(&mut Thread<'_>, &WindowPos) -> u32,
    destroy: DestroyWindow, add_window: impl FnOnce(&mut Thread<'_>) -> u32,
) -> Result<(), u32> {
    type EnumerationCall = extern "C" fn(&Thread<'_>, u32) -> u32;
    let query: extern "C" fn(&Thread<'_>, u32, u16, u32) -> u32 =
        unsafe { core::mem::transmute(entry(25, b"WINQUERYWINDOW")?) };
    let from_id: extern "C" fn(&Thread<'_>, u32, u16) -> u32 =
        unsafe { core::mem::transmute(entry(19, b"WINWINDOWFROMID")?) };
    let mult_ids: unsafe extern "C" fn(&Thread<'_>, u32, *mut u32, u16, u16) -> u32 =
        unsafe { core::mem::transmute(entry(20, b"WINMULTWINDOWFROMIDS")?) };
    let set_id: extern "C" fn(&Thread<'_>, u32, i16, u16) -> u32 =
        unsafe { core::mem::transmute(entry(28, b"WINSETWINDOWUSHORT")?) };
    let set_owner: extern "C" fn(&Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(24, b"WINSETOWNER")?) };
    let begin: EnumerationCall = unsafe { core::mem::transmute(entry(32, b"WINBEGINENUMWINDOWS")?) };
    let next: EnumerationCall = unsafe { core::mem::transmute(entry(33, b"WINGETNEXTWINDOW")?) };
    let end: EnumerationCall = unsafe { core::mem::transmute(entry(34, b"WINENDENUMWINDOWS")?) };
    let count: QueryLockCount = unsafe { core::mem::transmute(entry(39, b"WINQUERYWINDOWLOCKCOUNT")?) };
    let lock: LockWindow = unsafe { core::mem::transmute(entry(38, b"WINLOCKWINDOW")?) };
    let mut buffer = [];
    let unbound = Thread::new(&mut buffer);
    if query(thread, parent, QW_PARENT, 0) != DESKTOP_WINDOW
        || query(&unbound, parent, QW_TOP, 1) != sister || count(thread, sister) != 1
        || query(thread, parent, QW_BOTTOM, 0) != child || query(thread, sister, QW_NEXT, 0) != child
        || query(thread, child, QW_PREV, 0) != sister || query(thread, child, QW_NEXT, 0) != 0
        || query(thread, sister, QW_OWNER, 0) != child || query(thread, sister, QW_FRAMEOWNER, 0) != child
        || set_owner(&unbound, sister, 0) != 1 || query(thread, sister, QW_OWNER, 0) != 0
        || set_owner(thread, sister, child) != 1 || query(thread, sister, QW_OWNER, 0) != child
        || query(thread, 0, QW_PARENT, 1) != 0
        || lock(thread, sister, 0) != sister
        || from_id(&unbound, parent, 31) != sister || from_id(thread, parent, 32) != 0
    {
        return Err(line!());
    }
    let mut ids = [u32::MAX; 4];
    if unsafe { mult_ids(&unbound, parent, ids.as_mut_ptr(), 30, 33) } != 2 || ids != [0, child, 0, 0] {
        return Err(line!());
    }
    let send_item: extern "C" fn(&mut Thread<'_>, u32, u16, u16, usize, usize) -> usize =
        unsafe { core::mem::transmute(entry(127, b"WINSENDDLGITEMMSG")?) };
    if send_item(thread, parent, 31, 0x040a, 19, 31) != sister as usize
        || send_item(thread, parent, 32, 0x040a, 19, 31) != 0
    {
        return Err(line!());
    }
    let set_item: unsafe extern "C" fn(&mut Thread<'_>, u32, u16, *const u8) -> u32 =
        unsafe { core::mem::transmute(entry(134, b"WINSETDLGITEMTEXT")?) };
    let item_text = c"native caption".as_ptr().cast();
    if unsafe { set_item(thread, parent, 31, item_text) } != 1
        || unsafe { set_item(thread, parent, 32, item_text) } != 0
    {
        return Err(line!());
    }
    let query_item: unsafe extern "C" fn(&mut Thread<'_>, u32, u16, i16, *mut u8) -> u16 =
        unsafe { core::mem::transmute(entry(135, b"WINQUERYDLGITEMTEXT")?) };
    let mut buffer = [b'!'; 5];
    if unsafe { query_item(thread, parent, 32, 4, buffer.as_mut_ptr()) } != 4
        || &buffer != b"!!!!!"
        || unsafe { query_item(thread, parent, 31, 4, buffer.as_mut_ptr()) } != 3
        || &buffer != b"QQQ\0!"
    {
        return Err(line!());
    }
    let query_short: extern "C" fn(&mut Thread<'_>, u32, u16, Option<&mut u16>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(129, b"WINQUERYDLGITEMSHORT")?) };
    let mut result = 0x5a5a;
    if query_short(thread, parent, 32, Some(&mut result), 0) != 0 || result != 0 {
        return Err(line!());
    }
    for (index, (signed, expected, value)) in [
        (0, 1, 0xffff), (0, 0, 0), (1, 1, 0x8001), (1, 0, 0), (0, 0, 0),
        (1, 1, 1), (1, 0, 0), (1, 0, 0xffff), (1, 0, 1), (1, 0, 0), (1, 0, 0),
    ].into_iter().enumerate() {
        DIALOG_NUMBER_INPUT.store(index as u32 + 1, Relaxed);
        result = 0x5a5a;
        if query_short(thread, parent, 31, Some(&mut result), signed) != expected || result != value {
            return Err(line!());
        }
    }
    DIALOG_NUMBER_INPUT.store(0, Relaxed);
    let set_short: extern "C" fn(&mut Thread<'_>, u32, u16, u16, u32) -> u32 =
        unsafe { core::mem::transmute(entry(128, b"WINSETDLGITEMSHORT")?) };
    if set_short(thread, parent, 32, 1, 0) != 0 {
        return Err(line!());
    }
    for (index, (value, signed)) in [(0x8000, 1), (0xffff, 0), (0, 1), (0xffff, 1)].into_iter().enumerate() {
        DIALOG_NUMBER_OUTPUT.store(index as u32 + 1, Relaxed);
        if set_short(thread, parent, 31, value, signed) != 1 {
            return Err(line!());
        }
    }
    DIALOG_NUMBER_OUTPUT.store(0, Relaxed);
    let snapshot = begin(&unbound, parent);
    let skipping = begin(thread, parent);
    let desktop = begin(thread, 0);
    let desktop_top = query(thread, HWND_DESKTOP, QW_TOP, 0);
    if snapshot == 0 || skipping == 0 || skipping == snapshot
        || desktop == 0 || desktop_top == 0 || next(thread, desktop) != desktop_top
        || lock(thread, desktop_top, 0) != desktop_top || end(thread, desktop) != 1
    {
        return Err(line!());
    }
    let reorder = WindowPos {
        flags: SWP_ZORDER | SWP_NOADJUST, window: child, behind: HWND_TOP, ..WindowPos::default()
    };
    if set_pos(thread, &reorder) != 1 || query(thread, parent, QW_TOP, 0) != child
        || query(&unbound, child, QW_NEXT, 0) != sister || query(thread, child, QW_PREV, 0) != 0
        || query(thread, sister, QW_PARENT, 0) != parent || from_id(thread, parent, 31) != child
    {
        return Err(line!());
    }
    if send_item(thread, parent, 31, 0x040a, 19, 31) != child as usize {
        return Err(line!());
    }
    if unsafe { mult_ids(thread, parent, ids.as_mut_ptr(), 30, 33) } != 2 || ids != [0, sister, 0, 0]
        || set_id(&unbound, sister, -1, 33) != 1 || from_id(thread, parent, 33) != sister
        || unsafe { mult_ids(thread, parent, ids.as_mut_ptr(), 30, 33) } != 2 || ids != [0, child, 0, sister]
        || set_id(thread, sister, -1, 31) != 1
    {
        return Err(line!());
    }
    let extra = add_window(thread);
    if extra == 0 || next(thread, snapshot) != sister || count(thread, sister) != 1
        || lock(thread, sister, 0) != sister
        || next(&unbound, snapshot) != child || lock(thread, child, 0) != child
        || next(thread, snapshot) != 0 || next(thread, snapshot) != sister
        || end(thread, snapshot) != 1 || count(thread, sister) != 1 || end(thread, snapshot) != 0
        || lock(thread, sister, 0) != sister
        || destroy(thread, sister) != 1
        || next(thread, skipping) != child || lock(thread, child, 0) != child || next(thread, skipping) != 0
        || end(&unbound, skipping) != 1 || destroy(thread, extra) != 1
    {
        return Err(line!());
    }
    Ok(())
}
type IsWindow = extern "C" fn(&Thread<'_>, u32, u32) -> u32;

#[derive(Clone, Copy)]
struct CheckedWindowLock {
    hwnd: u32,
    lock: LockWindow,
    count: QueryLockCount,
    is_window: IsWindow,
}

unsafe extern "C" fn release_test_lock(arg: *mut core::ffi::c_void) -> *mut core::ffi::c_void {
    let test = unsafe { *arg.cast::<CheckedWindowLock>() };
    let mut buffer = [];
    let thread = Thread::new(&mut buffer);
    let mut waiting = false;
    for _ in 0..50 {
        if (test.lock)(&thread, test.hwnd, 1) == 0 {
            waiting = LOCK_DESTROY_NOTIFIED.load(Acquire) == 1
                && (test.count)(&thread, test.hwnd) == 1
                && (test.is_window)(&thread, 0, test.hwnd) == 1;
            break;
        }
        if (test.lock)(&thread, test.hwnd, 0) != test.hwnd { break; }
        let delay = dcpu32_user::time::Timespec::new(0, 10_000_000);
        if dcpu32_user::time::nanosleep(delay, None).is_err() { break; }
    }
    let released = (test.lock)(&thread, test.hwnd, 0) == test.hwnd;
    usize::from(!(waiting && released)) as *mut core::ffi::c_void
}

fn check_window_lock(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>,
    parent: u32, hwnd: u32, destroy: DestroyWindow,
) -> Result<(), u32> {
    let lock: LockWindow = unsafe { core::mem::transmute(entry(38, b"WINLOCKWINDOW")?) };
    let count: QueryLockCount = unsafe { core::mem::transmute(entry(39, b"WINQUERYWINDOWLOCKCOUNT")?) };
    let is_window: IsWindow = unsafe { core::mem::transmute(entry(21, b"WINISWINDOW")?) };
    let hit: extern "C" fn(&mut Thread<'_>, u32, Option<&Point>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(35, b"WINWINDOWFROMPOINT")?) };
    let mut buffer = [];
    let mut unbound = Thread::new(&mut buffer);
    if count(thread, hwnd) != 0 || lock(&unbound, hwnd, 0) != 0
        || hit(&mut unbound, parent, Some(&Point::new(7, 7)), 1, 1) != hwnd
        || count(thread, hwnd) != 1 || lock(thread, hwnd, 1) != hwnd
        || count(&unbound, hwnd) != 2 || lock(&unbound, hwnd, 0) != hwnd
        || count(thread, hwnd) != 1
    {
        return Err(line!());
    }
    let register: extern "C" fn(&Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(40, b"WINREGISTERWINDOWDESTROY")?) };
    if register(thread, 0, 1) != 0 || register(thread, hwnd, 0) != 1
        || register(thread, hwnd, 1) != 1 || register(thread, hwnd, 1) != 1
        || register(thread, hwnd, 0) != 1
    {
        return Err(line!());
    }
    REGISTERED_DESTROY_TRACE.store(0, Relaxed);
    LOCK_DESTROY_NOTIFIED.store(0, Relaxed);
    LOCK_TEST_WINDOW.store(hwnd, Relaxed);
    let mut args = CheckedWindowLock { hwnd, lock, count, is_window };
    let mut receiver = 0;
    let argument = (&mut args as *mut CheckedWindowLock).cast();
    if unsafe { dcpu32_user::ffi::pthread_create(&mut receiver, core::ptr::null(), release_test_lock, argument) } != 0 {
        let _ = lock(thread, hwnd, 0);
        return Err(line!());
    }
    let destroyed = destroy(thread, hwnd);
    let joined = dcpu32_user::pthread::thread_join(receiver);
    LOCK_TEST_WINDOW.store(0, Relaxed);
    if destroyed != 1 { return Err(line!()); }
    if joined != Ok(0) { return Err(line!()); }
    if is_window(thread, 0, hwnd) != 0 || count(thread, hwnd) != 0 { return Err(line!()); }
    if REGISTERED_DESTROY_TRACE.load(Relaxed) != 1 { return Err(line!()); }
    let query_focus: QueryFocus = unsafe { core::mem::transmute(entry(78, b"WINQUERYFOCUS")?) };
    if query_focus(thread, HWND_DESKTOP, 0) != 0 || FOCUS_TRACE.load(Acquire) != 0x1212 {
        return Err(line!());
    }
    Ok(())
}

#[inline(never)]
fn paint_storage<'a>() -> Box<Option<dcpu32_gpi::Gpi<'a>>> {
    Box::write(Box::new_uninit(), None)
}

#[inline(never)]
fn check_window_surface(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, api: SendTest, thread: &mut Thread<'_>,
    hab: u32, hwnd: u32, (screen_x, screen_y): (i32, i32), marker: &[u8],
) -> Result<(), u32> {
    use dcpu32_gpi::{
        bitmap::BitmapInfo, device::{NativeDc, NativeDevice, GPIA_ASSOC, GPIF_LONG, PU_PELS},
        DeviceContext, Gpi, MixMode, Point, Rect, Rgb,
    };
    use dcpu32_user::time::Timespec;

    let begin: extern "C" fn(&Thread<'_>, u32, &mut Paint<'_, '_>, Option<&mut RectL>) -> u32 =
        unsafe { core::mem::transmute(entry(45, b"WINBEGINPAINT")?) };
    let end: extern "C" fn(&Thread<'_>, &mut Paint<'_, '_>) -> u32 =
        unsafe { core::mem::transmute(entry(46, b"WINENDPAINT")?) };
    let invalidate: extern "C" fn(&mut Thread<'_>, u32, Option<&RectL>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(47, b"WININVALIDATERECT")?) };
    let validate: extern "C" fn(&Thread<'_>, u32, Option<&RectL>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(49, b"WINVALIDATERECT")?) };
    let query: extern "C" fn(&Thread<'_>, u32, Option<&mut RectL>) -> u32 =
        unsafe { core::mem::transmute(entry(51, b"WINQUERYUPDATERECT")?) };

    let fill: extern "C" fn(Option<&mut Gpi<'_>>, Option<&RectL>, i32) -> u32 =
        unsafe { core::mem::transmute(entry(173, b"WINFILLRECT")?) };
    let invert: extern "C" fn(Option<&mut Gpi<'_>>, Option<&RectL>) -> u32 =
        unsafe { core::mem::transmute(entry(172, b"WININVERTRECT")?) };
    let full = RectL::new(0, 0, 50, 60);
    let patch = RectL::new(3, 59, 5, 60);
    let clip_destination;
    let mut pels = alloc::vec![0; 50 * 60];
    let mut bitmap_bytes = alloc::vec![0; 8 * 60];
    let mut bitmap_colors = [Rgb::BLACK, Rgb::WHITE];
    let mut storage = paint_storage();
    let dc = NativeDc::default();
    let context = DeviceContext::memory(&mut pels, 50, 60, &[Rgb::BLACK, Rgb::WHITE]).map_err(|_| line!())?;
    let mut device = NativeDevice::new(context, &dc, &mut storage).map_err(|_| line!())?;
    let ps = device.create(Point::new(50, 60), PU_PELS | GPIF_LONG | GPIA_ASSOC).map_err(|_| line!())?;
    clip_destination = query_test_region(ps)?;
    let format = BitmapInfo { width: 50, height: 60, bits: 1 };
    let mut bitmap = Some(ps.create_bitmap(format, None, &mut bitmap_bytes, &mut bitmap_colors).map_err(|_| line!())?);
    ps.set_bitmap(&mut bitmap).map_err(|_| line!())?;
    let mut paint = Paint::new(ps);
    let mut bounds = RectL::EMPTY;
    if invalidate(thread, hwnd, None, 0) != 1 { return Err(line!()); }
    if begin(thread, hwnd, &mut paint, Some(&mut bounds)) != 1 { return Err(line!()); }
    if bounds != full { return Err(line!()); }
    if query(thread, hwnd, Some(&mut bounds)) != 0 { return Err(line!()); }
    if bounds != RectL::EMPTY { return Err(line!()); }
    if invalidate(thread, hwnd, Some(&patch), 0) != 1 { return Err(line!()); }
    if begin(thread, hwnd, &mut paint, None) != 0 { return Err(line!()); }
    let ps = paint.presentation_space();
    ps.set_foreground(-1).map_err(|_| line!())?;
    ps.set_mix(MixMode::Leave).map_err(|_| line!())?;
    ps.set_position(Point::new(10, 11)).map_err(|_| line!())?;
    let first_pel = RectL::new(0, 59, 1, 60);
    if fill(Some(ps), Some(&first_pel), -2) != 1
        || ps.pel_at(Point::new(0, 59)) != Ok(Rgb::WHITE)
        || ps.pel_at(Point::new(1, 59)) != Ok(Rgb::BLACK)
        || invert(Some(ps), Some(&first_pel)) != 1
        || ps.pel_at(Point::new(0, 59)) != Ok(Rgb::BLACK)
        || invert(Some(ps), Some(&first_pel)) != 1
        || ps.pel_at(Point::new(0, 59)) != Ok(Rgb::WHITE)
        || ps.position() != Point::new(10, 11) || ps.mix() != MixMode::Leave || ps.foreground() != -1
    {
        return Err(line!());
    }
    if end(thread, &mut paint) != 1
        || query(thread, hwnd, Some(&mut bounds)) != 1 || bounds != patch
    {
        return Err(line!());
    }
    let mut message = Message::default();
    let wm_paint = WM_PAINT as u16;
    if (api.peek)(thread, hab, Some(&mut message), hwnd, wm_paint, wm_paint, PM_REMOVE) != 1
        || message.window != hwnd
    {
        return Err(line!());
    }

    // Clear the local copy. The compositor must retain the first pel outside the patch.
    let ps = paint.presentation_space();
    ps.set_foreground(-1).map_err(|_| line!())?;
    ps.set_pel_at(Point::new(0, 59)).map_err(|_| line!())?;
    if ps.pel_at(Point::new(0, 59)) != Ok(Rgb::BLACK) {
        return Err(line!());
    }
    if begin(thread, hwnd, &mut paint, Some(&mut bounds)) != 1 || bounds != patch
        || paint.presentation_space().clip() != Rect::new(3, 59, 5, 60)
    {
        return Err(line!());
    }
    let ps = paint.presentation_space();
    let clipped_fill = RectL::new(1, 59, 4, 60);
    if fill(Some(ps), Some(&clipped_fill), -2) != 1 || invert(None, Some(&clipped_fill)) != 0 {
        return Err(line!());
    }
    if end(thread, &mut paint) != 1 || paint.presentation_space().clip() != Rect::new(0, 0, 50, 60)
        || query(thread, hwnd, Some(&mut bounds)) != 0 || bounds != RectL::EMPTY
        || end(thread, &mut paint) != 0
    {
        return Err(line!());
    }
    check_window_update_region(entry, thread, hwnd, (screen_x, screen_y), &mut paint)?;
    let exclude_region: for<'a> extern "C" fn(Option<&mut Gpi<'a>>, u32, Option<&'a dcpu32_gpi::region::RegionHandle>) -> i16 =
        unsafe { core::mem::transmute(entry(54, b"WINEXCLUDEUPDATEREGION")?) };
    let ps = paint.presentation_space();
    let hole = RectL::new(1, 1, 3, 3);
    if exclude_region(Some(ps), hwnd, None) != 2
        || invalidate(thread, hwnd, Some(&hole), 0) != 1
        || exclude_region(Some(ps), hwnd, Some(&clip_destination)) != 3
        || ps.pel_at(Point::new(0, 0)).is_err()
        || ps.pel_at(Point::new(2, 2)).is_ok()
        || query(thread, hwnd, Some(&mut bounds)) != 1 || bounds != hole
        || exclude_region(Some(ps), 0, None) != 0
        || ps.pel_at(Point::new(2, 2)).is_ok()
    {
        return Err(line!());
    }
    ps.select_clip_region(None).map_err(|_| line!())?;
    if invalidate(thread, hwnd, None, 0) != 1
        || exclude_region(Some(ps), hwnd, Some(&clip_destination)) != 1
        || ps.pel_at(Point::new(0, 0)).is_ok()
        || validate(thread, hwnd, None, 0) != 1
    {
        return Err(line!());
    }
    ps.select_clip_region(None).map_err(|_| line!())?;
    check_locked_window_paint(entry, thread, hwnd, (screen_x, screen_y), &mut paint)?;
    if validate(thread, HWND_DESKTOP, None, 1) != 1 { return Err(line!()); }
    check_window_dc_transport(hwnd, (screen_x, screen_y))?;
    write_all(1, marker).map_err(|_| line!())?;
    // Let the image test sample the framebuffer before the window is destroyed.
    dcpu32_user::time::nanosleep(Timespec::new(0, 50_000_000), None)
        .map_err(|_| line!())
}

#[inline(never)]
fn check_window_dc_transport(hwnd: u32, (screen_x, screen_y): (i32, i32)) -> Result<(), u32> {
    use dcpu32_user::{close, ninep::pm_window_dc, open, read, write, EBUSY, O_CLOEXEC, O_RDWR};
    use pm_window_dc::{span_header, READ_SPAN, SPAN_HEADER_BYTES, WRITE_SPAN};

    let mut digits = [0; 20];
    let id = number(u64::from(hwnd), &mut digits);
    let mut path = [0; pm_window_dc::PATH.len() + 10];
    path[..pm_window_dc::PATH.len()].copy_from_slice(pm_window_dc::PATH);
    let length = pm_window_dc::PATH.len() + id.len();
    path[pm_window_dc::PATH.len()..length].copy_from_slice(id);
    let path = &path[..length];
    let fd = open(path, O_RDWR | O_CLOEXEC).map_err(|_| line!())?;
    let result = (|| {
        if open(path, O_RDWR | O_CLOEXEC) != Err(EBUSY) { return Err(line!()); }
        let mut reply = [0; 128];
        if read(fd, &mut reply).map_err(|_| line!())? < pm_window_dc::GEOMETRY_HEADER_BYTES {
            return Err(line!());
        }
        let fields = reply[..pm_window_dc::GEOMETRY_HEADER_BYTES].as_chunks::<4>().0;
        let [width, height, x, y, count, hdc] = core::array::from_fn(|i| i32::from_le_bytes(fields[i]));
        if [width, height, x, y] != [50, 60, screen_x, screen_y] || count == 0 || hdc & 3 != 1 {
            return Err(line!());
        }
        let sample = || {
            let header = span_header(READ_SPAN, 3, 59, 1);
            let mut pel = [0; 1];
            if write(fd, &header) != Ok(SPAN_HEADER_BYTES) || read(fd, &mut pel) != Ok(1) {
                return Err(line!());
            }
            Ok(pel[0])
        };
        let draw = |pel| {
            let mut request = [0; SPAN_HEADER_BYTES + 1];
            request[..SPAN_HEADER_BYTES].copy_from_slice(&span_header(WRITE_SPAN, 3, 59, 1));
            request[SPAN_HEADER_BYTES] = pel;
            write(fd, &request) == Ok(request.len())
        };
        if sample()? != 1 || !draw(0) || sample()? != 0 || !draw(1) {
            return Err(line!());
        }
        Ok(())
    })();
    let closed = close(fd).map_err(|_| line!());
    result.and(closed)
}

type OpenWindowDc = extern "C" fn(u32, Option<&dcpu32_gpi::device::NativeDc<'_>>) -> *const ();

#[derive(Clone, Copy)]
struct WindowDcApi {
    open: OpenWindowDc,
    query: extern "C" fn(&Thread<'_>, u32) -> *const (),
    window: extern "C" fn(&Thread<'_>, *const ()) -> u32,
}

impl WindowDcApi {
    fn load(entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>) -> Result<Self, u32> {
        Ok(Self {
            open: unsafe { core::mem::transmute(entry(41, b"WINOPENWINDOWDC")?) },
            query: unsafe { core::mem::transmute(entry(265, b"WINQUERYWINDOWDC")?) },
            window: unsafe { core::mem::transmute(entry(57, b"WINWINDOWFROMDC")?) },
        })
    }
}

struct WindowDcLookup {
    api: WindowDcApi,
    hwnd: u32,
    handle: usize,
}

unsafe extern "C" fn lookup_window_dc(argument: *mut core::ffi::c_void) -> *mut core::ffi::c_void {
    let lookup = unsafe { Box::from_raw(argument.cast::<WindowDcLookup>()) };
    let mut messages = [];
    let thread = Thread::new(&mut messages);
    let handle = (lookup.api.query)(&thread, lookup.hwnd);
    let found = handle.addr() == lookup.handle && (lookup.api.window)(&thread, handle) == lookup.hwnd;
    core::ptr::without_provenance_mut(usize::from(!found))
}

#[inline(never)]
fn check_window_dc_handles(
    api: WindowDcApi, thread: &mut Thread<'_>, hwnd: u32, destroy: DestroyWindow,
) -> Result<(), u32> {
    use dcpu32_gpi::device::NativeDc;
    use dcpu32_win_user::pmwin::OBJECT_WINDOW;

    let dc = NativeDc::default();
    let extra = NativeDc::default();
    if hwnd == 0 || !(api.query)(thread, hwnd).is_null() || !(api.open)(0, Some(&dc)).is_null()
        || !(api.open)(hwnd, None).is_null() || (api.window)(thread, extra.handle()) != 0
    {
        return Err(line!());
    }
    let handle = (api.open)(hwnd, Some(&dc));
    if handle.is_null() || (api.query)(thread, hwnd) != handle || (api.window)(thread, handle) != hwnd
        || !(api.open)(hwnd, Some(&extra)).is_null()
    {
        return Err(line!());
    }

    let mut worker = 0;
    let lookup = Box::into_raw(Box::new(WindowDcLookup { api, hwnd, handle: handle.addr() }));
    if unsafe { dcpu32_user::ffi::pthread_create(&mut worker, core::ptr::null(), lookup_window_dc, lookup.cast()) } != 0 {
        drop(unsafe { Box::from_raw(lookup) });
        return Err(line!());
    }
    if dcpu32_user::pthread::thread_join(worker) != Ok(0) || destroy(thread, hwnd) != 1
        || !(api.query)(thread, hwnd).is_null() || (api.window)(thread, handle) != 0 || dc.window_handle().is_some()
    {
        return Err(line!());
    }

    let desktop = (api.open)(DESKTOP_WINDOW, Some(&extra));
    if desktop.is_null() || (api.query)(thread, HWND_DESKTOP) != desktop
        || (api.window)(thread, desktop) != DESKTOP_WINDOW
    {
        return Err(line!());
    }
    let object_dc = NativeDc::default();
    let object = (api.open)(HWND_OBJECT, Some(&object_dc));
    if object.is_null() || object == desktop || (api.query)(thread, OBJECT_WINDOW) != object
        || (api.window)(thread, object) != OBJECT_WINDOW
    {
        return Err(line!());
    }
    Ok(())
}

#[inline(never)]
fn cached_ps_storage<'a>() -> Box<dcpu32_gpi::device::CachedWindowPs<'a>> {
    Box::write(Box::new_uninit(), dcpu32_gpi::device::CachedWindowPs::default())
}

#[inline(never)]
fn check_cached_window_ps(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, dc_api: WindowDcApi,
    thread: &mut Thread<'_>, parent: u32, child: u32,
) -> Result<(), u32> {
    use dcpu32_gpi::{device::{CachedWindowPs, NativeDc, PU_PELS}, region::RegionKind, GpiError, Point, Rect, Rgb};
    use dcpu32_user::ninep::{HGC_HEIGHT, HGC_WIDTH};
    use dcpu32_win_user::pmwin::SWP_SHOW;

    let get: extern "C" fn(u32, Option<&mut CachedWindowPs<'_>>) -> *mut () =
        unsafe { core::mem::transmute(entry(43, b"WINGETPS")?) };
    let release: extern "C" fn(*const (), Option<&mut CachedWindowPs<'_>>) -> u32 =
        unsafe { core::mem::transmute(entry(44, b"WINRELEASEPS")?) };
    let set_bits: extern "C" fn(&Thread<'_>, u32, i16, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(278, b"WINSETWINDOWBITS")?) };
    let set_pos: extern "C" fn(&mut Thread<'_>, &WindowPos) -> u32 =
        unsafe { core::mem::transmute(entry(8, b"WINSETWINDOWPOS")?) };
    let destroy: DestroyWindow = unsafe { core::mem::transmute(entry(7, b"WINDESTROYWINDOW")?) };
    const WS_PARENTCLIP: u32 = 0x0800_0000;
    if child == 0 || set_bits(thread, child, -2, WS_PARENTCLIP, WS_PARENTCLIP) != 1 {
        return Err(line!());
    }
    for (window, x, y, width, height) in [(parent, 20, 30, 20, 20), (child, 5, 6, 7, 8)] {
        let pos = WindowPos {
            flags: SWP_MOVE | SWP_SIZE | SWP_SHOW | SWP_NOADJUST, window, x, y, width, height,
            ..WindowPos::default()
        };
        if set_pos(thread, &pos) != 1 { return Err(line!()); }
    }
    check_clipped_window_ps(entry, thread, child)?;
    check_screen_ps(entry, thread, child)?;
    check_raster_paint(entry, thread, parent, child)?;
    let dc = NativeDc::default();
    let persistent = (dc_api.open)(child, Some(&dc));
    let mut first = cached_ps_storage();
    let mut second = cached_ps_storage();
    let one = get(child, Some(&mut first));
    let two = get(child, Some(&mut second));
    if persistent.is_null() || one.is_null() || two.is_null() || one == two
        || !get(child, Some(&mut first)).is_null() || (dc_api.query)(thread, child) != persistent
    {
        return Err(line!());
    }

    let sample = Point::new(-4, -5);
    let ps = first.presentation().ok_or(line!())?;
    let mut page = Point::default();
    let temporary = ps.native_device_handle();
    // ProbeWindow's class includes WS_CLIPCHILDREN, so the inherited region has a hole.
    if temporary.is_null() || temporary == persistent || (dc_api.window)(thread, temporary) != 0
        || !ps.is_micro() || ps.query_ps(&mut page) != Ok(PU_PELS)
        || page != Point::new(HGC_WIDTH as i32, HGC_HEIGHT as i32)
        || ps.query_clip_box() != Ok((RegionKind::Complex, Rect::new(-5, -6, 15, 14)))
        || ps.point_visible(Point::default()) != Ok(false)
    {
        return Err(line!());
    }
    ps.fill_device_rectangle(Rect::new(sample.x, sample.y, sample.x + 1, sample.y + 1), -2)
        .map_err(|_| line!())?;
    if release(two, Some(&mut first)) != 0 || release(one, Some(&mut first)) != 1
        || release(one, Some(&mut first)) != 0
    {
        return Err(line!());
    }
    let ps = second.presentation().ok_or(line!())?;
    if ps.pel_at(sample) != Ok(Rgb::WHITE) { return Err(line!()); }
    ps.fill_device_rectangle(Rect::new(sample.x, sample.y, sample.x + 1, sample.y + 1), -1)
        .map_err(|_| line!())?;
    if ps.pel_at(sample) != Ok(Rgb::BLACK) || destroy(thread, parent) != 1
        || ps.pel_at(sample) != Err(GpiError::INVALID_HANDLE)
        || release(two, Some(&mut second)) != 1 || !(dc_api.query)(thread, child).is_null()
    {
        return Err(line!());
    }
    Ok(())
}

#[inline(never)]
fn check_clipped_window_ps(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>, child: u32,
) -> Result<(), u32> {
    use dcpu32_gpi::{device::CachedWindowPs, region::RegionKind, Point, Rect, Rgb};
    use dcpu32_user::ninep::pm_window_dc::{PSF_CLIPDOWNWARDS, PSF_CLIPUPWARDS, PSF_LOCKWINDOWUPDATE};

    let get: extern "C" fn(u32, u32, u32, Option<&mut CachedWindowPs<'_>>) -> *mut () =
        unsafe { core::mem::transmute(entry(279, b"WINGETCLIPPS")?) };
    let release: extern "C" fn(*const (), Option<&mut CachedWindowPs<'_>>) -> u32 =
        unsafe { core::mem::transmute(entry(44, b"WINRELEASEPS")?) };
    let lock: extern "C" fn(&mut Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(55, b"WINLOCKWINDOWUPDATE")?) };
    let mut slot = cached_ps_storage();
    if !get(child, 0, PSF_CLIPDOWNWARDS | PSF_CLIPUPWARDS, Some(&mut slot)).is_null()
        || !get(child, 0, 0x40, Some(&mut slot)).is_null()
    {
        return Err(line!());
    }

    // Explicit flags replace ProbeWindow's style and the manually set WS_PARENTCLIP.
    let plain = get(child, 0, 0, Some(&mut slot));
    if plain.is_null() || slot.presentation().ok_or(line!())?.query_clip_box()
        != Ok((RegionKind::Simple, Rect::new(0, 0, 7, 8))) || release(plain, Some(&mut slot)) != 1
        || lock(thread, HWND_DESKTOP, child) != 1
    {
        return Err(line!());
    }

    let locked = get(child, HWND_TOP, 0, Some(&mut slot));
    if locked.is_null() || slot.presentation().ok_or(line!())?.point_visible(Point::default()) != Ok(false)
        || release(locked, Some(&mut slot)) != 1
    {
        return Err(line!());
    }
    let bypass = get(child, HWND_TOP, PSF_LOCKWINDOWUPDATE, Some(&mut slot));
    let ps = slot.presentation().ok_or(line!())?;
    if bypass.is_null() || ps.point_visible(Point::default()) != Ok(true) {
        return Err(line!());
    }
    let pixel = Rect::new(0, 0, 1, 1);
    ps.fill_device_rectangle(pixel, -2).map_err(|_| line!())?;
    if ps.pel_at(Point::default()) != Ok(Rgb::WHITE) { return Err(line!()); }
    ps.fill_device_rectangle(pixel, -1).map_err(|_| line!())?;
    if release(bypass, Some(&mut slot)) != 1 || lock(thread, HWND_DESKTOP, 0) != 1 {
        return Err(line!());
    }
    Ok(())
}

#[inline(never)]
fn check_screen_ps(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>, child: u32,
) -> Result<(), u32> {
    use dcpu32_gpi::{device::CachedWindowPs, region::RegionKind, Point, Rect, Rgb};
    use dcpu32_user::ninep::{HGC_HEIGHT, HGC_WIDTH};

    let get: extern "C" fn(u32, Option<&mut CachedWindowPs<'_>>) -> *mut () =
        unsafe { core::mem::transmute(entry(42, b"WINGETSCREENPS")?) };
    let release: extern "C" fn(*const (), Option<&mut CachedWindowPs<'_>>) -> u32 =
        unsafe { core::mem::transmute(entry(44, b"WINRELEASEPS")?) };
    let lock: extern "C" fn(&mut Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(55, b"WINLOCKWINDOWUPDATE")?) };
    let mut slot = cached_ps_storage();
    for window in [0, child, HWND_OBJECT] {
        if !get(window, Some(&mut slot)).is_null() { return Err(line!()); }
    }
    if !get(HWND_DESKTOP, None).is_null() { return Err(line!()); }

    // This pixel is inside the visible child at desktop position (25, 36).
    let sample = Point::new(25, 36);
    for desktop in [HWND_DESKTOP, DESKTOP_WINDOW] {
        let screen = get(desktop, Some(&mut slot));
        let ps = slot.presentation().ok_or(line!())?;
        if screen.is_null() || ps.query_clip_box()
            != Ok((RegionKind::Simple, Rect::new(0, 0, HGC_WIDTH as i32, HGC_HEIGHT as i32)))
            || ps.point_visible(Point::new(-1, -1)) != Ok(false)
            || lock(thread, HWND_DESKTOP, child) != 1
            || ps.point_visible(sample) != Ok(true)
        {
            return Err(line!());
        }
        let pixel = Rect::new(sample.x, sample.y, sample.x + 1, sample.y + 1);
        let before = ps.pel_at(sample).map_err(|_| line!())?;
        let (color, expected, restore) = if before == Rgb::WHITE {
            (-1, Rgb::BLACK, -2)
        } else {
            (-2, Rgb::WHITE, -1)
        };
        ps.fill_device_rectangle(pixel, color).map_err(|_| line!())?;
        if ps.pel_at(sample) != Ok(expected) { return Err(line!()); }
        ps.fill_device_rectangle(pixel, restore).map_err(|_| line!())?;
        if lock(thread, HWND_DESKTOP, 0) != 1 || lock(thread, HWND_DESKTOP, HWND_DESKTOP) != 1
            || ps.point_visible(sample) != Ok(false) || lock(thread, HWND_DESKTOP, 0) != 1
            || ps.point_visible(sample) != Ok(true) || release(screen, Some(&mut slot)) != 1
        {
            return Err(line!());
        }
    }
    Ok(())
}

#[inline(never)]
fn check_raster_paint(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>, parent: u32, child: u32,
) -> Result<(), u32> {
    use dcpu32_gpi::{device::CachedWindowPs, Point, Rect, Rgb};
    use dcpu32_user::ninep::{HGC_HEIGHT, HGC_WIDTH};

    let begin: extern "C" fn(&Thread<'_>, u32, &mut Paint<'_, '_>, Option<&mut RectL>) -> u32 =
        unsafe { core::mem::transmute(entry(45, b"WINBEGINPAINT")?) };
    let end: extern "C" fn(&Thread<'_>, &mut Paint<'_, '_>) -> u32 =
        unsafe { core::mem::transmute(entry(46, b"WINENDPAINT")?) };
    let invalidate: extern "C" fn(&mut Thread<'_>, u32, Option<&RectL>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(47, b"WININVALIDATERECT")?) };
    let validate: extern "C" fn(&Thread<'_>, u32, Option<&RectL>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(49, b"WINVALIDATERECT")?) };
    let query: extern "C" fn(&Thread<'_>, u32, Option<&mut RectL>) -> u32 =
        unsafe { core::mem::transmute(entry(51, b"WINQUERYUPDATERECT")?) };
    let get: extern "C" fn(u32, u32, u32, Option<&mut CachedWindowPs<'_>>) -> *mut () =
        unsafe { core::mem::transmute(entry(279, b"WINGETCLIPPS")?) };
    let release: extern "C" fn(*const (), Option<&mut CachedWindowPs<'_>>) -> u32 =
        unsafe { core::mem::transmute(entry(44, b"WINRELEASEPS")?) };
    let set_pos: extern "C" fn(&mut Thread<'_>, &WindowPos) -> u32 =
        unsafe { core::mem::transmute(entry(8, b"WINSETWINDOWPOS")?) };

    let a = RectL::new(1, 1, 4, 4);
    let b = RectL::new(16, 16, 18, 19);
    let mut bounds = RectL::EMPTY;
    let mut slot = cached_ps_storage();
    {
        let mut paint = Paint::cached(&mut slot);
        if validate(thread, parent, None, 0) != 1
            || invalidate(thread, parent, Some(&a), 0) != 1
            || invalidate(thread, parent, Some(&b), 0) != 1
            || begin(thread, parent, &mut paint, Some(&mut bounds)) != 1
            || bounds != RectL::new(1, 1, 18, 19)
            || begin(thread, parent, &mut paint, None) != 0
        {
            return Err(line!());
        }
        let ps = paint.presentation_space();
        let sample = Point::new(2, 2);
        if ps.point_visible(sample) != Ok(true)
            || ps.point_visible(Point::new(10, 4)) != Ok(false)
            || ps.point_visible(Point::new(17, 17)) != Ok(true)
        {
            return Err(line!());
        }
        let before = ps.pel_at(sample).map_err(|_| line!())?;
        let (color, expected, restore) = if before == Rgb::WHITE {
            (-1, Rgb::BLACK, -2)
        } else {
            (-2, Rgb::WHITE, -1)
        };
        let pixel = Rect::new(2, 2, 3, 3);
        ps.fill_device_rectangle(pixel, color).map_err(|_| line!())?;
        if ps.pel_at(sample) != Ok(expected) { return Err(line!()); }
        ps.fill_device_rectangle(pixel, restore).map_err(|_| line!())?;
        if query(thread, parent, Some(&mut bounds)) != 0
            || end(thread, &mut paint) != 1
            || paint.try_presentation_space().is_some()
            || end(thread, &mut paint) != 0
            || begin(thread, parent, &mut paint, Some(&mut bounds)) != 1
            || bounds != RectL::new(-20, -30, -20, -30)
            || end(thread, &mut paint) != 1
        {
            return Err(line!());
        }
    }

    // The parent is the source of damage, but the supplied HPS draws in child coordinates.
    let hps = get(child, 0, 0, Some(&mut slot));
    let ps = slot.presentation().ok_or(line!())?;
    let prior = Rect::new(1, 0, 7, 8);
    ps.reset_clip(prior).map_err(|_| line!())?;
    {
        let mut paint = Paint::new(ps);
        let overlap = RectL::new(4, 5, 8, 10);
        if hps.is_null()
            || invalidate(thread, parent, Some(&overlap), 0) != 1
            || invalidate(thread, parent, Some(&b), 0) != 1
            || begin(thread, parent, &mut paint, Some(&mut bounds)) != 1
            || bounds != RectL::new(1, 0, 3, 4)
            || core::ptr::from_mut(paint.presentation_space()).cast::<()>() != hps
            || paint.presentation_space().point_visible(Point::new(0, 0)) != Ok(false)
            || paint.presentation_space().point_visible(Point::new(2, 2)) != Ok(true)
            || paint.presentation_space().point_visible(Point::new(5, 5)) != Ok(false)
            || end(thread, &mut paint) != 1
            || paint.presentation_space().clip() != prior
            || query(thread, parent, Some(&mut bounds)) != 0
        {
            return Err(line!());
        }
    }
    if release(hps, Some(&mut slot)) != 1 { return Err(line!()); }

    let (screen_width, screen_height) = (HGC_WIDTH as i32, HGC_HEIGHT as i32);
    let mut resize = WindowPos {
        flags: SWP_SIZE | SWP_NOADJUST, window: parent,
        width: screen_width + 5, height: screen_height + 5, ..WindowPos::default()
    };
    let offscreen = RectL::new(screen_width, screen_height, screen_width + 1, screen_height + 1);
    let mut paint = Paint::cached(&mut slot);
    if set_pos(thread, &resize) != 1 || validate(thread, parent, None, 0) != 1
        || invalidate(thread, parent, Some(&a), 0) != 1
        || invalidate(thread, parent, Some(&offscreen), 0) != 1
        || begin(thread, parent, &mut paint, Some(&mut bounds)) != 1 || bounds != a
        || end(thread, &mut paint) != 1
    {
        return Err(line!());
    }
    resize.width = 20;
    resize.height = 20;
    if set_pos(thread, &resize) != 1 { return Err(line!()); }
    check_resize_valid_pixels(entry, thread)
}

#[inline(never)]
fn check_resize_valid_pixels(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>,
) -> Result<(), u32> {
    use dcpu32_gpi::{device::CachedWindowPs, Point, Rect, Rgb};
    use dcpu32_win_user::pmwin::{WM_CALCVALIDRECTS, WVR_ALIGNLEFT, WVR_ALIGNTOP, WVR_REDRAW};
    static RESIZE_MODE: AtomicU32 = AtomicU32::new(0);

    extern "C" fn resize_probe(_: &mut Thread<'_>, _: u32, id: u32, first: usize, second: usize) -> usize {
        if id != WM_CALCVALIDRECTS { return 0; }
        match RESIZE_MODE.load(Relaxed) {
            0 => (WVR_ALIGNLEFT | WVR_ALIGNTOP) as usize,
            1 => {
                let source = unsafe { &mut *(first as *mut RectL) };
                let target = unsafe { &mut *(second as *mut RectL) };
                *source = RectL::new(source.left + 2, source.bottom + 6, source.left + 3, source.bottom + 7);
                *target = RectL::new(target.left + 12, target.bottom + 9, target.left + 13, target.bottom + 10);
                0
            }
            _ => WVR_REDRAW as usize,
        }
    }

    let register: unsafe extern "C" fn(&Thread<'_>, u32, *const u8, Option<WindowProc>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(3, b"WINREGISTERCLASS")?) };
    let create: unsafe extern "C" fn(&mut Thread<'_>, &CreateWindow) -> u32 =
        unsafe { core::mem::transmute(entry(6, b"WINCREATEWINDOW")?) };
    let destroy: DestroyWindow = unsafe { core::mem::transmute(entry(7, b"WINDESTROYWINDOW")?) };
    let set: SetWindowPos = unsafe { core::mem::transmute(entry(8, b"WINSETWINDOWPOS")?) };
    let begin: extern "C" fn(&Thread<'_>, u32, &mut Paint<'_, '_>, Option<&mut RectL>) -> u32 =
        unsafe { core::mem::transmute(entry(45, b"WINBEGINPAINT")?) };
    let end: extern "C" fn(&Thread<'_>, &mut Paint<'_, '_>) -> u32 =
        unsafe { core::mem::transmute(entry(46, b"WINENDPAINT")?) };
    let invalidate: extern "C" fn(&mut Thread<'_>, u32, Option<&RectL>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(47, b"WININVALIDATERECT")?) };
    let query: extern "C" fn(&Thread<'_>, u32, Option<&mut RectL>) -> u32 =
        unsafe { core::mem::transmute(entry(51, b"WINQUERYUPDATERECT")?) };
    let get: extern "C" fn(u32, u32, u32, Option<&mut CachedWindowPs<'_>>) -> *mut () =
        unsafe { core::mem::transmute(entry(279, b"WINGETCLIPPS")?) };
    let release: extern "C" fn(*const (), Option<&mut CachedWindowPs<'_>>) -> u32 =
        unsafe { core::mem::transmute(entry(44, b"WINRELEASEPS")?) };
    let class = c"ResizePixelProbe".as_ptr().cast();
    if unsafe { register(thread, thread.anchor(), class, Some(resize_probe), 0, 0) } != 1 { return Err(line!()); }
    let spec = CreateWindow {
        parent: HWND_DESKTOP, class, text: core::ptr::null(), style: 0x8000_0000, x: 250, y: 20,
        width: 10, height: 10, owner: 0, behind: dcpu32_win_user::pmwin::HWND_TOP, id: 0,
        control: core::ptr::null(), presentation: core::ptr::null(),
    };
    let hwnd = unsafe { create(thread, &spec) };
    if hwnd == 0 { return Err(line!()); }
    let mut slot = cached_ps_storage();
    {
        let mut paint = Paint::cached(&mut slot);
        if begin(thread, hwnd, &mut paint, None) != 1 { return Err(line!()); }
        let ps = paint.presentation_space();
        ps.fill_device_rectangle(Rect::new(0, 0, 10, 10), -1).map_err(|_| line!())?;
        ps.fill_device_rectangle(Rect::new(2, 2, 3, 3), -2).map_err(|_| line!())?;
        if end(thread, &mut paint) != 1 { return Err(line!()); }
    }
    let resize = WindowPos { flags: SWP_SIZE, window: hwnd, width: 17, height: 14, ..WindowPos::default() };
    RESIZE_MODE.store(0, Relaxed);
    if invalidate(thread, hwnd, Some(&RectL::new(4, 4, 5, 5)), 0) != 1 || set(thread, &resize) != 1 {
        return Err(line!());
    }
    let hps = get(hwnd, 0, 0, Some(&mut slot));
    if hps.is_null() || slot.presentation().ok_or(line!())?.pel_at(Point::new(2, 6)) != Ok(Rgb::WHITE)
        || release(hps, Some(&mut slot)) != 1
    { return Err(line!()); }
    {
        let mut paint = Paint::cached(&mut slot);
        if begin(thread, hwnd, &mut paint, None) != 1
            || paint.presentation_space().point_visible(Point::new(2, 6)) != Ok(false)
            || paint.presentation_space().point_visible(Point::new(4, 8)) != Ok(true)
            || paint.presentation_space().point_visible(Point::new(16, 8)) != Ok(true)
            || end(thread, &mut paint) != 1
        { return Err(line!()); }
    }
    RESIZE_MODE.store(1, Relaxed);
    if set(thread, &WindowPos { width: 20, height: 17, ..resize }) != 1 { return Err(line!()); }
    let hps = get(hwnd, 0, 0, Some(&mut slot));
    if hps.is_null() || slot.presentation().ok_or(line!())?.pel_at(Point::new(12, 9)) != Ok(Rgb::WHITE)
        || release(hps, Some(&mut slot)) != 1
    { return Err(line!()); }
    RESIZE_MODE.store(2, Relaxed);
    let mut bounds = RectL::default();
    if set(thread, &WindowPos { width: 22, height: 18, ..resize }) != 1
        || query(thread, hwnd, Some(&mut bounds)) != 1 || bounds != RectL::new(0, 0, 22, 18)
        || destroy(thread, hwnd) != 1
    { return Err(line!()); }
    check_position_sync_paint(entry, thread)
}

#[inline(never)]
fn check_position_sync_paint(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>,
) -> Result<(), u32> {
    type Invalidate = extern "C" fn(&mut Thread<'_>, u32, Option<&RectL>, u32) -> u32;
    type Validate = extern "C" fn(&Thread<'_>, u32, Option<&RectL>, u32) -> u32;
    static PAINT_TRACE: AtomicU32 = AtomicU32::new(0);
    static INVALIDATE: AtomicUsize = AtomicUsize::new(0);
    static VALIDATE: AtomicUsize = AtomicUsize::new(0);

    fn record(message: u32) {
        PAINT_TRACE.store((PAINT_TRACE.load(Relaxed) << 4) | message, Relaxed);
    }

    extern "C" fn procedure(thread: &mut Thread<'_>, hwnd: u32, id: u32, _: usize, _: usize) -> usize {
        match id {
            dcpu32_win_user::pmwin::WM_SIZE => {
                let invalidate: Invalidate = unsafe { core::mem::transmute(INVALIDATE.load(Relaxed)) };
                record(1);
                invalidate(thread, hwnd, Some(&RectL::new(1, 1, 2, 2)), 0);
                record(3);
            }
            dcpu32_win_user::pmwin::WM_PAINT => {
                let validate: Validate = unsafe { core::mem::transmute(VALIDATE.load(Relaxed)) };
                record(2);
                validate(thread, hwnd, None, 0);
            }
            _ => {}
        }
        0
    }

    let register: unsafe extern "C" fn(&Thread<'_>, u32, *const u8, Option<WindowProc>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(3, b"WINREGISTERCLASS")?) };
    let create: unsafe extern "C" fn(&mut Thread<'_>, &CreateWindow) -> u32 =
        unsafe { core::mem::transmute(entry(6, b"WINCREATEWINDOW")?) };
    let destroy: DestroyWindow = unsafe { core::mem::transmute(entry(7, b"WINDESTROYWINDOW")?) };
    let set: SetWindowPos = unsafe { core::mem::transmute(entry(8, b"WINSETWINDOWPOS")?) };
    let multi: unsafe extern "C" fn(&mut Thread<'_>, u32, *const WindowPos, u16) -> u32 =
        unsafe { core::mem::transmute(entry(9, b"WINSETMULTWINDOWPOS")?) };
    let invalidate: Invalidate = unsafe { core::mem::transmute(entry(47, b"WININVALIDATERECT")?) };
    let validate: Validate = unsafe { core::mem::transmute(entry(49, b"WINVALIDATERECT")?) };
    INVALIDATE.store(invalidate as usize, Relaxed);
    VALIDATE.store(validate as usize, Relaxed);
    let anchor = thread.anchor();
    let class = c"PositionPaintProbe".as_ptr().cast();
    if unsafe { register(thread, anchor, class, Some(procedure), 4, 0) } != 1 { return Err(line!()); }
    let spec = CreateWindow {
        parent: HWND_DESKTOP, class, text: core::ptr::null(), style: 0x8200_0000, x: 250, y: 20,
        width: 10, height: 10, owner: 0, behind: dcpu32_win_user::pmwin::HWND_TOP, id: 0,
        control: core::ptr::null(), presentation: core::ptr::null(),
    };
    let first = unsafe { create(thread, &spec) };
    let second = unsafe { create(thread, &CreateWindow { x: 280, ..spec }) };
    if first == 0 || second == 0 { return Err(line!()); }
    let resize = WindowPos { flags: SWP_SIZE, window: first, width: 12, height: 12, ..WindowPos::default() };
    PAINT_TRACE.store(0, Relaxed);
    if set(thread, &resize) != 1 || PAINT_TRACE.load(Relaxed) != 0x132 { return Err(line!()); }
    PAINT_TRACE.store(0, Relaxed);
    let sizes = [
        WindowPos { width: 14, ..resize },
        WindowPos { window: second, width: 14, ..resize },
    ];
    if unsafe { multi(thread, anchor, sizes.as_ptr(), 2) } != 1 || PAINT_TRACE.load(Relaxed) != 0x131322 {
        return Err(line!());
    }
    PAINT_TRACE.store(0, Relaxed);
    if invalidate(thread, first, None, 0) != 1 || PAINT_TRACE.load(Relaxed) != 2
        || destroy(thread, second) != 1 || destroy(thread, first) != 1
    { return Err(line!()); }
    Ok(())
}

#[inline(never)]
fn check_text_cursor(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>,
) -> Result<(), u32> {
    use dcpu32_user::time::{nanosleep, Timespec};
    use dcpu32_win_user::{pmwin::{CursorInfo, CURSOR_FLASH, CURSOR_SETPOS}, Point};

    let create: extern "C" fn(&Thread<'_>, u32, &Point, &Point, u32, Option<&RectL>) -> u32 =
        unsafe { core::mem::transmute(entry(98, b"WINCREATECURSOR")?) };
    let destroy: extern "C" fn(&Thread<'_>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(99, b"WINDESTROYCURSOR")?) };
    let show: extern "C" fn(&Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(100, b"WINSHOWCURSOR")?) };
    let query: extern "C" fn(u32, Option<&mut CursorInfo>) -> u32 =
        unsafe { core::mem::transmute(entry(101, b"WINQUERYCURSORINFO")?) };
    let sys_value: extern "C" fn(u32, i16) -> i32 =
        unsafe { core::mem::transmute(entry(149, b"WINQUERYSYSVALUE")?) };
    let set_sys_value: extern "C" fn(u32, i16, i32) -> u32 =
        unsafe { core::mem::transmute(entry(150, b"WINSETSYSVALUE")?) };
    let begin: extern "C" fn(&Thread<'_>, u32, &mut Paint<'_, '_>, Option<&mut RectL>) -> u32 =
        unsafe { core::mem::transmute(entry(45, b"WINBEGINPAINT")?) };
    let end: extern "C" fn(&Thread<'_>, &mut Paint<'_, '_>) -> u32 =
        unsafe { core::mem::transmute(entry(46, b"WINENDPAINT")?) };
    let invalidate: extern "C" fn(&mut Thread<'_>, u32, Option<&RectL>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(47, b"WININVALIDATERECT")?) };

    let mut info = CursorInfo::default();
    let start = Point::new(8, 8);
    if query(HWND_DESKTOP, Some(&mut info)) != 0
        || create(thread, HWND_DESKTOP, &start, &Point::default(), 0, None) != 1
        || query(DESKTOP_WINDOW, Some(&mut info)) != 1
        || info.window != DESKTOP_WINDOW || info.position != start || info.size != Point::new(1, 1)
        || info.clip != RectL::EMPTY || sys_value(HWND_DESKTOP, 45) != 1
    {
        return Err(line!());
    }
    let clip = RectL::new(8, 8, 11, 12);
    if create(thread, DESKTOP_WINDOW, &start, &Point::new(4, 4), 0, Some(&clip)) != 1
        || create(thread, HWND_DESKTOP, &start, &Point::new(9, 9), CURSOR_SETPOS, None) != 1
        || query(HWND_DESKTOP, Some(&mut info)) != 1 || info.size != Point::new(4, 4) || info.clip != clip
        || show(thread, HWND_DESKTOP, 1) != 1 || show(thread, HWND_DESKTOP, 1) != 0
        || sys_value(HWND_DESKTOP, 45) != 0
    {
        return Err(line!());
    }
    let sample = |marker| -> Result<(), u32> {
        write_all(1, marker).map_err(|_| line!())?;
        nanosleep(Timespec::new(0, 40_000_000), None).map_err(|_| line!())
    };
    sample(b"native PMWIN cursor visible\n")?;
    let mut slot = cached_ps_storage();
    let mut paint = Paint::cached(&mut slot);
    let far = RectL::new(60, 60, 70, 70);
    if invalidate(thread, HWND_DESKTOP, Some(&far), 0) != 1
        || begin(thread, HWND_DESKTOP, &mut paint, None) != 1
        || sys_value(HWND_DESKTOP, 45) != 0
    {
        return Err(line!());
    }
    sample(b"native PMWIN cursor painting\n")?;
    if end(thread, &mut paint) != 1 { return Err(line!()); }
    sample(b"native PMWIN cursor restored\n")?;
    if destroy(thread, DESKTOP_WINDOW) != 1 || query(HWND_DESKTOP, Some(&mut info)) != 0 {
        return Err(line!());
    }
    let old_rate = sys_value(HWND_DESKTOP, 9);
    if set_sys_value(HWND_DESKTOP, 9, 25) != 1
        || create(thread, HWND_DESKTOP, &start, &Point::new(4, 4), CURSOR_FLASH, Some(&clip)) != 1
        || show(thread, HWND_DESKTOP, 1) != 1
    {
        return Err(line!());
    }
    write_all(1, b"native PMWIN cursor flashing\n").map_err(|_| line!())?;
    nanosleep(Timespec::new(0, 150_000_000), None).map_err(|_| line!())?;
    write_all(1, b"native PMWIN cursor flash complete\n").map_err(|_| line!())?;
    if destroy(thread, HWND_DESKTOP) != 1 || set_sys_value(HWND_DESKTOP, 9, old_rate) != 1 {
        return Err(line!());
    }
    Ok(())
}

#[inline(never)]
fn check_root_and_hidden_paint(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>, hidden: u32,
) -> Result<(), u32> {
    use dcpu32_gpi::{region::RegionHandle, Point, Rect};

    let begin: extern "C" fn(&Thread<'_>, u32, &mut Paint<'_, '_>, Option<&mut RectL>) -> u32 =
        unsafe { core::mem::transmute(entry(45, b"WINBEGINPAINT")?) };
    let end: extern "C" fn(&Thread<'_>, &mut Paint<'_, '_>) -> u32 =
        unsafe { core::mem::transmute(entry(46, b"WINENDPAINT")?) };
    let invalidate: extern "C" fn(&mut Thread<'_>, u32, Option<&RectL>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(47, b"WININVALIDATERECT")?) };
    let validate: extern "C" fn(&Thread<'_>, u32, Option<&RectL>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(49, b"WINVALIDATERECT")?) };
    let query: extern "C" fn(&Thread<'_>, u32, Option<&mut RectL>) -> u32 =
        unsafe { core::mem::transmute(entry(51, b"WINQUERYUPDATERECT")?) };
    let invalidate_region: extern "C" fn(&mut Thread<'_>, u32, Option<&RegionHandle>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(48, b"WININVALIDATEREGION")?) };
    let validate_region: extern "C" fn(&Thread<'_>, u32, Option<&RegionHandle>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(50, b"WINVALIDATEREGION")?) };
    let query_region: extern "C" fn(u32, Option<&RegionHandle>) -> i16 =
        unsafe { core::mem::transmute(entry(52, b"WINQUERYUPDATEREGION")?) };

    let damage = RectL::new(2, 3, 7, 9);
    let mut bounds = RectL::EMPTY;
    let mut slot = cached_ps_storage();
    let mut paint = Paint::cached(&mut slot);
    if hidden == 0 || validate(thread, HWND_DESKTOP, None, 0) != 1
        || invalidate(thread, DESKTOP_WINDOW, Some(&damage), 0) != 1
        || query(thread, HWND_DESKTOP, Some(&mut bounds)) != 1 || bounds != damage
        || begin(thread, DESKTOP_WINDOW, &mut paint, Some(&mut bounds)) != 1 || bounds != damage
        || paint.presentation_space().point_visible(Point::new(3, 4)) != Ok(true)
        || paint.presentation_space().point_visible(Point::new(8, 8)) != Ok(false)
        || query(thread, DESKTOP_WINDOW, Some(&mut bounds)) != 0
    {
        return Err(line!());
    }
    let ps = paint.presentation_space();
    let next = RectL::new(8, 2, 12, 4);
    let region = query_test_region(ps)?;
    if invalidate(thread, HWND_DESKTOP, Some(&next), 0) != 1
        || query_region(DESKTOP_WINDOW, Some(&region)) != 2
        || !ps.resolve_region(&region).map_err(|_| line!())?.rectangles().eq([Rect::new(8, 2, 12, 4)])
        || validate_region(thread, HWND_DESKTOP, Some(&region), 0) != 1
        || query(thread, DESKTOP_WINDOW, Some(&mut bounds)) != 0
        || invalidate_region(thread, DESKTOP_WINDOW, Some(&region), 0) != 1
        || end(thread, &mut paint) != 1
        || begin(thread, HWND_DESKTOP, &mut paint, Some(&mut bounds)) != 1 || bounds != next
        || end(thread, &mut paint) != 1
    {
        return Err(line!());
    }
    if invalidate(thread, HWND_OBJECT, Some(&damage), 0) != 1 { return Err(line!()); }
    for window in [HWND_DESKTOP, HWND_OBJECT, hidden] {
        if begin(thread, window, &mut paint, Some(&mut bounds)) != 1 { return Err(line!()); }
        if bounds != RectL::EMPTY || paint.presentation_space().point_visible(Point::default()) != Ok(false) {
            return Err(line!());
        }
        if end(thread, &mut paint) != 1 { return Err(line!()); }
    }
    Ok(())
}

fn check_window_dc_gpi(open: OpenWindowDc, hwnd: u32) -> Result<(), u32> {
    use dcpu32_gpi::{Point, Rgb};

    with_window_raster(open, hwnd, |ps| {
        let sample = Point::new(3, 59);
        if ps.point_visible(sample) != Ok(true) || ps.pel_at(sample) != Ok(Rgb::WHITE) {
            return Err(line!());
        }
        ps.set_foreground(-1).map_err(|_| line!())?;
        ps.set_pel_at(sample).map_err(|_| line!())?;
        if ps.pel_at(sample) != Ok(Rgb::BLACK) { return Err(line!()); }
        ps.set_foreground(-2).map_err(|_| line!())?;
        ps.set_pel_at(sample).map_err(|_| line!())?;
        if ps.pel_at(sample) != Ok(Rgb::WHITE) { return Err(line!()); }
        Ok(())
    })
}

#[inline(never)]
fn check_window_scroll(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>,
    open: OpenWindowDc, hwnd: u32,
) -> Result<(), u32> {
    use dcpu32_gpi::{Point, Rgb};
    use dcpu32_user::ninep::pm_queue::SW_INVALIDATERGN;
    use dcpu32_win_user::pmwin::ScrollWindow;

    let scroll: unsafe extern "C" fn(&mut Thread<'_>, &ScrollWindow) -> i16 =
        unsafe { core::mem::transmute(entry(153, b"WINSCROLLWINDOW")?) };
    let query: extern "C" fn(&Thread<'_>, u32, Option<&mut RectL>) -> u32 =
        unsafe { core::mem::transmute(entry(51, b"WINQUERYUPDATERECT")?) };
    let validate: extern "C" fn(&Thread<'_>, u32, Option<&RectL>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(49, b"WINVALIDATERECT")?) };
    let source = Point::new(2, 3);
    let destination = Point::new(5, 3);
    with_window_raster(open, hwnd, |ps| {
        ps.set_foreground(-1).map_err(|_| line!())?;
        ps.set_pel_at(destination).map_err(|_| line!())?;
        ps.set_foreground(-2).map_err(|_| line!())?;
        ps.set_pel_at(source).map_err(|_| line!())
    })?;
    let area = RectL::new(0, 0, 10, 8);
    let mut bounds = RectL::EMPTY;
    let mut request = ScrollWindow {
        window: hwnd, dx: 3, dy: 0, area: &area, clip: core::ptr::null(),
        update_region: core::ptr::null(), update_bounds: &mut bounds, flags: SW_INVALIDATERGN,
    };
    if unsafe { scroll(thread, &request) } != 2 { return Err(line!()); }
    if bounds != RectL::new(0, 0, 3, 8) { return Err(line!()); }
    if query(thread, hwnd, Some(&mut bounds)) != 1 { return Err(line!()); }
    if bounds != RectL::new(0, 0, 3, 8) { return Err(line!()); }
    with_window_raster(open, hwnd, |ps| {
        if ps.pel_at(destination) != Ok(Rgb::WHITE) { return Err(line!()); }
        Ok(())
    })?;
    request.dx = 0;
    request.update_bounds = core::ptr::from_mut(&mut bounds);
    if validate(thread, hwnd, None, 0) != 1
        || unsafe { scroll(thread, &request) } != 1 || bounds != RectL::new(0, 0, 3, 8)
        || query(thread, hwnd, Some(&mut bounds)) != 0
    {
        return Err(line!());
    }
    Ok(())
}

#[inline(never)]
fn check_scroll_children(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>, parent: u32, child: u32,
) -> Result<(), u32> {
    use dcpu32_user::ninep::pm_queue::SW_SCROLLCHILDREN;
    use dcpu32_win_user::pmwin::ScrollWindow;

    let scroll: unsafe extern "C" fn(&mut Thread<'_>, &ScrollWindow) -> i16 =
        unsafe { core::mem::transmute(entry(153, b"WINSCROLLWINDOW")?) };
    let query: extern "C" fn(&Thread<'_>, u32, Option<&mut RectL>) -> u32 =
        unsafe { core::mem::transmute(entry(51, b"WINQUERYUPDATERECT")?) };
    let query_pos: extern "C" fn(&Thread<'_>, u32, Option<&mut WindowPos>) -> u32 =
        unsafe { core::mem::transmute(entry(10, b"WINQUERYWINDOWPOS")?) };
    let lock_count: QueryLockCount = unsafe { core::mem::transmute(entry(39, b"WINQUERYWINDOWLOCKCOUNT")?) };
    let previous_locks = lock_count(thread, child);
    let mut before = WindowPos::default();
    let mut after = WindowPos::default();
    let mut bounds = RectL::EMPTY;
    let mut request = ScrollWindow {
        window: parent, dx: 2, dy: -1, area: core::ptr::null(), clip: core::ptr::null(),
        update_region: core::ptr::null(), update_bounds: core::ptr::null_mut(), flags: SW_SCROLLCHILDREN,
    };
    if query_pos(thread, child, Some(&mut before)) != 1
        || unsafe { scroll(thread, &request) } != 3
        || query_pos(thread, child, Some(&mut after)) != 1
        || (after.x, after.y) != (before.x + 2, before.y - 1)
        || query(thread, parent, Some(&mut bounds)) != 0
    {
        return Err(line!());
    }
    request.dx = -request.dx;
    request.dy = -request.dy;
    if unsafe { scroll(thread, &request) } != 3
        || query_pos(thread, child, Some(&mut after)) != 1
        || (after.x, after.y) != (before.x, before.y)
        || lock_count(thread, child) != previous_locks
    {
        return Err(line!());
    }
    Ok(())
}

#[inline(never)]
fn check_window_dc_overdraw(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &Thread<'_>,
    open: OpenWindowDc, parent: u32, child: u32,
) -> Result<(), u32> {
    use dcpu32_gpi::{Point, Rgb};

    const WS_CLIPCHILDREN: u32 = 0x2000_0000;
    let set_bits: extern "C" fn(&Thread<'_>, u32, i16, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(278, b"WINSETWINDOWBITS")?) };
    // The child is at (-1, 0), and the preceding paint test leaves WS_CLIPCHILDREN set.
    let sample = Point::new(2, 59);
    with_window_raster(open, parent, |ps| {
        if ps.point_visible(sample) != Ok(false) { return Err(line!()); }
        Ok(())
    })?;
    if set_bits(thread, parent, -2, 0, WS_CLIPCHILDREN) != 1 { return Err(line!()); }
    let result = with_window_raster(open, parent, |ps| {
        if ps.point_visible(sample) != Ok(true) { return Err(line!()); }
        ps.set_foreground(-1).map_err(|_| line!())?;
        ps.set_pel_at(sample).map_err(|_| line!())
    }).and_then(|()| with_window_raster(open, child, |ps| {
        let sample = Point::new(3, 59);
        if ps.pel_at(sample) != Ok(Rgb::BLACK) { return Err(line!()); }
        ps.set_foreground(-2).map_err(|_| line!())?;
        ps.set_pel_at(sample).map_err(|_| line!())
    }));
    let restored = (set_bits(thread, parent, -2, WS_CLIPCHILDREN, WS_CLIPCHILDREN) == 1)
        .then_some(()).ok_or(line!());
    result.and(restored)
}

#[inline(never)]
fn check_engine_regions(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, open: OpenWindowDc, hwnd: u32, other_window: u32,
) -> Result<(), u32> {
    use dcpu32_gpi::{Gpi, Point, Rect, region::RegionHandle};

    let bounds: extern "C" fn(&mut Gpi<'_>, &RegionHandle, &mut Rect) -> i32 =
        unsafe { core::mem::transmute(entry(515, b"ENGGETRGNBOX")?) };
    let set: extern "C" fn(&mut Gpi<'_>, &RegionHandle, &Rect) -> i32 =
        unsafe { core::mem::transmute(entry(516, b"ENGSETRECTRGN")?) };
    let offset: extern "C" fn(&mut Gpi<'_>, &RegionHandle, &Point) -> i32 =
        unsafe { core::mem::transmute(entry(520, b"ENGOFFSETRGN")?) };
    let create: extern "C" fn(&mut Gpi<'_>, &Rect, &mut Option<RegionHandle>) -> i32 =
        unsafe { core::mem::transmute(entry(523, b"ENGCREATERECTRGN")?) };
    let rect_in: extern "C" fn(&mut Gpi<'_>, &RegionHandle, &Rect) -> i32 =
        unsafe { core::mem::transmute(entry(524, b"ENGRECTINREGION")?) };
    let combine: extern "C" fn(
        &mut Gpi<'_>, &RegionHandle, Option<&RegionHandle>, Option<&RegionHandle>, i32,
    ) -> i32 = unsafe { core::mem::transmute(entry(527, b"ENGCOMBINERGN")?) };
    let destroy: extern "C" fn(&mut Gpi<'_>, &RegionHandle) -> i32 =
        unsafe { core::mem::transmute(entry(531, b"ENGDESTROYRGN")?) };

    // Keep the region operation's stack independent of the window regression.
    // The resolved function pointers and window handles are process-wide.
    run_engine_probe(move || {
        let initial = Rect::new(10, 20, 40, 60);
        let mut foreign_region = Box::write(Box::new_uninit(), None);
        with_window_raster(open, other_window, |ps| {
            if create(ps, &initial, &mut foreign_region) != 1 { return Err(line!()); }
            Ok(())
        })?;
        let foreign_region = foreign_region.as_ref().as_ref().ok_or(line!())?;
        with_window_raster(open, hwnd, |ps| {
            let mut region = Box::write(Box::new_uninit(), None);
            let mut neighbor = Box::write(Box::new_uninit(), None);
            if create(ps, &initial, &mut region) != 1
                || create(ps, &initial, &mut region) != 0
                || create(ps, &Rect::new(34, 24, 60, 54), &mut neighbor) != 1
            {
                return Err(line!());
            }
            let region = region.as_ref().as_ref().ok_or(line!())?;
            let neighbor = neighbor.as_ref().as_ref().ok_or(line!())?;
            let mut out = Rect::default();
            if bounds(ps, region, &mut out) != 2 || out != initial
                || offset(ps, region, &Point::new(-3, 5)) != 1
                || bounds(ps, region, &mut out) != 2 || out != Rect::new(7, 25, 37, 65)
                || set(ps, region, &Rect::new(-6, 24, 34, 54)) != 1
                || rect_in(ps, region, &Rect::new(0, 25, 30, 50)) != 3
                || rect_in(ps, region, &Rect::new(100, 110, 120, 130)) != 1
                || combine(ps, region, None, Some(neighbor), 1) != 2
                || bounds(ps, region, &mut out) != 2 || out != Rect::new(-6, 24, 60, 54)
            {
                return Err(line!());
            }

            if bounds(ps, foreign_region, &mut out) != 0 || out != Rect::new(-6, 24, 60, 54)
                || destroy(ps, foreign_region) != 0
                || set(ps, region, &Rect::new(0, 0, 1, 1)) != 1
                || set(ps, neighbor, &Rect::new(i32::MAX - 1, 0, i32::MAX, 1)) != 1
                || combine(ps, region, None, Some(neighbor), 1) != 3
                || offset(ps, region, &Point::new(1, 0)) != 0
                || bounds(ps, region, &mut out) != 3 || out != Rect::new(0, 0, i32::MAX, 1)
                || destroy(ps, region) != 1 || bounds(ps, region, &mut out) != 0
                || destroy(ps, region) != 0 || destroy(ps, neighbor) != 1
            {
                return Err(line!());
            }
            Ok(())
        })
    })
}

fn run_engine_probe<F: FnOnce() -> Result<(), u32> + Send + 'static>(visit: F) -> Result<(), u32> {
    unsafe extern "C" fn run<F: FnOnce() -> Result<(), u32>>(argument: *mut core::ffi::c_void) -> *mut core::ffi::c_void {
        let visit = unsafe { Box::from_raw(argument.cast::<F>()) };
        core::ptr::without_provenance_mut(visit().err().unwrap_or(0) as usize)
    }

    let argument = Box::into_raw(Box::new(visit));
    let mut worker = 0;
    if unsafe { dcpu32_user::ffi::pthread_create(&mut worker, core::ptr::null(), run::<F>, argument.cast()) } != 0 {
        drop(unsafe { Box::from_raw(argument) });
        return Err(line!());
    }
    match dcpu32_user::pthread::thread_join(worker) {
        Ok(0) => Ok(()),
        Ok(check) => Err(check),
        Err(_) => Err(line!()),
    }
}

#[inline(never)]
fn with_window_raster(
    open: OpenWindowDc, hwnd: u32, visit: impl FnOnce(&mut dcpu32_gpi::Gpi<'_>) -> Result<(), u32>,
) -> Result<(), u32> {
    use dcpu32_gpi::{device::{NativeDc, NativeDevice, GPIA_ASSOC, GPIF_LONG, PU_PELS}, Point};

    let dc = NativeDc::default();
    let handle = open(hwnd, Some(&dc));
    if handle.is_null() || dc.window_handle() != Some(hwnd) { return Err(line!()); }
    let mut storage = paint_storage();
    let mut device = NativeDevice::unopened(&dc, &mut storage).map_err(|_| line!())?;
    let ps = device.create(Point::default(), PU_PELS | GPIF_LONG | GPIA_ASSOC).map_err(|_| line!())?;
    if ps.native_device_handle() != handle { return Err(line!()); }
    visit(ps)?;
    device.destroy(None).map_err(|_| line!())
}

#[inline(never)]
fn check_engine_clip(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, open: OpenWindowDc, hwnd: u32,
) -> Result<(), u32> {
    use dcpu32_gpi::{
        device::{NativeDc, NativeDevice, GPIA_ASSOC, GPIF_LONG, PU_PELS}, region::RegionHandle, Gpi, Point, Rect,
    };

    type EditClip = for<'a> extern "C" fn(&mut Gpi<'a>, &Rect, Option<&'a RegionHandle>) -> i32;
    let clip_box: extern "C" fn(&mut Gpi<'_>, &mut Rect) -> i32 =
        unsafe { core::mem::transmute(entry(518, b"ENGGETCLIPBOX")?) };
    let intersect: EditClip = unsafe { core::mem::transmute(entry(521, b"ENGINTERSECTCLIPRECT")?) };
    let exclude: EditClip = unsafe { core::mem::transmute(entry(522, b"ENGEXCLUDECLIPRECT")?) };
    let query: for<'a> extern "C" fn(&Gpi<'a>) -> Option<&'a RegionHandle> =
        unsafe { core::mem::transmute(entry(528, b"ENGGETCLIPRGN")?) };
    let select: for<'a> extern "C" fn(&mut Gpi<'a>, Option<&'a RegionHandle>) -> i32 =
        unsafe { core::mem::transmute(entry(529, b"ENGSETCLIPRGN")?) };
    let create: extern "C" fn(&mut Gpi<'_>, &Rect, &mut Option<RegionHandle>) -> i32 =
        unsafe { core::mem::transmute(entry(523, b"ENGCREATERECTRGN")?) };
    let bounds: extern "C" fn(&mut Gpi<'_>, &RegionHandle, &mut Rect) -> i32 =
        unsafe { core::mem::transmute(entry(515, b"ENGGETRGNBOX")?) };

    run_engine_probe(move || {
        let mut implicit = Box::write(Box::new_uninit(), None);
        let mut explicit = Box::write(Box::new_uninit(), None);
        let mut offscreen = Box::write(Box::new_uninit(), None);
        let dc = NativeDc::default();
        let handle = open(hwnd, Some(&dc));
        if handle.is_null() || dc.window_handle() != Some(hwnd) { return Err(line!()); }
        let mut storage = paint_storage();
        let mut device = NativeDevice::unopened(&dc, &mut storage).map_err(|_| line!())?;
        let ps = device.create(Point::default(), PU_PELS | GPIF_LONG | GPIA_ASSOC).map_err(|_| line!())?;

        let rect = Rect::new(-10, 20, 40, 60);
        let clip = Rect::new(12, 21, 42, 50);
        let cut = Rect::new(20, 25, 35, 35);
        let same = |handle: Option<&RegionHandle>, expected: &RegionHandle| {
            handle.is_some_and(|handle| core::ptr::eq(handle, expected))
        };
        if ps.native_device_handle() != handle || query(ps).is_some()
            || create(ps, &Rect::default(), &mut implicit) != 1
            || create(ps, &rect, &mut explicit) != 1
            || create(ps, &Rect::new(710, 420, 740, 460), &mut offscreen) != 1
        {
            return Err(line!());
        }
        let implicit = implicit.as_ref().as_ref().ok_or(line!())?;
        let explicit = explicit.as_ref().as_ref().ok_or(line!())?;
        let offscreen = offscreen.as_ref().as_ref().ok_or(line!())?;
        let mut out = Rect::default();
        if intersect(ps, &clip, Some(implicit)) != 2 || !same(query(ps), implicit)
            || clip_box(ps, &mut out) != 2 || out != clip
            || select(ps, Some(offscreen)) != 1 || bounds(ps, implicit, &mut out) != 0
            || !same(query(ps), offscreen)
            || clip_box(ps, &mut out) != 1 || out != Rect::default()
            || select(ps, Some(explicit)) != 2 || bounds(ps, offscreen, &mut out) != 0
            || select(ps, Some(implicit)) != 0 || !same(query(ps), explicit)
            || select(ps, Some(explicit)) != 2 || !same(query(ps), explicit)
            || clip_box(ps, &mut out) != 2 || out.left < 0
        {
            return Err(line!());
        }
        let visible = out;
        if exclude(ps, &Rect::new(-8, 25, -2, 35), None) != 2
            || clip_box(ps, &mut out) != 2 || out != visible
            || intersect(ps, &clip, None) != 2
            || clip_box(ps, &mut out) != 2 || out != Rect::new(12, 21, 39, 50)
            || exclude(ps, &cut, None) != 3 || !same(query(ps), explicit)
            || clip_box(ps, &mut out) != 3 || out != Rect::new(12, 21, 39, 50)
            || ps.point_visible(Point::new(20, 25)) != Ok(false)
            || ps.point_visible(Point::new(39, 50)) != Ok(true)
            || exclude(ps, &Rect::new(0, 0, i32::MAX, 10), None) != 0
            || clip_box(ps, &mut out) != 3
            || intersect(ps, &Rect::new(112, 121, 142, 150), None) != 1
            || clip_box(ps, &mut out) != 1 || out != Rect::default()
            || select(ps, None) != 2 || query(ps).is_some()
            || bounds(ps, explicit, &mut out) != 0 || out != Rect::default()
        {
            return Err(line!());
        }
        device.destroy(None).map_err(|_| line!())
    })
}

#[inline(never)]
fn check_engine_text(entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>) -> Result<(), u32> {
    use dcpu32_gpi::{
        bitmap::BitmapInfo, device::{NativeDc, NativeDevice, GPIA_ASSOC, GPIF_LONG, PU_PELS},
        DeviceContext, Gpi, Point, Rgb,
    };
    use dcpu32_win_user::pmwin::{EngineFontAttributes, EngineString};

    let draw: extern "C" fn(&mut Gpi<'_>, &Point, &EngineString<'_>) -> i32 =
        unsafe { core::mem::transmute(entry(519, b"ENGTEXTOUT")?) };
    let set_colors: extern "C" fn(&mut Gpi<'_>, i32, i32) -> i32 =
        unsafe { core::mem::transmute(entry(544, b"ENGSETTEXTCOLORS")?) };
    let colors: extern "C" fn(&mut Gpi<'_>, &mut [i32; 2]) -> i32 =
        unsafe { core::mem::transmute(entry(545, b"ENGGETTEXTCOLORS")?) };
    let extent: extern "C" fn(&mut Gpi<'_>, &EngineString<'_>, &mut Point) -> i32 =
        unsafe { core::mem::transmute(entry(546, b"ENGGETTEXTEXTENT")?) };
    let font: extern "C" fn(&mut Gpi<'_>, &mut EngineFontAttributes) -> i32 =
        unsafe { core::mem::transmute(entry(547, b"ENGGETFONTATTRIBUTES")?) };

    run_engine_probe(move || {
        let mut pixels = [0; 32 * 24];
        let mut bitmap_bytes = [0; 4 * 24];
        let mut bitmap_colors = [Rgb::BLACK, Rgb::WHITE];
        let mut storage = paint_storage();
        let dc = NativeDc::default();
        let context = DeviceContext::memory(&mut pixels, 32, 24, &[Rgb::BLACK, Rgb::WHITE]).map_err(|_| line!())?;
        let mut device = NativeDevice::new(context, &dc, &mut storage).map_err(|_| line!())?;
        let ps = device.create(Point::new(32, 24), PU_PELS | GPIF_LONG | GPIA_ASSOC).map_err(|_| line!())?;
        let format = BitmapInfo { width: 32, height: 24, bits: 1 };
        let mut bitmap = Some(ps.create_bitmap(format, None, &mut bitmap_bytes, &mut bitmap_colors).map_err(|_| line!())?);
        ps.set_bitmap(&mut bitmap).map_err(|_| line!())?;

        let mut attributes = EngineFontAttributes::default();
        let mut pair = [0; 2];
        let text = EngineString { bytes: b"AB" };
        let mut size = Point::new(-1, -1);
        if colors(ps, &mut pair) != 1 || pair != [7, 0]
            || set_colors(ps, i32::MIN, 2) != 1 || colors(ps, &mut pair) != 1 || pair != [7, 2]
            || set_colors(ps, 1, 2) != 1 || colors(ps, &mut pair) != 1 || pair != [1, 2]
            || set_colors(ps, -2, 0) != 1 || colors(ps, &mut pair) != 1 || pair != [-2, 0]
            || font(ps, &mut attributes) != 1
            || attributes != (EngineFontAttributes {
                average_width: 8, maximum_increment: 8, baseline_extent: 14,
                maximum_ascender: 11, maximum_descender: 3, external_leading: 0,
            })
            || extent(ps, &EngineString { bytes: b"" }, &mut size) != 1 || size != Point::default()
            || extent(ps, &EngineString { bytes: b"A" }, &mut size) != 1 || size != Point::new(8, 14)
            || extent(ps, &text, &mut size) != 1 || size != Point::new(16, 14)
            || draw(ps, &Point::new(4, 8), &text) != 1 || ps.position() != Point::new(20, 8)
        {
            return Err(line!());
        }
        let mut scans = [0; 4 * 24];
        let mut palette = [Rgb::BLACK; 2];
        if ps.query_bitmap_bits(0, 24, 1, &mut palette, &mut scans) != Ok(24)
            || palette != [Rgb::BLACK, Rgb::WHITE]
            || scans.iter().all(|byte| *byte == 0)
            || scans.chunks_exact(4).any(|row| row[0] & 0xf0 != 0 || row[2] & 0x0f != 0 || row[3] != 0)
        {
            return Err(line!());
        }
        ps.set_bitmap(&mut bitmap).map_err(|_| line!())?;
        device.destroy(None).map_err(|_| line!())
    })
}

#[inline(never)]
fn check_engine_bitmap(entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>) -> Result<(), u32> {
    use dcpu32_gpi::{
        bitmap::{Bitmap, BitmapInfo}, device::{NativeDc, NativeDevice, GPIA_ASSOC, GPIF_LONG, PU_PELS},
        pmgre::{BitmapScans, CreateBitmap}, DeviceContext, Gpi, Point, Rgb,
    };

    type Transfer = extern "C" fn(&mut Gpi<'_>, Option<&mut Bitmap<'_>>, u16, &mut BitmapScans<'_>) -> i32;
    let create: extern "C" fn(&Gpi<'_>, u32, &mut CreateBitmap<'_, '_>) -> i32 =
        unsafe { core::mem::transmute(entry(532, b"ENGCREATEBITMAP")?) };
    let delete: extern "C" fn(&mut Option<Bitmap<'_>>) -> i32 =
        unsafe { core::mem::transmute(entry(533, b"ENGDELETEBITMAP")?) };
    let select: for<'a> extern "C" fn(&mut Gpi<'a>, &mut Option<Bitmap<'a>>) -> i32 =
        unsafe { core::mem::transmute(entry(534, b"ENGSETBITMAP")?) };
    let write_scans: Transfer = unsafe { core::mem::transmute(entry(535, b"ENGSETBITMAPBITS")?) };
    let read_scans: Transfer = unsafe { core::mem::transmute(entry(536, b"ENGGETBITMAPBITS")?) };
    let parameters: extern "C" fn(Option<&Bitmap<'_>>, &mut BitmapInfo) -> i32 =
        unsafe { core::mem::transmute(entry(537, b"ENGGETBITMAPPARAMS")?) };

    run_engine_probe(move || {
        let mut pixels = [0; 32 * 16];
        let mut bitmap_bytes = [0; 4 * 16];
        let mut bitmap_colors = [Rgb::BLACK; 2];
        let colors = [Rgb::BLACK, Rgb::WHITE];
        let mut storage = paint_storage();
        let dc = NativeDc::default();
        let context = DeviceContext::memory(&mut pixels, 32, 16, &colors).map_err(|_| line!())?;
        let mut device = NativeDevice::new(context, &dc, &mut storage).map_err(|_| line!())?;
        let ps = device.create(Point::new(32, 16), PU_PELS | GPIF_LONG | GPIA_ASSOC).map_err(|_| line!())?;
        let format = BitmapInfo { width: 32, height: 16, bits: 1 };
        let mut bitmap = None;
        let mut request = CreateBitmap {
            format, storage: Some((&mut bitmap_bytes, &mut bitmap_colors)), initial: None, slot: &mut bitmap,
        };
        if create(ps, 4, &mut request) != 0 || request.storage.is_none()
            || create(ps, 3, &mut request) != 1 || request.storage.is_some()
            || create(ps, 0, &mut request) != 0
        {
            return Err(line!());
        }
        let mut info = BitmapInfo { width: 0, height: 0, bits: 0 };
        let original = [0x80, 0x04, 0x20, 0x01, 0xaa, 0x55, 0xaa, 0x55];
        let mut written = BitmapScans::Write { format, palette: &colors, bytes: &original };
        let mut output = [0; 8];
        let mut palette = [Rgb::BLACK; 2];
        if parameters(bitmap.as_ref(), &mut info) != 1 || info != format
            || write_scans(ps, bitmap.as_mut(), 2, &mut written) != 2
            || read_scans(ps, None, 2, &mut BitmapScans::Read { bits: 1, palette: &mut palette, bytes: &mut output }) != -1
            || read_scans(ps, bitmap.as_mut(), 2, &mut BitmapScans::Read { bits: 1, palette: &mut palette, bytes: &mut output[..7] }) != -1
            || output != [0; 8] || palette != [Rgb::BLACK; 2]
            || read_scans(ps, bitmap.as_mut(), 2, &mut BitmapScans::Read { bits: 1, palette: &mut palette, bytes: &mut output }) != 2
            || output != original || palette != colors
            || select(ps, &mut bitmap) != 1 || bitmap.is_some()
            || parameters(bitmap.as_ref(), &mut info) != 0 || info != format
            || delete(&mut bitmap) != 0
            || read_scans(ps, None, 2, &mut BitmapScans::Read { bits: 1, palette: &mut palette, bytes: &mut output }) != 2
            || output != original
        {
            return Err(line!());
        }
        let changed = [0xff; 8];
        if write_scans(ps, None, 2, &mut BitmapScans::Write { format, palette: &colors, bytes: &changed }) != 2
            || ps.pel_at(Point::new(0, 0)) != Ok(Rgb::WHITE)
            || select(ps, &mut bitmap) != 1 || bitmap.is_none()
            || read_scans(ps, bitmap.as_mut(), 2, &mut BitmapScans::Read { bits: 1, palette: &mut palette, bytes: &mut output }) != 2
            || output != changed || delete(&mut bitmap) != 1 || bitmap.is_some()
            || delete(&mut bitmap) != 0
        {
            return Err(line!());
        }
        device.destroy(None).map_err(|_| line!())
    })
}

#[inline(never)]
fn check_engine_blits(entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>) -> Result<(), u32> {
    use dcpu32_gpi::{
        bitmap::BitmapInfo, device::{NativeDc, NativeDevice, GPIA_ASSOC, GPIF_LONG, PU_PELS},
        pmgre::BlitSource, DeviceContext, Gpi, Point, Rect, Rgb,
    };

    let copy: extern "C" fn(&mut Gpi<'_>, &mut BlitSource<'_, '_>, &Rect, &Point, u8) -> i32 =
        unsafe { core::mem::transmute(entry(539, b"ENGBITBLT")?) };
    let pattern: extern "C" fn(&mut Gpi<'_>, &Rect, u8) -> i32 =
        unsafe { core::mem::transmute(entry(540, b"ENGPATBLT")?) };

    run_engine_probe(move || {
        let colors = [Rgb::BLACK, Rgb::WHITE];
        let input = [0x80, 0x04, 0x20, 0x01, 0xaa, 0x55, 0xaa, 0x55];
        let rect = Rect::new(0, 0, 32, 2);
        let origin = Point::new(0, 0);
        let size = Point::new(32, 2);
        let format = BitmapInfo { width: 32, height: 2, bits: 1 };
        let mut source_pels = [0; 64];
        let mut source_bytes = [0; 8];
        let mut source_colors = [Rgb::BLACK; 2];
        let mut source_storage = paint_storage();
        let source_dc = NativeDc::default();
        let source_context = DeviceContext::memory(&mut source_pels, 32, 2, &colors).map_err(|_| line!())?;
        let mut source_device = NativeDevice::new(source_context, &source_dc, &mut source_storage).map_err(|_| line!())?;
        let source = source_device.create(size, PU_PELS | GPIF_LONG | GPIA_ASSOC).map_err(|_| line!())?;
        let mut source_bitmap = Some(source.create_bitmap(format, Some((&input, &colors)), &mut source_bytes, &mut source_colors)
            .map_err(|_| line!())?);
        source.set_bitmap(&mut source_bitmap).map_err(|_| line!())?;

        let mut target_pels = [0; 64];
        let mut target_bytes = [0; 8];
        let mut target_colors = [Rgb::BLACK; 2];
        let mut target_storage = paint_storage();
        let target_dc = NativeDc::default();
        let target_context = DeviceContext::memory(&mut target_pels, 32, 2, &colors).map_err(|_| line!())?;
        let mut target_device = NativeDevice::new(target_context, &target_dc, &mut target_storage).map_err(|_| line!())?;
        let target = target_device.create(size, PU_PELS | GPIF_LONG | GPIA_ASSOC).map_err(|_| line!())?;
        let mut target_bitmap = Some(target.create_bitmap(format, None, &mut target_bytes, &mut target_colors).map_err(|_| line!())?);
        target.set_bitmap(&mut target_bitmap).map_err(|_| line!())?;

        let mut output = [0; 8];
        let mut palette = colors;
        if copy(target, &mut BlitSource::Surface(Some(source)), &rect, &origin, 0xcc) != 1
            || target.query_bitmap_bits(0, 2, 1, &mut palette, &mut output) != Ok(2) || output != input
            || pattern(target, &rect, 0xcc) != 0
            || target.query_bitmap_bits(0, 2, 1, &mut palette, &mut output) != Ok(2) || output != input
        {
            return Err(line!());
        }
        let mut scratch = [0; 64];
        if copy(target, &mut BlitSource::WithinTarget(&mut scratch[..63]), &Rect::new(1, 0, 32, 2), &origin, 0xcc) != 0
            || target.query_bitmap_bits(0, 2, 1, &mut palette, &mut output) != Ok(2) || output != input
            || copy(target, &mut BlitSource::WithinTarget(&mut scratch), &Rect::new(1, 0, 32, 2), &origin, 0xcc) != 1
            || target.query_bitmap_bits(0, 2, 1, &mut palette, &mut output) != Ok(2)
            || output != [0xc0, 0x02, 0x10, 0x00, 0xd5, 0x2a, 0xd5, 0x2a]
            || pattern(target, &rect, 0xff) != 1
            || target.query_bitmap_bits(0, 2, 1, &mut palette, &mut output) != Ok(2) || output != [0xff; 8]
        {
            return Err(line!());
        }
        target.set_bitmap(&mut target_bitmap).map_err(|_| line!())?;
        source.set_bitmap(&mut source_bitmap).map_err(|_| line!())?;
        target_device.destroy(None).map_err(|_| line!())?;
        source_device.destroy(None).map_err(|_| line!())
    })
}

#[inline(never)]
fn check_engine_fill(entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>) -> Result<(), u32> {
    use dcpu32_gpi::{
        bitmap::{Bitmap, BitmapInfo}, device::{NativeDc, NativeDevice, GPIA_ASSOC, GPIF_LONG, PU_PELS},
        DeviceContext, Gpi, Point, Rect, Rgb,
    };

    let color: extern "C" fn(&mut Gpi<'_>, i32) -> i32 =
        unsafe { core::mem::transmute(entry(541, b"ENGSETFILLCOLOR")?) };
    let select: for<'a> extern "C" fn(&mut Gpi<'a>, Option<&'a Bitmap<'a>>) -> i32 =
        unsafe { core::mem::transmute(entry(542, b"ENGSETFILLPATTERN")?) };
    let set_text: extern "C" fn(&mut Gpi<'_>, i32, i32) -> i32 =
        unsafe { core::mem::transmute(entry(544, b"ENGSETTEXTCOLORS")?) };
    let get_text: extern "C" fn(&mut Gpi<'_>, &mut [i32; 2]) -> i32 =
        unsafe { core::mem::transmute(entry(545, b"ENGGETTEXTCOLORS")?) };
    let paint: extern "C" fn(&mut Gpi<'_>, &Rect, u8) -> i32 =
        unsafe { core::mem::transmute(entry(540, b"ENGPATBLT")?) };

    run_engine_probe(move || {
        let colors = [Rgb::BLACK, Rgb::WHITE];
        let first = [0xa5; 32];
        let second = [0x69; 32];
        let tile = BitmapInfo { width: 8, height: 8, bits: 1 };
        let first = Bitmap::new(tile, &colors, &first).map_err(|_| line!())?;
        let second = Bitmap::new(tile, &colors, &second).map_err(|_| line!())?;
        let mut pixels = [0; 32 * 6];
        let mut scan_bytes = [0; 4 * 6];
        let mut scan_colors = [Rgb::BLACK; 2];
        let mut storage = paint_storage();
        let dc = NativeDc::default();
        let context = DeviceContext::memory(&mut pixels, 32, 6, &colors).map_err(|_| line!())?;
        let mut device = NativeDevice::new(context, &dc, &mut storage).map_err(|_| line!())?;
        let ps = device.create(Point::new(32, 6), PU_PELS | GPIF_LONG | GPIA_ASSOC).map_err(|_| line!())?;
        let format = BitmapInfo { width: 32, height: 6, bits: 1 };
        let mut bitmap = Some(ps.create_bitmap(format, None, &mut scan_bytes, &mut scan_colors).map_err(|_| line!())?);
        ps.set_bitmap(&mut bitmap).map_err(|_| line!())?;

        let mut text = [0; 2];
        let row = |y| Rect::new(0, y, 32, y + 1);
        if set_text(ps, 3, 0) != 1 || color(ps, -2) != 1 || get_text(ps, &mut text) != 1 || text != [-2, 0]
            || paint(ps, &row(0), 0xf0) != 1 || select(ps, Some(&first)) != 1
            || paint(ps, &row(1), 0xf0) != 1 || select(ps, Some(&first)) != 1
            || paint(ps, &row(2), 0xf0) != 1 || select(ps, Some(&second)) != 1
            || paint(ps, &row(3), 0xf0) != 1 || select(ps, None) != 0
            || color(ps, i32::MAX) != 0 || paint(ps, &row(4), 0xf0) != 1
            || color(ps, -2) != 1 || paint(ps, &row(5), 0xf0) != 1
        {
            return Err(line!());
        }
        let mut output = [0; 24];
        let mut palette = colors;
        if ps.query_bitmap_bits(0, 6, 1, &mut palette, &mut output) != Ok(6)
            || output != [0xff, 0xff, 0xff, 0xff, 0xa5, 0xa5, 0xa5, 0xa5, 0xa5, 0xa5, 0xa5, 0xa5,
                           0xa5, 0xa5, 0xa5, 0xa5, 0xa5, 0xa5, 0xa5, 0xa5, 0xff, 0xff, 0xff, 0xff]
        {
            return Err(line!());
        }
        Ok(())
    })
}

#[inline(never)]
fn check_sync_program(entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>) -> Result<(), u32> {
    use dcpu32_win_user::pmwin::SyncProgram;

    let start: extern "C" fn(&SyncProgram<'_>) -> u32 =
        unsafe { core::mem::transmute(entry(197, b"WINSYNCSTARTPGM")?) };
    let absent = SyncProgram { path: b"/native/nonexistent-pmwin-sync", arguments: &[], environment: &[] };
    if start(&absent) != 0 { return Err(line!()); }
    let child = SyncProgram {
        path: b"/native/pmwin-sync-probe",
        arguments: &[b"pmwin-sync-probe", b"--pmwin-sync-child"],
        environment: &[b"PMWIN_SYNC=child"],
    };
    if start(&child) != 1 || dcpu32_user::waitpid(-1, dcpu32_user::WNOHANG) != Err(dcpu32_user::ECHILD) {
        return Err(line!());
    }
    Ok(())
}

#[inline(never)]
fn check_legacy_debug(entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>) -> Result<(), u32> {
    use dcpu32_user::signal::{sigaction, SigAction, SIGTRAP};

    static TRAPS: AtomicU32 = AtomicU32::new(0);
    extern "C" fn trapped(signal: i32) {
        if signal == SIGTRAP { TRAPS.fetch_add(1, Relaxed); }
    }

    let reset: extern "C" fn() -> u32 = unsafe { core::mem::transmute(entry(199, b"WINRESETHANG")?) };
    let quit: extern "C" fn(u32) -> u32 = unsafe { core::mem::transmute(entry(201, b"WINQUITAPP")?) };
    let input: extern "C" fn(*mut u8) -> u32 = unsafe { core::mem::transmute(entry(510, b"DEBUGINPUT")?) };
    let output: extern "C" fn() -> u32 = unsafe { core::mem::transmute(entry(511, b"DEBUGOUTPUT")?) };
    let position: extern "C" fn() -> u32 = unsafe { core::mem::transmute(entry(512, b"DEBUGCURPOS")?) };
    let clear: extern "C" fn(u32) -> u32 = unsafe { core::mem::transmute(entry(513, b"DEBUGCLS")?) };
    let interrupt: extern "C" fn() = unsafe { core::mem::transmute(entry(514, b"WINDEBUGBREAK")?) };
    let mut buffer = 0x7d;
    if reset() != 1 || quit(u32::MAX) != 1 || input(&mut buffer) != 1 || buffer != 0x7d
        || output() != 1 || position() != 1 || clear(0) != 1
    {
        return Err(line!());
    }

    TRAPS.store(0, Relaxed);
    let previous = sigaction(SIGTRAP, Some(SigAction::handler(trapped, 0, 0))).map_err(|_| line!())?;
    interrupt();
    sigaction(SIGTRAP, Some(previous)).map_err(|_| line!())?;
    if TRAPS.load(Relaxed) != 1 { return Err(line!()); }
    Ok(())
}

#[inline(never)]
fn check_engine_dc(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, open: OpenWindowDc, hwnd: u32,
) -> Result<(), u32> {
    use dcpu32_gpi::{
        bitmap::{Bitmap, BitmapInfo}, device::{DeviceOpen, NativeDc, NativeDevice},
        region::RegionHandle, Gpi, Point, Rect, Rgb,
    };
    use dcpu32_win_user::pmwin::EngineString;

    let create: for<'a> extern "C" fn(
        &mut NativeDevice<'a, '_>, &EngineString<'_>, Option<&NativeDc<'_>>, &mut DeviceOpen<'a>,
    ) -> *const () = unsafe { core::mem::transmute(entry(549, b"ENGCREATEDC")?) };
    let delete: for<'a> extern "C" fn(&mut NativeDevice<'a, '_>, *const (), &mut Option<Bitmap<'a>>) -> i32 =
        unsafe { core::mem::transmute(entry(550, b"ENGDELETEDC")?) };
    let visibility: extern "C" fn(&mut Gpi<'_>, &mut Option<RegionHandle>) -> i32 =
        unsafe { core::mem::transmute(entry(526, b"ENGGETVISRGN")?) };
    let set_visibility: extern "C" fn(&Gpi<'_>, Option<&RegionHandle>) =
        unsafe { core::mem::transmute(entry(530, b"ENGSETVISRGN")?) };
    let set_state: extern "C" fn(&Gpi<'_>) = unsafe { core::mem::transmute(entry(538, b"ENGSETDCSTATE")?) };
    let pattern: extern "C" fn(&mut Gpi<'_>, &Rect, u8) -> i32 =
        unsafe { core::mem::transmute(entry(540, b"ENGPATBLT")?) };
    let bounds: extern "C" fn(&mut Gpi<'_>, &RegionHandle, &mut Rect) -> i32 =
        unsafe { core::mem::transmute(entry(515, b"ENGGETRGNBOX")?) };

    run_engine_probe(move || {
        with_window_raster(open, hwnd, |ps| {
            let mut first = Box::write(Box::new_uninit(), None);
            let mut second = Box::write(Box::new_uninit(), None);
            let (kind, expected) = ps.query_device_clip_box().map_err(|_| line!())?;
            if visibility(ps, &mut first) != 1 || visibility(ps, &mut first) != 0 { return Err(line!()); }
            let first = first.as_ref().as_ref().ok_or(line!())?;
            let mut out = Rect::default();
            if bounds(ps, first, &mut out) != kind as i32 || out != expected { return Err(line!()); }
            set_visibility(ps, None);
            if visibility(ps, &mut second) != 1 { return Err(line!()); }
            let second = second.as_ref().as_ref().ok_or(line!())?;
            if bounds(ps, second, &mut out) != kind as i32 || out != expected { return Err(line!()); }
            ps.destroy_region(first).and_then(|()| ps.destroy_region(second)).map_err(|_| line!())
        })?;

        let colors = [Rgb::BLACK, Rgb::WHITE];
        let driver = EngineString { bytes: b"DISPLAY" };
        let mut screen_request = DeviceOpen { pixels: None, size: Point::default(), colors: &colors };
        let mut screen_storage = paint_storage();
        let screen_dc = NativeDc::default();
        let mut screen = NativeDevice::unopened(&screen_dc, &mut screen_storage).map_err(|_| line!())?;
        if !create(&mut screen, &EngineString { bytes: b"unknown" }, None, &mut screen_request).is_null() {
            return Err(line!());
        }
        let screen_handle = create(&mut screen, &driver, None, &mut screen_request);
        let screen_ps = screen.presentation().ok_or(line!())?;
        let mut display_visible = Box::write(Box::new_uninit(), None);
        if screen_handle.is_null() || screen_ps.native_device_handle() != screen_handle
            || visibility(screen_ps, &mut display_visible) != 0 || display_visible.is_some()
        {
            return Err(line!());
        }
        let point = Point::new(screen_ps.width() - 2, screen_ps.height() - 2);
        let patch = Rect::new(point.x, point.y, point.x + 1, point.y + 1);
        let mut other_request = DeviceOpen { pixels: None, size: Point::default(), colors: &colors };
        let mut other_storage = paint_storage();
        let other_dc = NativeDc::default();
        let mut other = NativeDevice::unopened(&other_dc, &mut other_storage).map_err(|_| line!())?;
        let other_handle = create(&mut other, &driver, None, &mut other_request);
        let other_ps = other.presentation().ok_or(line!())?;
        if other_handle.is_null() || other_handle == screen_handle {
            return Err(line!());
        }
        let before = screen_ps.pel_at(point).map_err(|_| line!())?;
        if pattern(screen_ps, &patch, 0x55) != 1 || other_ps.pel_at(point).map_err(|_| line!())? == before
            || pattern(other_ps, &patch, 0x55) != 1 || screen_ps.pel_at(point) != Ok(before)
            || delete(&mut other, other_handle, &mut None) != 1 || other_dc.is_open()
        {
            return Err(line!());
        }

        let mut pels = [0; 32 * 16];
        let mut bitmap_bytes = [0; 4 * 16];
        let mut bitmap_colors = [Rgb::BLACK; 2];
        let mut memory_request = DeviceOpen { pixels: Some(&mut pels), size: Point::new(32, 16), colors: &colors };
        let mut memory_storage = paint_storage();
        let memory_dc = NativeDc::default();
        let closed = NativeDc::default();
        let mut memory = NativeDevice::unopened(&memory_dc, &mut memory_storage).map_err(|_| line!())?;
        if !create(&mut memory, &driver, Some(&closed), &mut memory_request).is_null()
            || memory_request.pixels.is_none()
        {
            return Err(line!());
        }
        let memory_handle = create(&mut memory, &driver, Some(&screen_dc), &mut memory_request);
        let memory_ps = memory.presentation().ok_or(line!())?;
        if memory_handle.is_null() || memory_ps.native_device_handle() != memory_handle
            || memory_handle == screen_handle || visibility(memory_ps, &mut display_visible) != 0
        {
            return Err(line!());
        }
        let format = BitmapInfo { width: 32, height: 16, bits: 1 };
        let mut slot = Some(memory_ps.create_bitmap(format, None, &mut bitmap_bytes, &mut bitmap_colors).map_err(|_| line!())?);
        memory_ps.set_bitmap(&mut slot).map_err(|_| line!())?;
        memory_ps.set_position(Point::new(3, 5)).map_err(|_| line!())?;
        set_state(memory_ps);
        if memory_ps.position() != Point::new(3, 5)
            || pattern(memory_ps, &Rect::new(0, 0, 32, 1), 0xff) != 1
            || delete(&mut memory, screen_handle, &mut slot) != 0
            || delete(&mut memory, memory_handle, &mut slot) != 1 || memory_dc.is_open()
            || slot.as_ref().is_none_or(|bitmap| bitmap.info() != format || bitmap.raster().0[..4] != [0xff; 4])
            || delete(&mut memory, memory_handle, &mut slot) != 0
            || delete(&mut screen, screen_handle, &mut None) != 1 || screen_dc.is_open()
        {
            return Err(line!());
        }
        let reopened = create(&mut screen, &driver, None, &mut screen_request);
        if reopened != screen_handle || delete(&mut screen, reopened, &mut None) != 1 {
            return Err(line!());
        }
        Ok(())
    })
}

#[inline(never)]
fn check_engine_origin(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, open: OpenWindowDc, hwnd: u32,
) -> Result<(), u32> {
    use dcpu32_gpi::{
        bitmap::BitmapInfo, device::{NativeDc, NativeDevice, GPIA_ASSOC, GPIF_LONG, PU_PELS},
        region::RegionHandle, DeviceContext, Gpi, Point, Rect, Rgb,
    };

    let set_origin: extern "C" fn(&mut Gpi<'_>, &Point) -> i32 =
        unsafe { core::mem::transmute(entry(517, b"ENGSETDCORG")?) };
    let get_origin: extern "C" fn(&Gpi<'_>, &mut Point) =
        unsafe { core::mem::transmute(entry(525, b"ENGGETDCORG")?) };
    let control: extern "C" fn(&mut Gpi<'_>, u32, u32) -> i32 =
        unsafe { core::mem::transmute(entry(551, b"ENGSETPROCESSCONTROL")?) };
    let take_bounds: extern "C" fn(&mut Gpi<'_>, &mut Rect) -> i32 =
        unsafe { core::mem::transmute(entry(548, b"ENGGETDCBOUNDS")?) };
    let clip_box: extern "C" fn(&mut Gpi<'_>, &mut Rect) -> i32 =
        unsafe { core::mem::transmute(entry(518, b"ENGGETCLIPBOX")?) };
    let select: for<'a> extern "C" fn(&mut Gpi<'a>, Option<&'a RegionHandle>) -> i32 =
        unsafe { core::mem::transmute(entry(529, b"ENGSETCLIPRGN")?) };
    let pattern: extern "C" fn(&mut Gpi<'_>, &Rect, u8) -> i32 =
        unsafe { core::mem::transmute(entry(540, b"ENGPATBLT")?) };

    run_engine_probe(move || {
        with_window_raster(open, hwnd, |ps| {
            let mut first = None;
            ps.visit_device_clip(|rect| {
                first.get_or_insert(Point::new(rect.left, rect.bottom));
                Ok(())
            }).map_err(|_| line!())?;
            let first = first.ok_or(line!())?;
            let pixel = ps.pel_at(first).map_err(|_| line!())?;
            let mut before = Rect::default();
            let kind = clip_box(ps, &mut before);
            let offset = Point::new(2, 3);
            let shifted = Point::new(first.x - offset.x, first.y - offset.y);
            let pel = Rect::new(shifted.x, shifted.y, shifted.x + 1, shifted.y + 1);
            let mut after = Rect::default();
            if kind < 2 || set_origin(ps, &offset) != 1
                || clip_box(ps, &mut after) != kind
                || after != Rect::new(before.left - 2, before.bottom - 3, before.right - 2, before.top - 3)
                || ps.pel_at(shifted) != Ok(pixel)
                || pattern(ps, &pel, 0x55) != 1 || ps.pel_at(shifted) == Ok(pixel)
                || pattern(ps, &pel, 0x55) != 1 || ps.pel_at(shifted) != Ok(pixel)
            {
                return Err(line!());
            }
            if control(ps, 9, 8) != 1 || pattern(ps, &pel, 0xff) != 1
                || take_bounds(ps, &mut after) != 1
                || after != Rect::new(first.x + 19, first.y + 30, first.x + 19, first.y + 30)
                || ps.pel_at(shifted) != Ok(pixel)
            {
                return Err(line!());
            }
            Ok(())
        })?;

        let colors = [Rgb::BLACK, Rgb::WHITE];
        let mut pixels = [0; 32 * 16];
        let mut bitmap_bytes = [0; 4 * 16];
        let mut bitmap_colors = [Rgb::BLACK; 2];
        let mut region = Box::write(Box::new_uninit(), None);
        let mut storage = paint_storage();
        let dc = NativeDc::default();
        let context = DeviceContext::memory(&mut pixels, 32, 16, &colors).map_err(|_| line!())?;
        let mut device = NativeDevice::new(context, &dc, &mut storage).map_err(|_| line!())?;
        let ps = device.create(Point::new(32, 16), PU_PELS | GPIF_LONG | GPIA_ASSOC).map_err(|_| line!())?;
        let format = BitmapInfo { width: 32, height: 16, bits: 1 };
        let mut bitmap = Some(ps.create_bitmap(format, None, &mut bitmap_bytes, &mut bitmap_colors).map_err(|_| line!())?);
        ps.set_bitmap(&mut bitmap).map_err(|_| line!())?;
        let mut origin = Point::new(-1, -1);
        let mut out = Rect::default();
        let mut palette = colors;
        let mut scan = [0; 4];
        let empty = Rect::new(i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        if take_bounds(ps, &mut out) != 1 || out != empty
            || control(ps, 9, 8) != 1 || pattern(ps, &Rect::new(30, 14, 35, 19), 0xff) != 1
            || take_bounds(ps, &mut out) != 1 || out != Rect::new(30, 14, 34, 18)
            || take_bounds(ps, &mut out) != 1 || out != empty
            || ps.query_boundary_data() != Ok(empty)
            || ps.query_bitmap_bits(14, 1, 1, &mut palette, &mut scan) != Ok(1) || scan != [0; 4]
            || control(ps, 1, 1) != 1
        {
            return Err(line!());
        }
        get_origin(ps, &mut origin);
        if origin != Point::default() || set_origin(ps, &Point::new(4, 5)) != 1
            || clip_box(ps, &mut out) != 2 || out != Rect::new(-4, -5, 27, 10)
            || pattern(ps, &Rect::new(5, 6, 6, 7), 0xff) != 1
            || ps.query_bitmap_bits(11, 1, 1, &mut palette, &mut scan) != Ok(1)
            || scan != [0, 0x40, 0, 0]
            || take_bounds(ps, &mut out) != 1 || out != Rect::new(9, 11, 9, 11)
        {
            return Err(line!());
        }
        *region = Some(ps.create_region(&[Rect::new(10, 6, 20, 10)]).map_err(|_| line!())?);
        let region = region.as_ref().as_ref().ok_or(line!())?;
        if select(ps, Some(region)) != 2 || set_origin(ps, &Point::new(7, 4)) != 1
            || set_origin(ps, &Point::new(i32::MIN, 4)) != 0
            || clip_box(ps, &mut out) != 2 || out != Rect::new(10, 6, 19, 9)
            || select(ps, None) != 2 || clip_box(ps, &mut out) != 2 || out != Rect::new(-7, -4, 24, 11)
        {
            return Err(line!());
        }
        get_origin(ps, &mut origin);
        if origin != Point::new(7, 4) || set_origin(ps, &Point::new(-2, -3)) != 1
            || ps.pel_at(Point::new(11, 14)) != Ok(Rgb::WHITE)
        {
            return Err(line!());
        }
        ps.set_bitmap(&mut bitmap).map_err(|_| line!())?;
        device.destroy(None).map_err(|_| line!())
    })
}

#[inline(never)]
fn check_locked_window_paint(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>,
    hwnd: u32, (screen_x, screen_y): (i32, i32), paint: &mut Paint<'_, '_>,
) -> Result<(), u32> {
    let lock: extern "C" fn(&mut Thread<'_>, u32, u32) -> u32 =
        unsafe { core::mem::transmute(entry(55, b"WINLOCKWINDOWUPDATE")?) };
    let visible: extern "C" fn(&Thread<'_>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(15, b"WINISWINDOWVISIBLE")?) };
    let begin: extern "C" fn(&Thread<'_>, u32, &mut Paint<'_, '_>, Option<&mut RectL>) -> u32 =
        unsafe { core::mem::transmute(entry(45, b"WINBEGINPAINT")?) };
    let end: extern "C" fn(&Thread<'_>, &mut Paint<'_, '_>) -> u32 =
        unsafe { core::mem::transmute(entry(46, b"WINENDPAINT")?) };
    let invalidate: extern "C" fn(&mut Thread<'_>, u32, Option<&RectL>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(47, b"WININVALIDATERECT")?) };
    let query: extern "C" fn(&Thread<'_>, u32, Option<&mut RectL>) -> u32 =
        unsafe { core::mem::transmute(entry(51, b"WINQUERYUPDATERECT")?) };

    let mut bounds = RectL::EMPTY;
    let full = RectL::new(0, 0, 50, 60);
    if lock(thread, 0, hwnd) != 0
        || invalidate(thread, hwnd, None, 0) != 1
        || begin(thread, hwnd, paint, Some(&mut bounds)) != 1 || bounds != full
        || lock(thread, HWND_DESKTOP, hwnd) != 1 || visible(thread, hwnd) != 1
    {
        return Err(line!());
    }
    // This application obtained its clip before the lock. The 9P compositor
    // must keep its old pixels even if that client now submits a full surface.
    paint.presentation_space().set_foreground(-1).map_err(|_| line!())?;
    paint.presentation_space().set_pel_at(dcpu32_gpi::Point::new(3, 59)).map_err(|_| line!())?;
    if end(thread, paint) != 1
        || invalidate(thread, hwnd, None, 0) != 1
        || lock(thread, DESKTOP_WINDOW, HWND_DESKTOP) != 1
        || begin(thread, hwnd, paint, Some(&mut bounds)) != 1
        || bounds != RectL::new(-screen_x, -screen_y, -screen_x, -screen_y)
        || !paint.presentation_space().clip().is_empty()
        || end(thread, paint) != 1
        || query(thread, hwnd, Some(&mut bounds)) != 0
        || lock(thread, HWND_DESKTOP, 0) != 1
        || query(thread, hwnd, Some(&mut bounds)) != 1 || bounds != full
        || lock(thread, HWND_DESKTOP, u32::MAX) != 0
    {
        return Err(line!());
    }
    Ok(())
}

#[inline(never)]
fn query_test_region(ps: &mut dcpu32_gpi::Gpi<'_>) -> Result<Box<dcpu32_gpi::region::RegionHandle>, u32> {
    Ok(Box::write(Box::new_uninit(), ps.create_region(&[]).map_err(|_| line!())?))
}

#[inline(never)]
fn check_window_update_region(
    entry: &impl Fn(u16, &[u8]) -> Result<*const u8, u32>, thread: &mut Thread<'_>,
    hwnd: u32, (screen_x, screen_y): (i32, i32), paint: &mut Paint<'_, '_>,
) -> Result<(), u32> {
    use dcpu32_gpi::{Gpi, Point, Rect, Rgb};

    let begin: extern "C" fn(&Thread<'_>, u32, &mut Paint<'_, '_>, Option<&mut RectL>) -> u32 =
        unsafe { core::mem::transmute(entry(45, b"WINBEGINPAINT")?) };
    let end: extern "C" fn(&Thread<'_>, &mut Paint<'_, '_>) -> u32 =
        unsafe { core::mem::transmute(entry(46, b"WINENDPAINT")?) };
    let invalidate: extern "C" fn(&mut Thread<'_>, u32, Option<&RectL>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(47, b"WININVALIDATERECT")?) };
    let validate: extern "C" fn(&Thread<'_>, u32, Option<&RectL>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(49, b"WINVALIDATERECT")?) };
    let query: extern "C" fn(&Thread<'_>, u32, Option<&mut RectL>) -> u32 =
        unsafe { core::mem::transmute(entry(51, b"WINQUERYUPDATERECT")?) };
    let invalidate_region: extern "C" fn(&mut Thread<'_>, u32, Option<&dcpu32_gpi::region::RegionHandle>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(48, b"WININVALIDATEREGION")?) };
    let validate_region: extern "C" fn(&Thread<'_>, u32, Option<&dcpu32_gpi::region::RegionHandle>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(50, b"WINVALIDATEREGION")?) };
    let query_region: extern "C" fn(u32, Option<&dcpu32_gpi::region::RegionHandle>) -> i16 =
        unsafe { core::mem::transmute(entry(52, b"WINQUERYUPDATEREGION")?) };

    let fill: extern "C" fn(Option<&mut Gpi<'_>>, Option<&RectL>, i32) -> u32 =
        unsafe { core::mem::transmute(entry(173, b"WINFILLRECT")?) };
    let full = RectL::new(0, 0, 50, 60);
    let mut bounds = RectL::EMPTY;
    let wide_patch = RectL::new(0, 59, 4, 60);
    let validated = RectL::new(1, 59, 3, 60);
    let ps = paint.presentation_space();
    let region = query_test_region(ps)?;
    ps.set_foreground(-2).map_err(|_| line!())?;
    ps.set_pel_at(Point::new(1, 59)).map_err(|_| line!())?;
    if invalidate(thread, hwnd, Some(&wide_patch), 0) != 1
        || query_region(hwnd, Some(&region)) != 2
        || validate(thread, hwnd, Some(&validated), 0) != 1
        || query(thread, hwnd, Some(&mut bounds)) != 1 || bounds != wide_patch
        || query_region(hwnd, Some(&region)) != 3 || query_region(0, Some(&region)) != 0
        || query_region(hwnd, None) != 0
    {
        return Err(line!());
    }
    let expected_region = [Rect::new(0, 59, 1, 60), Rect::new(3, 59, 4, 60)];
    if !ps.resolve_region(&region).map_err(|_| line!())?.rectangles().eq(expected_region)
        || validate_region(thread, hwnd, None, 0) != 1
        || invalidate_region(thread, hwnd, Some(&region), 0) != 1
        || query_region(hwnd, Some(&region)) != 3
        || query_region(HWND_DESKTOP, Some(&region)) != 1
        || query_region(HWND_OBJECT, Some(&region)) != 1
        || begin(thread, hwnd, paint, Some(&mut bounds)) != 1 || bounds != wide_patch
    {
        return Err(line!());
    }
    let ps = paint.presentation_space();
    if fill(Some(ps), Some(&wide_patch), -2) != 1
        || ps.pel_at(Point::new(0, 59)) != Ok(Rgb::WHITE)
        || ps.pel_at(Point::new(2, 59)).is_ok()
        || ps.pel_at(Point::new(3, 59)) != Ok(Rgb::WHITE)
        || end(thread, paint) != 1
        || paint.presentation_space().pel_at(Point::new(2, 59)) != Ok(Rgb::BLACK)
        || query(thread, hwnd, Some(&mut bounds)) != 0
        || query_region(hwnd, Some(&region)) != 1
    {
        return Err(line!());
    }
    let screen_patch = RectL::new(screen_x, screen_y + 59, screen_x + 4, screen_y + 60);
    if invalidate(thread, hwnd, Some(&wide_patch), 0) != 1
        || validate(thread, HWND_DESKTOP, Some(&screen_patch), 0) != 1
        || query(thread, hwnd, Some(&mut bounds)) != 1
        || validate(thread, HWND_DESKTOP, Some(&screen_patch), 1) != 1
        || query(thread, hwnd, Some(&mut bounds)) != 0
    {
        return Err(line!());
    }
    if invalidate(thread, hwnd, None, 0) != 1 { return Err(line!()); }
    for x in (1..32).step_by(2) {
        let stripe = RectL::new(x, 0, x + 1, 60);
        if validate(thread, hwnd, Some(&stripe), 0) != 1 { return Err(line!()); }
    }
    for y in (1..34).step_by(2) {
        let stripe = RectL::new(0, y, 50, y + 1);
        if validate(thread, hwnd, Some(&stripe), 0) != 1 { return Err(line!()); }
    }
    if query_region(hwnd, Some(&region)) != 3 { return Err(line!()); }
    {
        let snapshot = paint.presentation_space().resolve_region(&region).map_err(|_| line!())?;
        if snapshot.rectangles().count() != 17 * 18
            || !snapshot.contains(Point::new(49, 59)) || snapshot.contains(Point::new(1, 40))
        {
            return Err(line!());
        }
    }
    if query(thread, hwnd, Some(&mut bounds)) != 1 || bounds != full
        || validate_region(thread, hwnd, Some(&region), 0) != 1
        || query_region(hwnd, Some(&region)) != 1
        || invalidate(thread, hwnd, None, 0) != 1
        || validate_region(thread, hwnd, None, 0) != 1
        || query(thread, hwnd, Some(&mut bounds)) != 0
    {
        return Err(line!());
    }
    Ok(())
}

fn check_timers(
    entry: impl Fn(u16, &[u8]) -> Result<*const u8, u32>, api: SendTest,
    thread: &mut Thread<'_>, hab: u32, hwnd: u32,
) -> Result<(), u32> {
    let start: extern "C" fn(&Thread<'_>, u32, u32, u16, u32) -> u32 =
        unsafe { core::mem::transmute(entry(84, b"WINSTARTTIMER")?) };
    let stop: extern "C" fn(&Thread<'_>, u32, u32, u16) -> u32 =
        unsafe { core::mem::transmute(entry(85, b"WINSTOPTIMER")?) };
    let wait: extern "C" fn(&mut Thread<'_>, u32, u16, u16) -> u32 =
        unsafe { core::mem::transmute(entry(67, b"WINWAITMSG")?) };
    let timer = WM_TIMER as u16;
    let mut message = Message::default();
    let before = dcpu32_user::time::monotonic_micros().map_err(|_| line!())? / 1_000;
    if start(thread, 0, hwnd, 49, 1) != 0 || start(thread, hab, hwnd, 49, 1) != 49 {
        return Err(line!());
    }
    let thread_id = start(thread, hab, 0, 49, 1);
    if thread_id < 320 || thread_id > u16::MAX as u32 {
        return Err(line!());
    }
    if (api.get)(thread, hab, Some(&mut message), hwnd, timer, timer) != 1
        || (message.window, message.id, message.param1, message.param2) != (hwnd, WM_TIMER, 49, 0)
        || message.time.wrapping_sub(before as u32) < 50
        || stop(thread, hab, hwnd, 49) != 1
        || stop(thread, hab, hwnd, 49) != 0
    {
        return Err(line!());
    }
    if (api.get)(thread, hab, Some(&mut message), 0, timer, timer) != 1
        || (message.window, message.id, message.param1, message.param2) != (0, WM_TIMER, thread_id, 0)
        || stop(thread, hab, 0, thread_id as u16) != 1
    {
        return Err(line!());
    }
    if start(thread, hab, hwnd, 57, 55) != 57
        || wait(thread, hab, timer, timer) != 1
        || (api.peek)(thread, hab, Some(&mut message), hwnd, timer, timer, 0) != 1
        || message.param1 != 57
    {
        return Err(line!());
    }
    let child = dcpu32_user::fork().map_err(|_| line!())?;
    if child == 0 {
        let mut unused = [];
        let mut sender = Thread::new(&mut unused);
        let delay = dcpu32_user::time::Timespec::new(0, 140_000_000);
        let sent = dcpu32_user::time::nanosleep(delay, None).is_ok()
            && (api.post)(&mut sender, hwnd, timer, 85, 0) == 1;
        dcpu32_user::exit(i32::from(!sent));
    }
    if wait(thread, hab, timer, timer) != 1
        || (api.peek)(thread, hab, Some(&mut message), hwnd, timer, timer, PM_REMOVE) != 1
        || message.param1 != 85
        || (api.peek)(thread, hab, Some(&mut message), hwnd, timer, timer, PM_REMOVE) != 1
        || message.param1 != 57
        || stop(thread, hab, hwnd, 57) != 1
        || (api.peek)(thread, hab, Some(&mut message), 0, timer, timer, PM_REMOVE) != 0
        || dcpu32_user::waitpid(child, 0) != Ok((child, 0))
    {
        return Err(line!());
    }
    Ok(())
}

fn check_rects(
    entry: impl Fn(u16, &[u8]) -> Result<*const u8, u32>, anchor: u32,
) -> Result<(), u32> {
    type Combine = unsafe extern "C" fn(u32, *mut RectL, *const RectL, *const RectL) -> u32;
    type Adjust = extern "C" fn(u32, &mut RectL, i32, i32) -> u32;
    let clear: extern "C" fn(u32, &mut RectL) -> u32 =
        unsafe { core::mem::transmute(entry(159, b"WINSETRECTEMPTY")?) };
    let set: extern "C" fn(u32, &mut RectL, i32, i32, i32, i32) -> u32 =
        unsafe { core::mem::transmute(entry(160, b"WINSETRECT")?) };
    let copy: unsafe extern "C" fn(u32, *mut RectL, *const RectL) -> u32 =
        unsafe { core::mem::transmute(entry(161, b"WINCOPYRECT")?) };
    let empty: extern "C" fn(u32, &RectL) -> u32 =
        unsafe { core::mem::transmute(entry(162, b"WINISRECTEMPTY")?) };
    let equal: extern "C" fn(u32, &RectL, &RectL) -> u32 =
        unsafe { core::mem::transmute(entry(163, b"WINEQUALRECT")?) };
    let contains: extern "C" fn(u32, &RectL, &Point) -> u32 =
        unsafe { core::mem::transmute(entry(164, b"WINPTINRECT")?) };
    let offset: Adjust = unsafe { core::mem::transmute(entry(165, b"WINOFFSETRECT")?) };
    let inflate: Adjust = unsafe { core::mem::transmute(entry(166, b"WININFLATERECT")?) };
    let intersect: Combine = unsafe { core::mem::transmute(entry(167, b"WININTERSECTRECT")?) };
    let union: Combine = unsafe { core::mem::transmute(entry(168, b"WINUNIONRECT")?) };
    let subtract: Combine = unsafe { core::mem::transmute(entry(169, b"WINSUBTRACTRECT")?) };
    let make_rect: extern "C" fn(u32, &mut RectL) -> u32 =
        unsafe { core::mem::transmute(entry(170, b"WINMAKERECT")?) };
    let make_points: unsafe extern "C" fn(u32, *mut Point, u32) -> u32 =
        unsafe { core::mem::transmute(entry(171, b"WINMAKEPOINTS")?) };

    let mut rect = RectL::EMPTY;
    if set(anchor, &mut rect, -3, 4, 50, 21) != 1
        || rect != RectL::new(-3, 4, 50, 21)
        || contains(anchor, &rect, &Point::new(-3, 4)) != 1
        || contains(anchor, &rect, &Point::new(50, 4)) != 0
        || empty(anchor, &rect) != 0
    {
        return Err(160);
    }
    let initial = RectL::new(10, 20, 30, 40);
    if unsafe { copy(anchor, &mut rect, &initial) } != 1
        || offset(anchor, &mut rect, 3, -4) != 1
        || rect != RectL::new(13, 16, 33, 36)
        || inflate(anchor, &mut rect, 2, -3) != 1
        || rect != RectL::new(11, 19, 35, 33)
    {
        return Err(165);
    }
    let partial = RectL::new(20, 30, 40, 50);
    let flat = RectL::new(5, 6, 5, 10);
    if unsafe { intersect(anchor, &mut rect, &initial, &partial) } != 1
        || rect != RectL::new(20, 30, 30, 40)
        || unsafe { intersect(anchor, &mut rect, &initial, &flat) } != 0
        || rect != RectL::EMPTY
        || equal(anchor, &rect, &flat) != 1
        || unsafe { union(anchor, &mut rect, &initial, core::ptr::null()) } != 1
        || rect != initial
    {
        return Err(167);
    }
    let alias = core::ptr::addr_of_mut!(rect);
    if unsafe { subtract(anchor, alias, alias, &RectL::new(5, 20, 20, 40)) } != 1
        || rect != RectL::new(20, 20, 30, 40)
        || clear(anchor, &mut rect) != 1
        || rect != RectL::EMPTY
    {
        return Err(169);
    }
    rect = RectL::new(65546, 65556, 65566, 65576);
    let mut points = [Point::new(65546, -65556), Point::new(65566, 65576), Point::new(88, 99)];
    if make_rect(anchor, &mut rect) != 1
        || rect != initial
        || unsafe { make_points(anchor, points.as_mut_ptr(), 2) } != 1
        || points != [Point::new(10, -20), Point::new(30, 40), Point::new(88, 99)]
    {
        return Err(170);
    }
    Ok(())
}

fn run(start: &Startup<'_>) -> i32 {
    if start.operands().next() == Some(b"--pmwin-sync-child") {
        if start.environment_value(c"PMWIN_SYNC") == Some(c"child") {
            let _ = write_all(1, b"native PMWIN sync child exited\n");
        }
        return 127;
    }
    let failure = match NativeModule::open(b"PMWIN", b"/native") {
        Ok(dll) => match check(&dll) {
            Ok(()) => return i32::from(write_all(1, b"native PMWIN queue passed\n").is_err()),
            Err(check) => (b"native PMWIN check " as &[u8], check),
        },
        Err(errno) => (b"native PMWIN load error " as &[u8], errno),
    };
    let mut digits = [0; 20];
    let _ = write_all(1, failure.0);
    let _ = write_all(1, number(u64::from(failure.1), &mut digits));
    let _ = write_all(1, b"\n");
    1
}
