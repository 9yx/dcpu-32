#![no_std]
#![no_main]

use dcpu32_programs::{gpi_files::NativeModule, io::{number, write_all}, startup::Startup};
use core::sync::atomic::{AtomicU32, AtomicUsize, Ordering::Relaxed};
use dcpu32_win_user::pmwin::{
    ClassInfo, CreateWindow, Message, PostStamp, RectL, Thread, WindowPos, WindowProc, HWND_DESKTOP, HWND_OBJECT,
    HWND_TOP, PM_REMOVE, WM_ADJUSTWINDOWPOS, WM_CREATE, WM_DESTROY, WM_QUIT,
};
use dcpu32_win_user::Point;

dcpu32_programs::entry!(run);

type DestroyWindow = extern "C" fn(&mut Thread<'_>, u32) -> u32;
static TRACE: AtomicU32 = AtomicU32::new(0);
static REJECTED_WINDOW: AtomicU32 = AtomicU32::new(0);
static PARENT_WINDOW: AtomicU32 = AtomicU32::new(0);
static DESTROY_ENTRY: AtomicUsize = AtomicUsize::new(0);

extern "C" fn window_proc(thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize) -> usize {
    let record = |event| TRACE.store((TRACE.load(Relaxed) << 4) | event, Relaxed);
    match message {
        WM_CREATE => {
            let create = unsafe { &*(second as *const CreateWindow) };
            if first != create.id as usize || first != create.control as usize || create.style != 0 {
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
        WM_DESTROY => {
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
        _ => 0,
    }
}

fn check(dll: &NativeModule<'_>) -> Result<(), u32> {
    let entry = |ordinal, name: &[u8]| {
        let address = dll.entry_by_ordinal(ordinal).ok_or(u32::from(ordinal))?;
        (dll.entry(name) == Some(address)).then_some(address).ok_or(u32::from(ordinal))
    };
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
    expect!(query_time(&thread, anchor) == 0);
    expect!(query_pos(&thread, anchor, Some(&mut point)) == 1);
    expect!(point == Point::new(0, 0));
    expect!(post(&mut thread, queue, 0x401, 1, 2, &stamp) == 1);
    expect!(post(&mut thread, queue, 0x402, 3, 4, &stamp) == 1);
    expect!(post(&mut thread, queue, 0x403, 5, 6, &stamp) == 0);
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
    expect!(peek(&mut thread, anchor, Some(&mut message), 0, 0, 0, PM_REMOVE) == 0);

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
    {
        let mut unused = [];
        let mut registrar = Thread::new(&mut unused);
        let registration_anchor = initialize(&mut registrar, 0);
        expect!(unsafe { register_class(&registrar, registration_anchor, class, Some(window_proc), 0x2000_0004, 0) } == 1);
    }
    expect!(unsafe { register_class(&thread, anchor, class, Some(window_proc), 0, 0) } == 0);
    expect!(unsafe { register_class(&thread, anchor, c"probewindow".as_ptr().cast(), None, 0, 0) } == 1);
    let mut definition = ClassInfo::default();
    expect!(unsafe { query_class_info(&thread, anchor, class, Some(&mut definition)) } == 1);
    expect!((definition.style, definition.window_data, definition.proc.map(|proc| proc as usize))
        == (0x2000_0004, 0, Some(window_proc as WindowProc as usize)));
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
    expect!(query_window_pos(&thread, hwnd, Some(&mut position)) == 1);
    expect!((position.x, position.y, position.width, position.height) == (-2, 8, 30, 20));
    expect!(position.flags == 0x1017 && position.window == hwnd && position.reserved == [0; 2]);
    expect!(create_hwnd(&mut thread, HWND_OBJECT, 99) == 0);
    let rejected = REJECTED_WINDOW.load(Relaxed);
    expect!(rejected != 0 && post_window(&mut thread, rejected, 0x481, 8, 9) == 0);
    expect!(TRACE.load(Relaxed) == 0x12121);

    let sender = dcpu32_user::fork().map_err(|_| line!())?;
    if sender == 0 {
        let mut unused = [];
        let mut sender = Thread::new(&mut unused);
        let result = post_window(&mut sender, 0, 0x481, 8, 9) == 0
            && post_window(&mut sender, hwnd, 0x481, 8, 9) == 1;
        let hab = initialize(&mut sender, 0);
        let hmq = create(&mut sender, hab, 1);
        let isolated = hmq != 0 && create_hwnd(&mut sender, HWND_OBJECT, 13) == 0
            && destroy_window(&mut sender, hwnd) == 0;
        dcpu32_user::exit(i32::from(!(result && isolated)));
    }
    expect!(dcpu32_user::waitpid(sender, 0) == Ok((sender, 0)));
    expect!(post_window(&mut thread, 0, 0x481, 6, 7) == 1);
    expect!(get(&mut thread, anchor, Some(&mut message), parent, 0x481, 0x481) == 1);
    expect!((message.window, message.param1, message.param2) == (hwnd, 8, 9));
    expect!(dispatch(&mut thread, anchor, Some(&message)) == 17);
    expect!(TRACE.load(Relaxed) == 0x121213);
    expect!(get(&mut thread, anchor, Some(&mut message), 0, 0, 0) == 1);
    expect!((message.window, message.param1, message.param2) == (0, 6, 7));
    expect!(post_window(&mut thread, hwnd, 0x481, 3, 4) == 1);
    TRACE.store(0, Relaxed);
    expect!(destroy_window(&mut thread, parent) == 1 && TRACE.load(Relaxed) == 0x45);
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

fn run(_: &Startup<'_>) -> i32 {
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
