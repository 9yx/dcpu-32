#![no_std]
#![no_main]
extern crate alloc;

#[global_allocator]
static HEAP: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

use dcpu32_gdi::{
    font::RasterFont, BitmapHandle, BrushHandle, ColorRef, DcHandle, DeviceProfile,
    DeviceRequest, DeviceTarget, Gdi, Rect, Region, Rop3,
};
use dcpu32_programs::{
    hgc::{activate_device, pack_frame},
    io::{number, write_all},
    startup::Startup,
    user_files::{load_resources, receive_session_messages, synchronize_session_timer, PosixDirectory, SentMessageSource,
        SessionCaretBlinkSource, SessionKeyboardSource, SessionMessageSource},
};
use dcpu32_user::ninep::{HGC_FRAME_BYTES, HGC_HEIGHT as HEIGHT, HGC_WIDTH as WIDTH};
use dcpu32_user::{
    close, fork, getcwd, open, open_mode,
    poll::{poll, PollFd, POLLIN},
    read, tcgetattr, tcsetattr,
    termios::{ECHO, ICANON, TCSANOW},
    time::monotonic_micros,
    unlink, waitpid, EINVAL, O_CREAT, O_EXCL, O_WRONLY,
};
use dcpu32_win_user::{
    draw_text, load_accelerators,
    rects::{fill_rect, frame_rect, invert_rect},
    resources::{load_bitmap, load_string, ResourceId, Resources},
    ButtonKind, ButtonSpec, CaretShape, Class, ClassDcStyle, ClassHandle, CursorHandle,
    DialogSpec, DialogTemplate, DialogUnits, EditSpec, GrayString, KeyModifiers, MenuSelector, Message,
    MessageFilter, Point, PropertyKey, User, WindowHandle, WindowSpec, WindowTextHandlers,
    BM_GETCHECK, BN_CLICKED, BN_DISABLE, BN_PAINT, EN_CHANGE, HTCAPTION, HTGROWBOX,
    HTTRANSPARENT, IDCANCEL, IDOK, LB_GETCOUNT, LB_GETCURSEL, LB_SETCURSEL, SB_LINEDOWN,
    SB_PAGEDOWN, SB_TOP, SC_CLOSE, SC_MOVE, SC_SIZE, SW_OTHERUNZOOM, SW_OTHERZOOM,
    SW_PARENTCLOSING, SW_PARENTOPENING,
    WM_ACTIVATE, WM_CHAR, WM_CLOSE, WM_COMMAND, WM_ENABLE,
    WM_INITDIALOG, WM_INITMENUPOPUP, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCHITTEST, WM_NCLBUTTONDOWN, WM_NCMOUSEMOVE, WM_PAINT,
    WM_QUIT, WM_SETVISIBLE, WM_SHOWWINDOW, WM_SYSCOMMAND, WM_SYSTIMER, WM_USER, WM_VSCROLL,
};
use dcpu32_win_user::{
    ControlColor, MessageBoxSpec, PaintBrush, COLOR_BACKGROUND, COLOR_MENU, IDNO, MB_DEFBUTTON2,
    MB_ICONQUESTION, MB_SYSTEMMODAL, MB_YESNO, WM_CTLCOLOR, WM_SYSKEYDOWN,
};
use dcpu32_win_user::{
    ScrollWindowSpec, ShowWindowMode, TextFormat, TileColumn, MK_LBUTTON, MK_RBUTTON, SC_MOUSEMENU,
    SC_ZOOM,
    SIZEZOOMHIDE, SIZEZOOMSHOW, SM_CXSCREEN, SM_CYMENU, SM_CYSCREEN, SM_FULLSCREEN,
    SM_MOUSEPRESENT, SM_SWAPBUTTON, WM_RBUTTONDOWN, WM_SIZE, WS_CAPTION, WS_SIZEBOX,
};

const BACK: Rect = Rect::new(40, 30, 400, 250);
const FRONT: Rect = Rect::new(200, 100, 580, 300);
const CHILD: Rect = Rect::new(24, 54, 160, 100);
const FRONT_PANEL: u32 = 2;
const VETO_ICON_OPEN: PropertyKey<'static> = PropertyKey::Name(b"veto-icon-open");
const CHILD_PANEL: u32 = 3;
const CUSTOM_BUTTON_PANEL: u32 = 4;
const CUSTOM_BUTTON_ID: u32 = 5;
const CLOSE_PANEL: u32 = 1;
const QUIT_DEMO: u32 = 2;
const MODIFIED_KEY_DEMO: u32 = 4;
const EDIT_ID: u32 = 0x1_0003;
const BUTTON_ID: u32 = 0x1_0004;
const DEMO_DOS_DRIVES: u32 = 1; // Drive A.
const MODULE: &[u8] = include_bytes!("../../../win-user/tests/fixtures/string-table.ne");
const DIALOG_MODULE: &[u8] =
    include_bytes!("../../../win-user/tests/fixtures/dialog-group-box.ne");
const BITMAP_MODULE: &[u8] =
    include_bytes!("../../../win-user/tests/fixtures/bitmap-resource.ne");
const ICON_MODULE: &[u8] = include_bytes!("../../../win-user/tests/fixtures/icon-resource.ne");
const CURSOR_MODULE: &[u8] =
    include_bytes!("../../../win-user/tests/fixtures/cursor-resource.ne");
const CURSOR_START: Point = Point::new(462, 311);
const CURSOR_END: Point = Point::new(502, 321);
const MDA_GLYPHS: &[u8; 256 * 14] = include_bytes!("../../../../crates/hgc/assets/mda9.f14");
const FONT_BITS: usize = 122;
static DEMO_FONT: [u8; FONT_BITS + MDA_GLYPHS.len()] = menu_font();
static SPACED_EDIT_FONT: [u8; FONT_BITS + MDA_GLYPHS.len()] = {
    let mut font = menu_font();
    font[78] = 3;
    font
};

static mut WINDOWS: User = User::new_with_oem_timing(WIDTH as i32, HEIGHT as i32)
    .with_edit_clipboard(dcpu32_programs::user_files::edit_clipboard())
    .with_message_beep(|kind| { let _ = dcpu32_programs::user_files::message_beep(kind); })
    .with_edit_input_yield(dcpu32_programs::user_files::yield_edit_input)
    .with_window_session(dcpu32_programs::user_files::window_session())
    .with_posted_queue_session(dcpu32_programs::user_files::posted_queue_session())
    .with_session_popup_query(dcpu32_programs::user_files::any_session_popup)
    .with_session_layout_counts(dcpu32_programs::user_files::session_layout_counts)
    .with_system_menu_session(dcpu32_programs::user_files::system_menu_session())
    .with_timer_session(dcpu32_programs::user_files::timer_session())
    .with_pointer_session(dcpu32_programs::user_files::pointer_session());
static mut GDI: Gdi<'static> = Gdi::new();
static mut PIXELS: [u32; WIDTH * HEIGHT] = [0; WIDTH * HEIGHT];
static mut SNAPSHOT_PIXELS: [u32; WIDTH * HEIGHT] = [0; WIDTH * HEIGHT];
static mut FRAME: [u8; HGC_FRAME_BYTES] = [0; HGC_FRAME_BYTES];
static mut RESOURCE_BITMAP: [u8; 4] = [0; 4];
static mut MENU_BITMAP_BITS: [u8; 4] = [0x80, 0, 0x40, 0];
static mut SESSION_MENU_BITMAP_BITS: [u8; 16 * 260] = [0; 16 * 260];
static mut GRAY_STRING_SCRATCH: [u8; 4] = [0; 4];
static mut MENU_WORKSPACE: [u8; WIDTH.div_ceil(16) * 2 * HEIGHT] = [0; WIDTH.div_ceil(16) * 2 * HEIGHT];
const CLIPBOARD_BITMAP_BITS: [u8; 12] = [0x81, 0x40, 0x80, 0, 0x42, 0x20, 0, 0, 0x24, 0x10, 0x80, 0];
const CLIPBOARD_RENDERED_BITS: [u8; 12] = [0x11, 0x22, 0x80, 0, 0x33, 0x44, 0, 0, 0x55, 0x66, 0x80, 0];
const CLIPBOARD_DISPLAY_BITMAP_BITS: [u8; 12] = [0x21, 0x02, 0, 0, 0x43, 0x04, 0, 0, 0x65, 0x06, 0, 0];
const CLIPBOARD_DISPLAY_RENDERED_BITS: [u8; 12] = [0x31, 0x13, 0, 0, 0x42, 0x24, 0, 0, 0x53, 0x35, 0, 0];
static mut CLIPBOARD_BITMAP_SOURCE: [u8; 12] = CLIPBOARD_BITMAP_BITS;
static mut CLIPBOARD_BITMAP_RENDER: [u8; 12] = CLIPBOARD_RENDERED_BITS;
static mut CLIPBOARD_BITMAP_RECEIVED: [u8; 64] = [0; 64];
static mut CLIPBOARD_BITMAP_RECEIVED_LATE: [u8; 64] = [0; 64];
static mut CLIPBOARD_DISPLAY_BITMAP_SOURCE: [u8; 12] = CLIPBOARD_DISPLAY_BITMAP_BITS;
static mut CLIPBOARD_DISPLAY_BITMAP_RENDER: [u8; 12] = CLIPBOARD_DISPLAY_RENDERED_BITS;
static mut CLIPBOARD_DISPLAY_BITMAP_RECEIVED: [u8; 64] = [0; 64];
static mut CLIPBOARD_DISPLAY_BITMAP_RECEIVED_LATE: [u8; 64] = [0; 64];
const CLIPBOARD_OEM_METAFILE: &[u8; 58] = include_bytes!("../../../gdi/tests/fixtures/win101-oem-path.met");
static mut CLIPBOARD_METAFILE_SOURCE: [u8; 384] = [0; 384];
static mut CLIPBOARD_METAFILE_RENDER: [u8; CLIPBOARD_OEM_METAFILE.len()] = *CLIPBOARD_OEM_METAFILE;
static mut CLIPBOARD_METAFILE_RECEIVED: [u8; 400] = [0; 400];
static mut CLIPBOARD_METAFILE_RECEIVED_LATE: [u8; 144] = [0; 144];
static mut CLIPBOARD_METAFILE_PIXELS: [u32; 16] = [0; 16];
static mut CLIPBOARD_PAINT_METAFILE: [u8; 8192] = [0; 8192];
static mut CLIPBOARD_PAINT_REPLY: [u8; 8192] = [0; 8192];
static mut CLIPBOARD_RENDER_GDI: Gdi<'static> = Gdi::new();
static mut CHILD_DIALOG_GDI: Gdi<'static> = Gdi::new();
static mut CHILD_DIALOG_PIXELS: [u32; 64] = [0; 64];

dcpu32_programs::entry!(run, report_panic);

fn report_panic(info: &core::panic::PanicInfo<'_>) {
    if let Some(location) = info.location() {
        let mut digits = [0; 20];
        let _ = write_all(1, b"USER panic at ");
        let _ = write_all(1, location.file().as_bytes());
        let _ = write_all(1, b":");
        let _ = write_all(1, number(u64::from(location.line()), &mut digits));
        let _ = write_all(1, b"\n");
    }
}

fn run(startup: &Startup<'_>) -> i32 {
    if startup.operands().eq([b"--system-menu-check".as_slice()]) {
        return run_system_menu_check();
    }
    verify_registered_messages();
    // The guest entry point is single-threaded. These workspaces are disjoint
    // and remain owned by this invocation.
    let user = unsafe { &mut *core::ptr::addr_of_mut!(WINDOWS) };
    user.init_app().unwrap();
    assert_eq!(user.available_message_slots(), 8);
    assert_eq!(user.get_system_metrics(SM_MOUSEPRESENT), 1);
    user.set_message_queue_capacity(dcpu32_win_user::MAX_MESSAGE_QUEUE as u32).unwrap();
    user.init_app().unwrap();
    assert_eq!(user.available_message_slots(), dcpu32_win_user::MAX_MESSAGE_QUEUE as u32);
    verify_task_quit(user);
    verify_clipboard_data(user);
    let gdi = unsafe { &mut *core::ptr::addr_of_mut!(GDI) };
    let workspace = unsafe { &mut *core::ptr::addr_of_mut!(MENU_WORKSPACE) };
    let _ = gdi.replace_mono_workspace(Some(workspace));
    let snapshot = unsafe { &mut *core::ptr::addr_of_mut!(SNAPSHOT_PIXELS) };
    let _ = gdi.replace_snapshot_workspace(Some(snapshot));
    verify_clipboard_bitmap(user, gdi);
    verify_clipboard_metafile(user, gdi);
    verify_clipboard_owner_display(user, gdi);
    verify_clipboard_rendering(user);
    let pixels = unsafe { &mut *core::ptr::addr_of_mut!(PIXELS) };
    let frame = unsafe { &mut *core::ptr::addr_of_mut!(FRAME) };
    let mut resource_bitmap = Some(unsafe { &mut *core::ptr::addr_of_mut!(RESOURCE_BITMAP) });

    synchronize_session_timer(user).unwrap();
    let boot_millis = refresh_user_clock(user).unwrap();
    user.post_message(Message::application(WM_USER, 0, 0))
        .unwrap();
    let message = user.peek_message(MessageFilter::default(), true).unwrap();
    assert_eq!(
        (message.id, message.time),
        (WM_USER, boot_millis)
    );
    assert_eq!(user.get_message_time(), user.get_oem_current_time());
    let mut digits = [0; 20];
    write_all(1, b"USER boot clock ").unwrap();
    write_all(1, number(u64::from(boot_millis), &mut digits)).unwrap();
    write_all(1, b"\n").unwrap();
    let mut serial = dcpu32_win_user::comm::DeviceControlBlock::default();
    assert_eq!(dcpu32_win_user::comm::build_comm_dcb(b"COM2:9600,N,8,1", &mut serial), 0);
    assert_eq!((serial.id, serial.baud_rate, serial.byte_size), (1, 9600, 8));
    verify_comm_io();
    verify_user_timers(user);

    let request = DeviceRequest::from_driver_name(b"DISPLAY").unwrap();
    let bitmap = gdi
        .create_bitmap(WIDTH as u32, HEIGHT as u32, pixels)
        .unwrap();
    let dc = gdi
        .open_device_context(request, DeviceTarget::Bitmap(bitmap), activate_device)
        .unwrap();
    refresh_user_clock(user).unwrap();
    let paused_timer = user.set_timer_with_proc(None, 0, 500, None).unwrap();
    let remaining_before_suspend = user.next_timer_timeout();
    user.disable_oem_layer(gdi, dc, dcpu32_programs::hgc::deactivate_device).unwrap();
    assert_eq!(gdi.get_pixel(dc, Point::default()), Err(dcpu32_gdi::Error::InvalidParameter));
    assert_eq!(user.show_cursor(true), -1);
    assert_eq!(user.show_cursor(false), -2);
    let original = tcgetattr(0).unwrap();
    let mut raw = original;
    raw.c_lflag &= !(ICANON | ECHO);
    tcsetattr(0, TCSANOW, &raw).unwrap();
    user.validate_rect(WindowHandle::DESKTOP, None).unwrap();
    write_all(1, b"USER OEM input suspended\n").unwrap();
    let sends = SentMessageSource::open(user).unwrap();
    assert!(matches!(read_console_event(user, &sends, |user| sends.dispatch(user)), Ok(ConsoleEvent::Wake)));
    assert_eq!(poll(&mut [PollFd::new(0, POLLIN)], -1), Ok(1));
    refresh_user_clock(user).unwrap();
    assert_eq!(user.next_timer_timeout(), None);
    assert_eq!(
        dcpu32_programs::user_files::enable_console_oem_layer(user, gdi, dc, request, -1),
        Err(dcpu32_gdi::DeviceLifecycleError::Driver(dcpu32_user::EBADF)),
    );
    assert!(!user.oem_input_enabled());
    dcpu32_programs::user_files::enable_console_oem_layer(user, gdi, dc, request, 0).unwrap();
    if user.get_key_state(0x14) == 1 {
        write_all(1, b"USER OEM Caps Lock restored\n").unwrap();
    }
    assert_eq!(poll(&mut [PollFd::new(0, POLLIN)], 0), Ok(0));
    tcsetattr(0, TCSANOW, &original).unwrap();
    assert_eq!(user.next_timer_timeout(), remaining_before_suspend);
    assert!(user.kill_timer_for(None, paused_timer).unwrap());
    assert_eq!(gdi.get_pixel(dc, Point::new(1, 0)), Ok(ColorRef::WHITE));
    assert_eq!(user.show_cursor(true), 0);
    assert_eq!(user.show_cursor(false), -1);
    user.set_sys_colors(&[(COLOR_BACKGROUND, ColorRef::BLACK)])
        .unwrap();
    user.paint(WindowHandle::DESKTOP, gdi, dc, |_, _, _| Ok(())).unwrap();
    let font = gdi
        .create_raster_font(RasterFont::parse(&DEMO_FONT).unwrap())
        .unwrap();
    gdi.select_font(dc, font).unwrap();
    let mut scanout = dcpu32_programs::hgc::scanout().unwrap();
    let class = user
        .register_class_with_dc_style(
            b"Panel",
            Class {
                procedure: panel_proc,
            },
            ClassDcStyle::Class,
        )
        .unwrap();
    verify_edit_limit_beep(user, class);
    verify_clipboard_window_lifecycle(user, class);
    verify_clipboard_exec(user);
    verify_posted_session_messages(user, class, gdi, dc);
    verify_init_app_failure(user, class);
    verify_session_focus(user, class, gdi);
    verify_sent_session_messages(user, &mut scanout, frame);
    verify_session_edit_pixels(user, gdi, dc);
    verify_session_edit_dbcs(user, class);
    verify_aligned_edit(user, class, gdi, dc);
    verify_listbox_item_damage(user, gdi, dc);
    verify_listbox_capture_transfer(user, gdi, dc, class);
    verify_clipboard_viewers(user);
    let mut title = [0; 32];
    // Keep modules that outlive nested modal calls off the 64 KiB guest stack.
    let mut modules = alloc::vec![0; MODULE.len() + DIALOG_MODULE.len()];
    let (module, dialog_module) = modules.split_at_mut(MODULE.len());
    let resources = load_demo_module(MODULE, module);
    let cursor = verify_cursor_module_identity(user);
    user.set_cursor(Some(cursor)).unwrap();
    user.set_default_cursor(Some(cursor)).unwrap();
    verify_directory_wait_cursor(user, class, gdi, dc, bitmap, &mut scanout, frame);
    let dialog_resources = load_demo_module(DIALOG_MODULE, dialog_module);
    verify_custom_dialog_text(user, &dialog_resources, &resources, gdi, dc);
    verify_child_modal_session_input(user, class);
    let title_length = load_string(&resources, 0, &mut title).unwrap() as usize;
    assert_eq!(&title[..=title_length], b"Workspace\0");
    write_all(1, b"USER string resource verified\n").unwrap();
    let accelerators = load_accelerators(&resources, ResourceId::Number(1))
        .unwrap()
        .unwrap();
    let back = user
        .create_window(WindowSpec {
            class,
            parent: None,
            rect: BACK,
            title: &title[..title_length],
            visible: true,
        })
        .unwrap();
    let menu_resource = ResourceId::Number(1);
    user.set_class_menu_resource(class, Some((&resources, menu_resource))).unwrap();
    assert_eq!(user.get_class_long(back, dcpu32_win_user::GCL_MENUNAME), Ok(1));
    let front = user
        .create_window(WindowSpec {
            class,
            parent: None,
            rect: FRONT,
            title: b"Controls",
            visible: true,
        })
        .unwrap();
    assert_eq!(user.set_class_long(front, dcpu32_win_user::GCL_MENUNAME, 0), Ok(1));
    assert_eq!(dcpu32_win_user::mul_div(-1, 3, 2), Ok(-1));
    assert_eq!(user.icon_band_height(), 28);
    verify_class_cursor(user, class, back, cursor);
    user.set_window_data(front, FRONT_PANEL).unwrap();
    let menu = user.get_menu(front).unwrap().unwrap();
    verify_menu_item_state(user, menu);
    verify_bitmap_menu(user, gdi, dc, front);
    verify_popup_checkmark(user, gdi, dc);
    verify_session_system_menu(user, class);
    user.set_menu(front, Some(menu)).unwrap();
    user.hilite_menu_item(front, menu, MenuSelector::Position(0), true)
        .unwrap();
    verify_system_colors(user, gdi, dc, front);
    verify_control_brush(user, gdi, dc);
    verify_rect_drawing(user, gdi, dc);
    verify_gray_string(user, gdi, dc);
    verify_system_metrics(user, front);
    verify_window_frame(user, gdi, dc, class, bitmap, frame);
    verify_standard_scrollbars(user, gdi, dc, class);
    verify_key_state(user, back);
    verify_class_dc(user, gdi, dc, back, front);
    user.set_class_word(back, dcpu32_win_user::GCW_HBRBACKGROUND, (dcpu32_win_user::COLOR_WINDOW + 1) as u32)
        .unwrap();
    verify_class_background(user, gdi, dc, back);
    user.set_class_background_brush(class, Some(BrushHandle::WHITE), gdi)
        .unwrap();
    verify_paint_caret(user, gdi, dc, back);
    verify_retired_paint(user, gdi, dc, class);
    let indicator_id = 0x1_0006;
    let child = user
        .create_child_window(WindowSpec {
            class,
            parent: Some(back),
            rect: CHILD,
            title: b"Indicator",
            visible: true,
        }, indicator_id)
        .unwrap();
    assert_eq!(user.get_dlg_item(back, indicator_id), Ok(Some(child)));
    user.set_window_data(child, CHILD_PANEL).unwrap();
    verify_window_queries(user, gdi, dc, class, back, front, child);
    verify_window_properties(user, back, front);
    verify_window_metadata(user, cursor, gdi, dc);
    for window in [back, front] {
        user.set_window_procedure_on_display(window, Some(panel_proc_on_display)).unwrap();
    }
    verify_iconic_window(user, gdi, dc, class, back, front, child);
    verify_tiled_columns(user, gdi, dc, frame);
    user.create_window(WindowSpec {
        class: ClassHandle::STATIC,
        parent: Some(back),
        rect: Rect::new(20, 107, 150, 126),
        title: b"Input",
        visible: true,
    })
    .unwrap();
    let edit = user
        .create_edit(EditSpec {
            parent: back,
            rect: Rect::new(20, 128, 150, 148),
            text: b"",
            visible: true,
            id: EDIT_ID,
        })
        .unwrap();
    let button = user
        .create_button(ButtonSpec {
            parent: back,
            rect: Rect::new(20, 154, 150, 176),
            text: b"Check",
            visible: true,
            id: BUTTON_ID,
            kind: ButtonKind::AutoCheck,
        })
        .unwrap();
    let style = user.get_window_long(button, dcpu32_win_user::GWL_STYLE).unwrap();
    assert_eq!(style & 0x000f, 3);
    let manual = (style & !0x000f) | ButtonKind::Check as u32;
    assert_eq!(user.set_window_long(button, dcpu32_win_user::GWL_STYLE, manual), Ok(style));
    assert_eq!(user.set_window_word(button, dcpu32_win_user::GWL_STYLE, style), Ok(manual));
    user.set_active_window(Some(front)).unwrap();
    user.set_focus(Some(front)).unwrap();

    let original_tty = tcgetattr(0).unwrap();
    let mut tty = original_tty;
    tty.c_lflag &= !(ICANON | ECHO);
    tcsetattr(0, TCSANOW, &tty).unwrap();
    write_all(
        1,
        b"USER controls: d opens setup, m opens modal setup, g opens a message box, e edits text, b toggles checkbox, t toggles caret, v toggles the pointer, w moves it, p opens panel menu, Esc cancels, c closes panel, s opens system menu, x selects last item, q exits\n",
    )
    .unwrap();
    let mut changed = false;
    let mut dialog = None;
    user.take_display_redraw();
    loop {
        if sends.is_ready().unwrap() {
            refresh_user_clock(user).unwrap();
            sends.dispatch_on_display(user, gdi, dc).unwrap();
        }
        changed |= user.take_display_redraw();
        let filter = MessageFilter::default();
        let message = match user.peek_message(filter, true) {
            Some(message) => message,
            None => {
                if changed {
                    if let Some(storage) = resource_bitmap.take() {
                        draw_resource_bitmap(&resources, gdi, dc, storage);
                        draw_resource_icon(user, gdi, dc);
                    }
                    publish_frame(user, gdi, bitmap, &mut scanout, frame).unwrap();
                    changed = false;
                }
                if !read_console(user, &sends, back, edit, button, gdi, dc).unwrap() {
                    break;
                }
                continue;
            }
        };
        assert_eq!(user.get_message_pos(), message.screen_point);
        if user.take_credits_request() {
            match show_credits(user, gdi, dc, bitmap, &mut scanout, frame, &sends) {
                Ok(()) => changed = true,
                Err(dcpu32_user::ENOENT) => {}
                Err(_) => { let _ = write_all(2, b"USER cannot open credits dialog\n"); }
            }
        }
        let move_outline = user.window_move_preview();
        match message.id {
            WM_QUIT => break,
            WM_PAINT => {
                draw_window(user, gdi, dc, message.window.unwrap()).unwrap();
                changed = true;
            }
            WM_CHAR if message.window != Some(edit) && message.wparam == u32::from(b'v') => {
                let show = user.cursor_overlay().is_none();
                if show {
                    user.set_cursor_pos(CURSOR_START).unwrap();
                }
                user.show_cursor(show);
                changed = true;
            }
            WM_CHAR if message.window != Some(edit) && message.wparam == u32::from(b'w') => {
                let point = if user.get_cursor_pos() == CURSOR_START {
                    CURSOR_END
                } else {
                    CURSOR_START
                };
                user.set_cursor_pos(point).unwrap();
                changed = true;
            }
            _ => {
                dialog = dialog.filter(|&window| user.is_window(window));
                if message.id == WM_CHAR
                    && message.wparam == u32::from(b'g')
                    && dialog.is_none()
                    && message.window != Some(edit)
                {
                    let result = user
                        .message_box(
                            MessageBoxSpec {
                                owner: Some(back),
                                text: b"Save the workspace settings?",
                                caption: Some(b"Workspace"),
                                style: MB_YESNO
                                    | MB_ICONQUESTION
                                    | MB_DEFBUTTON2
                                    | MB_SYSTEMMODAL,
                            },
                            gdi,
                            dc,
                            |user| {
                                assert!(user.get_sys_modal_window().is_some());
                                assert_eq!(
                                    user.get_sys_modal_window(),
                                    user.get_active_window()
                                );
                                read_modal_input(user, &sends, back)
                            },
                            |user, gdi, message| {
                                dispatch_modal_demo(user, gdi, dc, message, |user, gdi| {
                                    publish_frame(user, gdi, bitmap, &mut scanout, frame)
                                })
                            },
                        )
                        .unwrap();
                    if result == Some(IDNO as i32) {
                        assert!(user.is_window_enabled(back));
                        assert_eq!(user.get_focus(), Some(back));
                        assert_eq!(user.get_sys_modal_window(), None);
                        write_all(1, b"USER message box returned No\n").unwrap();
                    }
                    continue;
                }
                if message.id == WM_CHAR
                    && (message.wparam == u32::from(b'd') || message.wparam == u32::from(b'm'))
                    && dialog.is_none()
                    && message.window != Some(edit)
                {
                    let mut spec = DialogSpec {
                        owner: Some(back),
                        units: DialogUnits::from_dc(gdi, dc).unwrap(),
                        procedure: Some(setup_proc),
                    };
                    let id = ResourceId::Number(9);
                    if message.wparam == u32::from(b'm') {
                        spec.procedure = Some(modal_setup_proc);
                        let result = user
                            .dialog_box(
                                &dialog_resources,
                                id,
                                spec,
                                |user| read_modal_input(user, &sends, back),
                                |user, message| {
                                    dispatch_modal_demo(user, gdi, dc, message, |user, gdi| {
                                        publish_frame(user, gdi, bitmap, &mut scanout, frame)
                                    })
                                },
                            )
                            .unwrap();
                        if result == Some(0x1234_5678) {
                            assert!(user.is_window_enabled(back));
                            write_all(1, b"USER modal result verified\n").unwrap();
                        }
                    } else {
                        dialog = user.create_dialog(&dialog_resources, id, spec).unwrap();
                        let identity = user.session_window(dialog.unwrap()).unwrap();
                        for selector in [
                            dcpu32_win_user::ClassSelector::IntegerAtom(0x8002),
                            dcpu32_win_user::ClassSelector::Name(b"Dialog"),
                        ] {
                            assert_eq!(
                                dcpu32_programs::user_files::find_session_window_by_class(user, Some(selector), None),
                                Ok(Some(identity))
                            );
                        }
                    }
                    continue;
                }
                let for_dialog = dialog
                    .is_some_and(|window| user.is_dialog_message(window, message).unwrap());
                let translated = !for_dialog
                    && user.get_active_window().is_some_and(|window| {
                        user.translate_accelerator_on_display(
                            window,
                            accelerators,
                            &message,
                            message.modifiers,
                            (gdi, dc),
                            |user, gdi| {
                                write_frame(user, gdi, bitmap, &mut scanout, frame)
                                    .and_then(|()| write_all(1, b"USER accelerator feedback frame\n"))
                                    .map_err(dcpu32_win_user::Error::WindowSession)
                            },
                        )
                        .unwrap()
                    });
                if !for_dialog && !translated {
                    if message.id == WM_SYSKEYDOWN {
                        user.translate_message(&message, |key, _| {
                            let key = u8::try_from(key).ok()?;
                            match key {
                                b'A'..=b'Z' | b'0'..=b'9' | b' ' => Some(char::from(key)),
                                _ => None,
                            }
                        })
                        .unwrap();
                    }
                    user.dispatch_message_on_display(message, gdi, dc).unwrap();
                }
                if user.get_focus().is_none() && user.is_window(back) {
                    user.set_active_window(Some(back)).unwrap();
                    user.set_focus(Some(back)).unwrap();
                }
            }
        }
        changed |= move_outline != user.window_move_preview();
        if !user.is_window(back) {
            user.post_quit_message(0);
        }
    }
    let task_cleanup = user.destroy_task_windows();
    user.release_display_dcs(gdi, dc).unwrap();
    drop(scanout);
    tcsetattr(0, TCSANOW, &original_tty).unwrap();
    task_cleanup.unwrap();
    if user.oem_input_enabled() {
        verify_session_menu_removal(user, class, gdi, dc);
    }
    gdi.delete_dc(dc).unwrap();
    if user.oem_input_enabled() {
        verify_exit_windows_status(user, gdi, request, bitmap);
    }
    write_all(1, b"USER exited\n").unwrap();
    0
}

#[inline(never)]
fn run_system_menu_check() -> i32 {
    // This startup mode owns the same single-process workspaces as the full demo.
    let user = unsafe { &mut *core::ptr::addr_of_mut!(WINDOWS) };
    let gdi = unsafe { &mut *core::ptr::addr_of_mut!(GDI) };
    let pixels = unsafe { &mut *core::ptr::addr_of_mut!(PIXELS) };
    user.init_app().unwrap();
    let bitmap = gdi.create_bitmap(WIDTH as u32, HEIGHT as u32, pixels).unwrap();
    let request = DeviceRequest::from_driver_name(b"DISPLAY").unwrap();
    let dc = gdi.open_device_context(request, DeviceTarget::Bitmap(bitmap), activate_device).unwrap();
    let font = gdi.create_raster_font(RasterFont::parse(&DEMO_FONT).unwrap()).unwrap();
    gdi.select_font(dc, font).unwrap();
    let class = user.register_class(b"System menu check", Class { procedure: User::def_window_proc }).unwrap();
    verify_session_menu_removal(user, class, gdi, dc);
    gdi.delete_dc(dc).unwrap();
    0
}

#[inline(never)]
fn verify_session_menu_removal(
    user: &mut User, class: ClassHandle, gdi: &mut Gdi<'static>, dc: DcHandle,
) {
    use dcpu32_programs::user_files::system_menu_session;
    use dcpu32_win_user::{MenuAvailability, MenuBitmap, MenuBreak, MenuChange, MenuHandle, MenuItem, MenuItemKind, SystemMenuCommand, SystemMenuEdit, SC_MOVE, SC_SIZE};

    const REPLACEMENT: u32 = 0x1_0156;
    const INSERTED: u32 = 0x1_0356;
    const SEPARATOR: u32 = 0x1_0256;

    let owner = user.create_window(WindowSpec {
        class, parent: None, rect: Rect::new(0, 0, 120, 80), title: b"", visible: true,
    }).unwrap();
    user.set_window_procedure(owner, |user, message| {
        if message.id == WM_INITMENUPOPUP {
            user.set_window_data(message.window.unwrap(), message.wparam).unwrap();
        }
        if message.id == WM_SYSCOMMAND && message.wparam != SC_MOUSEMENU {
            user.set_window_data(message.window.unwrap(), 0).unwrap();
            return 0;
        }
        user.def_window_proc(message)
    }).unwrap();
    user.set_system_menu_enabled(owner, true).unwrap();
    user.send_message(owner, WM_SYSCOMMAND, SC_MOUSEMENU, 0).unwrap();
    let capture = user.get_capture().unwrap();
    let before = user.get_window_rect(capture).unwrap();
    let menu = MenuHandle::from_raw(user.window_data(owner).unwrap());
    let size = MenuSelector::Command(SC_SIZE);
    user.enable_menu_item(menu, size, MenuAvailability::Enabled).unwrap();
    let child = fork().unwrap();
    if child == 0 {
        register_session_test_window();
        let session = system_menu_session();
        (session.remove_item)(0).unwrap();
        let previous = (session.read_items)().unwrap()[1];
        for expected in [true, false] {
            assert_eq!((session.replace_command)(
                1, previous.flags, previous.flags, previous.command,
                SystemMenuCommand::Command(REPLACEMENT), b"Replacement",
            ), Ok(expected));
        }
        assert_eq!((session.edit_order)(false, SystemMenuEdit::Insert(
            Some(2), SystemMenuCommand::Command(INSERTED), 0, b"Inserted",
        )), Ok(true));
        dcpu32_user::exit(0);
    }
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    let mut label = [0; 16];
    assert_eq!(user.get_menu_string(menu, size, &mut label), Ok(0));
    assert_eq!(user.get_menu_string(menu, MenuSelector::Command(SC_MOVE), &mut label), Ok(0));
    assert_eq!(user.menu_item(menu, MenuSelector::Position(0)).unwrap().kind, MenuItemKind::Command(REPLACEMENT));
    assert_eq!(user.get_menu_string(menu, MenuSelector::Command(REPLACEMENT), &mut label), Ok(11));
    assert_eq!(&label[..11], b"Replacement");
    let mut release = Message::window(capture, WM_LBUTTONUP, 0, 0);
    release.screen_point = Point::new(before.left + 2, before.top + 2);
    user.dispatch_message(release).unwrap();
    assert_eq!(user.window_data(owner), Ok(menu.raw()));
    assert_eq!(user.get_window_rect(capture), Ok(before));
    assert!(user.end_menu());
    assert_eq!(user.menu_item(menu, MenuSelector::Position(1)).unwrap().kind, MenuItemKind::Command(INSERTED));
    let inserted = MenuSelector::Command(INSERTED);
    assert_eq!(user.get_menu_string(menu, inserted, &mut label), Ok(8));
    assert_eq!(&label[..8], b"Inserted");
    assert_eq!(user.check_menu_item(menu, inserted, true), Ok(false));
    assert!(user.menu_item(menu, inserted).unwrap().checked);
    user.change_menu(menu, MenuChange::Replace(inserted, MenuItem {
        kind: MenuItemKind::SeparatorWithId(INSERTED), label: b"",
        availability: MenuAvailability::Disabled, checked: false,
    })).unwrap();
    assert_eq!(user.menu_item(menu, MenuSelector::Position(1)).unwrap().kind, MenuItemKind::SeparatorWithId(INSERTED));
    user.change_menu(menu, MenuChange::Delete(inserted)).unwrap();
    assert!(user.menu_item(menu, inserted).is_err());
    user.change_menu(menu, MenuChange::Insert(MenuSelector::Command(REPLACEMENT), MenuItem {
        kind: MenuItemKind::Command(INSERTED), label: b"Local insertion",
        availability: MenuAvailability::Enabled, checked: false,
    })).unwrap();
    let snapshot = (system_menu_session().read_order)(false).unwrap();
    assert_eq!(snapshot[0].unwrap().item.command, Some(SystemMenuCommand::Command(INSERTED)));
    user.change_menu(menu, MenuChange::Delete(inserted)).unwrap();
    let private = user.get_system_menu(owner, false).unwrap().unwrap();
    assert!(user.menu_item(private, size).is_ok());
    assert_eq!(user.menu_item(private, MenuSelector::Position(1)).unwrap().kind, MenuItemKind::Command(SC_MOVE));
    assert_eq!(user.get_system_menu(owner, true), Ok(None));
    user.change_menu(menu, MenuChange::Delete(MenuSelector::Command(SC_CLOSE))).unwrap();
    assert!((system_menu_session().read_items)().unwrap()[4].removed);
    user.change_menu(menu, MenuChange::Replace(MenuSelector::Command(REPLACEMENT), MenuItem {
        kind: MenuItemKind::SeparatorWithId(SEPARATOR), label: b"",
        availability: MenuAvailability::Disabled, checked: false,
    })).unwrap();
    assert_eq!((system_menu_session().read_items)().unwrap()[1].command, Some(SystemMenuCommand::SeparatorWithId(SEPARATOR)));
    user.send_message(owner, WM_SYSCOMMAND, SC_MOUSEMENU, 0).unwrap();
    let after = user.get_window_rect(user.get_capture().unwrap()).unwrap();
    assert!(after.bottom - after.top < before.bottom - before.top);
    assert_eq!(user.menu_item(menu, MenuSelector::Position(0)).unwrap().kind, MenuItemKind::SeparatorWithId(SEPARATOR));
    assert!(user.end_menu());

    let child = fork().unwrap();
    if child == 0 {
        register_session_test_window();
        // This bitmap belongs to the publisher process and stays alive through encoding.
        let bits = unsafe { &mut *core::ptr::addr_of_mut!(SESSION_MENU_BITMAP_BITS) };
        bits[0] = 0x80;
        let bitmap = gdi.create_packed_bitmap(128, 260, 1, 1, bits).unwrap();
        user.change_menu_with_graphics(menu, MenuChange::Insert(
            MenuSelector::Command(SEPARATOR),
            MenuItem {
                kind: MenuItemKind::BitmapCommand(INSERTED, MenuBitmap::new(gdi, bitmap).unwrap()),
                label: b"", availability: MenuAvailability::Enabled, checked: false,
            },
        ), MenuBreak::None, gdi).unwrap();
        gdi.delete_object(dcpu32_gdi::Object::Bitmap(bitmap)).unwrap();
        dcpu32_user::exit(0);
    }
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    user.send_message(owner, WM_SYSCOMMAND, SC_MOUSEMENU, 0).unwrap();
    let popup = user.get_capture().unwrap();
    let bounds = user.get_window_rect(popup).unwrap();
    let item = user.menu_item(menu, MenuSelector::Position(0)).unwrap();
    assert!(matches!(item.kind, MenuItemKind::SharedBitmapCommand(INSERTED, _)));
    assert_eq!(item.content_extent(gdi, dc), Ok(Point::new(128, 260)));
    user.paint(popup, gdi, dc, |_, _, _| unreachable!()).unwrap();
    assert_eq!(gdi.get_pixel(dc, Point::new(bounds.left + 16, bounds.top)), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(dc, Point::new(bounds.left + 17, bounds.top)), Ok(ColorRef::BLACK));
    assert!(user.end_menu());
    user.change_menu(menu, MenuChange::Delete(inserted)).unwrap();
    user.destroy_window(owner).unwrap();
    write_all(1, b"USER large shared system menu verified\n").unwrap();
}

#[inline(never)]
fn verify_exit_windows_status(user: &mut User, gdi: &mut Gdi<'_>, request: DeviceRequest<'_>, bitmap: BitmapHandle) {
    use dcpu32_programs::user_files::exit_windows;
    use dcpu32_user::{pipe, poll::POLLHUP, EBADF};

    assert!(user.enum_windows(0, |_, _, _| false));
    let class = user.register_class(b"Exit probe", Class { procedure: User::def_window_proc }).unwrap();
    let make_window = |user: &mut User| {
        user.create_window(WindowSpec {
            class,
            parent: None,
            rect: Rect::new(0, 0, 16, 16),
            title: b"Exit probe",
            visible: true,
        }).unwrap()
    };
    let (ready, announce) = pipe().unwrap();
    let peer = fork().unwrap();
    if peer == 0 {
        close(ready).unwrap();
        let temporary = make_window(user);
        let expired = SentMessageSource::open(user).unwrap();
        let window = make_window(user);
        user.destroy_window(temporary).unwrap();
        assert_eq!(expired.is_ready(), Ok(true));
        assert_eq!(expired.dispatch(user), Err(dcpu32_win_user::Error::WindowSession(EBADF)));
        assert!(user.is_window(window));
        drop(expired);
        let incoming = SentMessageSource::open(user).unwrap();
        user.post_message(Message::application(WM_USER, 123, 0)).unwrap();
        user.set_timer_with_proc(None, 0, 400, None).unwrap();
        write_all(announce, b"r").unwrap();
        close(announce).unwrap();
        for _ in 0..2 {
            assert_eq!(poll(&mut [PollFd::new(incoming.fd(), POLLIN)], -1), Ok(1));
            assert!(incoming.dispatch(user).unwrap());
        }
        let mut fds = [PollFd::new(incoming.fd(), POLLIN)];
        assert_eq!(poll(&mut fds, -1), Ok(1));
        assert_eq!(fds[0].revents, POLLHUP);
        assert_eq!(incoming.is_ready(), Ok(true));
        assert_eq!(incoming.dispatch(user), Ok(false));
        assert_eq!(incoming.dispatch(user), Ok(false));
        assert!(!user.is_window(window));
        assert_eq!(user.next_timer_timeout(), None);
        assert_eq!(user.peek_message(MessageFilter::default(), true).unwrap().id, WM_QUIT);
        dcpu32_user::exit(37);
    }
    close(announce).unwrap();
    assert_eq!(read(ready, &mut [0]), Ok(1));
    close(ready).unwrap();

    for (option, requested, expected) in [(0, 0x1234, 0x34), (2, 0x5678, 1)] {
        let child = fork().unwrap();
        if child == 0 {
            let display = gdi.open_device_context(request, DeviceTarget::Bitmap(bitmap), activate_device).unwrap();
            let mut framebuffer = Some(dcpu32_programs::hgc::scanout().unwrap());
            let window = make_window(user);
            let code = exit_windows(user, gdi, display, &mut framebuffer, option, requested).unwrap().unwrap();
            assert!(framebuffer.is_none());
            assert!(!user.is_window(window));
            assert_eq!(gdi.dc_from_raw(display.raw()), Err(dcpu32_gdi::Error::InvalidHandle));
            dcpu32_user::exit(code);
        }
        assert_eq!(waitpid(child, 0), Ok((child, expected << 8)));
        if option == 0 {
            assert_eq!(waitpid(peer, 0), Ok((peer, 37 << 8)));
        }
        write_all(1, b"USER ExitWindows status verified\n").unwrap();
    }
}

#[inline(never)]
fn verify_comm_io() {
    use dcpu32_programs::user_files::PosixCommDevice;
    use dcpu32_win_user::comm::CommPorts;

    const PATH: &[u8] = b"/tmp/user-demo-comm";
    let fd = open_mode(PATH, O_WRONLY | O_CREAT | O_EXCL, 0o600).unwrap();
    close(fd).unwrap();
    let mut ports = CommPorts::new();
    let bind = |initial: &dcpu32_win_user::comm::DeviceControlBlock, _, _| {
        PosixCommDevice::open_port(PATH, initial).map_err(|_| -1)
    };
    assert_eq!(ports.open_comm(b"COM2:", 16, 16, bind), 1);
    assert_eq!(ports.write_comm(1, b"ab"), 2);
    assert_eq!(ports.close_comm(1), 0);
    assert_eq!(ports.open_comm(b"COM2", 16, 16, bind), 1);
    assert_eq!(ports.unget_comm_char(1, 0xff), 0);
    assert_eq!(ports.transmit_comm_char(1, 65), dcpu32_win_user::comm::CE_MODE);
    assert_eq!(ports.escape_comm_function(1, 3), dcpu32_win_user::comm::CE_MODE);
    assert_eq!(ports.set_comm_break(1), dcpu32_win_user::comm::CE_MODE);
    assert_eq!(ports.flush_comm(1, 1), dcpu32_win_user::comm::CE_MODE);
    let mut status = dcpu32_win_user::comm::CommStatus::default();
    assert_eq!(ports.get_comm_error(1, &mut status), dcpu32_win_user::comm::CE_MODE);
    assert_eq!(ports.open_comm(b"LPT1", 0, 0, bind), 128);
    let mut config = dcpu32_win_user::comm::DeviceControlBlock::default();
    assert_eq!(ports.get_comm_state(128, &mut config), 0);
    assert_eq!((config.id, config.baud_rate), (128, 9600));
    config.tx_delay = 0x1234_5678;
    assert_eq!(ports.set_comm_state(&config), 0);
    let mut copy = dcpu32_win_user::comm::DeviceControlBlock::default();
    assert_eq!(ports.get_comm_state(128, &mut copy), 0);
    assert_eq!(copy, config);
    assert_eq!(ports.get_comm_state(1, &mut copy), -1);
    assert_eq!(copy, config);
    assert_eq!(ports.get_comm_error(128, &mut status), 0);
    assert_eq!((status.input_bytes, status.output_bytes), (0, 0));
    assert_eq!(ports.escape_comm_function(128, 7), dcpu32_win_user::comm::CE_MODE);
    assert_eq!(ports.close_comm(128), 0);
    assert_eq!(ports.set_comm_state(&config), -3);
    assert_eq!(ports.get_comm_state(128, &mut copy), -3);
    assert_eq!(copy, config);
    let mut bytes = [0; 4];
    assert_eq!(ports.read_comm(1, &mut bytes), 3);
    assert_eq!(bytes, [0xff, b'a', b'b', 0]);
    assert_eq!(ports.close_comm(1), 0);
    use dcpu32_user::ninep::LPT1_PATH;
    let bind_printer = |initial: &dcpu32_win_user::comm::DeviceControlBlock, _, _| {
        PosixCommDevice::open_port(LPT1_PATH, initial).map_err(|error| {
            if error == dcpu32_user::EBUSY { -2 } else { -1 }
        })
    };
    assert_eq!(ports.open_comm(b"LPT1", 0, 0, bind_printer), 128);
    let mut second_ports = CommPorts::new();
    assert_eq!(second_ports.open_comm(b"PRN", 0, 0, bind_printer), -2);
    write_all(1, b"USER LPT1 reset pending\n").unwrap();
    assert_eq!(ports.escape_comm_function(128, 7), 0);
    write_all(1, b"USER LPT1 ready\n").unwrap();
    assert_eq!(ports.write_comm(128, b"USER"), 4);
    assert_eq!(ports.transmit_comm_char(128, u32::from(b'!')), 0);
    assert_eq!(ports.close_comm(128), 0);
    assert_eq!(second_ports.open_comm(b"PRN", 0, 0, bind_printer), 128);
    assert_eq!(second_ports.close_comm(128), 0);
    write_all(1, b"USER LPT1 delivered\n").unwrap();

    let tty = dcpu32_user::open(b"/dev/tty", dcpu32_user::O_RDWR).unwrap();
    let original = dcpu32_user::tcgetattr(tty).unwrap();
    assert_eq!(ports.open_comm(b"COM1", 16, 16, |initial, input_queue, _| {
        PosixCommDevice::open_port_with_input_queue(b"/dev/tty", initial, input_queue).map_err(|_| -1)
    }), 0);
    assert_eq!(ports.get_comm_state(0, &mut config), 0);
    assert_eq!((config.id, config.baud_rate), (0, 9600));
    write_all(1, b"USER UART framing opened\n").unwrap();
    use dcpu32_user::termios::{IXANY, IXOFF, IXON, VSTART, VSTOP};
    config.baud_rate = 2400;
    config.flags = 0x0201;
    config.xon_char = u32::from(b'>');
    config.xoff_char = u32::from(b'<');
    assert_eq!(ports.set_comm_state(&config), 0);
    let attrs = dcpu32_user::tcgetattr(tty).unwrap();
    assert_eq!(dcpu32_user::termios::cfgetospeed(&attrs), dcpu32_user::termios::B2400);
    assert_eq!(attrs.c_iflag & (IXON | IXOFF | IXANY), IXON | IXOFF);
    assert_eq!((attrs.c_cc[VSTART], attrs.c_cc[VSTOP]), (b'>', b'<'));
    write_all(1, b"USER UART framing 2400\n").unwrap();
    let seven_bit_probe = b"\xc1 UART seven-bit output\n";
    assert_eq!(ports.write_comm(0, seven_bit_probe), seven_bit_probe.len() as i32);
    config.baud_rate = 1234;
    assert_eq!(ports.set_comm_state(&config), 0);
    let numeric = dcpu32_user::tcgetattr(tty).unwrap();
    use dcpu32_user::termios::{baud_rate, cfgetispeed, cfgetospeed};
    assert_eq!(baud_rate(cfgetispeed(&numeric)), Some(1234));
    assert_eq!(baud_rate(cfgetospeed(&numeric)), Some(1234));
    assert_eq!(ports.get_comm_state(0, &mut copy), 0);
    assert_eq!(copy, config);
    write_all(1, b"USER UART numeric baud\n").unwrap();
    config.baud_rate = 2400;
    assert_eq!(ports.set_comm_state(&config), 0);
    config.flags = 0x2200;
    assert_eq!(ports.set_comm_state(&config), 0);
    let attrs = dcpu32_user::tcgetattr(tty).unwrap();
    assert_eq!(attrs.c_iflag & (IXON | IXOFF | IXANY), 0);
    config.byte_size = 8;
    assert_eq!(ports.set_comm_state(&config), -11);
    assert_eq!(ports.get_comm_state(0, &mut copy), 0);
    assert_eq!(copy, config);
    config.parity = 0;
    config.flags |= 4;
    config.baud_rate = 19201;
    assert_eq!(ports.set_comm_state(&config), -12);
    assert_eq!(ports.get_comm_state(0, &mut copy), 0);
    assert_eq!(copy.flags, config.flags & !4);
    assert_eq!(dcpu32_user::tcgetattr(tty).unwrap(), attrs);
    write_all(1, b"USER UART rejected framing\n").unwrap();
    copy.baud_rate = 9600;
    copy.flags = 1;
    assert_eq!(ports.set_comm_state(&copy), 0);
    write_all(1, b"USER UART eight-bit framing\n").unwrap();
    assert_eq!(ports.escape_comm_function(0, 6), 0);
    dcpu32_user::tcsetattr(tty, dcpu32_user::termios::TCSANOW, &original).unwrap();
    close(tty).unwrap();
    assert_eq!(ports.set_comm_break(0), 0);
    assert_eq!(ports.clear_comm_break(0), 0);
    write_all(1, b"USER modem output probe\n").unwrap();
    for selector in [3, 5, 4, 6] {
        assert_eq!(ports.escape_comm_function(0, selector), 0);
    }
    use dcpu32_win_user::comm::{EV_CTS, EV_DSR, EV_RING, EV_RLSD, EV_RXCHAR};
    let event_word = ports.set_comm_event_mask(0, EV_CTS | EV_DSR | EV_RING | EV_RLSD).unwrap();
    write_all(1, b"USER modem rising probe\n").unwrap();
    let modem_events = ports.get_comm_event_mask(0, EV_CTS);
    if modem_events != 0 {
        assert_eq!(modem_events, EV_CTS | EV_DSR | EV_RLSD);
        assert_eq!(event_word.load(core::sync::atomic::Ordering::Relaxed), EV_DSR | EV_RLSD);
        assert_eq!(ports.get_comm_event_mask(0, u32::MAX), EV_DSR | EV_RLSD);
        assert_eq!(ports.get_comm_event_mask(0, 0), 0);
        write_all(1, b"USER modem falling probe\n").unwrap();
        assert_eq!(ports.get_comm_event_mask(0, u32::MAX), EV_RING);
        assert_eq!(ports.get_comm_event_mask(0, 0), 0);
        write_all(1, b"USER modem verified\n").unwrap();
        use dcpu32_win_user::comm::{build_comm_dcb, EV_RXFLAG};
        let mut event_dcb = dcpu32_win_user::comm::DeviceControlBlock::default();
        assert_eq!(build_comm_dcb(b"COM1:9600,E,7,1", &mut event_dcb), 0);
        event_dcb.event_char = u32::from(b'Z');
        assert_eq!(ports.set_comm_state(&event_dcb), 0);
        ports.set_comm_event_mask(0, EV_RXCHAR | EV_RXFLAG).unwrap();
        assert_eq!(ports.get_comm_event_mask(0, 0), 0);
        write_all(1, b"USER RX event probe\n").unwrap();
        let mut line = [0; 2];
        assert_eq!(ports.read_comm(0, &mut line), 2);
        assert_eq!(&line, b"Z\n");
        assert_eq!(ports.get_comm_event_mask(0, EV_RXCHAR), EV_RXCHAR | EV_RXFLAG);
        assert_eq!(ports.get_comm_event_mask(0, EV_RXFLAG), EV_RXFLAG);
        assert_eq!(ports.get_comm_event_mask(0, 0), 0);
        event_dcb.event_char = u32::from(b'\n');
        assert_eq!(ports.set_comm_state(&event_dcb), 0);
        assert_eq!(ports.get_comm_event_mask(0, 0), 0);
        write_all(1, b"USER RX flag changed probe\n").unwrap();
        assert_eq!(ports.get_comm_event_mask(0, u32::MAX), EV_RXCHAR | EV_RXFLAG);
        assert_eq!(ports.read_comm(0, &mut line), 2);
        assert_eq!(&line, b"N\n");
        assert_eq!(ports.get_comm_event_mask(0, 0), 0);
        write_all(1, b"USER RX event verified\n").unwrap();
        use dcpu32_win_user::comm::EV_BREAK;
        ports.set_comm_event_mask(0, EV_BREAK | EV_RXCHAR | EV_RXFLAG).unwrap();
        write_all(1, b"USER incoming break probe\n").unwrap();
        assert_eq!(ports.get_comm_event_mask(0, EV_BREAK), EV_BREAK);
        assert_eq!(ports.get_comm_event_mask(0, 0), 0);
        assert_eq!(ports.get_comm_error(0, &mut status), 0);
        assert_eq!(status.input_bytes, 0);
        write_all(1, b"USER incoming break verified\n").unwrap();
        event_dcb.cts_timeout = 3;
        assert_eq!(ports.set_comm_state(&event_dcb), 0);
        ports.set_comm_event_mask(0, EV_CTS).unwrap();
        write_all(1, b"USER CTS timeout probe\n").unwrap();
        let start = dcpu32_user::time::monotonic_micros().unwrap();
        assert_eq!(ports.write_comm(0, b"blocked"), 0);
        assert!(dcpu32_user::time::monotonic_micros().unwrap() - start >= 3000);
        assert_eq!(ports.get_comm_error(0, &mut status), 0);
        assert_eq!(ports.get_comm_event_mask(0, EV_CTS), EV_CTS);
        write_all(1, b"USER CTS recover probe\n").unwrap();
        assert_eq!(ports.write_comm(0, b"M\n"), 2);
        assert_eq!(ports.get_comm_event_mask(0, EV_CTS), EV_CTS);
        event_dcb.cts_timeout = 0;
        assert_eq!(ports.set_comm_state(&event_dcb), 0);
        write_all(1, b"USER CTS timeout verified\n").unwrap();
        event_dcb.dsr_timeout = u32::MAX;
        assert_eq!(ports.set_comm_state(&event_dcb), 0);
        write_all(1, b"USER DSR wait probe\n").unwrap();
        let start = dcpu32_user::time::monotonic_micros().unwrap();
        assert_eq!(ports.write_comm(0, b"D\n"), 2);
        assert!(dcpu32_user::time::monotonic_micros().unwrap() - start >= 3000);
        event_dcb.dsr_timeout = 0;
        event_dcb.rls_timeout = 50;
        assert_eq!(ports.set_comm_state(&event_dcb), 0);
        write_all(1, b"USER DCD restore probe\n").unwrap();
        let start = dcpu32_user::time::monotonic_micros().unwrap();
        assert_eq!(ports.write_comm(0, b"blocked"), 0);
        let elapsed = dcpu32_user::time::monotonic_micros().unwrap() - start;
        assert!((1000..50_000).contains(&elapsed));
        assert_eq!(ports.write_comm(0, b"C\n"), 2);
        assert_eq!(ports.get_comm_error(0, &mut status), 0);
        event_dcb.rls_timeout = 0;
        assert_eq!(ports.set_comm_state(&event_dcb), 0);
        write_all(1, b"USER modem waits verified\n").unwrap();
        event_dcb.flags = 0x6200;
        event_dcb.xon_limit = 2;
        event_dcb.xoff_limit = 12;
        assert_eq!(ports.set_comm_state(&event_dcb), 0);
        write_all(1, b"USER input handshake probe\n").unwrap();
        assert_eq!(ports.get_comm_error(0, &mut status), 0);
        assert_eq!((status.input_bytes, status.flags & 16), (5, 16));
        write_all(1, b"USER input handshake stopped\n").unwrap();
        let mut bytes = [0; 5];
        assert_eq!(ports.read_comm(0, &mut bytes[..2]), 2);
        assert_eq!(ports.get_comm_error(0, &mut status), 0);
        assert_eq!((status.input_bytes, status.flags & 16), (3, 16));
        assert_eq!(ports.read_comm(0, &mut bytes[2..3]), 1);
        assert_eq!(ports.get_comm_error(0, &mut status), 0);
        assert_eq!((status.input_bytes, status.flags & 16), (2, 0));
        write_all(1, b"USER input handshake resumed\n").unwrap();
        assert_eq!(ports.read_comm(0, &mut bytes[3..]), 2);
        assert_eq!(&bytes, b"ABCD\n");
        event_dcb.flags = 1;
        event_dcb.xon_char = 0;
        event_dcb.xoff_char = 0x13;
        assert_eq!(ports.set_comm_state(&event_dcb), 0);
        write_all(1, b"USER NUL XON probe\n").unwrap();
        assert_eq!(ports.get_comm_error(0, &mut status), 0);
        assert_eq!((status.input_bytes, status.flags & 8), (0, 0));
        event_dcb.xon_char = 0x11;
        event_dcb.xoff_char = 0;
        assert_eq!(ports.set_comm_state(&event_dcb), 0);
        write_all(1, b"USER NUL XOFF probe\n").unwrap();
        assert_eq!(ports.get_comm_error(0, &mut status), 0);
        assert_eq!((status.input_bytes, status.flags & 8), (0, 8));
        assert_eq!(ports.escape_comm_function(0, 2), 0);
        event_dcb.flags |= 0x0800;
        assert_eq!(ports.set_comm_state(&event_dcb), 0);
        write_all(1, b"USER discard NUL probe\n").unwrap();
        assert_eq!(ports.get_comm_error(0, &mut status), 0);
        assert_eq!((status.input_bytes, status.flags & 8), (0, 0));
        event_dcb.flags = 1;
        event_dcb.xon_char = 0x13;
        event_dcb.xoff_char = 0x13;
        assert_eq!(ports.set_comm_state(&event_dcb), 0);
        write_all(1, b"USER equal flow characters probe\n").unwrap();
        assert_eq!(ports.get_comm_error(0, &mut status), 0);
        assert_eq!((status.input_bytes, status.flags & 8), (0, 8));
        assert_eq!(ports.escape_comm_function(0, 2), 0);
        write_all(1, b"USER flow characters verified\n").unwrap();
        event_dcb.flags = 0x0201;
        event_dcb.xon_char = 0;
        event_dcb.xoff_char = 0x13;
        assert_eq!(ports.set_comm_state(&event_dcb), 0);
        write_all(1, b"USER software input flow probe\n").unwrap();
        assert_eq!(ports.get_comm_error(0, &mut status), 0);
        assert_eq!((status.input_bytes, status.flags & 16), (5, 16));
        write_all(1, b"USER software input stopped\n").unwrap();
        assert_eq!(ports.read_comm(0, &mut bytes[..2]), 2);
        assert_eq!(ports.get_comm_error(0, &mut status), 0);
        assert_eq!((status.input_bytes, status.flags & 16), (3, 16));
        write_all(1, b"USER software input held\n").unwrap();
        assert_eq!(ports.read_comm(0, &mut bytes[2..3]), 1);
        assert_eq!(ports.get_comm_error(0, &mut status), 0);
        assert_eq!((status.input_bytes, status.flags & 16), (2, 0));
        write_all(1, b"USER software input resumed\n").unwrap();
        assert_eq!(ports.read_comm(0, &mut bytes[3..]), 2);
        assert_eq!(&bytes, b"WXYZ\n");
        event_dcb.flags = 1;
        assert_eq!(ports.set_comm_state(&event_dcb), 0);
        verify_input_handshake_lifetime();
    }
    // Flush output only: queued console input belongs to the interactive demo.
    assert_eq!(ports.flush_comm(0, 0), 0);
    assert_eq!(ports.get_comm_error(0, &mut status), 0);
    write_all(1, b"USER UART overrun probe\n").unwrap();
    let errors = ports.set_comm_break(0);
    assert_eq!(ports.clear_comm_break(0), errors);
    assert_eq!(ports.flush_comm(0, 0), errors);
    assert_eq!(ports.escape_comm_function(0, 1), errors);
    assert_eq!(ports.escape_comm_function(0, 2), errors);
    if errors != 0 {
        use dcpu32_win_user::comm::{CE_FRAME, CE_OVERRUN};
        assert_eq!(errors & !(CE_OVERRUN | CE_FRAME), 0);
        if errors == CE_OVERRUN | CE_FRAME {
            write_all(1, b"USER UART combined errors verified\n").unwrap();
        }
        assert_eq!(ports.unget_comm_char(0, u32::from(b'!')), 0);
        let mut input = [0; 2];
        assert_eq!(ports.read_comm(0, &mut input), 1);
        assert_eq!(input, [b'!', 0]);
        assert_eq!(ports.get_comm_error(0, &mut status), errors);
        assert_eq!(ports.get_comm_error(0, &mut status), 0);
        assert_eq!(ports.read_comm(0, &mut input), 2);
        assert_eq!(&input, b"R\n");
        assert_eq!(ports.flush_comm(0, 1), 0);
        assert_eq!(ports.get_comm_error(0, &mut status), 0);
        write_all(1, b"USER UART overrun verified\n").unwrap();
    } else {
        assert_eq!(ports.get_comm_error(0, &mut status), 0);
    }
    use dcpu32_win_user::comm::{build_comm_dcb, CE_RXPARITY};
    let mut parity_dcb = dcpu32_win_user::comm::DeviceControlBlock::default();
    assert_eq!(build_comm_dcb(b"COM1:9600,E,7,1", &mut parity_dcb), 0);
    parity_dcb.flags |= 4;
    parity_dcb.xon_char = 0x11;
    parity_dcb.xoff_char = 0x13;
    assert_eq!(ports.set_comm_state(&parity_dcb), 0);
    write_all(1, b"USER parity enabled probe\n").unwrap();
    let parity_error = ports.escape_comm_function(0, 0);
    assert!(matches!(parity_error, 0 | CE_RXPARITY));
    parity_dcb.flags &= !4;
    assert_eq!(ports.set_comm_state(&parity_dcb), 0);
    assert_eq!(ports.get_comm_error(0, &mut status), parity_error);
    assert_eq!(ports.get_comm_error(0, &mut status), 0);
    if parity_error != 0 {
        write_all(1, b"USER parity disabled probe\n").unwrap();
        assert_eq!(ports.get_comm_error(0, &mut status), 0);
        write_all(1, b"USER parity verified\n").unwrap();
    }
    use dcpu32_win_user::comm::EV_TXEMPTY;
    ports.get_comm_event_mask(0, u32::MAX);
    ports.set_comm_event_mask(0, EV_TXEMPTY).unwrap();
    assert_eq!(ports.get_comm_event_mask(0, u32::MAX), 0);
    assert_eq!(ports.write_comm(0, b"T\n"), 2);
    assert_eq!(ports.get_comm_event_mask(0, EV_TXEMPTY), EV_TXEMPTY);
    assert_eq!(ports.get_comm_event_mask(0, 0), 0);
    let queued = status.input_bytes;
    assert_eq!(ports.unget_comm_char(0, 65), 0);
    assert_eq!(ports.escape_comm_function(0, 1), 0);
    assert_eq!(ports.write_comm(0, b"blocked"), 0);
    assert_eq!(ports.get_comm_event_mask(0, 0), 0);
    assert_eq!(ports.transmit_comm_char(0, b'\n' as u32), 0);
    assert_eq!(ports.get_comm_event_mask(0, 0), 0);
    assert_eq!(ports.get_comm_error(0, &mut status), 0);
    assert!(status.input_bytes > queued);
    assert_eq!(status.flags & 8, 8);
    assert_eq!(ports.escape_comm_function(0, 2), 0);
    assert_eq!(ports.get_comm_error(0, &mut status), 0);
    assert_eq!(status.flags & 8, 0);
    assert_eq!(ports.get_comm_event_mask(0, EV_TXEMPTY), EV_TXEMPTY);
    assert_eq!(ports.get_comm_event_mask(0, 0), 0);
    assert_eq!(ports.close_comm(0), 0);
    unlink(PATH).unwrap();
}

#[inline(never)]
fn verify_input_handshake_lifetime() {
    use dcpu32_user::{dup, pipe, read, tcflush, terminal_input_handshake, terminal_queue_status, EBUSY, O_RDWR};

    use dcpu32_programs::user_files::PosixCommDevice;
    use dcpu32_win_user::comm::{CommPorts, DeviceControlBlock};

    let mut competitor = CommPorts::new();
    assert_eq!(competitor.open_comm(b"COM2", 16, 16, |initial, queue, _| {
        PosixCommDevice::open_port_with_input_queue(b"/dev/tty", initial, queue).map_err(|_| -1)
    }), 1);

    let (release_read, release_write) = pipe().unwrap();
    let (ready_read, ready_write) = pipe().unwrap();
    let child = fork().unwrap();
    if child == 0 {
        close(release_write).unwrap();
        close(ready_read).unwrap();
        let tty = open(b"/dev/tty", O_RDWR).unwrap();
        terminal_input_handshake(tty, 3, 0, 3).unwrap();
        let duplicate = dup(tty).unwrap();
        close(tty).unwrap();
        write_all(1, b"USER input owner probe\n").unwrap();
        assert!(terminal_queue_status(duplicate).unwrap().input_throttled);
        write_all(1, b"USER input owner throttled\n").unwrap();
        write_all(ready_write, b"r").unwrap();
        let mut release = [0];
        assert_eq!(read(release_read, &mut release), Ok(1));
        dcpu32_user::exit(0);
    }
    close(release_read).unwrap();
    close(ready_write).unwrap();
    let tty = open(b"/dev/tty", O_RDWR).unwrap();
    let mut ready = [0];
    assert_eq!(read(ready_read, &mut ready), Ok(1));
    assert_eq!(terminal_input_handshake(tty, 1, 0, 3), Err(EBUSY));
    let original = dcpu32_user::tcgetattr(tty).unwrap();
    let mut config = DeviceControlBlock::default();
    assert_eq!(competitor.get_comm_state(1, &mut config), 0);
    config.baud_rate = 2400;
    config.flags = 0x2204;
    assert_eq!(competitor.set_comm_state(&config), -1);
    assert_eq!(dcpu32_user::tcgetattr(tty).unwrap(), original);
    assert!(terminal_queue_status(tty).unwrap().input_throttled);
    let mut stored = DeviceControlBlock::default();
    assert_eq!(competitor.get_comm_state(1, &mut stored), 0);
    assert_eq!(stored, config);
    write_all(release_write, b"x").unwrap();
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    let status = terminal_queue_status(tty).unwrap();
    assert_eq!(status.input_bytes, 3);
    assert!(!status.input_throttled);
    write_all(1, b"USER input owner released\n").unwrap();
    assert_eq!(terminal_input_handshake(tty, 1, 0, 3), Ok(()));
    tcflush(tty, dcpu32_user::termios::TCIFLUSH).unwrap();
    close(tty).unwrap();
    close(ready_read).unwrap();
    close(release_write).unwrap();
    assert_eq!(competitor.close_comm(1), 0);
}

#[inline(never)]
fn verify_task_quit(user: &mut User) {
    let system_error = dcpu32_win_user::WM_SYSTEMERROR;
    let system_errors = MessageFilter::application_messages(Some((system_error, system_error)));
    assert!(user.post_sys_error(None, 0x8765_4321));
    let error = user.peek_message(system_errors, true).unwrap();
    assert_eq!((error.window, error.id, error.wparam, error.lparam), (None, system_error, 0x8765_4321, 0));
    let posted = MessageFilter { window: None, range: Some((WM_USER, WM_USER)) };
    user.post_message(Message::application(WM_USER, 1, 0)).unwrap();
    user.post_quit_message(-7);
    user.post_quit_message(19);
    assert!(user.peek_message(MessageFilter { window: None, range: Some((WM_USER + 1, WM_USER + 1)) }, false).is_none());
    assert_eq!(user.peek_message(posted, true).unwrap().wparam, 1);
    let quit = user.peek_message(posted, false).unwrap();
    assert_eq!((quit.id, quit.wparam as i32), (WM_QUIT, -7));
    user.post_message(Message::application(WM_USER, 2, 0)).unwrap();
    assert_eq!(user.peek_message(posted, true), Some(quit));
    assert_eq!(user.peek_message(posted, true).unwrap().wparam, 2);
}

#[inline(never)]
fn verify_edit_limit_beep(user: &mut User, class: ClassHandle) {
    let parent = user.create_window(WindowSpec {
        class, parent: None, rect: Rect::new(0, 0, 80, 40),
        title: b"", visible: false,
    }).unwrap();
    let edit = user.create_edit(dcpu32_win_user::EditSpec {
        parent, rect: Rect::new(0, 0, 60, 20), text: b"x", visible: false, id: 1,
    }).unwrap();
    user.send_message(edit, dcpu32_win_user::EM_LIMITTEXT, 1, 0).unwrap();
    user.set_edit_selection(edit, 1, 1).unwrap();
    let start = monotonic_micros().unwrap();
    write_all(1, b"USER speaker waiting\n").unwrap();
    assert_eq!(user.replace_edit_selection(edit, b"y"), Ok(false));
    assert!(monotonic_micros().unwrap() - start >= 80_000);
    assert_eq!(user.get_window_text(edit), Ok(&b"x"[..]));
    assert_eq!(user.get_edit_selection(edit), Ok((1, 1)));
    user.destroy_window(parent).unwrap();
    write_all(1, b"USER speaker verified\n").unwrap();
}

#[inline(never)]
fn verify_registered_messages() {
    use dcpu32_programs::user_files::{
        get_clipboard_format_name, register_clipboard_format, register_window_message,
    };

    let shared = register_window_message(b"USER/demo").unwrap();
    assert!((0xc000..=0xffff).contains(&shared));
    let child = fork().unwrap();
    if child == 0 {
        assert_eq!(register_window_message(b"user/DEMO"), Ok(shared));
        assert_eq!(register_clipboard_format(b"User/Demo"), Ok(shared));
        let mut name = [0; 10];
        assert_eq!(get_clipboard_format_name(shared, &mut name), Ok(9));
        assert_eq!(&name, b"USER/demo\0");
        assert_eq!(register_clipboard_format(b"Other"), Ok(shared + 1));
        dcpu32_user::exit(0);
    }
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    assert_eq!(register_window_message(b"OTHER"), Ok(shared + 1));
    assert_eq!(register_window_message(b"#173"), Ok(173));
    write_all(1, b"USER registered messages verified\n").unwrap();

    let mut name = [b'?'; 8];
    assert_eq!(get_clipboard_format_name(shared + 1, &mut name[..4]), Ok(3));
    assert_eq!(&name, b"Oth\0????");
    assert_eq!(get_clipboard_format_name(1, &mut name), Ok(0));
    assert_eq!(&name, b"Oth\0????");
    assert_eq!(get_clipboard_format_name(0xffff, &mut name), Ok(0));
    assert_eq!(&name, b"\0th\0????");
    assert_eq!(get_clipboard_format_name(0xbfff, &mut name), Ok(6));
    assert_eq!(&name, b"#49151\0?");
    write_all(1, b"USER clipboard formats verified\n").unwrap();
}

#[inline(never)]
fn verify_clipboard_data(user: &mut User) {
    use dcpu32_programs::user_files::{count_clipboard_formats, get_clipboard_owner, open_clipboard};
    use dcpu32_user::{
        getpid, ninep::{ClipboardCommand, ClipboardOwner, CLIPBOARD_EMPTY_FINISH, CLIPBOARD_EMPTY_START, CLIPBOARD_PATH, USER_SEND_PATH},
        write, EBUSY, ENOENT, O_RDWR,
    };
    use dcpu32_win_user::WM_DESTROYCLIPBOARD;

    static PAYLOAD: [u8; 6001] = [0xa7; 6001];
    let format = dcpu32_programs::user_files::register_clipboard_format(b"dcpu32 clipboard demo").unwrap();
    let class = user.register_class(b"ClipboardOwnerProbe", Class { procedure: |user, message| {
        if message.id == WM_DESTROYCLIPBOARD {
            let window = message.window.unwrap();
            let identity = user.session_window(window).unwrap();
            assert_eq!(get_clipboard_owner(), Ok(Some(ClipboardOwner { process: identity.process, window: identity.id })));
            assert_eq!(count_clipboard_formats(), Ok(2));
            assert!(matches!(open_clipboard(None), Err(EBUSY)));
            assert_eq!((message.wparam, message.lparam), (0, 0));
            let delivered = user.window_data(window).unwrap();
            user.set_window_data(window, delivered + 1).unwrap();
            return 0;
        }
        user.def_window_proc(message)
    } }).unwrap();
    let window = user.create_window(WindowSpec {
        class, parent: None, rect: Rect::new(0, 0, 8, 8), title: b"", visible: false,
    }).unwrap();
    let identity = user.session_window(window).unwrap();
    let owner = ClipboardOwner { process: getpid().unwrap(), window: identity.id };
    let fd = open(CLIPBOARD_PATH, O_RDWR).unwrap();
    assert_eq!(write(fd, &[1, 99, 0, 0, 0, 1, 0, 0, 0]), Err(EINVAL));
    close(fd).unwrap();
    let mut writer = open_clipboard(Some((user, window))).unwrap();
    assert_eq!(get_clipboard_owner(), Ok(None));
    writer.empty_clipboard(user).unwrap();
    assert_eq!(get_clipboard_owner(), Ok(Some(owner)));
    writer.set_clipboard_data(1, b"Text\r\n\0").unwrap();
    writer.set_clipboard_data(format, &PAYLOAD).unwrap();
    assert!(matches!(open_clipboard(None), Err(EBUSY)));
    assert_eq!(count_clipboard_formats(), Ok(2));
    let mut alias = open_clipboard(Some((user, window))).unwrap();
    assert_eq!(alias.enum_clipboard_formats(0), Ok(1));
    assert_eq!(writer.enum_clipboard_formats(1), Ok(format));
    alias.close_clipboard(user).unwrap();
    assert_eq!(writer.enum_clipboard_formats(0), Err(dcpu32_user::EBADF));
    let mut reopened = open_clipboard(Some((user, window))).unwrap();
    assert_eq!(writer.close_clipboard(user), Err(dcpu32_user::EBADF));
    assert_eq!(reopened.enum_clipboard_formats(0), Ok(1));
    let mut writer = reopened;
    writer.empty_clipboard(user).unwrap();
    assert_eq!(user.window_data(window), Ok(1));
    assert_eq!(count_clipboard_formats(), Ok(0));
    writer.set_clipboard_data(1, b"Text\r\n\0").unwrap();
    writer.set_clipboard_data(format, &PAYLOAD).unwrap();
    writer.close_clipboard(user).unwrap();

    for close_clipboard_first in [false, true] {
        let fd = open(CLIPBOARD_PATH, O_RDWR).unwrap();
        assert_eq!(write(fd, &[ClipboardCommand::OpenNative as u8, 0, 0, 0, 0]), Ok(5));
        let mut lease = [0; 4];
        assert_eq!(read(fd, &mut lease), Ok(4));
        let [a, b, c, d] = lease;
        let call = open(USER_SEND_PATH, O_RDWR).unwrap();
        assert_eq!(write(call, &[a, b, c, d, CLIPBOARD_EMPTY_START]), Ok(5));
        assert_eq!(write(fd, &[ClipboardCommand::Empty as u8]), Err(EBUSY));
        assert_eq!(write(call, &[a, b, c, d, CLIPBOARD_EMPTY_FINISH]), Err(EINVAL));
        if close_clipboard_first {
            close(fd).unwrap();
            let mut result = [0; 8];
            assert_eq!(read(call, &mut result), Ok(8));
            assert_eq!(result[..4], dcpu32_user::EBADF.to_le_bytes());
            close(call).unwrap();
        } else {
            close(call).unwrap();
            close(fd).unwrap();
        }
        assert_eq!(user.window_data(window), Ok(1));
        assert_eq!(get_clipboard_owner(), Ok(Some(owner)));
        assert_eq!(count_clipboard_formats(), Ok(2));
    }

    let child = fork().unwrap();
    if child == 0 {
        let fd = open(CLIPBOARD_PATH, O_RDWR).unwrap();
        let [a, b, c, d] = owner.window.to_le_bytes();
        assert_eq!(write(fd, &[1, a, b, c, d]), Err(ENOENT));
        close(fd).unwrap();
        let child_window = user.session_window(WindowHandle::DESKTOP).unwrap();
        assert_ne!(child_window.id, owner.window);
        let mut reader = open_clipboard(Some((user, WindowHandle::DESKTOP))).unwrap();
        assert_eq!(get_clipboard_owner(), Ok(Some(owner)));
        assert_eq!(reader.enum_clipboard_formats(0), Ok(1));
        assert_eq!(reader.enum_clipboard_formats(1), Ok(format));
        assert_eq!(reader.enum_clipboard_formats(format), Ok(0));
        let mut data = [0; 6001];
        assert_eq!(reader.get_clipboard_data(user, format, &mut data[..1]), Ok(PAYLOAD.len()));
        assert_eq!(data[0], 0);
        assert_eq!(reader.get_clipboard_data(user, format, &mut data), Ok(PAYLOAD.len()));
        assert!(data == PAYLOAD);
        reader.empty_clipboard(user).unwrap();
        let child_owner = ClipboardOwner { process: getpid().unwrap(), window: child_window.id };
        assert_eq!(get_clipboard_owner(), Ok(Some(child_owner)));
        assert_eq!(count_clipboard_formats(), Ok(0));
        reader.set_clipboard_data(format, b"retained").unwrap();
        dcpu32_user::exit(0);
    }
    let incoming = SentMessageSource::open(user).unwrap();
    assert_eq!(poll(&mut [PollFd::new(incoming.fd(), POLLIN)], -1), Ok(1));
    assert!(incoming.dispatch(user).unwrap());
    assert_eq!(user.window_data(window), Ok(2));
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    user.destroy_window(window).unwrap();
    assert_eq!(get_clipboard_owner(), Ok(None));
    assert_eq!(count_clipboard_formats(), Ok(1));
    let mut writer = open_clipboard(None).unwrap();
    let mut retained = [0; 8];
    assert_eq!(writer.get_clipboard_data(user, format, &mut retained), Ok(retained.len()));
    assert_eq!(&retained, b"retained");
    writer.empty_clipboard(user).unwrap();
    assert_eq!(get_clipboard_owner(), Ok(None));
    assert_eq!(count_clipboard_formats(), Ok(0));
    assert_eq!(writer.get_clipboard_data(user, format, &mut []), Err(ENOENT));
    let alias = open_clipboard(None).unwrap();
    alias.close_clipboard(user).unwrap();
    assert_eq!(writer.close_clipboard(user), Err(dcpu32_user::EBADF));

    let mut previous = open_clipboard(None).unwrap();
    previous.set_clipboard_data(format, b"shared").unwrap();
    let next = fork().unwrap();
    if next == 0 {
        let mut clipboard = open_clipboard(None).unwrap();
        assert_eq!(previous.enum_clipboard_formats(0), Err(dcpu32_user::EBADF));
        let mut data = [0; 6];
        assert_eq!(clipboard.get_clipboard_data(user, format, &mut data), Ok(data.len()));
        assert_eq!(&data, b"shared");
        clipboard.empty_clipboard(user).unwrap();
        clipboard.close_clipboard(user).unwrap();
        dcpu32_user::exit(0);
    }
    assert_eq!(waitpid(next, 0), Ok((next, 0)));
    assert_eq!(previous.close_clipboard(user), Err(dcpu32_user::EBADF));
    assert_eq!(count_clipboard_formats(), Ok(0));
    write_all(1, b"USER clipboard data verified\n").unwrap();
}

#[inline(never)]
fn verify_clipboard_bitmap(user: &mut User, gdi: &mut Gdi<'static>) {
    use dcpu32_programs::user_files::{open_clipboard, set_rendered_clipboard_bitmap, CF_BITMAP, CF_DSPBITMAP};
    use dcpu32_user::{pipe, EBADF, EBUSY, ENOSPC};
    use dcpu32_win_user::WM_RENDERFORMAT;

    let class = user.register_class(b"ClipboardBitmapProbe", Class { procedure: |user, message| {
        if message.id != WM_RENDERFORMAT {
            return user.def_window_proc(message);
        }
        // This arena is used only by the clipboard probe procedures.
        let renderer = unsafe { &mut *core::ptr::addr_of_mut!(CLIPBOARD_RENDER_GDI) };
        let source = match message.wparam {
            CF_BITMAP => core::ptr::addr_of_mut!(CLIPBOARD_BITMAP_RENDER),
            CF_DSPBITMAP => core::ptr::addr_of_mut!(CLIPBOARD_DISPLAY_BITMAP_RENDER),
            _ => panic!("unexpected bitmap format"),
        };
        let source = unsafe { &mut *source };
        let bitmap = renderer.create_packed_bitmap(17, 3, 1, 1, source).unwrap();
        set_rendered_clipboard_bitmap(user, message, renderer, bitmap, &mut [0; 64]).unwrap();
        assert_eq!(renderer.bitmap_dimensions(bitmap), Err(dcpu32_gdi::Error::InvalidHandle));
        0
    } }).unwrap();
    let window = user.create_window(WindowSpec {
        class, parent: None, rect: Rect::new(0, 0, 8, 8), title: b"", visible: false,
    }).unwrap();
    let source = unsafe { &mut *core::ptr::addr_of_mut!(CLIPBOARD_BITMAP_SOURCE) };
    let bitmap = gdi.create_packed_bitmap(17, 3, 1, 1, source).unwrap();
    let mut clipboard = open_clipboard(Some((user, window))).unwrap();
    clipboard.empty_clipboard(user).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let mut scratch = [0; 64];
    assert_eq!(clipboard.set_clipboard_bitmap(gdi, bitmap, &mut scratch), Err(EBUSY));
    gdi.select_default_bitmap(dc).unwrap();
    gdi.delete_dc(dc).unwrap();
    let alias = open_clipboard(Some((user, window))).unwrap();
    alias.close_clipboard(user).unwrap();
    assert_eq!(clipboard.set_clipboard_bitmap(gdi, bitmap, &mut scratch), Err(EBADF));
    assert_eq!(gdi.bitmap_dimensions(bitmap), Ok((17, 3)));
    drop(clipboard);
    let mut clipboard = open_clipboard(Some((user, window))).unwrap();
    clipboard.set_clipboard_bitmap(gdi, bitmap, &mut scratch).unwrap();
    assert_eq!(gdi.bitmap_dimensions(bitmap), Err(dcpu32_gdi::Error::InvalidHandle));
    let source = unsafe { &mut *core::ptr::addr_of_mut!(CLIPBOARD_DISPLAY_BITMAP_SOURCE) };
    let display = gdi.create_packed_bitmap(17, 3, 1, 1, source).unwrap();
    assert_eq!(clipboard.set_clipboard_bitmap_format(1, gdi, display, &mut scratch), Err(EINVAL));
    assert_eq!(gdi.bitmap_dimensions(display), Ok((17, 3)));
    clipboard.set_clipboard_bitmap_format(CF_DSPBITMAP, gdi, display, &mut scratch).unwrap();
    assert_eq!(gdi.bitmap_dimensions(display), Err(dcpu32_gdi::Error::InvalidHandle));
    clipboard.close_clipboard(user).unwrap();

    let (report, announce) = pipe().unwrap();
    let (receive, resume) = pipe().unwrap();
    let child = fork().unwrap();
    if child == 0 {
        close(report).unwrap();
        close(resume).unwrap();
        let mut clipboard = open_clipboard(None).unwrap();
        assert_eq!(clipboard.enum_clipboard_formats(0), Ok(CF_BITMAP));
        assert_eq!(clipboard.enum_clipboard_formats(CF_BITMAP), Ok(CF_DSPBITMAP));
        assert_eq!(clipboard.enum_clipboard_formats(CF_DSPBITMAP), Ok(0));
        assert_eq!(clipboard.get_clipboard_bitmap(user, gdi, &mut []), Err(ENOSPC));
        let storage = unsafe { &mut *core::ptr::addr_of_mut!(CLIPBOARD_BITMAP_RECEIVED) };
        let eager = clipboard.get_clipboard_bitmap(user, gdi, storage).unwrap();
        assert_ne!(eager, bitmap);
        assert_eq!(gdi.bitmap_dimensions(eager), Ok((17, 3)));
        let storage = unsafe { &mut *core::ptr::addr_of_mut!(CLIPBOARD_DISPLAY_BITMAP_RECEIVED) };
        let display = clipboard.get_clipboard_bitmap_format(user, CF_DSPBITMAP, gdi, storage).unwrap();
        clipboard.close_clipboard(user).unwrap();
        write_all(announce, &[1]).unwrap();
        assert_eq!(read(receive, &mut [0]), Ok(1));

        let mut clipboard = open_clipboard(None).unwrap();
        let storage = unsafe { &mut *core::ptr::addr_of_mut!(CLIPBOARD_BITMAP_RECEIVED_LATE) };
        let rendered = clipboard.get_clipboard_bitmap(user, gdi, storage).unwrap();
        assert_ne!(eager, rendered);
        let storage = unsafe { &mut *core::ptr::addr_of_mut!(CLIPBOARD_DISPLAY_BITMAP_RECEIVED_LATE) };
        let display_rendered = clipboard.get_clipboard_bitmap_format(user, CF_DSPBITMAP, gdi, storage).unwrap();
        clipboard.close_clipboard(user).unwrap();
        let mut bytes = [0; 12];
        for (bitmap, expected) in [(eager, CLIPBOARD_BITMAP_BITS), (rendered, CLIPBOARD_RENDERED_BITS),
            (display, CLIPBOARD_DISPLAY_BITMAP_BITS), (display_rendered, CLIPBOARD_DISPLAY_RENDERED_BITS)] {
            assert_eq!(gdi.get_bitmap_bits(bitmap, &mut bytes), Ok(12));
            assert_eq!(bytes, expected);
            gdi.delete_packed_bitmap(bitmap).unwrap();
        }
        dcpu32_user::exit(0);
    }
    close(announce).unwrap();
    close(receive).unwrap();
    assert_eq!(read(report, &mut [0]), Ok(1));
    close(report).unwrap();
    let mut clipboard = open_clipboard(Some((user, window))).unwrap();
    clipboard.defer_clipboard_data(CF_BITMAP).unwrap();
    clipboard.defer_clipboard_data(CF_DSPBITMAP).unwrap();
    clipboard.close_clipboard(user).unwrap();
    let incoming = SentMessageSource::open(user).unwrap();
    write_all(resume, &[1]).unwrap();
    close(resume).unwrap();
    for _ in 0..2 {
        assert_eq!(poll(&mut [PollFd::new(incoming.fd(), POLLIN)], -1), Ok(1));
        assert!(incoming.dispatch(user).unwrap());
    }
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    let mut clipboard = open_clipboard(Some((user, window))).unwrap();
    clipboard.set_clipboard_data(CF_BITMAP, &[0; 40]).unwrap();
    let storage = unsafe { &mut *core::ptr::addr_of_mut!(CLIPBOARD_BITMAP_RECEIVED) };
    assert_eq!(clipboard.get_clipboard_bitmap(user, gdi, storage), Err(EINVAL));
    clipboard.close_clipboard(user).unwrap();
    user.destroy_window(window).unwrap();
    write_all(1, b"USER clipboard bitmap verified\n").unwrap();
}

#[inline(never)]
fn verify_clipboard_metafile(user: &mut User, gdi: &mut Gdi<'static>) {
    use dcpu32_gdi::{Error, MapMode};
    use dcpu32_programs::user_files::{
        open_clipboard, set_rendered_clipboard_metafile, MetafilePicture, CF_DSPMETAFILEPICT, CF_METAFILEPICT,
    };
    use dcpu32_user::{EBADF, ENOSPC};
    use dcpu32_win_user::WM_RENDERFORMAT;

    let class = user.register_class(b"ClipboardMetafileProbe", Class { procedure: |user, message| {
        if message.id != WM_RENDERFORMAT {
            return user.def_window_proc(message);
        }
        assert_eq!(message.wparam, CF_DSPMETAFILEPICT);
        // The renderer arena is used only by the clipboard probe procedures.
        let renderer = unsafe { &mut *core::ptr::addr_of_mut!(CLIPBOARD_RENDER_GDI) };
        let source = unsafe { &mut *core::ptr::addr_of_mut!(CLIPBOARD_METAFILE_RENDER) };
        let metafile = renderer.get_metafile(source, CLIPBOARD_OEM_METAFILE.len()).unwrap();
        let picture = MetafilePicture { mapping_mode: MapMode::Isotropic, x_extent: 0, y_extent: 0, metafile };
        let buffer = set_rendered_clipboard_metafile(user, message, renderer, picture, &mut [0; 144]).unwrap();
        assert_eq!(&*buffer, CLIPBOARD_OEM_METAFILE.as_slice());
        assert_eq!(renderer.metafile_bytes(metafile), Err(Error::InvalidHandle));
        0
    } }).unwrap();
    let window = user.create_window(WindowSpec {
        class, parent: None, rect: Rect::new(0, 0, 8, 8), title: b"", visible: false,
    }).unwrap();
    let source = unsafe { &mut *core::ptr::addr_of_mut!(CLIPBOARD_METAFILE_SOURCE) };
    let source_address = source.as_ptr();
    let point = Point::new(1, 2);
    let recording = gdi.create_metafile(source).unwrap();
    user.draw_system_frame(gdi, recording, Rect::new(0, 0, 4, 4), dcpu32_win_user::rects::SystemFrameStyle::Tracking).unwrap();
    user.draw_system_frame(gdi, recording, Rect::new(2, 1, 3, 2), dcpu32_win_user::rects::SystemFrameStyle::Tracking).unwrap();
    gdi.set_pixel(recording, point, ColorRef::WHITE).unwrap();
    let metafile = gdi.close_metafile(recording).unwrap();
    let picture = MetafilePicture { mapping_mode: MapMode::Anisotropic, x_extent: -75_000, y_extent: 90_000, metafile };
    let mut clipboard = open_clipboard(Some((user, window))).unwrap();
    clipboard.empty_clipboard(user).unwrap();
    assert_eq!(clipboard.set_clipboard_metafile(CF_METAFILEPICT, gdi, picture, &mut []), Err(ENOSPC));
    let alias = open_clipboard(Some((user, window))).unwrap();
    alias.close_clipboard(user).unwrap();
    let mut scratch = [0; 400];
    assert_eq!(clipboard.set_clipboard_metafile(CF_METAFILEPICT, gdi, picture, &mut scratch), Err(EBADF));
    assert!(gdi.metafile_bytes(metafile).is_ok());
    drop(clipboard);

    let mut clipboard = open_clipboard(Some((user, window))).unwrap();
    let buffer = clipboard.set_clipboard_metafile(CF_METAFILEPICT, gdi, picture, &mut scratch).unwrap();
    assert_eq!(buffer.as_ptr(), source_address);
    assert_eq!(gdi.metafile_bytes(metafile), Err(Error::InvalidHandle));
    clipboard.defer_clipboard_data(CF_DSPMETAFILEPICT).unwrap();
    clipboard.close_clipboard(user).unwrap();

    let child = fork().unwrap();
    if child == 0 {
        let mut clipboard = open_clipboard(None).unwrap();
        assert_eq!(clipboard.get_clipboard_metafile(user, CF_METAFILEPICT, gdi, &mut []), Err(ENOSPC));
        let storage = unsafe { &mut *core::ptr::addr_of_mut!(CLIPBOARD_METAFILE_RECEIVED) };
        let received = clipboard.get_clipboard_metafile(user, CF_METAFILEPICT, gdi, storage).unwrap();
        assert_ne!(received.metafile, picture.metafile);
        assert_eq!(MetafilePicture { metafile: picture.metafile, ..received }, picture);
        let storage = unsafe { &mut *core::ptr::addr_of_mut!(CLIPBOARD_METAFILE_RECEIVED_LATE) };
        let display = clipboard.get_clipboard_metafile(user, CF_DSPMETAFILEPICT, gdi, storage).unwrap();
        assert_eq!((display.mapping_mode, display.x_extent, display.y_extent), (MapMode::Isotropic, 0, 0));
        clipboard.close_clipboard(user).unwrap();

        assert_eq!(gdi.metafile_bytes(display.metafile), Ok(CLIPBOARD_OEM_METAFILE.as_slice()));
        let pixels = unsafe { &mut *core::ptr::addr_of_mut!(CLIPBOARD_METAFILE_PIXELS) };
        let bitmap = gdi.create_bitmap(4, 4, pixels).unwrap();
        let dc = gdi.create_compatible_dc().unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        assert_eq!(gdi.get_pixel(dc, point), Ok(ColorRef::BLACK));
        gdi.play_metafile(dc, received.metafile).unwrap();
        assert_eq!(gdi.get_pixel(dc, Point::new(2, 1)), Ok(ColorRef::BLACK));
        assert_eq!(gdi.get_pixel(dc, Point::new(1, 0)), Ok(ColorRef::WHITE));
        assert_eq!(gdi.get_pixel(dc, Point::new(0, 0)), Ok(ColorRef::BLACK));
        assert_eq!(gdi.get_pixel(dc, point), Ok(ColorRef::WHITE));
        gdi.delete_dc(dc).unwrap();
        gdi.delete_object(dcpu32_gdi::Object::Bitmap(bitmap)).unwrap();
        gdi.delete_metafile(received.metafile).unwrap();
        gdi.delete_metafile(display.metafile).unwrap();
        dcpu32_user::exit(0);
    }
    let incoming = SentMessageSource::open(user).unwrap();
    assert_eq!(poll(&mut [PollFd::new(incoming.fd(), POLLIN)], -1), Ok(1));
    assert!(incoming.dispatch(user).unwrap());
    assert_eq!(waitpid(child, 0), Ok((child, 0)));

    let mut clipboard = open_clipboard(Some((user, window))).unwrap();
    clipboard.set_clipboard_data(CF_METAFILEPICT, b"D32M\x01\0\0\0\0\0\0\0\0\0\0\0?").unwrap();
    let storage = unsafe { &mut *core::ptr::addr_of_mut!(CLIPBOARD_METAFILE_RECEIVED) };
    assert_eq!(clipboard.get_clipboard_metafile(user, CF_METAFILEPICT, gdi, storage), Err(EINVAL));
    clipboard.close_clipboard(user).unwrap();
    user.destroy_window(window).unwrap();
    write_all(1, b"USER clipboard metafile verified\n").unwrap();
}

#[inline(never)]
fn verify_clipboard_owner_display(user: &mut User, gdi: &mut Gdi<'static>) {
    use dcpu32_programs::user_files::{
        clipboard_display_name, open_clipboard, paint_clipboard_display, resize_clipboard_display,
        scroll_clipboard_display, set_clipboard_display_name, set_rendered_clipboard_data,
        submit_clipboard_paint, CF_OWNERDISPLAY,
    };
    use dcpu32_user::{
        ninep::{USER_CALL_BYTES, USER_CLIPBOARD_NAME_MAX, USER_CLIPBOARD_SCROLL_BYTES, USER_SEND_PATH},
        pipe, write, ENOENT, EPERM, O_RDONLY, O_RDWR,
    };
    use dcpu32_win_user::{
        Error, ScrollOrientation, SB_LINEDOWN, SB_THUMBPOSITION, SB_THUMBTRACK,
        WM_ASKCBFORMATNAME, WM_HSCROLLCLIPBOARD, WM_PAINTCLIPBOARD, WM_RENDERFORMAT,
        WM_SIZECLIPBOARD, WM_VSCROLLCLIPBOARD,
    };
    const BOUNDS: Rect = Rect::new(-65_537, -96, 81_920, 120_019);
    const CLOSED: Rect = Rect::new(0, 0, 0, 0);
    const DAMAGE: Rect = Rect::new(1, 1, 6, 6);
    const NAME: &[u8] = b"OEM \xe1 Clip";

    let class = user.register_class(b"ClipboardScrollProbe", Class { procedure: |user, message| {
        match message.id {
            WM_RENDERFORMAT => {
                assert_eq!((message.wparam, message.lparam), (CF_OWNERDISPLAY, 0));
                let window = message.window.unwrap();
                let count = user.window_data(window).unwrap();
                user.set_window_data(window, count + 1).unwrap();
                if count == 0 {
                    assert_eq!(set_rendered_clipboard_data(user, message, b"invalid"), Err(EINVAL));
                    set_rendered_clipboard_data(user, message, &[]).unwrap();
                }
                73
            }
            WM_HSCROLLCLIPBOARD | WM_VSCROLLCLIPBOARD => {
                assert_eq!(Ok(message.wparam), user.window_data(message.window.unwrap()));
                if message.id == WM_HSCROLLCLIPBOARD {
                    assert_eq!(message.lparam, SB_LINEDOWN as i32);
                    21
                } else {
                    assert_eq!(message.lparam as u32, 0xc123_0004);
                    -37
                }
            }
            WM_SIZECLIPBOARD => {
                assert_eq!(Ok(message.wparam), user.window_data(message.window.unwrap()));
                assert_eq!(message.lparam, 0);
                match message.clipboard_rect {
                    Some(bounds) if bounds == BOUNDS => 11,
                    Some(bounds) if bounds == CLOSED => 12,
                    _ => panic!("unexpected clipboard rectangle"),
                }
            }
            WM_ASKCBFORMATNAME => {
                assert_eq!(message.lparam, 0);
                let capacity = message.wparam as usize;
                assert!(capacity <= USER_CLIPBOARD_NAME_MAX);
                if capacity == 7 {
                    return user.def_window_proc(message);
                }
                let copied = capacity.saturating_sub(1).min(NAME.len());
                assert_eq!(set_clipboard_display_name(user, NAME), Ok(copied));
                if capacity == 12 {
                    let mut nested = [0xff; 2];
                    assert_eq!(clipboard_display_name(user, WindowHandle::DESKTOP, &mut nested), Ok(1));
                    assert_eq!(&nested, b"O\0");
                }
                if capacity == 5 {
                    assert!(user.reply_message(0).unwrap());
                    assert_eq!(set_clipboard_display_name(user, b"late"), Err(Error::InvalidParameter));
                }
                0
            }
            WM_PAINTCLIPBOARD => {
                assert_eq!(Ok(message.wparam), user.window_data(message.window.unwrap()));
                assert_eq!(message.clipboard_rect, Some(DAMAGE));
                assert_eq!(message.lparam, 0);
                // This arena and recording storage are reserved for these clipboard probes.
                let renderer = unsafe { &mut *core::ptr::addr_of_mut!(CLIPBOARD_RENDER_GDI) };
                let storage = unsafe { &mut *core::ptr::addr_of_mut!(CLIPBOARD_PAINT_METAFILE) };
                let recorder = renderer.create_metafile(storage).unwrap();
                renderer.select_clip_rgn(recorder, None).unwrap();
                for _ in 0..400 {
                    renderer.set_pixel(recorder, Point::new(8, 8), ColorRef::WHITE).unwrap();
                }
                renderer.pat_blt(recorder, Rect::new(0, 0, 10, 10), Rop3::DSTINVERT).unwrap();
                let drawing = renderer.close_metafile(recorder).unwrap();
                assert!(renderer.metafile_bytes(drawing).unwrap().len() > 4096);
                submit_clipboard_paint(user, renderer, drawing).unwrap();
                renderer.delete_metafile(drawing).unwrap();
                assert!(user.reply_message(0).unwrap());
                0
            }
            _ => user.def_window_proc(message),
        }
    } }).unwrap();
    let window = user.create_window(WindowSpec {
        class, parent: None, rect: Rect::new(0, 0, 8, 8), title: b"", visible: false,
    }).unwrap();
    let owner = user.session_window(window).unwrap();
    let desktop = WindowHandle::DESKTOP;
    assert_eq!(set_clipboard_display_name(user, NAME), Err(Error::InvalidParameter));
    let mut missing = [0xff; 5];
    assert_eq!(clipboard_display_name(user, desktop, &mut missing), Err(Error::WindowSession(ENOENT)));
    assert_eq!(missing, [0xff; 5]);
    assert_eq!(scroll_clipboard_display(user, desktop, ScrollOrientation::Horizontal, SB_LINEDOWN, 0),
        Err(Error::WindowSession(ENOENT)));
    let mut clipboard = open_clipboard(Some((user, window))).unwrap();
    assert_eq!(clipboard.set_clipboard_owner_display(), Err(EPERM));
    clipboard.empty_clipboard(user).unwrap();
    assert_eq!(clipboard.defer_clipboard_data(CF_OWNERDISPLAY), Err(EINVAL));
    assert_eq!(clipboard.set_clipboard_data(CF_OWNERDISPLAY, b"invalid"), Err(EINVAL));
    clipboard.set_clipboard_owner_display().unwrap();
    clipboard.set_clipboard_data(1, b"retained").unwrap();
    clipboard.close_clipboard(user).unwrap();

    let mut clipboard = open_clipboard(None).unwrap();
    let mut marker = [0xff];
    for expected in [1, 2] {
        assert_eq!(clipboard.get_clipboard_data(user, CF_OWNERDISPLAY, &mut marker), Ok(0));
        assert_eq!(marker, [0xff]);
        assert_eq!(user.window_data(window), Ok(expected));
    }
    assert_eq!(clipboard.enum_clipboard_formats(0), Ok(CF_OWNERDISPLAY));
    clipboard.close_clipboard(user).unwrap();

    let viewer_id = user.session_window(desktop).unwrap().id;
    user.set_window_data(window, viewer_id).unwrap();
    assert_eq!(resize_clipboard_display(user, desktop, BOUNDS), Ok(11));
    assert_eq!(clipboard_display_name(user, desktop, &mut []), Ok(0));
    let mut default_name = [0xff; 7];
    assert_eq!(clipboard_display_name(user, desktop, &mut default_name), Ok(0));
    assert_eq!(default_name, [0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]);
    let mut large = [0xff; USER_CLIPBOARD_NAME_MAX + 1];
    assert_eq!(clipboard_display_name(user, desktop, &mut large), Ok(NAME.len()));
    assert_eq!(&large[..NAME.len()], NAME);
    assert_eq!(large[NAME.len()], 0);
    assert!(large[NAME.len() + 1..].iter().all(|&byte| byte == 0xff));
    assert_eq!(scroll_clipboard_display(user, desktop, ScrollOrientation::Horizontal, SB_LINEDOWN, 0xabcd), Ok(21));
    assert_eq!(scroll_clipboard_display(user, desktop, ScrollOrientation::Vertical, SB_THUMBTRACK, 0),
        Err(Error::WindowSession(EINVAL)));

    let (listen, report) = pipe().unwrap();
    let child = fork().unwrap();
    if child == 0 {
        close(listen).unwrap();
        let viewer = user.session_window(desktop).unwrap();
        assert_ne!(viewer.id, viewer_id);
        write_all(report, &viewer.id.to_le_bytes()).unwrap();
        close(report).unwrap();
        let mut clipboard = open_clipboard(Some((user, desktop))).unwrap();
        assert_eq!(clipboard.set_clipboard_owner_display(), Err(EPERM));
        assert_eq!(clipboard.get_clipboard_data(user, CF_OWNERDISPLAY, &mut []), Ok(0));
        clipboard.close_clipboard(user).unwrap();

        let fd = open(USER_SEND_PATH, O_RDWR).unwrap();
        let mut forged = [0; USER_CLIPBOARD_SCROLL_BYTES];
        for (field, value) in forged.chunks_exact_mut(4).zip([owner.id, WM_VSCROLLCLIPBOARD, SB_LINEDOWN]) {
            field.copy_from_slice(&value.to_le_bytes());
        }
        assert_eq!(write(fd, &forged), Err(EPERM));
        forged[..4].copy_from_slice(&viewer.id.to_le_bytes());
        forged[4..8].copy_from_slice(&WM_SIZECLIPBOARD.to_le_bytes());
        forged[8..].fill(0);
        assert_eq!(write(fd, &forged), Err(EINVAL));
        close(fd).unwrap();

        assert_eq!(resize_clipboard_display(user, desktop, BOUNDS), Ok(11));
        assert_eq!(scroll_clipboard_display(user, desktop, ScrollOrientation::Vertical, SB_THUMBPOSITION, 0xc123), Ok(-37));
        assert_eq!(scroll_clipboard_display(user, desktop, ScrollOrientation::Horizontal, SB_LINEDOWN, 0xabcd), Ok(21));
        assert_eq!(resize_clipboard_display(user, desktop, CLOSED), Ok(12));
        let mut name = [0xff; 12];
        assert_eq!(clipboard_display_name(user, desktop, &mut name), Ok(NAME.len()));
        assert_eq!(&name[..NAME.len()], NAME);
        assert_eq!(&name[NAME.len()..], &[0, 0xff]);
        let mut short = [0xff; 5];
        assert_eq!(clipboard_display_name(user, desktop, &mut short), Ok(4));
        assert_eq!(&short, b"OEM \0");

        // This fork owns a private copy of the demo framebuffer.
        let pixels = unsafe { &mut *core::ptr::addr_of_mut!(PIXELS) };
        let target = gdi.create_bitmap(WIDTH as u32, HEIGHT as u32, pixels).unwrap();
        let request = DeviceRequest::from_driver_name(b"DISPLAY").unwrap();
        let display = gdi.open_device_context(request, DeviceTarget::Bitmap(target), |_| Ok::<(), ()>(())).unwrap();
        let white = Point::new(1, 1);
        let black = Point::new(3, 3);
        let outside = Point::new(8, 8);
        gdi.set_pixel(display, white, ColorRef::WHITE).unwrap();
        user.validate_rect(desktop, None).unwrap();
        user.invalidate_rect(desktop, Some(DAMAGE), false).unwrap();
        let paint = user.begin_paint_dc(desktop, gdi, display).unwrap();
        assert_eq!(paint.rect, DAMAGE);
        let output = unsafe { &mut *core::ptr::addr_of_mut!(CLIPBOARD_PAINT_REPLY) };
        paint_clipboard_display(user, &paint, gdi, output, &mut []).unwrap();
        user.end_paint(&paint, gdi).unwrap();
        assert_eq!(gdi.get_pixel(display, white), Ok(ColorRef::BLACK));
        assert_eq!(gdi.get_pixel(display, black), Ok(ColorRef::WHITE));
        assert_eq!(gdi.get_pixel(display, outside), Ok(ColorRef::BLACK));
        assert_eq!(paint_clipboard_display(user, &paint, gdi, output, &mut []), Err(Error::InvalidParameter));
        dcpu32_user::exit(0);
    }
    close(report).unwrap();
    let mut viewer = [0; 4];
    assert_eq!(read(listen, &mut viewer), Ok(4));
    close(listen).unwrap();
    user.set_window_data(window, 2).unwrap();
    let incoming = SentMessageSource::open(user).unwrap();
    assert_eq!(poll(&mut [PollFd::new(incoming.fd(), POLLIN)], -1), Ok(1));
    assert!(incoming.dispatch(user).unwrap());
    assert_eq!(user.window_data(window), Ok(3));
    user.set_window_data(window, u32::from_le_bytes(viewer)).unwrap();
    let short_receiver = open(USER_SEND_PATH, O_RDONLY).unwrap();
    assert_eq!(poll(&mut [PollFd::new(short_receiver, POLLIN)], -1), Ok(1));
    assert_eq!(read(short_receiver, &mut [0; USER_CALL_BYTES]), Err(EINVAL));
    close(short_receiver).unwrap();
    for _ in 0..7 {
        assert_eq!(poll(&mut [PollFd::new(incoming.fd(), POLLIN)], -1), Ok(1));
        assert!(incoming.dispatch(user).unwrap());
    }
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    user.destroy_window(window).unwrap();
    assert_eq!(scroll_clipboard_display(user, desktop, ScrollOrientation::Horizontal, SB_LINEDOWN, 0),
        Err(Error::WindowSession(ENOENT)));
    let mut clipboard = open_clipboard(None).unwrap();
    assert_eq!(clipboard.get_clipboard_data(user, CF_OWNERDISPLAY, &mut []), Err(ENOENT));
    let mut retained = [0; 8];
    assert_eq!(clipboard.get_clipboard_data(user, 1, &mut retained), Ok(retained.len()));
    assert_eq!(&retained, b"retained");
    clipboard.close_clipboard(user).unwrap();
    write_all(1, b"USER clipboard owner display verified\n").unwrap();
}

#[inline(never)]
fn verify_clipboard_rendering(user: &mut User) {
    use dcpu32_programs::user_files::{
        count_clipboard_formats, get_clipboard_owner, open_clipboard, send_window_message, set_clipboard_viewer,
        set_rendered_clipboard_data,
    };
    use dcpu32_user::{getppid, ninep::{ClipboardCommand, ClipboardOwner, CLIPBOARD_NATIVE_PATH}, pipe, write, EBUSY, ENOENT, EPERM, O_RDWR};
    use dcpu32_win_user::{Error, SessionWindow, WM_DRAWCLIPBOARD, WM_RENDERALLFORMATS, WM_RENDERFORMAT};

    static PAYLOAD: [u8; 6001] = [0x53; 6001];
    const RELEASE_ACK: u32 = 0x479;
    let class = user.register_class(b"ClipboardRenderProbe", Class { procedure: |user, message| {
        if message.id == RELEASE_ACK {
            user.set_window_data(message.window.unwrap(), 1).unwrap();
            return 313;
        }
        if message.id == WM_DRAWCLIPBOARD && message.wparam == 0 {
            assert_eq!(get_clipboard_owner(), Ok(None));
            assert_eq!(count_clipboard_formats(), Ok(4));
            let witness = SessionWindow {
                process: getppid().unwrap() as u32, id: user.window_data(message.window.unwrap()).unwrap(),
            };
            assert_eq!(send_window_message(user, witness, RELEASE_ACK, 0, 0), Ok(313));
            return 0;
        }
        if message.id == WM_RENDERALLFORMATS {
            let window = message.window.unwrap();
            assert_eq!((message.wparam, message.lparam), (0, 0));
            assert_eq!(user.destroy_window(window), Err(Error::InvalidWindow));
            let identity = user.session_window(window).unwrap();
            let mut clipboard = open_clipboard(Some((user, window))).unwrap();
            assert_eq!(get_clipboard_owner(), Ok(Some(ClipboardOwner { process: identity.process, window: identity.id })));
            clipboard.set_clipboard_data(2, b"saved").unwrap();
            clipboard.close_clipboard(user).unwrap();
            return 0;
        }
        if message.id != WM_RENDERFORMAT {
            return user.def_window_proc(message);
        }
        assert_eq!(message.lparam, 0);
        assert!(matches!(open_clipboard(None), Err(EBUSY)));
        let window = message.window.unwrap();
        if message.wparam == 4 {
            set_rendered_clipboard_data(user, message, &[]).unwrap();
            return 0;
        }
        assert_eq!(message.wparam, 1);
        let count = user.window_data(window).unwrap();
        user.set_window_data(window, count + 1).unwrap();
        if count == 0 {
            let owner = user.session_window(window).unwrap();
            let fd = open(CLIPBOARD_NATIVE_PATH, O_RDWR).unwrap();
            let mut request = [0; 13];
            request[0] = ClipboardCommand::Render as u8;
            request[1..5].copy_from_slice(&owner.id.to_le_bytes());
            request[5..9].copy_from_slice(&2u32.to_le_bytes());
            request[9..].copy_from_slice(&2u32.to_le_bytes());
            assert_eq!(write(fd, &request), Err(EPERM));
            request[5..9].copy_from_slice(&1u32.to_le_bytes());
            assert_eq!(write(fd, &request), Ok(request.len()));
            assert_eq!(write(fd, b"x"), Ok(1));
            close(fd).unwrap();
        } else {
            set_rendered_clipboard_data(user, message, &PAYLOAD).unwrap();
            assert_eq!(set_rendered_clipboard_data(user, message, b"overwrite"), Err(EBUSY));
        }
        0
    } }).unwrap();
    let window = user.create_window(WindowSpec {
        class, parent: None, rect: Rect::new(0, 0, 8, 8), title: b"", visible: false,
    }).unwrap();
    let identity = user.session_window(window).unwrap();
    let owner = Some(ClipboardOwner { process: identity.process, window: identity.id });
    let mut clipboard = open_clipboard(Some((user, window))).unwrap();
    clipboard.empty_clipboard(user).unwrap();
    clipboard.defer_clipboard_data(1).unwrap();
    clipboard.defer_clipboard_data(2).unwrap();
    clipboard.set_clipboard_data(3, b"keep").unwrap();
    clipboard.defer_clipboard_data(4).unwrap();
    clipboard.defer_clipboard_data(5).unwrap();
    assert_eq!(clipboard.get_clipboard_data(user, 4, &mut []), Ok(0));
    clipboard.close_clipboard(user).unwrap();
    assert_eq!(count_clipboard_formats(), Ok(5));

    let witness = user.create_window(WindowSpec {
        class, parent: None, rect: Rect::new(0, 0, 8, 8), title: b"", visible: false,
    }).unwrap();
    let witness_id = user.session_window(witness).unwrap().id;
    let (report, announce) = pipe().unwrap();
    let child = fork().unwrap();
    if child == 0 {
        close(report).unwrap();
        let mut reader = open_clipboard(None).unwrap();
        assert_eq!(reader.defer_clipboard_data(5), Err(EPERM));
        assert_eq!(reader.enum_clipboard_formats(0), Ok(1));
        assert_eq!(reader.enum_clipboard_formats(1), Ok(2));
        let mut bytes = [0; 6001];
        assert_eq!(reader.get_clipboard_data(user, 1, &mut bytes), Err(ENOENT));
        assert_eq!(reader.get_clipboard_data(user, 1, &mut bytes[..1]), Ok(PAYLOAD.len()));
        assert_eq!(bytes[0], 0);
        assert_eq!(reader.get_clipboard_data(user, 1, &mut bytes), Ok(PAYLOAD.len()));
        assert!(bytes == PAYLOAD);
        assert_eq!(reader.get_clipboard_data(user, 3, &mut bytes), Ok(4));
        assert_eq!(&bytes[..4], b"keep");
        assert_eq!(get_clipboard_owner(), Ok(owner));
        reader.close_clipboard(user).unwrap();
        let viewer = user.create_window(WindowSpec {
            class, parent: None, rect: Rect::new(0, 0, 8, 8), title: b"", visible: false,
        }).unwrap();
        user.set_window_data(viewer, witness_id).unwrap();
        assert_eq!(set_clipboard_viewer(user, viewer), Ok(None));
        let incoming = SentMessageSource::open(user).unwrap();
        write_all(announce, &[1]).unwrap();
        close(announce).unwrap();
        let mut fds = [PollFd::new(incoming.fd(), POLLIN)];
        for _ in 0..2 {
            assert_eq!(poll(&mut fds, -1), Ok(1));
            assert!(incoming.dispatch(user).unwrap());
        }
        receive_session_messages(user).unwrap();
        let filter = MessageFilter { window: Some(viewer), range: Some((WM_DRAWCLIPBOARD, WM_DRAWCLIPBOARD)) };
        assert!(user.peek_message(filter, true).is_none());
        user.destroy_window(viewer).unwrap();
        dcpu32_user::exit(0);
    }
    close(announce).unwrap();
    let incoming = SentMessageSource::open(user).unwrap();
    let mut fds = [PollFd::new(incoming.fd(), POLLIN)];
    for _ in 0..2 {
        assert_eq!(poll(&mut fds, -1), Ok(1));
        assert!(incoming.dispatch(user).unwrap());
    }
    assert_eq!(read(report, &mut [0]), Ok(1));
    close(report).unwrap();
    assert_eq!(user.window_data(window), Ok(2));
    user.destroy_window(window).unwrap();
    assert_eq!(user.window_data(witness), Ok(1));
    assert_eq!(get_clipboard_owner(), Ok(None));
    assert_eq!(count_clipboard_formats(), Ok(4));
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    user.destroy_window(witness).unwrap();
    let mut reader = open_clipboard(None).unwrap();
    assert_eq!(reader.get_clipboard_data(user, 5, &mut []), Err(ENOENT));
    let mut saved = [0; 5];
    assert_eq!(reader.get_clipboard_data(user, 2, &mut saved), Ok(5));
    assert_eq!(&saved, b"saved");
    assert_eq!(reader.get_clipboard_data(user, 1, &mut []), Ok(PAYLOAD.len()));
    reader.close_clipboard(user).unwrap();
    write_all(1, b"USER clipboard rendering verified\n").unwrap();
}

#[inline(never)]
fn verify_clipboard_window_lifecycle(user: &mut User, class: ClassHandle) {
    use dcpu32_programs::user_files::{count_clipboard_formats, get_clipboard_owner, open_clipboard};
    use dcpu32_user::{ninep::{ClipboardOwner, CLIPBOARD_PATH}, write, ENOENT, O_RDWR};

    let window = user.create_window(WindowSpec {
        class,
        parent: None,
        rect: Rect::new(0, 0, 8, 8),
        title: b"",
        visible: false,
    }).unwrap();
    let identity = user.session_window(window).unwrap();
    let mut clipboard = open_clipboard(Some((user, window))).unwrap();
    clipboard.empty_clipboard(user).unwrap();
    clipboard.set_clipboard_data(1, b"x\0").unwrap();
    assert_eq!(get_clipboard_owner(), Ok(Some(ClipboardOwner { process: identity.process, window: identity.id })));
    user.destroy_window(window).unwrap();
    assert_eq!(get_clipboard_owner(), Ok(None));
    assert_eq!(count_clipboard_formats(), Ok(1));
    let mut data = [0; 2];
    assert_eq!(clipboard.get_clipboard_data(user, 1, &mut data), Ok(2));
    assert_eq!(&data, b"x\0");
    clipboard.empty_clipboard(user).unwrap();
    assert_eq!(get_clipboard_owner(), Ok(None));
    clipboard.close_clipboard(user).unwrap();
    let fd = open(CLIPBOARD_PATH, O_RDWR).unwrap();
    let [a, b, c, d] = identity.id.to_le_bytes();
    assert_eq!(write(fd, &[1, a, b, c, d]), Err(ENOENT));
    close(fd).unwrap();
    write_all(1, b"USER clipboard window lifecycle verified\n").unwrap();
}

#[inline(never)]
fn verify_clipboard_exec(user: &mut User) {
    use dcpu32_programs::user_files::{get_clipboard_owner, open_clipboard};
    use dcpu32_user::{dup2, execve, fexecve, ninep::ClipboardOwner, pipe, ENOEXEC, O_CLOEXEC, O_RDONLY, WNOHANG};

    const MALFORMED: &[u8] = b"/tmp/user-malformed";
    const CAT: &[u8] = b"/bin/cat";
    let malformed = open_mode(MALFORMED, O_WRONLY | O_CREAT | O_EXCL, 0o700).unwrap();
    write_all(malformed, b"invalid ELF").unwrap();
    close(malformed).unwrap();

    for via_fd in [false, true] {
        let (input, send) = pipe().unwrap();
        let (receive, output) = pipe().unwrap();
        let child = fork().unwrap();
        if child == 0 {
            dup2(input, 0).unwrap();
            dup2(output, 1).unwrap();
            for fd in [input, send, receive, output] {
                close(fd).unwrap();
            }

            let identity = user.session_window(WindowHandle::DESKTOP).unwrap();
            let mut clipboard = open_clipboard(Some((user, WindowHandle::DESKTOP))).unwrap();
            clipboard.empty_clipboard(user).unwrap();
            clipboard.set_clipboard_data(1, b"exec\0").unwrap();
            if via_fd {
                let fd = open(MALFORMED, O_RDONLY).unwrap();
                assert_eq!(fexecve(fd, &[], &[]), Err(ENOEXEC));
                close(fd).unwrap();
            } else {
                assert_eq!(execve(MALFORMED, &[], &[]), Err(ENOEXEC));
            }
            assert_eq!(get_clipboard_owner(), Ok(Some(ClipboardOwner { process: identity.process, window: identity.id })));
            let mut retained = [0; 5];
            assert_eq!(clipboard.get_clipboard_data(user, 1, &mut retained), Ok(retained.len()));
            assert_eq!(&retained, b"exec\0");

            let result = if via_fd {
                let fd = open(CAT, O_RDONLY | O_CLOEXEC).unwrap();
                fexecve(fd, &[b"cat"], &[])
            } else {
                execve(CAT, &[b"cat"], &[])
            };
            panic!("clipboard demo could not exec cat: {}", result.unwrap_err());
        }

        close(input).unwrap();
        close(output).unwrap();
        write_all(send, b"x").unwrap();
        let mut echo = [0];
        assert_eq!(read(receive, &mut echo), Ok(1));
        assert_eq!(echo, *b"x");
        // Cat waits for more input, so an exit event cannot account for the reset.
        assert_eq!(waitpid(child, WNOHANG), Ok((0, 0)));
        assert_eq!(get_clipboard_owner(), Ok(None));
        let mut clipboard = open_clipboard(None).unwrap();
        let mut retained = [0; 5];
        assert_eq!(clipboard.get_clipboard_data(user, 1, &mut retained), Ok(retained.len()));
        assert_eq!(&retained, b"exec\0");
        clipboard.empty_clipboard(user).unwrap();
        clipboard.close_clipboard(user).unwrap();
        close(send).unwrap();
        close(receive).unwrap();
        assert_eq!(waitpid(child, 0), Ok((child, 0)));
    }
    unlink(MALFORMED).unwrap();
    write_all(1, b"USER clipboard exec lifecycle verified\n").unwrap();
}

#[inline(never)]
fn verify_posted_session_messages(
    user: &mut User,
    class: ClassHandle,
    gdi: &mut Gdi<'_>,
    display: DcHandle,
) {
    use dcpu32_programs::user_files::{post_app_message, post_control_command, post_control_scroll, post_window_message, register_window_message};
    use dcpu32_win_user::{ScrollOrientation, SB_ENDSCROLL, SB_THUMBPOSITION, SB_THUMBTRACK, WM_HSCROLL, WM_VSCROLL};
    use dcpu32_user::{pipe, EAGAIN, ENOENT};
    use dcpu32_user::poll::POLLHUP;
    use dcpu32_win_user::{Error, SessionWindow};

    const DELIVERY_DELAY_MS: i32 = 20;
    let id = register_window_message(b"dcpu32 posted message demo").unwrap();
    let sender = dcpu32_user::getpid().unwrap();
    let (published, announce) = pipe().unwrap();
    let (wait, resume) = pipe().unwrap();
    let child = fork().unwrap();
    if child == 0 {
        close(published).unwrap();
        close(resume).unwrap();
        use dcpu32_win_user::{WM_ERASEBKGND, WM_NCPAINT, WS_BORDER};
        let frame_class = user.register_class(b"Conversion neighbor", Class {
            procedure: |user, message| match message.id {
                WM_NCPAINT | WM_ERASEBKGND => {
                    let window = message.window.unwrap();
                    let count = user.window_data(window).unwrap();
                    let event = if message.id == WM_NCPAINT { 1 } else { 2 };
                    user.set_window_data(window, count * 10 + event).unwrap();
                    if message.id == WM_NCPAINT {
                        user.def_window_proc(message);
                    }
                    1
                }
                _ => user.def_window_proc(message),
            },
        }).unwrap();
        let neighbor = user.create_window_with_frame(WindowSpec {
            class: frame_class, parent: None,
            rect: Rect::new(100, HEIGHT as i32 - 42, 140, HEIGHT as i32 - 35),
            title: b"", visible: true,
        }, WS_BORDER).unwrap();
        let window = user.create_convert_window(class, 0).unwrap();
        assert_eq!(
            user.get_window_rect(window),
            Ok(Rect::new(0, HEIGHT as i32, WIDTH as i32, HEIGHT as i32)),
        );
        user.set_convert_window_height(16).unwrap();
        assert_eq!(
            user.get_window_rect(window),
            Ok(Rect::new(0, HEIGHT as i32 - 16, WIDTH as i32, HEIGHT as i32 + 1)),
        );
        user.set_convert_window_height(40).unwrap();
        user.show_convert_window(window, 4).unwrap();
        assert!(user.is_window_visible(window));
        user.show_window_mode(neighbor, ShowWindowMode::Fullscreen).unwrap();
        assert_eq!(
            user.get_window_rect(neighbor),
            Ok(Rect::new(0, 0, WIDTH as i32, HEIGHT as i32)),
        );
        user.show_window_mode(neighbor, ShowWindowMode::Open).unwrap();
        let client_point = Point::new(4, 4);
        let old_position = user.client_to_screen(window, client_point).unwrap();
        let new_position = Point::new(old_position.x, old_position.y + 8);
        gdi.set_pixel(display, old_position, ColorRef::WHITE).unwrap();
        gdi.set_pixel(display, new_position, ColorRef::BLACK).unwrap();
        user.validate_rect(window, None).unwrap();
        let client = user.get_dc(Some(window), gdi, display).unwrap();
        user.set_convert_window_height_on_display(32, gdi, display).unwrap();
        assert_eq!(user.window_data(neighbor), Ok(12));
        assert_eq!(user.client_to_screen(window, client_point), Ok(new_position));
        assert_eq!(gdi.get_pixel(display, new_position), Ok(ColorRef::WHITE));
        gdi.set_pixel(client, client_point, ColorRef::BLACK).unwrap();
        assert_eq!(gdi.get_pixel(display, new_position), Ok(ColorRef::BLACK));
        assert!(user.release_dc(Some(window), client, gdi).unwrap());
        user.show_convert_window(window, 0).unwrap();
        user.destroy_window(neighbor).unwrap();
        let identity = user.session_window(window).unwrap();
        let capacity = dcpu32_win_user::MAX_MESSAGE_QUEUE as u32;
        let occupied = capacity - user.available_message_slots();
        user.set_message_queue_capacity(occupied + 5).unwrap();
        let messages = SessionMessageSource::open(user).unwrap();
        let mut fds = [PollFd::new(wait, POLLIN), PollFd::new(messages.fd(), POLLIN)];
        assert_eq!(poll(&mut fds, 0), Ok(0));
        write_all(announce, &identity.id.to_le_bytes()).unwrap();
        assert_eq!(poll(&mut fds, -1), Ok(1));
        assert_eq!((fds[0].revents, fds[1].revents), (0, POLLIN));
        assert_eq!(poll(&mut [PollFd::new(messages.fd(), POLLIN)], 0), Ok(1));
        let mut times = [0; 16];
        assert_eq!(read(wait, &mut times), Ok(times.len()));
        let before = u32::from_le_bytes(times[..4].try_into().unwrap());
        let after = u32::from_le_bytes(times[4..8].try_into().unwrap());
        let before_tick = u32::from_le_bytes(times[8..12].try_into().unwrap());
        let after_tick = u32::from_le_bytes(times[12..].try_into().unwrap());
        let verify_message_clock = |time: u32| {
            assert_eq!(time % 55, 0);
            assert!((time / 55).wrapping_sub(before_tick) & 0xffff
                <= after_tick.wrapping_sub(before_tick) & 0xffff);
        };
        let received = refresh_user_clock(user).unwrap();
        assert!(received.wrapping_sub(after) >= DELIVERY_DELAY_MS as u32);

        let filter = MessageFilter::from_oem_bounds(None, id, 0);
        assert_eq!(user.set_message_queue_capacity(occupied + 1), Err(Error::Capacity));
        messages.receive_one(user).unwrap();
        assert_eq!(post_app_message(identity.process, id, 0, 0), Err(EAGAIN));
        let application = MessageFilter::application_messages(filter.range);
        assert!(user.peek_message(application, false).is_none());
        let preview = user.peek_message(filter, false).unwrap();
        assert_eq!(preview.id, id);
        assert_eq!((preview.window, preview.wparam, preview.lparam), (Some(window), 0x8123_4567, i32::MIN));
        assert_eq!(user.get_message_pos(), Point::new(37, 46));
        assert_eq!(user.get_cursor_pos(), Point::new(82, 93));
        assert_eq!(post_app_message(identity.process, id, 0, 0), Err(EAGAIN));
        let preview_time = user.get_message_time();
        verify_message_clock(preview_time);
        assert_eq!(user.peek_message(filter, true), Some(preview));
        assert_eq!(user.get_message_time(), preview_time);
        assert!(user.peek_message(filter, false).is_none());
        assert_eq!(poll(&mut [PollFd::new(messages.fd(), POLLIN)], 0), Ok(1));
        messages.receive_one(user).unwrap();
        let app = user.get_message(application, |_| Ok::<_, u32>(false)).unwrap().unwrap();
        assert_eq!(app.id, id);
        assert_eq!((app.window, app.wparam, app.lparam), (None, 0xfedc_ba98, -7));
        assert_eq!(user.get_message_pos(), Point::new(37, 46));
        verify_message_clock(user.get_message_time());
        assert!(preview.time.wrapping_sub(before) <= after.wrapping_sub(before));
        assert!(app.time.wrapping_sub(before) <= after.wrapping_sub(before));
        assert!(user.peek_message(filter, true).is_none());
        assert!(user.is_window(window));
        for (id, target, wparam, lparam) in [
            (WM_CLOSE, Some(window), 0, 0),
            (WM_CHAR, None, 0x8123_4567, -13),
            (WM_QUIT, None, (-42i32) as u32, i32::MIN),
        ] {
            assert_eq!(poll(&mut [PollFd::new(messages.fd(), POLLIN)], 0), Ok(1));
            messages.receive_one(user).unwrap();
            let filter = MessageFilter::from_oem_bounds(target, id, id);
            let record = user.peek_message_checked(filter, true).unwrap().unwrap();
            assert_eq!((record.id, record.window, record.wparam, record.lparam), (id, target, wparam, lparam));
            assert_eq!(user.get_message_pos(), Point::new(37, 46));
            verify_message_clock(user.get_message_time());
            assert_eq!(user.peek_message_checked(filter, true), Ok(None));
        }
        assert_eq!(poll(&mut [PollFd::new(messages.fd(), POLLIN)], 0), Ok(0));
        user.set_message_queue_capacity(occupied + 1).unwrap();
        user.post_message(Message::application(id, 0, 0)).unwrap();
        assert_eq!(post_app_message(identity.process, id, 1, 0), Err(EAGAIN));
        let local = user.peek_message(application, true).unwrap();
        assert_eq!(local.screen_point, Point::new(81, 92));
        assert_eq!(user.get_cursor_pos(), Point::new(82, 93));
        post_app_message(identity.process, id, 1, 0).unwrap();
        assert_eq!(user.post_message(Message::application(id, 2, 0)), Err(Error::Capacity));
        messages.receive_one(user).unwrap();
        assert_eq!(user.peek_message(application, true).unwrap().wparam, 1);
        user.set_message_queue_capacity(occupied + 11).unwrap();
        let button_state = user.get_key_state(dcpu32_win_user::VK_LBUTTON);
        let vk_f9 = 0x78;
        let key_state = user.get_key_state(vk_f9);
        write_all(announce, b"f").unwrap();
        close(announce).unwrap();
        let mut child_id = [0; 4];
        assert_eq!(read(wait, &mut child_id), Ok(child_id.len()));
        let source = SessionWindow { process: sender, id: u32::from_le_bytes(child_id) };
        close(wait).unwrap();
        user.post_message(Message::application(id, 12, 0)).unwrap();
        post_app_message(identity.process, id, 13, 0).unwrap();
        assert_eq!(post_app_message(identity.process, id, 14, 0), Err(EAGAIN));
        let key = MessageFilter::from_oem_bounds(Some(window), WM_KEYDOWN, WM_KEYDOWN);
        let posted_key = user.peek_message_checked(key, true).unwrap().unwrap();
        assert_eq!((posted_key.window, posted_key.wparam, posted_key.lparam), (Some(window), vk_f9, 0x4043_0002));
        assert_eq!(user.get_key_state(vk_f9), key_state);
        let command = MessageFilter::from_oem_bounds(Some(window), WM_COMMAND, WM_COMMAND);
        let posted_command = user.peek_message_checked(command, true).unwrap().unwrap();
        assert_eq!((posted_command.window, posted_command.wparam, posted_command.lparam),
                   (Some(window), 0x1234, 0));
        assert_eq!(posted_command.session_source_window, None);
        let notification = user.peek_message_checked(command, true).unwrap().unwrap();
        assert_eq!((notification.window, notification.wparam, notification.lparam),
                   (Some(window), 0x8123_4567, i32::MIN));
        assert_eq!(notification.source_window, None);
        assert_eq!(notification.session_source_window, Some(source));
        let scroll = MessageFilter::from_oem_bounds(Some(window), WM_HSCROLL, WM_VSCROLL);
        for (id, request, position, source) in [
            (WM_HSCROLL, SB_THUMBTRACK, i32::MIN, Some(source)),
            (WM_VSCROLL, SB_THUMBPOSITION, i32::MAX, Some(source)),
            (WM_VSCROLL, SB_ENDSCROLL, -70_000, None),
        ] {
            let record = user.peek_message_checked(scroll, true).unwrap().unwrap();
            assert_eq!((record.window, record.id, record.wparam, record.lparam), (Some(window), id, request, position));
            assert_eq!((record.source_window, record.session_source_window), (None, source));
        }
        let pointer = |user: &mut User, id| {
            let filter = MessageFilter::from_oem_bounds(Some(window), id, id);
            let record = user.peek_message_checked(filter, true).unwrap().unwrap();
            assert_eq!(user.get_message_pos(), Point::new(89, 96));
            record
        };
        let client = pointer(user, WM_MOUSEMOVE);
        assert_eq!((client.window, client.lparam, client.client_point),
                   (Some(window), 0x0005_fffd, Point::new(-3, 5)));
        assert_eq!(Ok(client.screen_point), user.client_to_screen(window, client.client_point));
        assert!(client.modifiers.shift && client.modifiers.control);
        let nonclient = pointer(user, WM_NCLBUTTONDOWN);
        assert_eq!((nonclient.window, nonclient.wparam, nonclient.screen_point),
                   (Some(window), HTCAPTION as u32, Point::new(11, -7)));
        assert_eq!(user.get_key_state(dcpu32_win_user::VK_LBUTTON), button_state);
        assert_eq!(user.get_cursor_pos(), Point::new(91, 97));
        for expected in [11, 12] {
            assert_eq!(user.peek_message(application, true).unwrap().wparam, expected);
        }
        messages.receive(user).unwrap();
        assert_eq!(user.peek_message(application, true).unwrap().wparam, 13);

        user.terminate_task_windows().unwrap();
        assert_eq!(user.find_class(b"Conversion neighbor"), None);
        assert_eq!(user.find_class(b"Panel"), None);
        let destroyed = MessageFilter::from_oem_bounds(Some(window), id, 0);
        assert_eq!(user.validate_message_filter(destroyed), Err(Error::InvalidWindow));
        assert_eq!(user.get_message_checked(destroyed, |_| -> Result<bool, Error> { unreachable!() }), Err(Error::InvalidWindow));
        let mut expired = [PollFd::new(messages.fd(), POLLIN)];
        assert_eq!(poll(&mut expired, 0), Ok(1));
        assert_eq!(expired[0].revents, POLLHUP);
        let last_read = (user.get_message_time(), user.get_message_pos());
        user.post_quit_message(-12);
        let quit = user.get_message_checked::<Error>(application, |_| unreachable!()).unwrap().unwrap();
        assert_eq!((quit.id, quit.wparam as i32), (WM_QUIT, -12));
        user.post_quit_message(88);
        assert_eq!(user.peek_message_checked(application, true), Ok(Some(quit)));
        assert_eq!((user.get_message_time(), user.get_message_pos()), last_read);
        dcpu32_user::exit(0);
    }

    close(announce).unwrap();
    close(wait).unwrap();
    let mut window = [0; 4];
    assert_eq!(read(published, &mut window), Ok(4));
    let target = SessionWindow { process: child as u32, id: u32::from_le_bytes(window) };
    let parent = user.session_window(WindowHandle::DESKTOP).unwrap().process;
    assert_eq!(post_window_message(SessionWindow { process: parent, ..target }, id, 0, 0), Err(ENOENT));
    assert_eq!(post_window_message(target, WM_COMMAND, 0x10001, 0x1234), Err(EINVAL));
    // Let the receiver enter its indefinite wait before either post.
    write_all(1, b"USER session reader waiting\n").unwrap();
    assert_eq!(poll(&mut [], DELIVERY_DELAY_MS), Ok(0));
    let pointer = dcpu32_programs::user_files::pointer_session();
    let previous_pointer = (pointer.positions)().unwrap().current;
    let publish_pointer = |point: Point| {
        let fd = open(dcpu32_user::ninep::USER_POINTER_PATH, O_WRONLY).unwrap();
        let mut bytes = [0; 8];
        bytes[..4].copy_from_slice(&point.x.to_le_bytes());
        bytes[4..].copy_from_slice(&point.y.to_le_bytes());
        assert_eq!(dcpu32_user::write(fd, &bytes), Ok(bytes.len()));
        close(fd).unwrap();
    };
    publish_pointer(Point::new(37, 46));
    let before = refresh_user_clock(user).unwrap();
    let before_tick = user.get_tick_count();
    post_window_message(target, id, 0x8123_4567, i32::MIN).unwrap();
    post_app_message(target.process, id, 0xfedc_ba98, -7).unwrap();
    post_window_message(target, WM_CLOSE, 0, 0).unwrap();
    post_app_message(target.process, WM_CHAR, 0x8123_4567, -13).unwrap();
    post_app_message(target.process, WM_QUIT, (-42i32) as u32, i32::MIN).unwrap();
    assert_eq!(post_app_message(target.process, id, 0, 0), Err(EAGAIN));
    let after = refresh_user_clock(user).unwrap();
    let after_tick = user.get_tick_count();
    publish_pointer(Point::new(81, 92));
    user.clip_cursor(Some(Rect::new(82, 93, 100, 110))).unwrap();
    // Both messages are queued. Advance the clock before the receiver reads them.
    write_all(1, b"USER session messages queued\n").unwrap();
    assert_eq!(poll(&mut [], DELIVERY_DELAY_MS), Ok(0));
    let mut times = [0; 16];
    times[..4].copy_from_slice(&before.to_le_bytes());
    times[4..8].copy_from_slice(&after.to_le_bytes());
    times[8..12].copy_from_slice(&before_tick.to_le_bytes());
    times[12..].copy_from_slice(&after_tick.to_le_bytes());
    write_all(resume, &times).unwrap();
    let mut ready = [0];
    assert_eq!(read(published, &mut ready), Ok(1));
    assert_eq!(ready, *b"f");
    close(published).unwrap();
    publish_pointer(Point::new(89, 96));
    post_app_message(target.process, id, 11, 0).unwrap();
    post_window_message(target, WM_KEYDOWN, 0x78, 0x4043_0002).unwrap();
    post_window_message(target, WM_COMMAND, 0x1234, 0).unwrap();
    let child_id = register_session_test_child(target);
    let source = SessionWindow { process: sender, id: u32::from_le_bytes(child_id) };
    assert_eq!(post_control_command(target, SessionWindow { process: target.process, ..source }, 1, 0), Err(dcpu32_user::EPERM));
    post_control_command(target, source, 0x8123_4567, i32::MIN).unwrap();
    assert_eq!(post_control_scroll(target, source, ScrollOrientation::Vertical, SB_ENDSCROLL + 1, 0), Err(EINVAL));
    post_control_scroll(target, source, ScrollOrientation::Horizontal, SB_THUMBTRACK, i32::MIN).unwrap();
    post_control_scroll(target, source, ScrollOrientation::Vertical, SB_THUMBPOSITION, i32::MAX).unwrap();
    release_session_test_window(child_id);
    post_window_message(target, WM_VSCROLL, SB_ENDSCROLL, -70_000).unwrap();
    post_window_message(target, WM_MOUSEMOVE, 0x0d, 0x0005_fffd).unwrap();
    post_window_message(target, WM_NCLBUTTONDOWN, HTCAPTION as u32, 0xfff9_000b_u32 as i32).unwrap();
    publish_pointer(Point::new(91, 97));
    write_all(resume, &child_id).unwrap();
    close(resume).unwrap();
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    assert_eq!(user.find_class(b"Panel"), Some(class));
    user.clip_cursor(None).unwrap();
    publish_pointer(previous_pointer);
    assert_eq!(post_window_message(target, id, 0, 0), Err(ENOENT));
    assert_eq!(post_app_message(target.process, id, 0, 0), Err(ENOENT));
    write_all(1, b"USER posted session messages verified\n").unwrap();
}

#[inline(never)]
fn verify_init_app_failure(user: &mut User, class: ClassHandle) {
    use dcpu32_user::{pipe, ENOSPC, O_RDONLY, ninep::USER_WINDOW_PATH};
    use dcpu32_win_user::{Error, WM_SYSTEMERROR};

    let target = user.create_window(WindowSpec {
        class, parent: None, rect: Rect::new(0, 0, 40, 30), title: b"System error", visible: true,
    }).unwrap();
    let messages = SessionMessageSource::open(user).unwrap();
    let (ready, announce) = pipe().unwrap();
    let (wait, resume) = pipe().unwrap();
    let filler = fork().unwrap();
    if filler == 0 {
        close(ready).unwrap();
        close(resume).unwrap();
        loop {
            let fd = match open(USER_WINDOW_PATH, O_RDONLY) {
                Ok(fd) => fd,
                Err(ENOSPC) => break,
                Err(errno) => panic!("register window: {errno}"),
            };
            assert_eq!(read(fd, &mut [0; 4]), Ok(4));
            close(fd).unwrap();
        }
        write_all(announce, b"r").unwrap();
        assert_eq!(read(wait, &mut [0]), Ok(1));
        dcpu32_user::exit(0);
    }
    close(announce).unwrap();
    close(wait).unwrap();
    assert_eq!(read(ready, &mut [0]), Ok(1));
    close(ready).unwrap();
    assert_eq!(poll(&mut [PollFd::new(messages.fd(), POLLIN)], 0), Ok(0));
    let applicant = fork().unwrap();
    if applicant == 0 {
        assert_eq!(user.init_app(), Err(Error::WindowSession(ENOSPC)));
        dcpu32_user::exit(0);
    }
    assert_eq!(waitpid(applicant, 0), Ok((applicant, 0)));
    assert_eq!(poll(&mut [PollFd::new(messages.fd(), POLLIN)], 0), Ok(1));
    messages.receive(user).unwrap();
    let filter = MessageFilter::from_oem_bounds(Some(target), WM_SYSTEMERROR, WM_SYSTEMERROR);
    let error = user.peek_message(filter, true).unwrap();
    assert_eq!((error.window, error.wparam, error.lparam), (Some(target), 8, 0));
    assert!(user.peek_message(filter, true).is_none());
    write_all(resume, b"q").unwrap();
    close(resume).unwrap();
    assert_eq!(waitpid(filler, 0), Ok((filler, 0)));
    user.destroy_window(target).unwrap();
}

#[inline(never)]
fn verify_input_registration() {
    use dcpu32_user::{ninep::USER_INPUT_PATH, poll::POLLHUP, O_RDONLY};

    let first = register_session_test_window();
    let last = register_session_test_window();
    let reader = open(USER_INPUT_PATH, O_RDONLY).unwrap();
    let mut watch = [PollFd::new(reader, POLLIN)];
    release_session_test_window(first);
    assert_eq!(poll(&mut watch, 0), Ok(0));
    release_session_test_window(last);

    let replacement = register_session_test_window();
    assert_eq!(poll(&mut watch, 0), Ok(1));
    assert_eq!(watch[0].revents, POLLHUP);
    close(reader).unwrap();
    let reader = open(USER_INPUT_PATH, O_RDONLY).unwrap();
    assert_eq!(poll(&mut [PollFd::new(reader, POLLIN)], 0), Ok(0));
    close(reader).unwrap();
    release_session_test_window(replacement);
}

#[inline(never)]
fn verify_session_focus(user: &mut User, class: ClassHandle, gdi: &Gdi<'_>) {
    use dcpu32_programs::user_files::{
        get_session_capture, get_session_caret_blink_time, get_session_caret_pos, get_session_double_click_time,
        get_session_focus, get_session_modifier_scans, get_session_mouse_button_swap, set_session_caret_blink_time_oem,
        set_session_double_click_time, swap_session_mouse_button,
    };
    use dcpu32_user::{pipe, ninep::USER_KEYBOARD_PATH};
    use dcpu32_win_user::{SessionWindow, WM_KILLFOCUS, WM_RBUTTONUP, WM_SETFOCUS, WM_SYSKEYUP};
    const INTERVAL: u32 = 0x8123_4567;
    const MOUSE_SWAP: i32 = -7;
    let create = |user: &mut User, class| {
        user.create_window(WindowSpec {
            class, parent: None, rect: Rect::new(20, 20, 80, 60),
            title: b"Focus", visible: true,
        }).unwrap()
    };
    let probe = user.register_class(b"Focus callback", Class {
        procedure: |user, message| {
            if matches!(message.id, dcpu32_win_user::WM_NCACTIVATE | WM_ACTIVATE)
                && (message.wparam != 0 || message.lparam != 0)
            {
                assert_eq!(user.get_active_window(), message.window);
                let focus = user.get_focus();
                assert_eq!(get_session_focus(), Ok(focus.map(|focus| user.session_window(focus).unwrap())));
                if let Some(focus) = focus {
                    assert_eq!(user.get_parent(focus).unwrap().or(Some(focus)), message.window);
                }
            }
            if matches!(message.id, WM_KILLFOCUS | WM_SETFOCUS) {
                assert_eq!(user.get_focus(), message.window);
                let identity = user.session_window(message.window.unwrap()).unwrap();
                assert_eq!(get_session_focus(), Ok(Some(identity)));
                if message.id == WM_SETFOCUS {
                    let window = message.window.unwrap();
                    assert_eq!(user.get_active_window(), user.get_parent(window).unwrap().or(Some(window)));
                }
            }
            user.def_window_proc(message)
        },
    }).unwrap();
    let first = create(user, probe);
    let second = create(user, probe);
    let control = user.create_window(WindowSpec {
        class: probe, parent: Some(second), rect: Rect::new(0, 0, 40, 25),
        title: b"", visible: true,
    }).unwrap();
    let sibling = user.create_window(WindowSpec {
        class: probe, parent: Some(second), rect: Rect::new(42, 0, 58, 25),
        title: b"", visible: true,
    }).unwrap();
    let paints = MessageFilter { window: Some(second), range: Some((WM_PAINT, WM_PAINT)) };
    for window in [second, sibling, control] {
        assert_eq!(user.peek_message(paints, true).unwrap().window, Some(window));
        user.validate_rect(window, None).unwrap();
    }
    let saved = user.set_focus(Some(first)).unwrap();
    assert_eq!(user.set_focus(Some(control)), Ok(Some(first)));
    assert_eq!(user.set_focus(saved), Ok(Some(control)));
    user.destroy_window(second).unwrap();
    if saved.is_none() {
        assert_eq!(user.get_active_window(), Some(first));
        assert_eq!(user.get_focus(), None);
    }
    user.destroy_window(first).unwrap();

    let parent = create(user, class);
    let previous = user.set_focus(Some(parent)).unwrap();
    let parent_id = user.session_window(parent).unwrap();
    let shape = CaretShape::Solid { width: 1, height: 2 };
    user.create_caret(parent, shape, gdi).unwrap();
    assert_eq!(user.get_caret_pos(), Some(Point::default()));
    let caret_position = Point::new(13, 9);
    assert_eq!(user.set_caret_pos(caret_position), Ok(true));
    assert_eq!(get_session_focus(), Ok(Some(parent_id)));
    assert_eq!(get_session_double_click_time(), Ok(500));
    let blink = SessionCaretBlinkSource::open().unwrap();
    assert_eq!(get_session_caret_blink_time(), Ok(500));
    assert_eq!(poll(&mut [PollFd::new(blink.fd(), POLLIN)], 0), Ok(0));
    let (ready, notify) = pipe().unwrap();
    let (wait, resume) = pipe().unwrap();
    synchronize_session_timer(user).unwrap();
    let parent_tick = user.get_tick_count();
    user.invalidate_rect(parent, None, false).unwrap();
    let paint = MessageFilter { window: Some(parent), range: Some((WM_PAINT, WM_PAINT)) };
    assert_eq!(user.peek_message(paint, false).unwrap().window, Some(parent));
    let input = SessionKeyboardSource::open(user).unwrap();
    write_all(1, b"USER held modifiers waiting\n").unwrap();
    assert_eq!(poll(&mut [PollFd::new(input.fd(), POLLIN)], -1), Ok(1));
    for _ in 0..3 {
        let mut sample = [0; dcpu32_user::ninep::SESSION_KEY_BYTES];
        assert_eq!(read(input.fd(), &mut sample), Ok(sample.len()));
    }
    drop(input);
    let child = fork().unwrap();
    if child == 0 {
        close(ready).unwrap();
        close(resume).unwrap();
        assert!(user.peek_message(paint, false).is_none());
        verify_input_registration();
        let target = create(user, class);
        assert_eq!(user.set_session_focus(Some(target)), Ok(Some(parent_id)));
        let identity = user.session_window(target).unwrap();
        let keyboard = SessionKeyboardSource::open_combined(user).unwrap();
        assert_eq!(open(USER_KEYBOARD_PATH, O_WRONLY), Err(dcpu32_user::EPERM));
        synchronize_session_timer(user).unwrap();
        let mut reply = [0; 8];
        reply[..4].copy_from_slice(&identity.id.to_le_bytes());
        reply[4..].copy_from_slice(&user.get_tick_count().to_le_bytes());
        write_all(notify, &reply).unwrap();
        assert_eq!(poll(&mut [PollFd::new(keyboard.fd(), POLLIN)], -1), Ok(1));
        keyboard.receive(user).unwrap();
        let filter = MessageFilter { window: Some(target), range: Some((WM_KEYDOWN, WM_KEYDOWN)) };
        let key = user.peek_message(filter, true).unwrap();
        assert_eq!((key.wparam, key.lparam, key.modifiers.shift), (0x41, 0x001e_0001, true));
        write_all(1, b"USER transferred modifiers waiting\n").unwrap();
        assert_eq!(poll(&mut [PollFd::new(keyboard.fd(), POLLIN)], -1), Ok(1));
        keyboard.receive(user).unwrap();
        let keys = MessageFilter { window: Some(target), range: Some((WM_KEYDOWN, WM_SYSKEYUP)) };
        for (id, vk, control, previous_down) in [
            (WM_KEYDOWN, 0x78, true, true), (WM_KEYUP, 0x78, true, true), (WM_KEYUP, 0x11, false, true),
            (WM_SYSKEYDOWN, 0x79, false, false), (WM_SYSKEYUP, 0x79, false, true), (WM_SYSKEYUP, 0x12, false, true),
        ] {
            let key = user.peek_message(keys, true).unwrap();
            assert_eq!((key.id, key.wparam, key.modifiers.control), (id, vk, control));
            assert_ne!(key.lparam & (1 << 29), 0);
            assert_eq!(key.lparam & (1 << 30) != 0, previous_down);
        }
        write_all(1, b"USER modifier scans waiting\n").unwrap();
        assert_eq!(poll(&mut [PollFd::new(keyboard.fd(), POLLIN)], -1), Ok(1));
        keyboard.receive(user).unwrap();
        assert_eq!((user.control_key_scan(), user.alt_key_scan()), (0x9d, 0xb8));
        let modifiers = MessageFilter { window: Some(target), range: Some((WM_KEYDOWN, WM_SYSKEYUP)) };
        let first = user.peek_message(modifiers, true).unwrap();
        assert_eq!((first.id, first.wparam, first.lparam as u16), (WM_KEYDOWN, 0x11, 3));
        assert_eq!(first.lparam & (1 << 30), 0);
        for _ in 0..3 {
            assert!(user.peek_message(modifiers, true).is_some());
        }
        // The child's copy of the parent window must not consume the offer.
        user.show_window(parent, false).unwrap();
        let original_proc = user.set_window_procedure(target, |user, message| {
            if message.id == WM_NCHITTEST { HTTRANSPARENT } else { User::def_window_proc(user, message) }
        }).unwrap();
        user.bring_window_to_top(target).unwrap();
        let button = MessageFilter { window: Some(target), range: Some((WM_RBUTTONDOWN, WM_RBUTTONUP)) };
        let old_key_state = user.get_key_state(dcpu32_win_user::VK_RBUTTON);
        let old_swap = user.get_system_metrics(SM_SWAPBUTTON);
        write_all(1, b"USER transparent buttons waiting\n").unwrap();
        for _ in 0..2 {
            assert_eq!(poll(&mut [PollFd::new(keyboard.fd(), POLLIN)], -1), Ok(1));
            keyboard.receive_one(user).unwrap();
            assert!(user.peek_message(button, true).is_none());
            assert_eq!(user.get_key_state(dcpu32_win_user::VK_RBUTTON), old_key_state);
            assert_eq!(user.get_system_metrics(SM_SWAPBUTTON), old_swap);
        }
        write_all(notify, b"p").unwrap();
        assert_eq!(read(wait, &mut [0]), Ok(1));
        user.set_window_procedure(target, original_proc).unwrap();
        write_all(1, b"USER hardware input overrun waiting\n").unwrap();
        let mut resume_input = [0];
        assert_eq!(read(0, &mut resume_input), Ok(1));
        assert_eq!(resume_input, [b'\n']);
        let mut wire = [0; dcpu32_user::ninep::SESSION_KEY_BYTES];
        for _ in 0..30 {
            assert_eq!(read(keyboard.fd(), &mut wire), Ok(wire.len()));
            let key = dcpu32_user::ninep::SessionKey::from_bytes(wire);
            assert_eq!((key.virtual_key, key.scan), (0x78, 0xc3));
        }
        assert_eq!(poll(&mut [PollFd::new(keyboard.fd(), POLLIN)], 0), Ok(0));
        write_all(1, b"USER hardware keyboard waiting\n").unwrap();
        assert_eq!(poll(&mut [PollFd::new(keyboard.fd(), POLLIN)], -1), Ok(1));
        keyboard.receive(user).unwrap();
        let filter = MessageFilter { window: Some(target), range: Some((WM_KEYDOWN, WM_KEYUP)) };
        for (id, lparam) in [(WM_KEYDOWN, 0x003c_0001), (WM_KEYUP, 0xc03c_0001u32 as i32)] {
            let key = user.peek_message(filter, true).unwrap();
            assert_eq!((key.id, key.wparam, key.lparam), (id, 0x71, lparam));
        }
        user.move_window(target, Rect::new(540, 230, 610, 290)).unwrap();
        assert_eq!(user.get_capture(), None);
        write_all(1, b"USER hardware hit test waiting\n").unwrap();
        assert_eq!(poll(&mut [PollFd::new(keyboard.fd(), POLLIN)], -1), Ok(1));
        keyboard.receive_one(user).unwrap();
        let motion = MessageFilter {
            window: Some(target), range: Some((WM_MOUSEMOVE, WM_MOUSEMOVE)),
        };
        let event = user.peek_message_checked(motion, false).unwrap().unwrap();
        assert_eq!(event.screen_point, Point::new(560, 250));
        write_all(1, b"USER next hardware motion waiting\n").unwrap();
        assert_eq!(poll(&mut [PollFd::new(keyboard.fd(), POLLIN)], -1), Ok(1));
        keyboard.receive_one(user).unwrap();
        for x in [560, 562] {
            let event = user.peek_message_checked(motion, true).unwrap().unwrap();
            assert_eq!(event.screen_point, Point::new(x, 250));
        }
        assert_eq!(user.set_capture(target), Ok(None));
        write_all(1, b"USER hardware capture waiting\n").unwrap();
        assert_eq!(poll(&mut [PollFd::new(keyboard.fd(), POLLIN)], -1), Ok(1));
        keyboard.receive_one(user).unwrap();
        let event = user.peek_message(MessageFilter {
            window: Some(target), range: Some((WM_MOUSEMOVE, WM_MOUSEMOVE)),
        }, true).unwrap();
        assert_eq!(event.screen_point, Point::new(712, 340));
        assert_eq!(get_session_mouse_button_swap(), Ok(MOUSE_SWAP));
        for (id, buttons, prompt) in [
            (WM_RBUTTONDOWN, MK_RBUTTON, &b"USER swapped pointer down waiting\n"[..]),
            (WM_RBUTTONUP, 0, &b"USER swapped pointer up waiting\n"[..]),
        ] {
            write_all(1, prompt).unwrap();
            assert_eq!(poll(&mut [PollFd::new(keyboard.fd(), POLLIN)], -1), Ok(1));
            keyboard.receive_one(user).unwrap();
            let event = user.peek_message(MessageFilter {
                window: Some(target), range: Some((id, id)),
            }, true).unwrap();
            assert_eq!(event.wparam, buttons);
            assert_eq!(user.get_system_metrics(SM_SWAPBUTTON), 1);
        }
        user.move_window(target, Rect::new(690, 320, 720, 348)).unwrap();
        assert_eq!(get_session_capture(), Ok(Some(identity)));
        assert!(!user.end_menu());
        assert_eq!(user.get_capture(), None);
        assert_eq!(get_session_capture(), Ok(None));
        assert_eq!(poll(&mut [PollFd::new(keyboard.fd(), POLLIN)], 0), Ok(1));
        keyboard.receive_one(user).unwrap();
        let event = user.peek_message(MessageFilter {
            window: Some(target), range: Some((WM_MOUSEMOVE, WM_MOUSEMOVE)),
        }, true).unwrap();
        assert_eq!(event.screen_point, Point::new(712, 340));
        assert_eq!(user.set_capture(target), Ok(None));
        set_session_double_click_time(INTERVAL).unwrap();
        user.create_caret(target, shape, gdi).unwrap();
        assert_eq!(user.get_caret_pos(), Some(caret_position));
        assert_eq!(user.set_caret_pos(Point::new(-2, 8)), Ok(true));
        let boundary = user.timer_slot_limit();
        assert!(boundary > 0);
        set_session_caret_blink_time_oem(user, 0).unwrap();
        assert_eq!(user.get_caret_blink_time(), 0);
        assert_eq!(user.timer_slot_limit(), boundary);
        let filter = MessageFilter::from_oem_bounds(Some(target), WM_SYSTIMER, WM_SYSTIMER);
        write_all(1, b"USER caret timer waiting\n").unwrap();
        poll(&mut [], user.next_timer_timeout().unwrap() as i32).unwrap();
        synchronize_session_timer(user).unwrap();
        assert_eq!(user.peek_message(filter, false).unwrap().wparam, u32::MAX);
        set_session_caret_blink_time_oem(user, 100).unwrap();
        assert_eq!(user.get_caret_blink_time(), 100);
        assert!(user.peek_message(filter, false).is_none());
        set_session_caret_blink_time_oem(user, 0).unwrap();
        let caret_watch = SessionCaretBlinkSource::open().unwrap();
        let capture_watch = open(dcpu32_user::ninep::USER_CAPTURE_PATH, dcpu32_user::O_RDONLY).unwrap();
        let mut capture_poll = [PollFd::new(capture_watch, POLLIN)];
        assert_eq!(poll(&mut capture_poll, 0), Ok(0));
        user.track_capture(
            Message::window(target, WM_USER, 0, 0), 2, 2,
            |_, _| {},
            |_| -> Result<bool, dcpu32_win_user::Error> {
                write_all(notify, b"c").unwrap();
                assert_eq!(poll(&mut capture_poll, -1), Ok(1));
                assert_eq!(capture_poll[0].revents, POLLIN);
                Ok(true)
            },
            |_, _| unreachable!(),
        ).unwrap();
        assert_eq!(user.get_capture(), None);
        assert_eq!(get_session_capture(), Ok(Some(parent_id)));
        close(notify).unwrap();
        close(capture_watch).unwrap();
        assert_eq!(read(wait, &mut [0]), Ok(1));
        assert_eq!(user.get_caret_blink_time(), 0);
        assert_eq!(poll(&mut [PollFd::new(caret_watch.fd(), POLLIN)], 0), Ok(1));
        caret_watch.synchronize(user).unwrap();
        synchronize_session_timer(user).unwrap();
        assert_eq!(user.get_caret_blink_time(), 500);
        assert!(user.next_timer_timeout().is_some_and(|timeout| timeout > 55));
        close(wait).unwrap();
        dcpu32_user::exit(0);
    }
    close(wait).unwrap();
    close(notify).unwrap();
    let mut child_ready = [0; 8];
    assert_eq!(read(ready, &mut child_ready), Ok(child_ready.len()));
    let child_tick = u32::from_le_bytes(child_ready[4..].try_into().unwrap());
    synchronize_session_timer(user).unwrap();
    assert!(child_tick.wrapping_sub(parent_tick) <= user.get_tick_count().wrapping_sub(parent_tick));
    let child_window = SessionWindow {
        process: child as u32,
        id: u32::from_le_bytes(child_ready[..4].try_into().unwrap()),
    };
    assert_eq!(user.set_session_focus(None), Ok(None));
    assert_eq!(user.get_focus(), None);
    assert_eq!(get_session_focus(), Ok(Some(child_window)));
    assert_eq!(swap_session_mouse_button(user, MOUSE_SWAP), Ok(0));
    let keyboard = open(USER_KEYBOARD_PATH, O_WRONLY).unwrap();
    let mut sample = [0; 12];
    sample[..4].copy_from_slice(&0x41u32.to_le_bytes());
    sample[4..8].copy_from_slice(&0x1eu32.to_le_bytes());
    sample[8..].copy_from_slice(&1u32.to_le_bytes());
    write_all(keyboard, &sample).unwrap();
    close(keyboard).unwrap();
    assert_eq!(read(ready, &mut [0]), Ok(1));
    let input = SessionKeyboardSource::open_combined(user).unwrap();
    let pointer = MessageFilter { window: Some(parent), range: Some((WM_RBUTTONDOWN, WM_RBUTTONUP)) };
    for (id, buttons) in [(WM_RBUTTONDOWN, MK_RBUTTON), (WM_RBUTTONUP, 0)] {
        assert_eq!(poll(&mut [PollFd::new(input.fd(), POLLIN)], -1), Ok(1));
        input.receive_one(user).unwrap();
        let message = user.peek_message(pointer, true).unwrap();
        assert_eq!((message.id, message.wparam, message.screen_point), (id, buttons, Point::new(30, 32)));
        assert_eq!(user.get_key_state(dcpu32_win_user::VK_RBUTTON) < 0, id == WM_RBUTTONDOWN);
    }
    drop(input);
    write_all(resume, b"p").unwrap();
    let mut blink_wait = [PollFd::new(blink.fd(), POLLIN)];
    assert_eq!(poll(&mut blink_wait, -1), Ok(1));
    assert_eq!(blink_wait[0].revents, POLLIN);
    assert_eq!(read(ready, &mut [0]), Ok(1));
    close(ready).unwrap();
    assert_eq!(get_session_focus(), Ok(Some(child_window)));
    assert_eq!(get_session_modifier_scans(), Ok([0x9d, 0xb8]));
    assert_eq!((user.control_key_scan(), user.alt_key_scan()), (0x80, 0x80));
    assert_eq!(get_session_capture(), Ok(Some(child_window)));
    assert_eq!(user.set_session_capture(parent), Ok(Some(child_window)));
    assert_eq!(get_session_capture(), Ok(Some(parent_id)));
    assert_eq!(get_session_double_click_time(), Ok(INTERVAL));
    assert_eq!(swap_session_mouse_button(user, 0), Ok(MOUSE_SWAP));
    blink.synchronize(user).unwrap();
    assert_eq!(user.get_caret_pos(), None);
    assert_eq!(get_session_caret_pos(), Ok(Point::new(-2, 8)));
    assert_eq!(get_session_caret_blink_time(), Ok(0));
    assert_eq!(user.get_caret_blink_time(), 0);
    set_session_caret_blink_time_oem(user, 500).unwrap();
    assert_eq!(user.get_caret_blink_time(), 500);
    assert_eq!(user.caret_blink_timeout(), None);
    write_all(resume, &[1]).unwrap();
    close(resume).unwrap();
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    assert_eq!(get_session_caret_pos(), Ok(Point::new(-2, 8)));
    assert_eq!(get_session_focus(), Ok(None));
    assert_eq!(get_session_capture(), Ok(Some(parent_id)));
    let input = SessionKeyboardSource::open_combined(user).unwrap();
    assert_eq!(poll(&mut [PollFd::new(input.fd(), POLLIN)], 0), Ok(1));
    assert_eq!(user.get_capture(), Some(parent));
    let pointer = MessageFilter { window: Some(parent), range: Some((WM_MOUSEMOVE, WM_RBUTTONUP)) };
    // These records were queued before the setting was restored.
    for (id, buttons) in [(WM_MOUSEMOVE, 0), (WM_RBUTTONDOWN, MK_RBUTTON), (WM_RBUTTONUP, 0)] {
        input.receive_one(user).unwrap();
        let event = user.peek_message(pointer, true).unwrap();
        assert_eq!((event.id, event.wparam, event.screen_point), (id, buttons, Point::new(717, 344)));
    }
    assert_eq!(user.get_double_click_time(), INTERVAL);
    set_session_double_click_time(0).unwrap();
    assert_eq!(get_session_double_click_time(), Ok(500));
    user.set_double_click_time(0);
    for _ in 0..25 {
        input.receive_one(user).unwrap();
        let event = user.peek_message(pointer, true).unwrap();
        assert_eq!((event.id, event.screen_point), (WM_RBUTTONUP, Point::new(717, 344)));
    }
    input.receive_one(user).unwrap();
    let event = user.peek_message(pointer, true).unwrap();
    assert_eq!((event.id, event.screen_point), (WM_MOUSEMOVE, Point::new(719, 346)));
    assert_eq!(poll(&mut [PollFd::new(input.fd(), POLLIN)], 0), Ok(0));
    assert_eq!(swap_session_mouse_button(user, 0), Ok(0));
    assert_eq!(user.release_capture(), Some(parent));
    user.set_focus(previous).unwrap();
    user.destroy_window(parent).unwrap();
    write_all(1, b"USER session focus verified\n").unwrap();
}

const SENT_RETURN: u32 = WM_USER + 40;
const SENT_NESTED: u32 = WM_USER + 41;
const SENT_EARLY: u32 = WM_USER + 42;
const SENT_EXIT: u32 = WM_USER + 43;
const SENT_BROADCAST: u32 = WM_USER + 44;
const POSTED_BROADCAST: u32 = WM_USER + 0x300;
const SENT_POSTED_BROADCAST_CHECK: u32 = WM_USER + 0x301;
const SENT_BROADCAST_CHECK: u32 = WM_USER + 45;
const SENT_RENAME_WINDOW: u32 = WM_USER + 46;
const SENT_CREATE_LIVE_TEXT: u32 = WM_USER + 47;
const SENT_UPDATE_LIVE_TEXT: u32 = WM_USER + 48;
const SENT_DESTROY_LIVE_TEXT: u32 = WM_USER + 49;
const SENT_SET_WINDOW_VISIBILITY: u32 = WM_USER + 50;
const SENT_COUNT_ENABLE: u32 = WM_USER + 51;
const SENT_SET_MENU_VISIBILITY: u32 = WM_USER + 52;
const SENT_CREATE_EDIT: u32 = WM_USER + 53;
const SENT_RETURN_MODAL: u32 = WM_USER + 54;
const SENT_ACTIVATE_MODAL: u32 = WM_USER + 55;
const SENT_QUERY_DIALOG_OWNER: u32 = WM_USER + 56;
const SENT_DIALOG_OWNER_FOCUS: u32 = WM_USER + 57;
const SENT_MOVE_DIALOG_OWNER: u32 = WM_USER + 58;
const SENT_RENDER_CHILD_DIALOG: u32 = WM_USER + 59;
const SENT_RAISE_BASE_CHILD: u32 = WM_USER + 60;
const SENT_ENABLE_BASE_OWNER: u32 = WM_USER + 61;
const SENT_WAIT_BASE_POINTER: u32 = WM_USER + 62;
const SENT_ATTACH_FOREIGN_WINDOW: u32 = WM_USER + 63;
const SENT_DETACH_FOREIGN_WINDOW: u32 = WM_USER + 64;
const SENT_CREATE_FOREIGN_POPUP: u32 = WM_USER + 65;
const SENT_WRITE_WINDOW_STATE_STYLE: u32 = WM_USER + 66;
const SENT_TEST_FOREIGN_SIZE_BOX: u32 = WM_USER + 67;
const SENT_WRITE_WINDOW_TYPE_STYLE: u32 = WM_USER + 68;
const LIVE_TEXT_CLASS: &[u8] = b"Live\xc9";
const END_SESSION_VETO: u32 = 8;
const END_SESSION_QUERIED: u32 = 4;

fn sent_probe_proc(user: &mut User, message: Message) -> i32 {
    use dcpu32_programs::user_files::send_app_message;
    use dcpu32_win_user::{SessionWindow, WM_ENDSESSION, WM_QUERYENDSESSION};

    match message.id {
        WM_SYSCOMMAND if message.session_source_window.is_some() => {
            assert_eq!(message.screen_point, Point::new(-90_000, 130_000));
            let window = message.window.unwrap();
            let expected = user.window_data(window).unwrap();
            assert_eq!(message.wparam, expected | dcpu32_win_user::HTGROWBOX as u32);
            user.set_window_data(window, if expected == SC_SIZE { SC_ZOOM } else { 0 }).unwrap();
            0
        }
        WM_QUERYENDSESSION | WM_ENDSESSION => {
            let window = message.window.unwrap();
            let state = user.window_data(window).unwrap();
            assert_eq!(message.lparam, 0);
            if message.id == WM_QUERYENDSESSION {
                assert_eq!(message.wparam, 2);
                user.set_window_data(window, state | END_SESSION_QUERIED).unwrap();
                i32::from(state & END_SESSION_VETO == 0)
            } else {
                assert!(message.wparam <= 1);
                user.set_window_data(window, state | (1 << message.wparam)).unwrap();
                0
            }
        }
        WM_NCHITTEST if message.screen_point == Point::new(6, 6)
            && message.window.is_some_and(|window| user.get_window_text(window) == Ok(b"Broadcast popup")) =>
        {
            dcpu32_win_user::HTTRANSPARENT
        }
        WM_NCHITTEST if message.screen_point == Point::new(3, 1)
            && message.window.is_some_and(|window| user.get_window_text(window) == Ok(b"Broadcast child")) =>
        {
            dcpu32_win_user::HTTRANSPARENT
        }
        SENT_RETURN => message.lparam ^ message.wparam as i32,
        SENT_NESTED => {
            let target = SessionWindow { process: message.lparam as u32, id: message.wparam };
            send_app_message(user, target, SENT_RETURN, 0x8765_4321, -125).unwrap()
        }
        SENT_EARLY => {
            assert_eq!(user.reply_message(-77), Ok(true));
            assert_eq!(user.reply_message(-88), Ok(false));
            // The sender can unblock this read only after it receives ReplyMessage.
            assert_eq!(read(message.wparam as i32, &mut [0]), Ok(1));
            -88
        }
        SENT_EXIT => dcpu32_user::exit(0),
        SENT_BROADCAST => {
            let window = message.window.unwrap();
            assert_eq!(message.lparam, i32::MIN + 17);
            user.set_window_data(window, message.wparam).unwrap();
            if user.find_window(None, Some(b"Broadcast primary")) == Some(window) {
                let later = user.find_window(None, Some(b"Broadcast removed")).unwrap();
                assert_eq!(user.window_data(later), Ok(0));
                user.destroy_window(later).unwrap();
                let class = user.find_class(b"SentProbe").unwrap();
                user.create_window(WindowSpec {
                    class,
                    parent: None,
                    rect: Rect::new(0, 0, 8, 8),
                    title: b"Broadcast added",
                    visible: false,
                }).unwrap();
            }
            0
        }
        SENT_POSTED_BROADCAST_CHECK => {
            receive_session_messages(user).unwrap();
            let filter = |window| MessageFilter::from_oem_bounds(window, POSTED_BROADCAST, POSTED_BROADCAST);
            for title in [b"Broadcast primary".as_slice(), b"Broadcast removed", b"Broadcast popup"] {
                let window = user.find_window(None, Some(title)).unwrap();
                let posted = user.peek_message(filter(Some(window)), true).unwrap();
                assert_eq!((posted.window, posted.wparam, posted.lparam),
                           (Some(window), message.wparam, message.lparam));
            }
            assert!(user.peek_message(filter(None), true).is_none());
            1
        }
        SENT_BROADCAST_CHECK => {
            assert_eq!(user.find_window(None, Some(b"Broadcast removed")), None);
            let added = user.find_window(None, Some(b"Broadcast added")).unwrap();
            assert_eq!(user.window_data(added), Ok(0));
            let popup = user.find_window(None, Some(b"Broadcast popup")).unwrap();
            let result = user.window_data(message.window.unwrap()).unwrap();
            assert_eq!(user.window_data(popup), Ok(result));
            result as i32
        }
        SENT_RENAME_WINDOW => {
            let window = message.window.unwrap();
            let previous = user.window_caption(window).unwrap().unwrap();
            let caption = user.create_caption(b"R\xc9NAMED").unwrap();
            let index = dcpu32_win_user::GWW_HWNDTEXT;
            assert_eq!(user.get_window_word(window, index), Ok(previous.raw()));
            assert_eq!(user.set_window_word(window, index, caption.raw()), Ok(previous.raw()));
            assert_eq!(user.caption_text(previous), Ok(&b"Broadcast primary"[..]));
            user.free_caption(previous).unwrap();
            0
        }
        SENT_CREATE_LIVE_TEXT => {
            let name = if message.wparam == 0 { LIVE_TEXT_CLASS } else { b"#65538" };
            let class = user.register_class(name, Class { procedure: |user, message| {
                if message.id == dcpu32_win_user::WM_GETTEXTLENGTH
                    && user.window_data(message.window.unwrap()) == Ok(1)
                {
                    return 17;
                }
                sent_probe_proc(user, message)
            }}).unwrap();
            let window = user.create_window(WindowSpec {
                class,
                parent: None,
                rect: Rect::new(0, 0, 8, 8),
                title: b"Published caption",
                visible: false,
            }).unwrap();
            user.set_class_text_handlers(class, WindowTextHandlers {
                read: Some(|user, window| match user.window_data(window)? {
                    0 => Ok(b"\x81aZ"),
                    1 => Ok(b"\x81AZ"),
                    2 => Ok(&[b'A'; 127]),
                    _ => Ok(&[b'A'; 128]),
                }),
                write: Some(|user, window, text| match text {
                    b"\x81AZ" => user.set_window_data(window, 1).map(|_| ()),
                    _ => Err(dcpu32_win_user::Error::InvalidParameter),
                }),
            }).unwrap();
            user.session_window(window).unwrap().id as i32
        }
        SENT_UPDATE_LIVE_TEXT => {
            user.set_window_data(message.window.unwrap(), message.wparam).unwrap();
            0
        }
        SENT_DESTROY_LIVE_TEXT => {
            user.destroy_window(message.window.unwrap()).unwrap();
            0
        }
        SENT_SET_WINDOW_VISIBILITY => {
            let window = message.window.unwrap();
            match message.wparam {
                0 | 1 => { user.show_window(window, message.wparam == 1).unwrap(); }
                2 => assert_eq!(user.close_window(window), Ok(true)),
                3 => assert_eq!(user.open_icon(window), Ok(true)),
                4 | 5 => {
                    user.send_message(window, dcpu32_win_user::WM_SETREDRAW, message.wparam - 4, 0).unwrap();
                }
                _ => panic!("unexpected visibility operation"),
            }
            0
        }
        WM_ENABLE => {
            let window = message.window.unwrap();
            assert_eq!(message.lparam, 0);
            assert_eq!(message.wparam, u32::from(user.is_window_enabled(window)));
            user.set_window_data(window, user.window_data(window).unwrap() + 1).unwrap();
            0
        }
        SENT_COUNT_ENABLE => user.window_data(message.window.unwrap()).unwrap() as i32,
        SENT_WRITE_WINDOW_STATE_STYLE => {
            use dcpu32_win_user::{GWL_STYLE, WS_DISABLED, WS_ICONIC};
            let window = message.window.unwrap();
            let flag = match message.lparam {
                0 => WS_DISABLED,
                1 => 0x1000_0000,
                _ => WS_ICONIC,
            };
            let old = user.get_window_long(window, GWL_STYLE).unwrap();
            let style = (old & !flag) | if message.wparam != 0 { flag } else { 0 };
            let bounds = user.get_window_rect(window);
            assert_eq!(user.set_window_long(window, GWL_STYLE, style), Ok(old));
            if flag == WS_ICONIC {
                assert_eq!(user.is_iconic(window), message.wparam != 0);
                assert_eq!(user.get_window_rect(window), bounds);
            }
            i32::from(old & flag != 0)
        }
        SENT_CREATE_EDIT => {
            if message.wparam == 1 {
                return create_session_multiline_edit(user, message.window.unwrap());
            }
            let edit = user.create_edit(EditSpec {
                parent: message.window.unwrap(),
                rect: Rect::new(0, 0, 8, 8),
                text: b"Guest EDIT",
                visible: false,
                id: 8,
            }).unwrap();
            user.session_window(edit).unwrap().id as i32
        }
        SENT_SET_MENU_VISIBILITY => {
            let window = message.window.unwrap();
            if message.wparam != 0 {
                user.show_window(window, true).unwrap();
                user.set_system_menu_enabled(window, true).unwrap();
                user.send_message(window, WM_SYSCOMMAND, SC_MOUSEMENU, 0).unwrap();
                assert!(user.any_popup());
            } else {
                assert!(user.end_menu());
                user.set_system_menu_enabled(window, false).unwrap();
                user.show_window(window, false).unwrap();
            }
            0
        }
        SENT_ACTIVATE_MODAL => {
            let window = message.window.unwrap();
            user.set_active_window(None).unwrap();
            user.set_active_window(Some(window)).unwrap();
            i32::from(user.get_sys_modal_window() == Some(window))
        }
        SENT_DIALOG_OWNER_FOCUS => {
            let owner = message.window.unwrap();
            let focus = user.session_handle(SessionWindow {
                process: dcpu32_user::getpid().unwrap(), id: message.wparam,
            }).unwrap();
            if message.lparam == 1 {
                user.show_window(owner, true).unwrap();
                user.enable_window(focus, true).unwrap();
                user.set_active_window(Some(owner)).unwrap();
                user.set_focus(Some(focus)).unwrap();
            }
            i32::from(user.get_active_window() == Some(owner) && user.get_focus() == Some(focus))
        }
        SENT_RENDER_CHILD_DIALOG => {
            let parent = SessionWindow { id: message.wparam, process: message.lparam as u32 };
            render_foreign_child_dialog(user, parent)
        }
        SENT_RAISE_BASE_CHILD => {
            let child = user.children(message.window.unwrap()).next().unwrap();
            user.bring_window_to_top(child).unwrap();
            user.session_window(child).unwrap().id as i32
        }
        SENT_ENABLE_BASE_OWNER => {
            let window = message.window.unwrap();
            let counters = user.window_data(window).unwrap();
            user.enable_window(window, message.wparam != 0).unwrap();
            user.set_window_data(window, counters).unwrap();
            1
        }
        SENT_WAIT_BASE_POINTER => {
            let child = user.children(message.window.unwrap()).next().unwrap();
            let input = SessionKeyboardSource::open_combined(user).unwrap();
            let filter = MessageFilter { window: Some(child), range: Some((WM_MOUSEMOVE, WM_MOUSEMOVE)) };
            input.receive(user).unwrap();
            while user.peek_message(filter, true).is_some() {}
            let declined = message.wparam != 0;
            write_all(1, if declined { b"USER local child pointer decline waiting\n" }
                else { b"USER local child pointer waiting\n" }).unwrap();
            let mut fd = [PollFd::new(input.fd(), POLLIN)];
            assert_eq!(poll(&mut fd, -1), Ok(1));
            input.receive_one(user).unwrap();
            let message = user.peek_message(filter, true);
            if declined {
                assert!(message.is_none());
            } else {
                assert_eq!(message.unwrap().screen_point, Point::new(1, 1));
            }
            1
        }
        SENT_ATTACH_FOREIGN_WINDOW => {
            let parent = SessionWindow { id: message.wparam, process: message.lparam as u32 };
            attach_foreign_window_probe(user, parent)
        }
        SENT_DETACH_FOREIGN_WINDOW => {
            use dcpu32_programs::user_files::set_session_window_parent;
            let window = message.window.unwrap();
            if message.wparam == 0 {
                user.destroy_window(window).unwrap();
                return 1;
            }
            let parent = SessionWindow { id: message.wparam, process: message.lparam as u32 };
            assert_eq!(set_session_window_parent(user, window, None), Ok(Some(parent)));
            1
        }
        SENT_CREATE_FOREIGN_POPUP => {
            use dcpu32_programs::user_files::set_session_window_parent;
            let owner = SessionWindow { id: message.wparam, process: message.lparam as u32 };
            let popup = user.create_popup_window(WindowSpec {
                class: user.find_class(b"SentProbe").unwrap(), parent: None,
                rect: Rect::new(40, 40, 60, 60), title: b"Foreign owner probe", visible: true,
            }, None).unwrap();
            assert_eq!(set_session_window_parent(user, popup, Some(owner)), Ok(None));
            user.session_window(popup).unwrap().id as i32
        }
        SENT_WRITE_WINDOW_TYPE_STYLE => {
            use dcpu32_win_user::{GWL_STYLE, WS_CHILD, WS_POPUP};
            let window = message.window.unwrap();
            let mask = WS_CHILD | WS_POPUP;
            let old = user.get_window_long(window, GWL_STYLE).unwrap();
            let next = (old & !mask) | message.wparam;
            assert_eq!(user.set_window_long(window, GWL_STYLE, next), Ok(old));
            assert_eq!(user.get_window_long(window, GWL_STYLE), Ok(next));
            (old & mask) as i32
        }
        SENT_TEST_FOREIGN_SIZE_BOX => {
            use dcpu32_programs::user_files::set_session_window_parent;
            let parent = SessionWindow { id: message.wparam, process: message.lparam as u32 };
            let original = message.window.unwrap();
            let origin = user.client_to_screen(original, Point::default()).unwrap();
            let box_x = -90_002 - origin.x;
            let box_y = 129_998 - origin.y;
            let bar = user.create_window_with_styles(WindowSpec {
                class: ClassHandle::SCROLLBAR, parent: Some(original),
                rect: Rect::new(box_x, box_y, box_x + 15, box_y + 15), title: b"", visible: true,
            }, dcpu32_win_user::SBS_SIZEBOX).unwrap();
            let original = user.session_window(original).unwrap();
            assert_eq!(set_session_window_parent(user, bar, Some(parent)), Ok(Some(original)));
            for id in [WM_LBUTTONDOWN, WM_LBUTTONDBLCLK] {
                let mut click = Message::window(bar, id, 1, 0);
                click.client_point = Point::new(2, 2);
                assert_eq!(user.dispatch_message(click), Ok(0));
                assert_eq!(user.get_capture(), None);
            }
            user.destroy_window(bar).unwrap();
            1
        }
        SENT_MOVE_DIALOG_OWNER => {
            let bounds = if message.wparam != 0 { Rect::new(16, 23, 48, 47) } else { Rect::new(0, 0, 8, 8) };
            user.move_window(message.window.unwrap(), bounds).unwrap();
            0
        }
        SENT_QUERY_DIALOG_OWNER => {
            use dcpu32_programs::user_files::get_session_parent;
            let dialog = SessionWindow { id: message.wparam, process: message.lparam as u32 };
            let owner = user.session_window(message.window.unwrap()).unwrap();
            assert_eq!(get_session_parent(user, dialog), Ok(Some(owner)));
            1
        }
        SENT_RETURN_MODAL => {
            use dcpu32_programs::user_files::transfer_session_system_modal;
            let source = message.window.unwrap();
            let identity = user.session_window(source).unwrap();
            let target = SessionWindow { id: message.wparam, process: message.lparam as u32 };
            assert_eq!(user.get_sys_modal_window(), Some(source));
            assert_eq!(transfer_session_system_modal(user, source, target), Ok(Some(identity)));
            assert_eq!(user.get_sys_modal_window(), None);
            0
        }
        _ => user.def_window_proc(message),
    }
}

#[inline(never)]
fn attach_foreign_window_probe(user: &mut User, parent: dcpu32_win_user::SessionWindow) -> i32 {
    use dcpu32_programs::{
        hgc::{publish_child_surface, HgcChildSurface},
        user_files::set_session_window_parent,
    };
    let bounds = Rect::new(4, 4, 8, 8);
    let window = user.create_window(WindowSpec {
        class: user.find_class(b"SentProbe").unwrap(), parent: None,
        rect: bounds, title: b"Foreign window probe", visible: false,
    }).unwrap();
    let identity = user.session_window(window).unwrap();
    assert_eq!(set_session_window_parent(user, window, Some(parent)), Ok(None));
    assert_eq!(user.session_window(window), Ok(identity));
    assert_eq!(user.get_window_rect(window), Ok(bounds));
    user.show_window(window, true).unwrap();

    let gdi = unsafe { &mut *core::ptr::addr_of_mut!(CHILD_DIALOG_GDI) };
    let pixels = unsafe { &mut *core::ptr::addr_of_mut!(CHILD_DIALOG_PIXELS) };
    pixels.fill(0);
    let bitmap = gdi.create_bitmap(8, 8, pixels).unwrap();
    let dc = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    gdi.set_pixel(dc, Point::new(5, 5), ColorRef::WHITE).unwrap();
    let mut packed = [0; 8];
    publish_child_surface(
        user, window, &mut HgcChildSurface { gdi, bitmap, packed: &mut packed, coverage: None },
    ).unwrap();
    gdi.delete_dc(dc).unwrap();
    gdi.delete_object(dcpu32_gdi::Object::Bitmap(bitmap)).unwrap();
    identity.id as i32
}

#[inline(never)]
fn render_foreign_child_dialog(user: &mut User, parent: dcpu32_win_user::SessionWindow) -> i32 {
    use dcpu32_programs::hgc::{publish_child_layer, session_dialog_box_on_hgc, HgcDialogSurface};
    use dcpu32_win_user::Error;

    let gdi = unsafe { &mut *core::ptr::addr_of_mut!(CHILD_DIALOG_GDI) };
    let pixels = unsafe { &mut *core::ptr::addr_of_mut!(CHILD_DIALOG_PIXELS) };
    let bitmap = gdi.create_bitmap(8, 8, pixels).unwrap();
    let font = gdi.create_raster_font(RasterFont::parse(&DEMO_FONT).unwrap()).unwrap();
    let mut packed = [0; 16];
    let coverage = [
        Rect::new(0, 0, 2, 8),
        Rect::new(3, 0, 8, 8),
    ];
    let mut module = [0; DIALOG_MODULE.len()];
    module.copy_from_slice(DIALOG_MODULE);
    module[0x93] = 0x50;
    module[0x95..0x99].fill(0);
    let resources = Resources::parse(&module).unwrap();
    let spec = DialogSpec {
        owner: None,
        units: DialogUnits::new(4, 8).unwrap(),
        procedure: Some(|_, message| i32::from(message.id == WM_INITDIALOG)),
    };
    let mut switched = None;
    let result = session_dialog_box_on_hgc(
        user, &resources, ResourceId::Number(9), spec, parent,
        HgcDialogSurface { gdi, bitmap, packed: &mut packed, coverage: Some(&coverage) },
        |user| {
            let (dialog, _) = user.foreign_dialog_surface(parent)?.unwrap();
            let dialog_id = user.session_window(dialog)?;
            use dcpu32_programs::user_files::{
                get_session_parent, send_window_message, session_window_from_point, set_session_window_parent,
            };
            if let Some(new_parent) = switched {
                assert_eq!(get_session_parent(user, dialog_id), Ok(Some(new_parent)));
                assert_eq!(user.foreign_dialog_surface(parent)?.unwrap().1, Rect::new(0, 0, 4, 4));
                write_all(1, b"USER child layer reparented\n").map_err(Error::WindowSession)?;
                user.end_dialog(dialog, 0x4243)?;
                return Ok(true);
            }
            let local_child = dcpu32_win_user::SessionWindow {
                id: send_window_message(user, parent, SENT_RAISE_BASE_CHILD, 0, 0)? as u32,
                ..parent
            };
            write_all(1, b"USER base child covered\n").map_err(Error::WindowSession)?;
            assert_eq!(session_window_from_point(user, Point::new(1, 1)), Ok(Some(dialog_id)));
            assert_eq!(send_window_message(user, parent, SENT_ENABLE_BASE_OWNER, 1, 0), Ok(1));
            assert_eq!(session_window_from_point(user, Point::new(1, 1)), Ok(Some(local_child)));
            assert_eq!(send_window_message(user, parent, SENT_WAIT_BASE_POINTER, 0, 0), Ok(1));
            let input = SessionKeyboardSource::open_combined(user)?;
            let filter = MessageFilter { window: Some(dialog), range: Some((WM_MOUSEMOVE, WM_MOUSEMOVE)) };
            input.receive(user)?;
            while user.peek_message(filter, true).is_some() {}
            assert_eq!(send_window_message(user, parent, SENT_WAIT_BASE_POINTER, 1, 0), Ok(1));
            input.receive_one(user)?;
            assert_eq!(user.peek_message(filter, true).unwrap().screen_point, Point::new(3, 1));
            assert_eq!(session_window_from_point(user, Point::new(3, 1)), Ok(Some(dialog_id)));
            assert_eq!(send_window_message(user, parent, SENT_ENABLE_BASE_OWNER, 0, 0), Ok(1));
            let front = register_session_test_child(parent);
            publish_child_layer(
                dcpu32_win_user::SessionWindow { id: u32::from_le_bytes(front), ..dialog_id },
                Rect::new(3, 1, 4, 2),
                &[0],
            ).map_err(Error::WindowSession)?;
            write_all(1, b"USER child layer covered\n").map_err(Error::WindowSession)?;
            user.bring_window_to_top(dialog)?;
            assert_eq!(session_window_from_point(user, Point::new(1, 1)), Ok(Some(dialog_id)));
            assert_eq!(session_window_from_point(user, Point::new(2, 1)), Ok(Some(parent)));
            write_all(1, b"USER child layer composed\n").map_err(Error::WindowSession)?;
            release_session_test_window(front);
            assert_eq!(set_session_window_parent(user, dialog, Some(local_child)), Ok(Some(parent)));
            switched = Some(local_child);
            Ok(true)
        },
        |user, message, gdi, dc| {
            if message.id == WM_PAINT {
                let window = message.window.unwrap();
                let dialog = user.foreign_dialog_surface(parent)?.map(|(root, _)| root);
                if dialog.is_some_and(|root| root == window || user.is_child(root, window)) {
                    gdi.select_font(dc, font)?;
                    return user.paint(window, gdi, dc, |gdi, dc, paint| {
                        if dialog == Some(window) {
                            gdi.fill_solid_rect(dc, paint.rect, ColorRef::BLACK)?;
                            gdi.fill_solid_rect(dc, Rect::new(3, 1, 12, 4), ColorRef::WHITE)?;
                        }
                        Ok(())
                    });
                }
                return user.validate_rect(window, None);
            }
            user.dispatch_message(message).map(|_| ())
        },
    );
    gdi.delete_object(dcpu32_gdi::Object::Font(font)).unwrap();
    gdi.delete_bitmap(bitmap).unwrap();
    result.unwrap().unwrap()
}

#[inline(never)]
fn verify_remote_owner_dialog(
    user: &mut User, owner: dcpu32_win_user::SessionWindow, focus: dcpu32_win_user::SessionWindow,
) {
    use dcpu32_programs::user_files::{
        get_session_client_rect, get_session_parent, is_session_child, is_session_window,
        is_session_window_enabled, send_window_message, session_client_to_screen, session_dialog_box,
        set_session_window_parent,
    };
    use dcpu32_win_user::{Error, GWL_STYLE, WS_CHILD};

    use dcpu32_programs::user_files::{get_session_focus, get_session_system_modal, set_session_system_modal};
    assert_eq!(send_window_message(user, owner, SENT_DIALOG_OWNER_FOCUS, focus.id, 1), Ok(1));
    assert_eq!(get_session_focus(), Ok(Some(focus)));

    let spec = DialogSpec {
        owner: None,
        units: DialogUnits::new(4, 8).unwrap(),
        procedure: Some(|_, message| i32::from(message.id == WM_INITDIALOG)),
    };
    let mut child_template = [0; DIALOG_MODULE.len()];
    child_template.copy_from_slice(DIALOG_MODULE);
    assert_eq!(child_template[0x90] & 1, 1);
    child_template[0x93] = 0x50;
    child_template[0x95..0x99].fill(0);
    let resources = Resources::parse(&child_template).unwrap();
    let client = get_session_client_rect(user, owner).unwrap();
    let origin = session_client_to_screen(user, owner, Point::default()).unwrap();
    let client_end = session_client_to_screen(user, owner, Point::new(client.right, client.bottom)).unwrap();
    let clip = Rect::new(origin.x, origin.y, client_end.x, client_end.y);
    let child_spec = DialogSpec {
        procedure: Some(|user, message| {
            if message.id == dcpu32_win_user::WM_MOVE {
                let dialog = message.window.unwrap();
                assert_eq!(user.client_to_screen(dialog, Point::default()), Ok(message.client_point));
                user.set_window_data(dialog, user.window_data(dialog).unwrap() + 1).unwrap();
            }
            if message.id != WM_INITDIALOG {
                return 0;
            }
            let dialog = message.window.unwrap();
            let identity = user.session_window(dialog).unwrap();
            let parent = get_session_parent(user, identity).unwrap().unwrap();
            assert_ne!(parent.process, identity.process);
            assert_eq!(is_session_child(user, parent, identity), Ok(true));
            1
        }),
        ..spec
    };
    let mut created = None;
    assert_eq!(is_session_window_enabled(user, owner), Ok(true));
    assert_eq!(session_dialog_box::<Error>(
        user, &resources, ResourceId::Number(9), child_spec, owner,
        |user| {
            let focus = user.get_focus().unwrap();
            let dialog = user.get_parent(focus)?.unwrap();
            let identity = user.session_window(dialog)?;
            created = Some(identity);
            assert_eq!(get_session_parent(user, identity), Ok(Some(owner)));
            assert_eq!(user.get_window_long(dialog, GWL_STYLE)? & WS_CHILD, WS_CHILD);
            assert_eq!(is_session_window_enabled(user, owner), Ok(false));
            let bounds = user.get_window_rect(dialog)?;
            assert_eq!((bounds.left, bounds.top), (origin.x, origin.y));
            assert!(bounds.right > clip.right);
            let visible = user.visible_region(dialog)?.bounds();
            assert!(!visible.is_empty());
            assert_eq!(visible.intersection(clip), visible);
            let outside = Point::new(clip.right, clip.top);
            assert!(bounds.contains(outside));
            assert_eq!(user.query_window_from_point_in(dialog, outside), None);
            let input = SentMessageSource::open(user)?;
            user.set_window_data(dialog, 0)?;
            assert_eq!(send_window_message(user, owner, SENT_MOVE_DIALOG_OWNER, 1, 0), Ok(0));
            if user.get_window_rect(dialog)? == bounds {
                let mut fd = [PollFd::new(input.fd(), POLLIN)];
                assert_eq!(poll(&mut fd, 1_000), Ok(1));
                while input.is_ready()? {
                    assert!(input.dispatch(user)?);
                }
            }
            assert_eq!(user.window_data(dialog), Ok(1));
            let moved = user.get_window_rect(dialog)?;
            let moved_clip = Rect::new(16, 23, 48, 47);
            assert_eq!((moved.left, moved.top), (moved_clip.left, moved_clip.top));
            assert_eq!(moved.right - moved.left, bounds.right - bounds.left);
            let visible = user.visible_region(dialog)?.bounds();
            assert!(!visible.is_empty());
            assert_eq!(visible.intersection(moved_clip), visible);
            let outside = Point::new(moved_clip.right, moved_clip.top);
            assert!(moved.contains(outside));
            assert_eq!(user.query_window_from_point_in(dialog, outside), None);
            let keyboard = SessionKeyboardSource::open_combined(user)?;
            write_all(1, b"USER foreign child pointer waiting\n").unwrap();
            let mut fd = [PollFd::new(keyboard.fd(), POLLIN)];
            assert_eq!(poll(&mut fd, -1), Ok(1));
            keyboard.receive_one(user)?;
            let pointer = user.peek_message(MessageFilter {
                window: None, range: Some((WM_MOUSEMOVE, WM_MOUSEMOVE)),
            }, true).unwrap();
            assert_eq!(pointer.screen_point, Point::new(17, 24));
            let hit = pointer.window.unwrap();
            assert!(hit == dialog || user.is_child(dialog, hit));
            assert_eq!(set_session_window_parent(user, dialog, None), Ok(Some(owner)));
            assert_eq!(get_session_parent(user, identity), Ok(None));
            assert_eq!(user.get_window_rect(dialog), Ok(moved));
            assert_eq!(set_session_window_parent(user, dialog, Some(owner)), Ok(None));
            assert_eq!(get_session_parent(user, identity), Ok(Some(owner)));
            assert_eq!(is_session_window_enabled(user, owner), Ok(false));
            assert_eq!(set_session_window_parent(user, dialog, None), Ok(Some(owner)));
            user.end_dialog(dialog, 0x4242)?;
            assert_eq!(is_session_window_enabled(user, owner), Ok(false));
            Ok(true)
        },
        |user, message| {
            if message.id == WM_PAINT {
                return user.validate_rect(message.window.unwrap(), None);
            }
            user.dispatch_message(message).map(|_| ())
        },
    ), Ok(Some(0x4242)));
    assert_eq!(is_session_window(user, created.unwrap()), Ok(false));
    assert_eq!(is_session_window_enabled(user, owner), Ok(true));
    assert_eq!(send_window_message(user, owner, SENT_MOVE_DIALOG_OWNER, 0, 0), Ok(0));
    assert_eq!(send_window_message(user, owner, SENT_DIALOG_OWNER_FOCUS, focus.id, 1), Ok(1));

    assert_eq!(get_session_focus(), Ok(Some(focus)));
    assert_eq!(send_window_message(user, owner, SENT_DIALOG_OWNER_FOCUS, focus.id, 0), Ok(1));
    assert_eq!(set_session_system_modal(user, Some(owner)), Ok(None));
    let resources = Resources::parse(DIALOG_MODULE).unwrap();
    for destroy in [false, true] {
        let result = session_dialog_box::<Error>(user, &resources, ResourceId::Number(9), spec, owner,
            |user| {
                assert_eq!(is_session_window_enabled(user, owner), Ok(false));
                let dialog = user.get_active_window().unwrap();
                assert!(user.is_window_visible(dialog));
                let identity = user.session_window(dialog)?;
                assert_eq!(get_session_system_modal(), Ok(Some(identity)));
                assert_eq!(get_session_parent(user, identity), Ok(Some(owner)));
                assert_eq!(is_session_child(user, owner, identity), Ok(false));
                assert_eq!(send_window_message(user, owner, SENT_QUERY_DIALOG_OWNER, identity.id, identity.process as i32), Ok(1));
                if destroy {
                    user.destroy_window(dialog)?;
                    assert_eq!(get_session_system_modal(), Ok(Some(owner)));
                    return Ok(true);
                }
                let bounds = user.get_window_rect(dialog)?;
                assert_eq!(set_session_window_parent(user, dialog, Some(focus)), Ok(Some(owner)));
                assert_eq!(get_session_parent(user, identity), Ok(Some(focus)));
                assert_eq!(is_session_child(user, focus, identity), Ok(false));
                assert_eq!(user.get_window_rect(dialog), Ok(bounds));
                assert_eq!(get_session_system_modal(), Ok(Some(identity)));
                assert_eq!(is_session_window_enabled(user, owner), Ok(false));
                assert_eq!(set_session_window_parent(user, dialog, Some(owner)), Ok(Some(focus)));
                user.end_dialog(dialog, 0x1234_5678)?;
                assert_eq!(get_session_system_modal(), Ok(Some(owner)));
                assert_eq!(get_session_focus(), Ok(Some(focus)));
                assert_eq!(send_window_message(user, owner, SENT_DIALOG_OWNER_FOCUS, focus.id, 0), Ok(1));
                assert!(!user.is_window_visible(dialog));
                assert_eq!(is_session_window_enabled(user, owner), Ok(true));
                Ok(true)
            },
            |user, message| {
                if message.id == WM_PAINT {
                    return user.validate_rect(message.window.unwrap(), None);
                }
                user.dispatch_message(message).map(|_| ())
            },
        );
        assert_eq!(result, Ok((!destroy).then_some(0x1234_5678)));
        assert_eq!(is_session_window_enabled(user, owner), Ok(true));
        assert_eq!(get_session_focus(), Ok(Some(focus)));
    }
    let child = fork().unwrap();
    if child == 0 {
        let _ = session_dialog_box::<Error>(user, &resources, ResourceId::Number(9), spec, owner,
            |user| {
                let dialog = user.get_active_window().unwrap();
                assert_eq!(get_session_system_modal(), Ok(Some(user.session_window(dialog)?)));
                dcpu32_user::exit(42);
            },
            |user, message| {
                if message.id == WM_PAINT {
                    return user.validate_rect(message.window.unwrap(), None);
                }
                user.dispatch_message(message).map(|_| ())
            },
        );
        panic!("remote modal dialog returned before the process exit probe");
    }
    assert_eq!(waitpid(child, 0), Ok((child, 42 << 8)));
    assert_eq!(get_session_system_modal(), Ok(Some(owner)));
    assert_eq!(send_window_message(user, owner, SENT_DIALOG_OWNER_FOCUS, focus.id, 0), Ok(1));
    assert_eq!(is_session_window_enabled(user, owner), Ok(true));
    assert_eq!(get_session_focus(), Ok(Some(focus)));
    {
        use dcpu32_user::ninep::{SessionMessage, USER_SEND_PATH, USER_SUSPEND_DIALOG_OWNER};
        let call = open(USER_SEND_PATH, dcpu32_user::O_RDWR).unwrap();
        let request = SessionMessage {
            process: owner.process, window: owner.id, id: USER_SUSPEND_DIALOG_OWNER, wparam: 0, lparam: 0,
        }.to_bytes();
        assert_eq!(dcpu32_user::write(call, &request), Ok(request.len()));
        assert_eq!(poll(&mut [PollFd::new(call, POLLIN)], -1), Ok(1));
        assert_eq!(is_session_window_enabled(user, owner), Ok(false));
        close(call).unwrap();
        assert_eq!(send_window_message(user, owner, SENT_DIALOG_OWNER_FOCUS, focus.id, 0), Ok(1));
        assert_eq!(is_session_window_enabled(user, owner), Ok(true));
        assert_eq!(get_session_focus(), Ok(Some(focus)));
    }
    assert_eq!(set_session_system_modal(user, None), Ok(Some(owner)));
    assert_eq!(send_window_message(user, owner, SENT_SET_WINDOW_VISIBILITY, 0, 0), Ok(0));
}

fn register_session_test_window() -> [u8; 4] {
    let path = dcpu32_user::ninep::USER_WINDOW_PATH;
    let identity_file = open(path, dcpu32_user::O_RDONLY).unwrap();
    let mut id = [0; 4];
    assert_eq!(read(identity_file, &mut id), Ok(id.len()));
    close(identity_file).unwrap();
    id
}

fn register_session_test_child(parent: dcpu32_win_user::SessionWindow) -> [u8; 4] {
    let id = register_session_test_window();
    set_session_test_parent(id, parent);
    id
}

fn set_session_test_parent(id: [u8; 4], parent: dcpu32_win_user::SessionWindow) {
    let mut edge = [0; 12];
    edge[..4].copy_from_slice(&id);
    edge[4..8].copy_from_slice(&parent.process.to_le_bytes());
    edge[8..].copy_from_slice(&parent.id.to_le_bytes());
    let writer = open(dcpu32_user::ninep::USER_WINDOW_PATH, O_WRONLY).unwrap();
    write_all(writer, &edge).unwrap();
    close(writer).unwrap();
}

fn release_session_test_window(id: [u8; 4]) {
    let writer = open(dcpu32_user::ninep::USER_WINDOW_PATH, O_WRONLY).unwrap();
    write_all(writer, &id).unwrap();
    close(writer).unwrap();
}

#[inline(never)]
fn verify_sent_session_messages(user: &mut User, display_fd: &mut dcpu32_user::sysmem::Collection, frame: &mut [u8; HGC_FRAME_BYTES]) {
    use dcpu32_programs::user_files::{
        any_session_popup, enable_session_window, enum_session_windows, find_session_window, get_session_class_name, get_session_client_rect,
        get_session_parent, get_session_window_rect, get_session_window_text, get_session_window_text_length,
        is_session_child, is_session_window, negotiate_session_end, send_app_message, set_session_window_text,
        is_session_window_enabled, is_session_window_visible, send_window_message, session_client_to_screen,
        session_screen_to_client, session_window_from_point,
    };
    use dcpu32_user::{pipe, ESRCH};
    use dcpu32_win_user::{Error, SessionWindow};
    const GRANDCHILD_BOUNDS: Rect = Rect::new(-65_540, 81_271, -65_525, 81_288);

    let class = user.register_class(b"SentProbe", Class { procedure: sent_probe_proc }).unwrap();
    let make_window = |user: &mut User, title: &[u8]| user.create_window(WindowSpec {
        class,
        parent: None,
        rect: Rect::new(0, 0, 8, 8),
        title,
        visible: false,
    }).unwrap();
    let parent_window = make_window(user, b"Broadcast sender");
    let parent_child = user.create_window(WindowSpec {
        class,
        parent: Some(parent_window),
        rect: Rect::new(0, 0, 4, 4),
        title: b"Broadcast child",
        visible: false,
    }).unwrap();
    let parent_id = user.session_window(parent_window).unwrap();
    assert_eq!(user.reply_message(1), Ok(false));
    let (published, announce) = pipe().unwrap();
    let (unblock, signal) = pipe().unwrap();
    let child = fork().unwrap();
    if child == 0 {
        close(published).unwrap();
        close(signal).unwrap();
        user.destroy_window(parent_window).unwrap();
        // Anchor the reader to the desktop before creating removable recipients.
        let incoming = SentMessageSource::open(user).unwrap();
        user.register_class(b"Idle Peer Class", Class { procedure: User::def_window_proc }).unwrap();
        make_window(user, b"Broadcast removed");
        let window = make_window(user, b"Broadcast primary");
        user.create_popup_window(WindowSpec {
            class,
            parent: None,
            rect: Rect::new(4, 4, 8, 8),
            title: b"Broadcast popup",
            visible: false,
        }, Some(window)).unwrap();
        let control = user.create_window(WindowSpec {
            class,
            parent: Some(window),
            rect: Rect::new(0, 0, 4, 4),
            title: b"Remote visibility child",
            visible: true,
        }).unwrap();
        let grandchild = user.create_window(WindowSpec {
            class,
            parent: Some(control),
            rect: GRANDCHILD_BOUNDS,
            title: b"Remote grandchild",
            visible: true,
        }).unwrap();
        let identity = user.session_window(window).unwrap();
        let control = user.session_window(control).unwrap();
        let grandchild = user.session_window(grandchild).unwrap();
        let mut identities = [0; 16];
        identities[..4].copy_from_slice(&identity.id.to_le_bytes());
        identities[4..8].copy_from_slice(&control.id.to_le_bytes());
        identities[8..12].copy_from_slice(&grandchild.id.to_le_bytes());
        identities[12..].copy_from_slice(&register_session_test_child(parent_id));
        assert_eq!(incoming.is_ready(), Ok(false));
        let pending = Message::application(WM_USER + 1, 41, 0);
        user.post_message(pending).unwrap();
        write_all(announce, &identities).unwrap();
        close(announce).unwrap();
        let mut fds = [PollFd::new(incoming.fd(), POLLIN)];
        let filter = MessageFilter { window: None, range: Some((SENT_RETURN, SENT_CREATE_EDIT)) };
        let local = MessageFilter::application_messages(Some((pending.id, pending.id)));
        assert_eq!(poll(&mut fds, -1), Ok(1));
        assert_eq!(incoming.is_ready(), Ok(true));
        assert!(incoming.dispatch(user).unwrap());
        let queued = user.peek_message(local, true).unwrap();
        assert_eq!((queued.id, queued.wparam), (pending.id, pending.wparam));
        loop {
            assert_eq!(poll(&mut fds, -1), Ok(1));
            assert_eq!(fds[0].revents, POLLIN);
            assert!(user.peek_message(filter, false).is_none());
            assert!(incoming.dispatch(user).unwrap());
        }
    }

    close(announce).unwrap();
    close(unblock).unwrap();
    let mut identities = [0; 16];
    assert_eq!(read(published, &mut identities), Ok(identities.len()));
    close(published).unwrap();
    let target = SessionWindow { process: child as u32, id: u32::from_le_bytes(identities[..4].try_into().unwrap()) };
    assert_eq!(find_session_window(user, Some(b"idle PEER class"), Some(b"Broadcast sender")), Ok(None));
    assert_eq!(find_session_window(user, Some(b"Unknown peer class"), Some(b"Broadcast sender")), Ok(Some(parent_id)));
    assert_eq!(find_session_window(user, Some(b"#3"), Some(b"Broadcast sender")), Ok(None));
    let remote_child = SessionWindow { id: u32::from_le_bytes(identities[4..8].try_into().unwrap()), ..target };
    let grandchild = SessionWindow { id: u32::from_le_bytes(identities[8..12].try_into().unwrap()), ..target };
    let remote_link = SessionWindow { id: u32::from_le_bytes(identities[12..].try_into().unwrap()), ..target };
    let mut name = [0xff; 12];
    assert_eq!(get_session_class_name(user, grandchild, &mut name), Ok(9));
    assert_eq!(&name, b"SentProbe\0\xff\xff");
    let local_child = user.session_window(parent_child).unwrap();
    assert_eq!(get_session_parent(user, local_child), Ok(Some(parent_id)));
    assert_eq!(get_session_parent(user, target), Ok(None));
    assert_eq!(get_session_parent(user, remote_child), Ok(Some(target)));
    assert_eq!(get_session_parent(user, grandchild), Ok(Some(remote_child)));
    let mut visited = 0;
    assert_eq!(dcpu32_programs::user_files::enum_session_child_windows(user, target, -7, |_, child, arg| {
        assert_eq!(arg, -7);
        assert_eq!(child, [remote_child, grandchild][visited]);
        visited += 1;
        child != grandchild
    }), Ok(false));
    assert_eq!(visited, 2);
    assert_eq!(get_session_window_rect(user, grandchild), Ok(GRANDCHILD_BOUNDS));
    assert_eq!(get_session_client_rect(user, grandchild), Ok(Rect::new(0, 0, 15, 17)));
    let client_point = Point::new(-90_000, 130_000);
    let screen_point = Point::new(-155_540, 211_271);
    assert_eq!(session_client_to_screen(user, grandchild, client_point), Ok(screen_point));
    assert_eq!(session_screen_to_client(user, grandchild, screen_point), Ok(client_point));
    assert_eq!(session_client_to_screen(user, grandchild, Point::new(i32::MIN, 0)), Err(Error::InvalidParameter));
    assert_eq!(session_screen_to_client(user, grandchild, Point::new(i32::MAX, 0)), Err(Error::InvalidParameter));
    assert_eq!(get_session_window_rect(user, local_child), user.get_window_rect(parent_child));
    assert_eq!(get_session_client_rect(user, local_child), user.get_client_rect(parent_child));
    assert_eq!(is_session_child(user, parent_id, local_child), Ok(true));
    assert_eq!(is_session_child(user, parent_id, remote_child), Ok(false));
    // Exercise structural registry links before native cross-process UI embedding.
    let id = register_session_test_child(grandchild);
    let session_child = SessionWindow { id: u32::from_le_bytes(id), ..parent_id };
    assert_eq!(is_session_child(user, target, session_child), Ok(true));
    assert_eq!(get_session_parent(user, session_child), Ok(Some(grandchild)));

    let mixed_id = register_session_test_child(remote_link);
    let mixed_child = SessionWindow { id: u32::from_le_bytes(mixed_id), ..parent_id };
    assert_eq!(get_session_parent(user, remote_link), Ok(Some(parent_id)));
    assert_eq!(get_session_parent(user, mixed_child), Ok(Some(remote_link)));

    user.show_window(parent_window, true).unwrap();
    user.show_window(parent_child, true).unwrap();
    frame.fill(0);
    frame[WIDTH / 8] = 0x60;
    dcpu32_programs::hgc::write_user_frame(user, display_fd, frame).unwrap();
    let attached = SessionWindow {
        process: target.process,
        id: send_window_message(user, target, SENT_ATTACH_FOREIGN_WINDOW, parent_id.id, parent_id.process as i32).unwrap() as u32,
    };
    assert_eq!(get_session_parent(user, attached), Ok(Some(parent_id)));
    assert_eq!(dcpu32_programs::user_files::session_window_from_point(user, Point::new(5, 5)), Ok(Some(attached)));
    write_all(1, b"USER foreign window layer attached\n").unwrap();
    let parent_bounds = user.get_window_rect(parent_window).unwrap();
    user.move_window(parent_window, Rect::new(2, 2, 10, 10)).unwrap();
    assert_eq!(get_session_window_rect(user, attached), Ok(Rect::new(6, 6, 10, 10)));
    assert_eq!(send_window_message(user, attached, SENT_DETACH_FOREIGN_WINDOW, parent_id.id, parent_id.process as i32), Ok(1));
    assert_eq!(is_session_window(user, attached), Ok(true));
    assert_eq!(get_session_parent(user, attached), Ok(None));
    write_all(1, b"USER foreign window layer detached\n").unwrap();
    assert_eq!(send_window_message(user, attached, SENT_DETACH_FOREIGN_WINDOW, 0, 0), Ok(1));
    user.move_window(parent_window, parent_bounds).unwrap();
    assert_eq!(send_window_message(
        user, target, SENT_RENDER_CHILD_DIALOG, parent_id.id, parent_id.process as i32,
    ), Ok(0x4243));
    assert_eq!(user.window_data(parent_window), Ok(2));
    write_all(1, b"USER child layer withdrawn\n").unwrap();
    frame[WIDTH / 8] = 0;
    user.show_window(parent_child, false).unwrap();
    dcpu32_programs::hgc::present_frame(display_fd, frame).unwrap();
    user.show_window(parent_window, false).unwrap();
    assert_eq!(is_session_child(user, parent_id, mixed_child), Ok(true));

    let popup_owner = make_window(user, b"Popup owner probe");
    user.show_window(popup_owner, true).unwrap();
    let owner = user.session_window(popup_owner).unwrap();
    let popup = SessionWindow {
        id: send_window_message(user, target, SENT_CREATE_FOREIGN_POPUP, owner.id, owner.process as i32).unwrap() as u32,
        ..target
    };
    assert_eq!(get_session_parent(user, popup), Ok(Some(owner)));
    assert_eq!(is_session_child(user, owner, popup), Ok(false));
    {
        use dcpu32_win_user::{WS_CHILD, WS_POPUP};
        let bounds = get_session_window_rect(user, popup).unwrap();
        let mut previous = WS_POPUP;
        for (kind, parent, structural) in [
            (WS_CHILD, Some(owner), true),
            (0, None, false),
            (WS_CHILD | WS_POPUP, Some(owner), false),
            (WS_POPUP, Some(owner), false),
        ] {
            assert_eq!(send_window_message(user, popup, SENT_WRITE_WINDOW_TYPE_STYLE, kind, 0), Ok(previous as i32));
            assert_eq!(get_session_parent(user, popup), Ok(parent));
            assert_eq!(is_session_child(user, owner, popup), Ok(structural));
            assert_eq!(get_session_window_rect(user, popup), Ok(bounds));
            previous = kind;
        }
    }
    for visible in [false, true] {
        user.show_window(popup_owner, visible).unwrap();
        assert_eq!(is_session_window_visible(user, popup), Ok(visible));
    }
    user.destroy_window(popup_owner).unwrap();
    // The following synchronous call drains the peer's lifecycle notice.
    assert_eq!(get_session_window_rect(user, target), Ok(Rect::new(0, 0, 8, 8)));
    assert_eq!(is_session_window(user, popup), Ok(false));
    let size_owner = make_window(user, b"Size box owner probe");
    let owner = user.session_window(size_owner).unwrap();
    user.set_window_data(size_owner, SC_SIZE).unwrap();
    assert_eq!(send_window_message(user, target, SENT_TEST_FOREIGN_SIZE_BOX, owner.id, owner.process as i32), Ok(1));
    assert_eq!(user.window_data(size_owner), Ok(0));
    user.destroy_window(size_owner).unwrap();

    let removed_id = register_session_test_child(remote_link);
    let remaining_id = register_session_test_child(remote_link);
    let remaining = SessionWindow { id: u32::from_le_bytes(remaining_id), ..mixed_child };
    let mut visited = 0;
    assert_eq!(dcpu32_programs::user_files::enum_session_child_windows(user, parent_id, -17, |_, window, arg| {
        assert_eq!(arg, -17);
        assert_eq!(window, [local_child, remote_link][visited]);
        visited += 1;
        window != remote_link
    }), Ok(false));
    assert_eq!(visited, 2);

    let mut visited = 0;
    assert_eq!(dcpu32_programs::user_files::enum_session_child_windows(user, parent_id, 0, |_, window, _| {
        assert_eq!(window, [local_child, remote_link, mixed_child, remaining][visited]);
        visited += 1;
        if window == mixed_child {
            release_session_test_window(mixed_id);
            release_session_test_window(removed_id);
        }
        true
    }), Ok(true));
    assert_eq!(visited, 4);
    release_session_test_window(id);
    release_session_test_window(remaining_id);
    assert_eq!(is_session_child(user, target, session_child), Ok(false));
    assert_eq!(get_session_parent(user, mixed_child), Err(Error::InvalidWindow));
    let removed_parent = make_window(user, b"Enumerator parent");
    user.create_window(WindowSpec {
        class, parent: Some(removed_parent), rect: Rect::new(0, 0, 1, 1),
        title: b"Enumerator child", visible: false,
    }).unwrap();
    let removed_parent_id = user.session_window(removed_parent).unwrap();
    assert_eq!(dcpu32_programs::user_files::enum_session_child_windows(user, removed_parent_id, 0, |user, _, _| {
        user.destroy_window(removed_parent).unwrap();
        true
    }), Ok(true));
    assert_eq!(dcpu32_programs::user_files::enum_session_child_windows(user, removed_parent_id, 0, |_, _, _| {
        unreachable!()
    }), Err(Error::InvalidWindow));
    assert_eq!(is_session_child(user, target, grandchild), Ok(true));
    assert_eq!(is_session_child(user, grandchild, target), Ok(false));
    assert_eq!(is_session_child(user, target, target), Ok(false));
    assert_eq!(is_session_window_visible(user, parent_id), Ok(false));
    assert_eq!(is_session_window_visible(user, target), Ok(false));
    assert_eq!(is_session_window_visible(user, remote_child), Ok(false));
    let desktop = user.session_window(WindowHandle::DESKTOP).unwrap();
    assert_eq!(session_window_from_point(user, Point::new(-1, 0)), Ok(None));
    for (operation, visible) in [(1, true), (4, false), (5, true), (2, false), (3, true), (0, false)] {
        assert_eq!(send_window_message(user, target, SENT_SET_WINDOW_VISIBILITY, operation, 0), Ok(0));
        assert_eq!(is_session_window_visible(user, target), Ok(visible));
        assert_eq!(is_session_window_visible(user, remote_child), Ok(visible));
        assert_eq!(session_window_from_point(user, Point::new(1, 1)), Ok(Some(if visible { remote_child } else { desktop })));
        assert_eq!(session_window_from_point(user, Point::new(3, 6)), Ok(Some(if visible { target } else { desktop })));
    }
    assert_eq!(is_session_window_enabled(user, parent_id), Ok(true));
    assert_eq!(enable_session_window(user, parent_id, false), Ok(false));
    assert_eq!(enable_session_window(user, parent_id, true), Ok(true));
    assert_eq!(user.window_data(parent_window), Ok(4));
    assert_eq!(is_session_window_enabled(user, target), Ok(true));
    assert_eq!(send_window_message(user, target, SENT_SET_WINDOW_VISIBILITY, 1, 0), Ok(0));
    assert_eq!(session_window_from_point(user, Point::new(1, 1)), Ok(Some(remote_child)));
    assert_eq!(user.set_sys_modal_window(Some(parent_window)), Ok(None));
    assert_eq!(session_window_from_point(user, Point::new(1, 1)), Ok(Some(target)));
    use dcpu32_programs::user_files::{get_session_system_modal, set_session_system_modal, transfer_session_system_modal};
    assert_eq!(transfer_session_system_modal(user, parent_window, remote_child), Ok(Some(parent_id)));
    assert_eq!(get_session_system_modal(), Ok(Some(remote_child)));
    assert_eq!(transfer_session_system_modal(user, parent_window, target), Err(Error::WindowSession(dcpu32_user::EAGAIN)));
    assert_eq!(session_window_from_point(user, Point::new(1, 1)), Ok(Some(target)));
    assert_eq!(send_window_message(user, remote_child, SENT_RETURN_MODAL, parent_id.id, parent_id.process as i32), Ok(0));
    assert_eq!(get_session_system_modal(), Ok(Some(parent_id)));
    user.receive_session_system_modal(Some(parent_id));
    assert_eq!(user.set_sys_modal_window(None), Ok(Some(parent_window)));
    assert_eq!(send_window_message(user, target, SENT_ACTIVATE_MODAL, 0, 0), Ok(0));
    assert_eq!(get_session_system_modal(), Ok(None));
    assert_eq!(user.set_sys_modal_window(Some(parent_window)), Ok(None));
    assert_eq!(send_window_message(user, target, SENT_ACTIVATE_MODAL, 0, 0), Ok(1));
    assert_eq!(get_session_system_modal(), Ok(Some(target)));
    assert_eq!(set_session_system_modal(user, Some(remote_child)), Ok(Some(target)));
    assert_eq!(get_session_system_modal(), Ok(Some(remote_child)));
    assert_eq!(set_session_system_modal(user, None), Ok(Some(remote_child)));
    assert_eq!(get_session_system_modal(), Ok(None));
    assert_eq!(set_session_system_modal(user, Some(parent_id)), Ok(None));
    assert_eq!(user.set_sys_modal_window(None), Ok(Some(parent_window)));
    assert_eq!(session_window_from_point(user, Point::new(1, 1)), Ok(Some(remote_child)));
    assert_eq!(enable_session_window(user, target, false), Ok(false));
    assert_eq!(enable_session_window(user, target, false), Ok(true));
    assert_eq!(is_session_window_enabled(user, target), Ok(false));
    assert_eq!(is_session_window_enabled(user, remote_child), Ok(true));
    assert_eq!(session_window_from_point(user, Point::new(1, 1)), Ok(Some(target)));
    assert_eq!(enable_session_window(user, remote_child, false), Ok(false));
    assert_eq!(enable_session_window(user, target, true), Ok(true));
    assert_eq!(is_session_window_enabled(user, target), Ok(true));
    assert_eq!(is_session_window_enabled(user, remote_child), Ok(false));
    assert_eq!(session_window_from_point(user, Point::new(1, 1)), Ok(Some(target)));
    assert_eq!(send_window_message(user, target, SENT_SET_WINDOW_VISIBILITY, 0, 0), Ok(0));
    assert_eq!(send_window_message(user, target, SENT_COUNT_ENABLE, 0, 0), Ok(2));
    assert_eq!(send_window_message(user, remote_child, SENT_COUNT_ENABLE, 0, 0), Ok(1));
    assert_eq!(send_window_message(user, target, SENT_WRITE_WINDOW_STATE_STYLE, 1, 0), Ok(0));
    assert_eq!(is_session_window_enabled(user, target), Ok(false));
    assert_eq!(send_window_message(user, target, SENT_WRITE_WINDOW_STATE_STYLE, 0, 0), Ok(1));
    assert_eq!(is_session_window_enabled(user, target), Ok(true));
    assert_eq!(send_window_message(user, target, SENT_COUNT_ENABLE, 0, 0), Ok(2));
    assert_eq!(send_window_message(user, target, SENT_WRITE_WINDOW_STATE_STYLE, 1, 1), Ok(0));
    assert_eq!(is_session_window_visible(user, target), Ok(true));
    assert_eq!(send_window_message(user, target, SENT_WRITE_WINDOW_STATE_STYLE, 0, 1), Ok(1));
    assert_eq!(is_session_window_visible(user, target), Ok(false));
    assert_eq!(send_window_message(user, target, SENT_WRITE_WINDOW_STATE_STYLE, 1, 1), Ok(0));
    assert_eq!(is_session_window_visible(user, target), Ok(true));
    let bounds = get_session_window_rect(user, target).unwrap();
    assert_eq!(send_window_message(user, target, SENT_WRITE_WINDOW_STATE_STYLE, 1, 2), Ok(0));
    assert_eq!(is_session_window_visible(user, target), Ok(false));
    assert_eq!(get_session_window_rect(user, target), Ok(bounds));
    assert_eq!(send_window_message(user, target, SENT_WRITE_WINDOW_STATE_STYLE, 0, 2), Ok(1));
    assert_eq!(is_session_window_visible(user, target), Ok(true));
    assert_eq!(get_session_window_rect(user, target), Ok(bounds));
    assert_eq!(send_window_message(user, target, SENT_WRITE_WINDOW_STATE_STYLE, 0, 1), Ok(1));
    let first_in_session = |user: &mut User| {
        let mut first = None;
        assert_eq!(enum_session_windows(user, 0, |_, window, _| {
            first = Some(window);
            false
        }), Ok(false));
        first
    };
    assert_eq!(first_in_session(user), Some(target));
    assert_eq!(find_session_window(user, Some(b"sEnTpRoBe"), None), Ok(Some(target)));
    assert_eq!(find_session_window(user, None, Some(b"Broadcast child")), Ok(None));
    user.bring_window_to_top(parent_window).unwrap();
    assert_eq!(first_in_session(user), Some(parent_id));
    assert_eq!(find_session_window(user, Some(b"SENTPROBE"), None), Ok(Some(parent_id)));
    assert_eq!(find_session_window(user, None, Some(b"BROADCAST PRIMARY")), Ok(Some(target)));
    assert_eq!(send_app_message(user, target, SENT_RETURN, 0xfedc_ba98, -19), Ok(-19 ^ 0xfedc_ba98_u32 as i32));
    user.set_windows_hook(dcpu32_win_user::WH_CALLWNDPROC, Some(|user, message, _| {
        if message.id == SENT_RETURN && message.window.is_none() {
            let target = user.session_hook_target().unwrap();
            assert_ne!(target.process, dcpu32_user::getpid().unwrap());
            assert_ne!(target.id, 0);
            if message.wparam == 1 {
                message.id = WM_CLOSE;
            } else {
                message.wparam ^= 0xa5a5_a5a5;
                message.lparam = -23;
            }
        }
        false
    })).unwrap();
    assert_eq!(send_window_message(user, target, SENT_RETURN, 1, 0), Err(Error::InvalidParameter));
    assert_eq!(send_window_message(user, target, SENT_RETURN, 2, 0), Ok(-23 ^ (0xa5a5_a5a7_u32 as i32)));
    assert_eq!(user.session_hook_target(), None);
    user.set_windows_hook(dcpu32_win_user::WH_CALLWNDPROC, None).unwrap();
    assert_eq!(send_window_message(user, target, SENT_NESTED, parent_id.id, parent_id.process as i32), Ok(-125 ^ 0x8765_4321_u32 as i32));
    let popup = find_session_window(user, None, Some(b"Broadcast popup")).unwrap().unwrap();
    assert_eq!(get_session_parent(user, popup), Ok(Some(target)));
    assert_eq!(is_session_child(user, target, popup), Ok(false));
    assert_eq!(any_session_popup(user), Ok(false));
    assert_eq!(send_window_message(user, popup, SENT_SET_WINDOW_VISIBILITY, 1, 0), Ok(0));
    user.show_window(parent_window, true).unwrap();
    assert_eq!(session_window_from_point(user, Point::new(7, 7)), Ok(Some(popup)));
    assert_eq!(session_window_from_point(user, Point::new(6, 6)), Ok(Some(parent_id)));
    assert_eq!(user.set_sys_modal_window(Some(parent_window)), Ok(None));
    assert_eq!(session_window_from_point(user, Point::new(6, 6)), Ok(Some(popup)));
    assert_eq!(user.set_sys_modal_window(None), Ok(Some(parent_window)));
    assert_eq!(session_window_from_point(user, Point::new(6, 6)), Ok(Some(parent_id)));
    user.show_window(parent_window, false).unwrap();
    assert_eq!(send_window_message(user, target, SENT_EARLY, unblock as u32, 0), Ok(-77));
    // The target cannot service incoming calls until this process writes to signal.
    assert!(!user.any_popup());
    assert_eq!(any_session_popup(user), Ok(true));
    assert_eq!(is_session_window(user, parent_id), Ok(true));
    assert_eq!(is_session_window(user, target), Ok(true));
    assert_eq!(is_session_window(user, remote_child), Ok(true));
    assert_eq!(is_session_window(user, SessionWindow { process: parent_id.process, ..target }), Ok(false));
    assert_eq!(is_session_window(user, SessionWindow { id: 0, ..target }), Ok(false));
    write_all(signal, &[1]).unwrap();
    close(signal).unwrap();
    assert_eq!(send_window_message(user, popup, SENT_SET_WINDOW_VISIBILITY, 0, 0), Ok(0));
    assert_eq!(any_session_popup(user), Ok(false));
    assert_eq!(send_window_message(user, target, SENT_SET_MENU_VISIBILITY, 1, 0), Ok(0));
    assert_eq!(session_client_to_screen(user, target, Point::new(0, 0)), Ok(Point::new(0, 8)));
    assert_eq!(session_screen_to_client(user, target, Point::new(0, 8)), Ok(Point::new(0, 0)));
    assert_eq!(send_window_message(user, popup, SENT_SET_WINDOW_VISIBILITY, 0, 0), Ok(0));
    assert_eq!(is_session_window_visible(user, popup), Ok(false));
    assert_eq!(any_session_popup(user), Ok(true));
    assert_eq!(send_window_message(user, target, SENT_SET_MENU_VISIBILITY, 0, 0), Ok(0));
    assert_eq!(any_session_popup(user), Ok(false));
    verify_post_broadcast(user, parent_window, parent_child, target);
    let value = 0xfedc_ba98;
    assert_eq!(user.send_message(WindowHandle::BROADCAST, SENT_BROADCAST, value, i32::MIN + 17), Ok(1));
    assert_eq!(user.window_data(parent_window), Ok(value));
    assert_eq!(user.window_data(parent_child), Ok(0));
    assert_eq!(send_window_message(user, target, SENT_BROADCAST_CHECK, 0, 0), Ok(value as i32));
    let front = first_in_session(user);
    assert_eq!(send_window_message(user, target, SENT_RENAME_WINDOW, 0, 0), Ok(0));
    assert_eq!(find_session_window(user, None, Some(b"Broadcast primary")), Ok(None));
    assert_eq!(find_session_window(user, Some(b"sentprobe"), Some(b"r\xe9named")), Ok(Some(target)));
    assert_eq!(first_in_session(user), front);
    verify_session_window_text(user, target);
    let remote_edit = verify_session_edit_text(user, target);
    let mut created = None;
    let mut saw_created = false;
    assert_eq!(dcpu32_programs::user_files::enum_session_child_windows(user, remote_child, 0, |user, window, _| {
        if window == grandchild {
            let id = send_window_message(user, window, SENT_CREATE_EDIT, 0, 0).unwrap();
            created = Some(SessionWindow { id: id as u32, ..window });
        } else {
            assert_eq!(Some(window), created);
            saw_created = true;
        }
        true
    }), Ok(true));
    assert!(saw_created);

    let local_state = user.window_data(parent_window).unwrap();
    user.set_window_data(parent_window, 0).unwrap();
    for (state, accepted, notice) in [(END_SESSION_VETO, false, 1), (0, true, 2)] {
        assert_eq!(send_window_message(user, target, SENT_UPDATE_LIVE_TEXT, state, 0), Ok(0));
        assert_eq!(send_window_message(user, popup, SENT_UPDATE_LIVE_TEXT, 0, 0), Ok(0));
        assert_eq!(negotiate_session_end(user), Ok(accepted));
        assert_eq!(user.window_data(parent_window), Ok(0));
        assert_eq!(send_window_message(user, target, SENT_COUNT_ENABLE, 0, 0),
            Ok((state | END_SESSION_QUERIED | notice) as i32));
        let popup_state = notice | if accepted { END_SESSION_QUERIED } else { 0 };
        assert_eq!(send_window_message(user, popup, SENT_COUNT_ENABLE, 0, 0), Ok(popup_state as i32));
    }
    user.set_window_data(parent_window, local_state).unwrap();
    verify_remote_owner_dialog(user, target, remote_child);

    let attached = user.create_window(WindowSpec {
        class, parent: Some(parent_window), rect: Rect::new(0, 0, 1, 1),
        title: b"Foreign parent teardown", visible: false,
    }).unwrap();
    const ORPHAN_DESTROYED: u32 = 0x3c7f_ec01;
    user.set_window_procedure(attached, |user, message| {
        if message.id == dcpu32_win_user::WM_DESTROY {
            let parent = user.get_parent(message.window.unwrap()).unwrap().unwrap();
            user.set_window_data(parent, ORPHAN_DESTROYED).unwrap();
        }
        User::def_window_proc(user, message)
    }).unwrap();
    let attached_id = user.session_window(attached).unwrap();
    set_session_test_parent(attached_id.id.to_le_bytes(), remote_child);
    assert_eq!(get_session_parent(user, attached_id), Ok(Some(remote_child)));


    let parameter = i32::MIN + 0x10203;
    let mut visited = 0;
    assert_eq!(enum_session_windows(user, parameter, |_, _, passed| {
        assert_eq!(passed, parameter);
        visited += 1;
        false
    }), Ok(false));
    assert_eq!(visited, 1);

    assert_eq!(send_window_message(user, popup, SENT_SET_WINDOW_VISIBILITY, 1, 0), Ok(0));
    assert_eq!(any_session_popup(user), Ok(true));
    visited = 0;
    let mut added = None;
    assert_eq!(enum_session_windows(user, parameter, |user, window, passed| {
        assert_eq!(passed, parameter);
        visited += 1;
        if window.process == target.process {
            assert!(added.is_none());
            assert_eq!(send_window_message(user, target, SENT_EXIT, 0, 0), Err(Error::WindowSession(ESRCH)));
            assert_eq!(waitpid(child, 0), Ok((child, 0)));
            added = Some(make_window(user, b"Enum added"));
        } else {
            assert_eq!(window, parent_id);
        }
        true
    }), Ok(true));
    assert_eq!(visited, 2);
    if user.is_window(attached) {
        let incoming = SentMessageSource::open(user).unwrap();
        assert_eq!(incoming.is_ready(), Ok(true));
        assert_eq!(incoming.dispatch(user), Ok(true));
    }
    assert!(!user.is_window(attached));
    assert_eq!(user.window_data(parent_window), Ok(ORPHAN_DESTROYED));
    assert_eq!(is_session_window(user, attached_id), Ok(false));
    assert_eq!(is_session_window_visible(user, target), Err(Error::InvalidWindow));
    assert_eq!(find_session_window(user, Some(b"Idle Peer Class"), Some(b"Broadcast sender")), Ok(Some(parent_id)));
    assert_eq!(is_session_window_visible(user, remote_child), Err(Error::InvalidWindow));
    write_all(1, b"USER session visibility verified\n").unwrap();
    assert_eq!(is_session_window_enabled(user, remote_child), Err(Error::InvalidWindow));
    assert_eq!(enable_session_window(user, remote_child, true), Err(Error::InvalidWindow));
    write_all(1, b"USER session enabled state verified\n").unwrap();
    assert_eq!(is_session_window(user, target), Ok(false));
    assert_eq!(is_session_window(user, remote_child), Ok(false));
    write_all(1, b"USER session window existence verified\n").unwrap();
    assert_eq!(any_session_popup(user), Ok(false));
    write_all(1, b"USER session popup query verified\n").unwrap();
    assert_eq!(get_session_parent(user, grandchild), Err(Error::InvalidWindow));
    assert_eq!(is_session_child(user, target, grandchild), Ok(false));
    write_all(1, b"USER session window family verified\n").unwrap();
    assert_eq!(get_session_window_rect(user, grandchild), Err(Error::InvalidWindow));
    assert_eq!(get_session_client_rect(user, grandchild), Err(Error::InvalidWindow));
    assert_eq!(session_client_to_screen(user, grandchild, client_point), Err(Error::InvalidWindow));
    assert_eq!(session_screen_to_client(user, grandchild, screen_point), Err(Error::InvalidWindow));
    write_all(1, b"USER session geometry verified\n").unwrap();
    assert_eq!(get_session_class_name(user, grandchild, &mut name), Err(Error::InvalidWindow));
    write_all(1, b"USER session class names verified\n").unwrap();
    assert_eq!(get_session_window_text(user, remote_edit, &mut name), Err(Error::InvalidWindow));
    assert_eq!(get_session_window_text_length(user, remote_edit), Err(Error::InvalidWindow));
    assert_eq!(set_session_window_text(user, remote_edit, b""), Err(Error::InvalidWindow));
    write_all(1, b"USER session window text verified\n").unwrap();

    let added = added.unwrap();
    let added_id = user.session_window(added).unwrap();
    let mut seen = [None; 2];
    let mut visited = 0;
    assert_eq!(enum_session_windows(user, 0, |_, window, _| {
        seen[visited] = Some(window);
        visited += 1;
        true
    }), Ok(true));
    assert_eq!(seen, [Some(added_id), Some(parent_id)]);
    user.destroy_window(added).unwrap();
    user.destroy_window(parent_window).unwrap();
    write_all(1, b"USER sent session messages verified\n").unwrap();
}

#[inline(never)]
fn verify_post_broadcast(
    user: &mut User, window: WindowHandle, child: WindowHandle, target: dcpu32_win_user::SessionWindow,
) {
    use dcpu32_programs::user_files::{enum_session_windows, post_window_message_retail, send_window_message};
    let filter = |window| MessageFilter::from_oem_bounds(Some(window), POSTED_BROADCAST, POSTED_BROADCAST);
    let value = 0xfedc_ba98;
    assert_eq!(post_window_message_retail(user, WindowHandle::BROADCAST, POSTED_BROADCAST, value, i32::MIN), Ok(()));
    let posted = user.peek_message(filter(window), true).unwrap();
    assert_eq!((posted.window, posted.wparam, posted.lparam), (Some(window), value, i32::MIN));
    assert!(user.peek_message(filter(child), true).is_none());
    let broadcast = MessageFilter::from_oem_bounds(None, POSTED_BROADCAST, POSTED_BROADCAST);
    while let Some(posted) = user.peek_message(broadcast, true) {
        assert_ne!(posted.window, Some(child));
    }
    assert_eq!(send_window_message(user, target, SENT_POSTED_BROADCAST_CHECK, value, i32::MIN), Ok(1));
    assert_eq!(post_window_message_retail(user, child, POSTED_BROADCAST, 17, -2), Ok(()));
    let posted = user.peek_message(filter(child), true).unwrap();
    assert_eq!((posted.window, posted.wparam, posted.lparam), (Some(child), 17, -2));

    user.bring_window_to_top(window).unwrap();
    let local = user.session_window(window).unwrap();
    let mut reached_local = false;
    assert_eq!(enum_session_windows(user, 0, |_, entry, _| {
        if entry == target {
            assert!(reached_local);
            return false;
        }
        reached_local |= entry == local;
        true
    }), Ok(false));

    let capacity = dcpu32_win_user::MAX_MESSAGE_QUEUE as u32;
    let occupied = capacity - user.available_message_slots();
    user.set_message_queue_capacity(occupied + 1).unwrap();
    let marker = POSTED_BROADCAST + 2;
    user.post_message(Message::application(marker, 1, 0)).unwrap();
    assert_eq!(post_window_message_retail(user, WindowHandle::BROADCAST, POSTED_BROADCAST, value + 1, -3), Ok(()));
    assert_eq!(send_window_message(user, target, SENT_POSTED_BROADCAST_CHECK, value + 1, -3), Ok(1));
    user.set_message_queue_capacity(capacity).unwrap();
    let marker = MessageFilter::application_messages(Some((marker, marker)));
    assert_eq!(user.peek_message(marker, true).unwrap().wparam, 1);
    receive_session_messages(user).unwrap();
    assert!(user.peek_message(filter(window), true).is_none());
}

#[inline(never)]
fn verify_session_window_text(user: &mut User, remote: dcpu32_win_user::SessionWindow) {
    use dcpu32_programs::user_files::{
        find_session_window, get_session_class_name, get_session_window_text, get_session_window_text_length,
        send_window_message, set_session_window_text,
    };
    use dcpu32_win_user::{OemLeadBytes, SessionWindow};

    let mut original = [0; 97];
    let length = get_session_window_text(user, remote, &mut original).unwrap() as usize;
    let mut caption = [b'A'; 127];
    caption[126] = b'Z';
    assert_eq!(set_session_window_text(user, remote, &caption), Ok(()));
    let remote_class = Some(b"sentprobe".as_slice());
    assert_eq!(find_session_window(user, remote_class, Some(&caption)), Ok(Some(remote)));
    assert_eq!(find_session_window(user, remote_class, Some(&caption[..96])), Ok(None));
    assert_eq!(set_session_window_text(user, remote, &original[..length]), Ok(()));

    let class = user.register_class(LIVE_TEXT_CLASS, Class { procedure: sent_probe_proc }).unwrap();
    let window = user.create_window(WindowSpec {
        class,
        parent: None,
        rect: Rect::new(0, 0, 8, 8),
        title: b"\x81AZ",
        visible: false,
    }).unwrap();
    let local = user.session_window(window).unwrap();
    let id = send_window_message(user, remote, SENT_CREATE_LIVE_TEXT, 0, 0).unwrap();
    let live = SessionWindow { id: id as u32, ..remote };
    let mut name = [0xff; 64];
    assert_eq!(get_session_class_name(user, live, &mut name), Ok(5));
    assert_eq!(&name[..7], b"Live\xc9\0\xff");
    assert_eq!(get_session_class_name(user, local, &mut name[..3]), Ok(2));
    assert_eq!(&name[..4], b"Li\0e");
    assert_eq!(get_session_class_name(user, live, &mut name[..1]), Ok(0));
    assert_eq!(&name[..2], b"\0i");
    assert_eq!(get_session_class_name(user, live, &mut []), Ok(0));
    let class_name = Some(&b"lIvE\xe9"[..]);
    user.set_oem_lead_bytes(OemLeadBytes::new([0x81, 0x9f], [0xe0, 0xfc]));
    assert_eq!(find_session_window(user, class_name, None), Ok(Some(live)));
    assert_eq!(find_session_window(user, class_name, Some(b"\x81Az")), Ok(Some(local)));
    assert_eq!(find_session_window(user, class_name, Some(b"\x81az")), Ok(Some(live)));
    assert_eq!(find_session_window(user, class_name, Some(b"Published caption")), Ok(None));
    let mut text = [0xff; 6];
    assert_eq!(get_session_window_text_length(user, live), Ok(3));
    assert_eq!(set_session_window_text(user, live, b"\x81AZ"), Ok(()));
    assert_eq!(get_session_window_text_length(user, live), Ok(17));
    assert_eq!(get_session_window_text(user, live, &mut text), Ok(3));
    assert_eq!(&text, b"\x81AZ\0\xff\xff");
    assert_eq!(set_session_window_text(user, live, b"Rejected"), Err(dcpu32_win_user::Error::InvalidParameter));
    assert_eq!(find_session_window(user, class_name, Some(b"\x81Az")), Ok(Some(live)));
    assert_eq!(find_session_window(user, class_name, Some(b"\x81az")), Ok(None));
    assert_eq!(send_window_message(user, live, SENT_DESTROY_LIVE_TEXT, 0, 0), Ok(0));
    assert_eq!(find_session_window(user, class_name, Some(b"\x81Az")), Ok(Some(local)));
    assert_eq!(set_session_window_text(user, local, b"Caption"), Ok(()));
    assert_eq!(get_session_window_text_length(user, local), Ok(7));
    assert_eq!(get_session_window_text(user, local, &mut text), Ok(5));
    assert_eq!(&text, b"Capti\0");
    user.set_oem_lead_bytes(OemLeadBytes::SINGLE_BYTE);
    user.destroy_window(window).unwrap();

    use dcpu32_programs::user_files::find_session_window_by_class;
    use dcpu32_win_user::{ClassSelector, Error};
    let id = send_window_message(user, remote, SENT_CREATE_LIVE_TEXT, 1, 0).unwrap();
    let live = SessionWindow { id: id as u32, ..remote };
    assert_eq!(get_session_class_name(user, live, &mut name[..4]), Ok(2));
    assert_eq!(&name[..4], b"#2\0e");
    assert_eq!(get_session_class_name(user, live, &mut name[..2]), Ok(1));
    assert_eq!(&name[..4], b"#\0\0e");
    let atom = Some(ClassSelector::IntegerAtom(2));
    assert_eq!(find_session_window_by_class(user, atom, None), Ok(Some(live)));
    assert_eq!(find_session_window(user, Some(b"#00002"), None), Ok(Some(live)));
    assert_eq!(find_session_window_by_class(user, Some(ClassSelector::IntegerAtom(0xc300)), None), Err(Error::InvalidParameter));
    assert_eq!(send_window_message(user, live, SENT_UPDATE_LIVE_TEXT, 2, 0), Ok(0));
    assert_eq!(find_session_window_by_class(user, atom, Some(&[b'a'; 128])), Ok(Some(live)));
    assert_eq!(find_session_window_by_class(user, Some(ClassSelector::IntegerAtom(0)), Some(&[b'a'; 128])), Ok(Some(live)));
    for name in [b"#".as_slice(), b"#0", b"#49152", b"#65536"] {
        assert_eq!(find_session_window(user, Some(name), Some(&[b'a'; 128])), Ok(Some(live)));
    }
    assert_eq!(find_session_window(user, Some(b"#65538"), Some(&[b'a'; 255])), Ok(Some(live)));
    assert_eq!(send_window_message(user, live, SENT_UPDATE_LIVE_TEXT, 3, 0), Ok(0));
    assert_eq!(find_session_window_by_class(user, atom, Some(&[b'a'; 128])), Ok(None));
    assert_eq!(send_window_message(user, live, SENT_DESTROY_LIVE_TEXT, 0, 0), Ok(0));
}

#[inline(never)]
fn verify_session_edit_pixels(user: &mut User, gdi: &mut Gdi<'_>, dc: DcHandle) {
    use dcpu32_programs::user_files::{
        comp_update_rect_session_oem, post_window_message, replace_session_edit_selection, send_window_message,
        send_window_message_on_display, set_session_edit_selection, set_session_window_text,
    };
    use dcpu32_user::ninep::{SessionMessage, USER_CALL_BYTES, USER_REPLY_BYTES, USER_SEND_PATH};
    use dcpu32_win_user::{ES_MULTILINE, SessionWindow, UpdateOptions, WM_HSCROLL, WM_SETREDRAW};
    const START_REFRESH: u32 = WM_USER + 96;
    const WAIT_FOR_REFRESH: u32 = WM_USER + 97;
    const CHECK_DAMAGE: u32 = WM_USER + 98;
    const DRAW_ON_DISPLAY: u32 = WM_USER + 99;
    const QUEUED_DURING_DRAW: u32 = WM_USER + 100;
    const DRAW_REPLY: i32 = 0x5678;
    const DRAW_POINT: Point = Point::new(700, 330);

    struct Console;
    impl core::fmt::Write for Console {
        fn write_str(&mut self, text: &str) -> core::fmt::Result {
            write_all(1, text.as_bytes()).map_err(|_| core::fmt::Error)
        }
    }
    use core::fmt::Write;

    let requester = user.session_window(WindowHandle::DESKTOP).unwrap();
    let (receive, announce) = dcpu32_user::pipe().unwrap();
    let child = fork().unwrap();
    if child == 0 {
        close(receive).unwrap();
        let class = user.register_class(b"SentEditPixels", Class { procedure: |user, message| {
            if message.id == CHECK_DAMAGE {
                let parent = message.window.unwrap();
                let edit = user.children(parent).next().unwrap();
                let expected = match message.wparam {
                    0 => None,
                    1 | 2 => {
                        let top_left = user.screen_to_client(edit, Point::new(4, 6)).unwrap();
                        let right = if message.wparam == 1 { 12 } else { 8 };
                        let bottom_right = user.screen_to_client(edit, Point::new(right, 14)).unwrap();
                        Some(Rect::new(top_left.x, top_left.y, bottom_right.x, bottom_right.y))
                    }
                    _ => unreachable!(),
                };
                assert_eq!(user.get_update_rect(edit), Ok(expected));
                return 1;
            }
            User::def_window_proc(user, message)
        } }).unwrap();
        let parent = user.create_window(WindowSpec {
            class, parent: None, rect: Rect::new(0, 0, 80, 60), title: b"", visible: true,
        }).unwrap();
        let edit = user.create_window_with_styles(WindowSpec {
            class: ClassHandle::EDIT, parent: Some(parent), rect: Rect::new(0, 0, 80, 60),
            title: b"abcd\r\nefgh\r\nijkl", visible: true,
        }, ES_MULTILINE).unwrap();
        assert!(!user.any_popup());
        user.set_focus(Some(edit)).unwrap();
        user.set_edit_selection(edit, 7, 7).unwrap();
        user.set_windows_hook(dcpu32_win_user::WH_CALLWNDPROC, Some(|user, message, _| {
            if message.id == QUEUED_DURING_DRAW {
                assert_eq!(user.reply_message(-1), Ok(false));
            }
            if message.id == WM_PAINT {
                if let Some(parent) = message.window.and_then(|window| user.get_parent(window).ok().flatten()) {
                    user.set_window_data(parent, user.window_data(parent).unwrap() + 1).unwrap();
                }
            }
            if message.id == dcpu32_win_user::WM_ERASEBKGND {
                if let Some(window) = message.window.filter(|&window| user.get_class_name(window) == Ok(b"EDIT")) {
                    user.set_window_data(window, user.window_data(window).unwrap() + 1).unwrap();
                }
            }
            false
        })).unwrap();
        let incoming = SentMessageSource::open(user).unwrap();
        write_all(announce, &user.session_window(edit).unwrap().id.to_le_bytes()).unwrap();
        close(announce).unwrap();

        let metrics = gdi.text_metrics(dc).unwrap();
        let destination = user.client_to_screen(edit, Point::new(40, 1)).unwrap();
        for (offset, exposed) in [
            (Point::new(metrics.average_width as i32, 0), Point::new(78, 20)),
            (Point::new(0, metrics.height as i32), Point::new(42, 59)),
        ] {
            user.paint(edit, gdi, dc, |_, _, _| unreachable!()).unwrap();
            gdi.set_pixel(dc, destination, ColorRef::BLACK).unwrap();
            let source = Point::new(destination.x + offset.x, destination.y + offset.y);
            let exposed = user.client_to_screen(edit, exposed).unwrap();
            let background = gdi.get_pixel(dc, exposed).unwrap();
            let marker = if background == ColorRef::WHITE { ColorRef::BLACK } else { ColorRef::WHITE };
            gdi.set_pixel(dc, exposed, marker).unwrap();
            gdi.set_pixel(dc, source, ColorRef::WHITE).unwrap();
            let mut fds = [PollFd::new(incoming.fd(), POLLIN)];
            assert_eq!(poll(&mut fds, -1), Ok(1));
            let caret = user.get_caret_pos().unwrap();
            assert_eq!(incoming.dispatch_on_display(user, gdi, dc), Ok(true));
            assert_eq!(user.get_caret_pos(), Some(Point::new(caret.x - offset.x, caret.y - offset.y)));
            assert_eq!(gdi.get_pixel(dc, destination), Ok(ColorRef::WHITE));
            assert_eq!(gdi.get_pixel(dc, exposed), Ok(background));
            assert_eq!(user.get_update_rect(edit), Ok(None));
            assert!(user.take_display_redraw());
        }
        assert!(!user.any_popup());
        assert_eq!(user.window_data(parent), Ok(2));
        let background = user.get_sys_color(dcpu32_win_user::COLOR_WINDOW);
        let pixel = if background == ColorRef::WHITE { ColorRef::BLACK } else { ColorRef::WHITE };
        gdi.set_pixel(dc, destination, pixel).unwrap();
        let dispatch = |user: &mut User, gdi: &mut Gdi<'_>| {
            let mut fds = [PollFd::new(incoming.fd(), POLLIN)];
            assert_eq!(poll(&mut fds, -1), Ok(1));
            assert_eq!(incoming.dispatch_on_display(user, gdi, dc), Ok(true));
        };
        dispatch(user, gdi); // WM_SETREDRAW(0)
        dispatch(user, gdi); // SetWindowText
        let paints = MessageFilter::from_oem_bounds(Some(edit), WM_PAINT, WM_PAINT);
        assert!(user.is_window_visible(edit));
        assert_eq!(user.get_focus(), Some(edit));
        assert_eq!(user.get_window_text(edit), Ok(&b""[..]));
        assert!(user.get_update_rect(edit).unwrap().is_some());
        assert!(user.peek_message(paints, false).is_none());
        user.paint(edit, gdi, dc, |_, _, _| unreachable!()).unwrap();
        assert_eq!(gdi.get_pixel(dc, destination), Ok(pixel));
        dispatch(user, gdi); // WM_SETREDRAW(2)
        assert!(user.peek_message(paints, false).is_some());
        user.paint(edit, gdi, dc, |_, _, _| unreachable!()).unwrap();
        assert_eq!(gdi.get_pixel(dc, destination), Ok(background));
        assert_eq!(user.get_update_rect(edit), Ok(None));
        dispatch(user, gdi); // SetWindowText
        user.paint(edit, gdi, dc, |_, _, _| unreachable!()).unwrap();
        let sample = user.client_to_screen(edit, Point::new(1, 1)).unwrap();
        let before = gdi.get_pixel(dc, sample).unwrap();
        dispatch(user, gdi); // 32-bit selection
        assert_eq!(gdi.get_pixel(dc, sample), Ok(ColorRef::from_raw(!before.raw())));
        assert_eq!(user.get_update_rect(edit), Ok(None));
        let next_row = user.client_to_screen(edit, Point::new(40, metrics.height as i32 + 1)).unwrap();
        let next_background = gdi.get_pixel(dc, next_row).unwrap();
        let marker = ColorRef::from_raw(!next_background.raw());
        gdi.set_pixel(dc, next_row, marker).unwrap();
        dispatch(user, gdi); // EM_REPLACESEL
        assert_eq!(user.get_window_text(edit), Ok(&b"   \r\n  \r\n  "[..]));
        assert_eq!(gdi.get_pixel(dc, sample), Ok(before));
        assert_eq!(gdi.get_pixel(dc, next_row), Ok(marker));
        assert_eq!(user.get_update_rect(edit), Ok(None));
        user.set_window_data(edit, 0).unwrap();
        let posts = SessionMessageSource::open(user).unwrap();
        let signal = MessageFilter::from_oem_bounds(Some(edit), START_REFRESH, START_REFRESH);
        let mut fds = [PollFd::new(posts.fd(), POLLIN)];
        let source = loop {
            if let Some(message) = user.peek_message(signal, true) {
                break SessionWindow { id: message.wparam, ..requester };
            }
            assert_ne!(poll(&mut fds, -1), Ok(0));
            posts.receive(user).unwrap();
        };
        set_session_test_parent(user.session_window(parent).unwrap().id.to_le_bytes(), source);
        user.set_window_procedure_on_display(parent, Some(|user, message, gdi, dc| {
            if message.id == DRAW_ON_DISPLAY {
                let message = Message::window(message.window.unwrap(), QUEUED_DURING_DRAW, 0, 0);
                assert_eq!(user.dispatch_message(message), Ok(0));
                gdi.set_pixel(dc, DRAW_POINT, ColorRef::WHITE).unwrap();
                assert_eq!(user.reply_message(DRAW_REPLY), Ok(true));
                return 0;
            }
            let window = message.window.unwrap();
            let procedure = user.get_window_procedure(window).unwrap();
            user.call_window_proc(procedure, message)
        })).unwrap();
        assert_eq!(send_window_message_on_display(user, requester, WAIT_FOR_REFRESH, 0, 0, gdi, dc), Ok(1));
        assert_eq!(gdi.get_pixel(dc, DRAW_POINT), Ok(ColorRef::WHITE));
        assert!(user.window_data(edit).unwrap() > 0);
        assert_eq!(user.get_update_rect(edit), Ok(Some(user.get_client_rect(edit).unwrap())));
        assert!(user.peek_message(paints, false).is_some());
        user.destroy_window(parent).unwrap();
        dcpu32_user::exit(0);
    }
    close(announce).unwrap();
    let mut id = [0; 4];
    assert_eq!(read(receive, &mut id), Ok(id.len()));
    close(receive).unwrap();
    let target = SessionWindow { process: child as u32, id: u32::from_le_bytes(id) };
    let class = user.find_class(b"Panel").unwrap();
    let popup = user.create_popup_window(WindowSpec {
        class, parent: None, rect: Rect::new(100, 10, 140, 40), title: b"", visible: true,
    }, None).unwrap();
    for message in [WM_HSCROLL, WM_VSCROLL] {
        assert_eq!(send_window_message(user, target, message, SB_LINEDOWN, 0), Ok(0x10001));
    }
    assert_eq!(send_window_message(user, target, WM_SETREDRAW, 0, 0), Ok(0));
    assert_eq!(set_session_window_text(user, target, b""), Ok(()));
    assert_eq!(send_window_message(user, target, WM_SETREDRAW, 2, 0), Ok(0));
    assert_eq!(set_session_window_text(user, target, b"  \r\n  \r\n  "), Ok(()));
    assert_eq!(set_session_edit_selection(user, target, 0, 1), Ok(()));
    assert_eq!(replace_session_edit_selection(user, target, b"  "), Ok(true));
    let incoming = SentMessageSource::open(user).unwrap();
    let source = user.create_popup_window(WindowSpec {
        class, parent: None, rect: Rect::new(4, 6, 40, 40), title: b"", visible: true,
    }, None).unwrap();
    let source_id = user.session_window(source).unwrap();
    post_window_message(target, START_REFRESH, source_id.id, 0).unwrap();
    let mut fds = [PollFd::new(incoming.fd(), POLLIN)];
    assert_ne!(poll(&mut fds, -1), Ok(0));
    // Keep this call pending until the child's nested message pump has serviced the redraw.
    let mut packet = [0; USER_CALL_BYTES];
    assert_eq!(read(incoming.fd(), &mut packet), Ok(USER_CALL_BYTES));
    let token = u32::from_le_bytes(packet[..4].try_into().unwrap());
    assert_ne!(token, 0);
    let request = SessionMessage::from_bytes(packet[4..].try_into().unwrap());
    assert_eq!((request.process, request.window, request.id), (requester.process, requester.id, WAIT_FOR_REFRESH));
    let foreign_parent = dcpu32_programs::user_files::get_session_parent(user, target).unwrap().unwrap();
    verify_session_rect_damage(user, source, foreign_parent, CHECK_DAMAGE, gdi, dc);
    if let Err(error) = comp_update_rect_session_oem(user, None, None, UpdateOptions::default(), gdi, dc) {
        let _ = writeln!(Console, "USER desktop refresh failed: {error:?}");
        panic!("desktop refresh failed");
    }
    assert_eq!(
        send_window_message_on_display(user, foreign_parent, DRAW_ON_DISPLAY, 0, 0, gdi, dc),
        Ok(DRAW_REPLY),
    );
    let mut reply = [0; USER_REPLY_BYTES];
    reply[..4].copy_from_slice(&token.to_le_bytes());
    reply[8..].copy_from_slice(&1i32.to_le_bytes());
    let fd = open(USER_SEND_PATH, O_WRONLY).unwrap();
    write_all(fd, &reply).unwrap();
    close(fd).unwrap();
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    user.destroy_window(source).unwrap();
    user.destroy_window(popup).unwrap();
    write_all(1, b"USER session EDIT pixels verified\n").unwrap();
}

#[inline(never)]
fn verify_session_rect_damage(
    user: &mut User, source: WindowHandle, target: dcpu32_win_user::SessionWindow, check: u32,
    gdi: &mut Gdi<'_>, dc: DcHandle,
) {
    use dcpu32_programs::user_files::{
        comp_update_rect_session_oem, invalidate_rect_session_oem, send_window_message_on_display, validate_rect_session_oem,
    };
    use dcpu32_win_user::UpdateOptions;

    let origin = user.client_to_screen(source, Point::default()).unwrap();
    let in_client = |left, top, right, bottom| Rect::new(left - origin.x, top - origin.y, right - origin.x, bottom - origin.y);
    let rect = Some(in_client(2, 4, 12, 14));
    let right = Some(in_client(8, 6, 12, 14));
    let verify = |user: &mut User, gdi: &mut Gdi<'_>, expected| {
        assert_eq!(send_window_message_on_display(user, target, check, expected, 0, gdi, dc), Ok(1));
    };
    assert_eq!(comp_update_rect_session_oem(user, Some(source), rect, UpdateOptions::default(), gdi, dc), Ok(()));
    verify(user, gdi, 0);
    assert_eq!(invalidate_rect_session_oem(user, Some(source), rect, true, gdi, dc), Ok(()));
    verify(user, gdi, 1);
    assert_eq!(validate_rect_session_oem(user, Some(source), right, gdi, dc), Ok(()));
    verify(user, gdi, 2);
    assert_eq!(validate_rect_session_oem(user, Some(source), None, gdi, dc), Ok(()));
    verify(user, gdi, 0);
}

#[inline(never)]
fn verify_session_edit_dbcs(user: &mut User, class: ClassHandle) {
    use dcpu32_programs::user_files::post_window_message;
    use dcpu32_win_user::{KeyTranslation, OemLeadBytes};

    let parent = user.create_window(WindowSpec {
        class, parent: None, rect: Rect::new(0, 0, 80, 60), title: b"", visible: false,
    }).unwrap();
    let edit = user.create_edit(dcpu32_win_user::EditSpec {
        parent, rect: Rect::new(0, 0, 60, 16), text: b"", visible: false, id: 1,
    }).unwrap();
    user.set_oem_lead_bytes(OemLeadBytes::new([0x81, 0x9f], [0xe0, 0xfc]));
    let target = user.session_window(edit).unwrap();
    post_window_message(target, WM_CHAR, 0x81, 0).unwrap();
    post_window_message(target, WM_USER, 0x55, 0).unwrap();
    post_window_message(target, WM_CHAR, 0x82, 0).unwrap();
    receive_session_messages(user).unwrap();
    let chars = MessageFilter::from_oem_bounds(Some(edit), WM_CHAR, WM_CHAR);
    let lead = user.peek_message(chars, true).unwrap();
    assert_eq!(lead.wparam, 0x81);
    assert_eq!(user.dispatch_message(lead), Ok(0));
    assert_eq!(user.get_window_text(edit), Ok(&b"\x81\x82"[..]));
    assert_eq!(user.get_edit_selection(edit), Ok((2, 2)));
    let posts = MessageFilter::from_oem_bounds(Some(edit), WM_USER, WM_USER);
    assert_eq!(user.peek_message(posts, true).unwrap().wparam, 0x55);

    let key = Message::window(edit, WM_KEYDOWN, 0x41, 0);
    assert_eq!(user.translate_message_with_layout(&key, |_| {
        KeyTranslation::Characters(&['\u{81}', '\u{82}'])
    }), Ok(true));
    let lead = user.peek_message(chars, true).unwrap();
    assert_eq!(user.dispatch_message(lead), Ok(0));
    assert_eq!(user.get_window_text(edit), Ok(&b"\x81\x82\x81\x82"[..]));
    assert_eq!(user.get_edit_selection(edit), Ok((4, 4)));
    user.set_oem_lead_bytes(OemLeadBytes::SINGLE_BYTE);
    user.destroy_window(parent).unwrap();
    write_all(1, b"USER session EDIT double-byte input verified\n").unwrap();
}

#[inline(never)]
fn verify_aligned_edit(user: &mut User, class: ClassHandle, gdi: &mut Gdi<'_>, dc: DcHandle) {
    use dcpu32_win_user::{EM_FMTLINES, EM_GETLINECOUNT, EM_LINEINDEX, EM_UNDO, ES_MULTILINE, ES_RIGHT};

    let parent = user.create_window(WindowSpec {
        class, parent: None, rect: Rect::new(0, 0, 80, 60), title: b"", visible: true,
    }).unwrap();
    let edit = user.create_window_with_styles(WindowSpec {
        class: ClassHandle::EDIT, parent: Some(parent), rect: Rect::new(0, 0, 80, 60),
        title: b"A\r\nAA", visible: true,
    }, ES_MULTILINE | ES_RIGHT).unwrap();
    let focus = user.get_focus();
    user.set_focus(Some(edit)).unwrap();
    user.paint(edit, gdi, dc, |_, _, _| unreachable!()).unwrap();
    let metrics = gdi.text_metrics(dc).unwrap();
    let x = user.get_edit_rect(edit).unwrap().right - 3 * metrics.average_width as i32;
    assert_eq!(user.get_caret_pos(), Some(Point::new(x, 0)));
    user.set_edit_selection(edit, 3, 3).unwrap();
    user.paint(edit, gdi, dc, |_, _, _| unreachable!()).unwrap();
    assert_eq!(user.get_caret_pos(), Some(Point::new(x, metrics.height as i32)));

    let cell = metrics.average_width as i32;
    user.move_window(edit, Rect::new(0, 0, 5 * cell, 60)).unwrap();
    user.set_window_text(edit, b"AA AAAA").unwrap();
    user.paint(edit, gdi, dc, |_, _, _| unreachable!()).unwrap();
    assert_eq!(user.send_message(edit, EM_GETLINECOUNT, 0, 0), Ok(2));
    assert_eq!(user.send_message(edit, EM_LINEINDEX, 1, 0), Ok(3));
    let mut row = [0; 8];
    assert_eq!(user.get_edit_line(edit, 0, &mut row), Ok(3));
    assert_eq!(&row[..3], b"AA ");
    assert_eq!(user.get_window_text(edit), Ok(&b"AA AAAA"[..]));
    user.set_edit_selection(edit, 4, 4).unwrap();
    user.send_message(edit, WM_CHAR, 9, 0).unwrap();
    assert_eq!(user.get_window_text(edit), Ok(&b"AA A       AAA"[..]));
    assert_eq!(user.send_message(edit, EM_UNDO, 0, 0), Ok(1));
    assert_eq!(user.send_message(edit, EM_FMTLINES, 1, 0), Ok(1));
    assert_eq!(user.get_window_text(edit), Ok(&b"AA \r\r\nAAAA"[..]));
    user.set_edit_selection(edit, 6, 6).unwrap();
    user.send_message(edit, WM_CHAR, 8, 0).unwrap();
    assert_eq!(user.get_window_text(edit), Ok(&b"AA AAAA"[..]));
    let spaced = gdi.create_raster_font(RasterFont::parse(&SPACED_EDIT_FONT).unwrap()).unwrap();
    let original = gdi.select_font(dc, spaced).unwrap().unwrap();
    assert_eq!(user.send_message(edit, dcpu32_win_user::EM_SETFONT, 10, 0), Ok(0));
    user.set_window_text(edit, b"A\r\nAA").unwrap();
    user.set_edit_selection(edit, 3, 3).unwrap();
    user.paint(edit, gdi, dc, |_, _, _| unreachable!()).unwrap();
    let height = gdi.text_metrics(dc).unwrap().height as i32;
    assert_eq!(user.get_caret_pos().unwrap().y, height + 3);
    gdi.select_font(dc, original).unwrap();
    gdi.delete_object(dcpu32_gdi::Object::Font(spaced)).unwrap();
    let point = Point::new(1, 45);
    let initial = gdi.get_pixel(dc, point).unwrap();
    let background = if initial == ColorRef::BLACK { ColorRef::WHITE } else { ColorRef::BLACK };
    assert_eq!(user.send_message(edit, dcpu32_win_user::EM_SETCOLOR, 1, background.raw() as i32), Ok(0));
    user.invalidate_rect(edit, None, true).unwrap();
    user.paint(edit, gdi, dc, |_, _, _| unreachable!()).unwrap();
    assert_eq!(gdi.get_pixel(dc, point), Ok(background));
    let saved = gdi.save_dc(dc).unwrap();
    let query = Message::window(edit, WM_CTLCOLOR, dc.raw(), ControlColor::Edit as i32);
    let raw = user.dispatch_message_on_display(query, gdi, dc).unwrap() as u32;
    let brush = gdi.brush_from_raw(raw).unwrap();
    let sample = Rect::new(point.x, point.y, point.x + 1, point.y + 1);
    gdi.set_pixel(dc, point, initial).unwrap();
    fill_rect(gdi, dc, sample, brush).unwrap();
    assert_eq!(gdi.get_pixel(dc, point), Ok(background));
    gdi.delete_object(dcpu32_gdi::Object::Brush(brush)).unwrap();
    assert_eq!(gdi.brush_from_raw(raw), Err(dcpu32_gdi::Error::InvalidHandle));
    gdi.set_pixel(dc, point, initial).unwrap();
    user.paint_rect(edit, edit, gdi, dc, sample, PaintBrush::Control(ControlColor::Edit)).unwrap();
    assert_eq!(gdi.get_pixel(dc, point), Ok(background));
    gdi.restore_dc(dc, saved).unwrap();
    let tint = ColorRef::rgb(10, 20, 30);
    user.set_window_text(edit, b"  ").unwrap();
    assert_eq!(user.send_message(edit, dcpu32_win_user::EM_SETCOLOR, 1, tint.raw() as i32), Ok(0));
    user.paint(edit, gdi, dc, |_, _, _| unreachable!()).unwrap();
    let caret = user.get_caret_pos().unwrap();
    let selected = user.client_to_screen(edit, Point::new(caret.x + 1, caret.y)).unwrap();
    let before = gdi.get_pixel(dc, selected).unwrap();
    let select = Message::window(edit, dcpu32_win_user::EM_SETSEL, 0, 1 << 16);
    assert_eq!(user.dispatch_message_on_display(select, gdi, dc), Ok(0));
    assert_eq!(user.get_update_rect(edit), Ok(None));
    assert_eq!(gdi.get_pixel(dc, selected), Ok(ColorRef::from_raw(!before.raw())));
    let adjacent = Point::new(selected.x + cell, selected.y);
    let adjacent_before = gdi.get_pixel(dc, adjacent).unwrap();
    gdi.set_pixel(dc, selected, before).unwrap();
    let extend = Message::window(edit, dcpu32_win_user::EM_SETSEL, 0, 2 << 16);
    assert_eq!(user.dispatch_message_on_display(extend, gdi, dc), Ok(0));
    assert_eq!(gdi.get_pixel(dc, selected), Ok(before));
    assert_eq!(gdi.get_pixel(dc, adjacent), Ok(ColorRef::from_raw(!adjacent_before.raw())));
    assert_eq!(user.get_update_rect(edit), Ok(None));
    let outside = Point::new(selected.x - 2, selected.y);
    gdi.set_pixel(dc, outside, ColorRef::from_raw(!before.raw())).unwrap();
    let collapse = Message::window(edit, dcpu32_win_user::EM_SETSEL, 0, 1 | (1 << 16));
    assert_eq!(user.dispatch_message_on_display(collapse, gdi, dc), Ok(0));
    assert_eq!(user.get_caret_pos(), Some(Point::new(caret.x + cell, caret.y)));
    assert_eq!(gdi.get_pixel(dc, adjacent), Ok(adjacent_before));
    assert_eq!(gdi.get_pixel(dc, outside), Ok(ColorRef::from_raw(!before.raw())));
    // Reset the first sample after using it to prove that extending a selection preserves it.
    gdi.set_pixel(dc, selected, before).unwrap();
    user.post_key_with_modifiers(
        0x25, true, KeyModifiers { shift: true, control: false },
    ).unwrap();
    let key = user.peek_message(MessageFilter::from_oem_bounds(
        Some(edit), WM_KEYDOWN, WM_KEYDOWN,
    ), true).unwrap();
    assert_eq!(user.dispatch_message_on_display(key, gdi, dc), Ok(0));
    assert_eq!(user.get_edit_selection(edit), Ok((0, 1)));
    assert_eq!(gdi.get_pixel(dc, selected), Ok(ColorRef::from_raw(!before.raw())));
    assert_eq!(user.get_caret_pos(), None);
    assert_eq!(gdi.get_pixel(dc, outside), Ok(ColorRef::from_raw(!before.raw())));
    assert_eq!(user.get_update_rect(edit), Ok(None));
    user.post_key(0x25, false).unwrap();
    let key = user.peek_message(MessageFilter::from_oem_bounds(
        Some(edit), WM_KEYUP, WM_KEYUP,
    ), true).unwrap();
    user.dispatch_message_on_display(key, gdi, dc).unwrap();
    user.set_focus(focus).unwrap();
    user.destroy_window(parent).unwrap();
    user.paint(WindowHandle::DESKTOP, gdi, dc, |_, _, _| Ok(())).unwrap();
}

#[inline(never)]
fn verify_listbox_item_damage(user: &mut User, gdi: &mut Gdi<'_>, dc: DcHandle) {
    use dcpu32_programs::user_files::{
        add_session_listbox_string, enable_session_window, get_session_listbox_text, insert_session_listbox_string,
        select_session_listbox_string, send_window_message,
    };
    use dcpu32_win_user::{Error, LB_DELETESTRING, LB_GETTEXTLEN, LB_SETSEL, SB_THUMBPOSITION, WM_SETREDRAW};

    let (receive, announce) = dcpu32_user::pipe().unwrap();
    let child = fork().unwrap();
    if child != 0 {
        close(announce).unwrap();
        let mut id = [0; 4];
        assert_eq!(read(receive, &mut id), Ok(id.len()));
        close(receive).unwrap();
        let target = dcpu32_win_user::SessionWindow { process: child as u32, id: u32::from_le_bytes(id) };
        assert_eq!(send_window_message(user, target, LB_GETCOUNT, 0, 0), Ok(5));
        assert_eq!(send_window_message(user, target, LB_GETTEXTLEN, 0, 0), Ok(4));
        let mut item = [0xff; 8];
        assert_eq!(get_session_listbox_text(user, target, 0, &mut item), Ok(4));
        assert_eq!(&item[..6], b"M\xC9NU\0\xff");
        assert_eq!(get_session_listbox_text(user, target, 0, &mut item[..3]), Ok(2));
        assert_eq!(&item[..4], b"M\xC9\0U");
        assert_eq!(get_session_listbox_text(user, target, 0, &mut []), Ok(0));
        assert_eq!(get_session_listbox_text(user, target, u32::MAX, &mut item), Err(Error::InvalidParameter));
        assert_eq!(send_window_message(user, target, WM_VSCROLL, SB_LINEDOWN, 0), Ok(0));
        assert_eq!(send_window_message(user, target, WM_VSCROLL, SB_THUMBPOSITION, 50), Ok(0));
        assert_eq!(select_session_listbox_string(user, target, Some(70_000), b"m\xc9"), Ok(Some(0)));
        assert_eq!(send_window_message(user, target, LB_GETCURSEL, 0, 0), Ok(0));
        assert_eq!(select_session_listbox_string(user, target, None, b"m\xe9"), Ok(None));
        assert_eq!(send_window_message(user, target, LB_GETCURSEL, 0, 0), Ok(-1));
        assert_eq!(add_session_listbox_string(user, target, b"Alpha"), Ok(0));
        assert_eq!(add_session_listbox_string(user, target, b"ALPHA"), Ok(0));
        assert_eq!(add_session_listbox_string(user, target, b"\xe9"), Ok(0));
        assert_eq!(select_session_listbox_string(user, target, Some(1), b"alpha"), Ok(Some(2)));
        assert_eq!(insert_session_listbox_string(user, target, Some(1), b"Z"), Ok(1));
        assert_eq!(get_session_listbox_text(user, target, 1, &mut item), Ok(1));
        assert_eq!(&item[..2], b"Z\0");
        assert_eq!(send_window_message(user, target, LB_GETCURSEL, 0, 0), Ok(1));
        assert_eq!(send_window_message(user, target, LB_DELETESTRING, 1, 0), Ok(3));
        assert_eq!(send_window_message(user, target, LB_GETCURSEL, 0, 0), Ok(1));
        assert_eq!(insert_session_listbox_string(user, target, Some(70_000), b"x"), Err(Error::InvalidParameter));
        assert_eq!(insert_session_listbox_string(user, target, None, b"tail"), Ok(3));
        assert_eq!(add_session_listbox_string(user, target, b"full"), Err(Error::Capacity));
        let last = MAX_LIST_ITEMS as u32 - 1;
        assert_eq!(send_window_message(user, target, LB_SETCURSEL, last, 0), Ok(last as i32));
        assert_eq!(send_window_message(user, target, LB_SETCURSEL, u32::MAX, 0), Ok(-1));
        assert_eq!(send_window_message(user, target, LB_RESETCONTENT, 0, 0), Ok(0));
        assert_eq!(send_window_message(user, target, WM_SETREDRAW, 0, 0), Ok(0));
        assert_eq!(send_window_message(user, target, LB_SETSEL, 1, -1), Ok(0));
        assert_eq!(send_window_message(user, target, WM_SETREDRAW, 1, 0), Ok(0));
        assert_eq!(send_window_message(user, target, LB_SETSEL, 1, -1), Ok(0));
        assert_eq!(send_window_message(user, target, WM_SETREDRAW, 0, 0), Ok(0));
        assert_eq!(send_window_message(user, target, LB_SETSEL, 0, -1), Ok(0));
        assert_eq!(enable_session_window(user, target, false), Ok(false));
        assert_eq!(enable_session_window(user, target, true), Ok(true));
        assert_eq!(enable_session_window(user, target, false), Ok(false));
        assert_eq!(enable_session_window(user, target, true), Ok(true));
        assert_eq!(waitpid(child, 0), Ok((child, 0)));
        return;
    }
    close(receive).unwrap();
    let class = user.register_class(b"SentListboxPixels", Class { procedure: User::def_window_proc }).unwrap();
    let parent = user.create_window(WindowSpec {
        class, parent: None, rect: Rect::new(0, 0, 80, 60), title: b"", visible: true,
    }).unwrap();
    let height = gdi.text_metrics(dc).unwrap().height as i32;
    let list = user.create_listbox(dcpu32_win_user::ListBoxSpec {
        parent,
        rect: Rect::new(0, 0, 70, 2 * height),
        visible: true,
        id: 1,
        style: dcpu32_win_user::ListBoxStyle::default(),
    }).unwrap();
    for text in [&b"M\xC9NU"[..], b" ", b" "] {
        user.add_listbox_string(list, text).unwrap();
    }
    user.paint(parent, gdi, dc, |_, _, _| Ok(())).unwrap();
    user.paint(list, gdi, dc, |_, _, _| unreachable!()).unwrap();
    let first = user.client_to_screen(list, Point::new(50, 0)).unwrap();
    let second = user.client_to_screen(list, Point::new(50, height)).unwrap();
    let background = gdi.get_pixel(dc, first).unwrap();
    let second_background = gdi.get_pixel(dc, second).unwrap();
    let marker = ColorRef::from_raw(!background.raw());
    gdi.set_pixel(dc, first, marker).unwrap();
    gdi.set_pixel(dc, second, ColorRef::from_raw(!second_background.raw())).unwrap();

    let mut directory = PosixDirectory::open(b"/bin").unwrap();
    assert_eq!(
        user.listbox_directory_oem_on_display(list, b"wC??", 0, &mut directory, 0, (gdi, dc)),
        Ok(Some(3)),
    );
    assert_eq!(user.send_message(list, LB_GETCOUNT, 0, 0), Ok(4));
    assert_eq!(user.get_update_rect(list), Ok(None));
    assert_eq!(gdi.get_pixel(dc, first), Ok(background));
    assert_eq!(gdi.get_pixel(dc, second), Ok(second_background));
    gdi.set_pixel(dc, first, marker).unwrap();
    gdi.set_pixel(dc, second, marker).unwrap();

    user.insert_listbox_string(list, Some(1), b" ").unwrap();
    assert_eq!(user.get_update_rect(list).unwrap().unwrap().top, height);
    user.paint(list, gdi, dc, |_, _, _| unreachable!()).unwrap();
    assert_eq!(gdi.get_pixel(dc, first), Ok(marker));
    assert_eq!(gdi.get_pixel(dc, second), Ok(marker));

    gdi.set_pixel(dc, first, background).unwrap();
    gdi.set_pixel(dc, second, marker).unwrap();
    user.set_windows_hook(dcpu32_win_user::WH_CALLWNDPROC, Some(|user, message, _| {
        if message.id == WM_PAINT {
            let window = message.window.unwrap();
            user.set_window_data(window, user.window_data(window).unwrap() + 1).unwrap();
        }
        false
    })).unwrap();
    let incoming = SentMessageSource::open(user).unwrap();
    write_all(announce, &user.session_window(list).unwrap().id.to_le_bytes()).unwrap();
    close(announce).unwrap();
    let mut fds = [PollFd::new(incoming.fd(), POLLIN)];
    for _ in 0..6 {
        assert_eq!(poll(&mut fds, -1), Ok(1));
        assert_eq!(incoming.dispatch(user), Ok(true));
    }
    assert_eq!(poll(&mut fds, -1), Ok(1));
    assert_eq!(incoming.dispatch_on_display(user, gdi, dc), Ok(true));
    assert_eq!(user.window_data(list), Ok(1));
    assert_eq!(user.get_update_rect(list), Ok(None));
    assert_eq!(gdi.get_pixel(dc, first), Ok(marker));
    assert_eq!(gdi.get_pixel(dc, second), Ok(background));

    // At 50 percent of a three-row span the first row stays at index one.
    assert_eq!(poll(&mut fds, -1), Ok(1));
    assert_eq!(incoming.dispatch_on_display(user, gdi, dc), Ok(true));
    assert_eq!(user.window_data(list), Ok(1));
    assert_eq!(gdi.get_pixel(dc, first), Ok(marker));

    for (selected, fill) in [(0, marker), (-1, background)] {
        assert_eq!(poll(&mut fds, -1), Ok(1));
        assert_eq!(incoming.dispatch_on_display(user, gdi, dc), Ok(true));
        assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(selected));
        assert_eq!(user.get_update_rect(list), Ok(None));
        assert_eq!(gdi.get_pixel(dc, first), Ok(fill));
        assert_eq!(poll(&mut fds, -1), Ok(1));
        assert_eq!(incoming.dispatch(user), Ok(true));
    }

    user.set_focus(Some(list)).unwrap();
    assert_eq!(user.send_message(list, LB_SETCURSEL, 2, 0), Ok(2));
    user.paint(list, gdi, dc, |_, _, _| unreachable!()).unwrap();
    assert_eq!(gdi.get_pixel(dc, second), Ok(marker));
    let down = Message::window(list, WM_KEYDOWN, 0x28, 0);
    assert_eq!(user.dispatch_message_on_display(down, gdi, dc), Ok(0));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(2));
    assert_eq!(user.get_update_rect(list), Ok(None));
    assert_eq!(gdi.get_pixel(dc, first), Ok(background));
    assert_eq!(gdi.get_pixel(dc, second), Ok(marker));
    user.set_focus(Some(parent)).unwrap();
    assert_eq!(dcpu32_programs::user_files::get_session_focus(), Ok(Some(user.session_window(parent).unwrap())));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(2));
    user.set_focus(Some(list)).unwrap();
    user.paint(list, gdi, dc, |_, _, _| unreachable!()).unwrap();
    assert_eq!(gdi.get_pixel(dc, first), Ok(background));
    assert_eq!(gdi.get_pixel(dc, second), Ok(marker));
    let mut button = Message::window(list, WM_LBUTTONDOWN, 1, 0);
    button.client_point = Point::new(4, 1);
    assert_eq!(user.dispatch_message_on_display(button, gdi, dc), Ok(0));
    assert_eq!(user.get_capture(), None);
    assert_eq!(dcpu32_programs::user_files::get_session_capture(), Ok(None));
    assert_eq!(gdi.get_pixel(dc, second), Ok(marker));
    let up = Message { id: WM_KEYUP, ..down };
    assert_eq!(user.dispatch_message_on_display(up, gdi, dc), Ok(0));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(3));

    assert_eq!(user.dispatch_message_on_display(button, gdi, dc), Ok(0));
    let home = Message::window(list, WM_KEYDOWN, 0x24, 0);
    assert_eq!(user.dispatch_message_on_display(home, gdi, dc), Ok(0));
    assert_eq!(user.dispatch_message_on_display(down, gdi, dc), Ok(0));
    assert_eq!(user.dispatch_message_on_display(up, gdi, dc), Ok(0));
    assert_eq!(user.get_capture(), Some(list));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(3));
    assert_eq!(gdi.get_pixel(dc, first), Ok(marker));
    let below = Point::new(4, 2 * height + 4);
    let mut motion = Message::window(list, WM_MOUSEMOVE, 1, 0);
    motion.client_point = below;
    assert_eq!(user.dispatch_message_on_display(motion, gdi, dc), Ok(0));
    assert_eq!(gdi.get_pixel(dc, first), Ok(marker));
    let repeat = Message::window(list, WM_SYSTIMER, 1, 0);
    assert_eq!(user.dispatch_message_on_display(repeat, gdi, dc), Ok(0));
    assert_eq!(user.get_update_rect(list), Ok(None));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(3));
    assert_eq!(gdi.get_pixel(dc, first), Ok(background));
    assert_eq!(gdi.get_pixel(dc, second), Ok(marker));
    let mut release = Message::window(list, WM_LBUTTONUP, 0, 0);
    release.client_point = below;
    assert_eq!(user.dispatch_message_on_display(release, gdi, dc), Ok(0));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(4));
    assert_eq!(user.get_capture(), None);
    assert_eq!(user.add_listbox_string(list, b"Z"), Ok(5));
    let character = Message::window(list, WM_CHAR, b'z' as u32, 0);
    assert_eq!(user.dispatch_message_on_display(character, gdi, dc), Ok(0));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(5));
    assert_eq!(user.get_update_rect(list), Ok(None));
    assert_eq!(gdi.get_pixel(dc, first), Ok(background));
    assert_eq!(gdi.get_pixel(dc, second), Ok(marker));
    assert_eq!(user.add_listbox_string(list, b"@"), Ok(6));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(1));
    assert_eq!(user.send_message(list, LB_SETCURSEL, 5, 0), Ok(5));
    let mut control_at = Message::window(list, WM_CHAR, 0, 0);
    control_at.modifiers.control = true;
    assert_eq!(user.dispatch_message_on_display(control_at, gdi, dc), Ok(0));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(5));
    assert_eq!(user.get_update_rect(list), Ok(None));
    let caret = Point::new(0, 2 * height - 1);
    assert_eq!(user.get_caret_pos(), Some(caret));
    assert_eq!(dcpu32_programs::user_files::get_session_caret_pos(), Ok(caret));
    let underline = user.client_to_screen(list, Point::new(50, caret.y)).unwrap();
    let pixels = [
        gdi.get_pixel(dc, underline).unwrap(),
        gdi.get_pixel(dc, Point::new(underline.x + 1, underline.y)).unwrap(),
    ];
    assert_eq!(gdi.get_pixel(dc, first), Ok(marker));
    assert_eq!(gdi.get_pixel(dc, second), Ok(background));
    assert!(pixels.contains(&background) && pixels.contains(&marker));

    use dcpu32_win_user::{GWL_STYLE, LB_GETSEL};
    let style = user.get_window_long(list, GWL_STYLE).unwrap();
    assert_eq!(user.set_window_long(list, GWL_STYLE, style | 8), Ok(style));
    user.paint(list, gdi, dc, |_, _, _| unreachable!()).unwrap();
    assert_eq!(user.dispatch_message_on_display(character, gdi, dc), Ok(0));
    assert_eq!(user.send_message(list, LB_GETSEL, 5, 0), Ok(1));
    assert_eq!(user.send_message(list, LB_GETSEL, 6, 0), Ok(0));
    assert_eq!(gdi.get_pixel(dc, second), Ok(background));

    control_at.modifiers.shift = true;
    assert_eq!(user.dispatch_message_on_display(control_at, gdi, dc), Ok(0));
    assert_eq!(user.send_message(list, LB_GETSEL, 5, 0), Ok(1));
    assert_eq!(user.send_message(list, LB_GETSEL, 6, 0), Ok(1));
    assert_eq!(user.get_update_rect(list), Ok(None));
    assert_eq!(gdi.get_pixel(dc, second), Ok(marker));

    dialog_input(user, b' ').unwrap();
    let chars = MessageFilter::from_oem_bounds(Some(list), WM_CHAR, WM_CHAR);
    let space = user.peek_message(chars, true).unwrap();
    assert_eq!(space.wparam, u32::from(b' '));
    assert_eq!(user.dispatch_message_on_display(space, gdi, dc), Ok(0));
    assert_eq!(user.send_message(list, LB_GETSEL, 5, 0), Ok(1));
    assert_eq!(user.send_message(list, LB_GETSEL, 6, 0), Ok(0));
    assert_eq!(user.get_update_rect(list), Ok(None));
    assert_eq!(gdi.get_pixel(dc, second), Ok(background));

    let mut extend = Message::window(list, WM_KEYDOWN, 0x26, 0);
    extend.modifiers.shift = true;
    assert_eq!(user.dispatch_message_on_display(extend, gdi, dc), Ok(0));
    assert_eq!(user.send_message(list, LB_GETSEL, 5, 0), Ok(1));
    assert_eq!(user.send_message(list, LB_GETSEL, 6, 0), Ok(1));
    assert_eq!(gdi.get_pixel(dc, first), Ok(background));
    assert_eq!(user.dispatch_message_on_display(Message { id: WM_KEYUP, ..extend }, gdi, dc), Ok(0));
    assert_eq!(user.send_message(list, LB_GETSEL, 6, 0), Ok(1));
    let release_shift = Message::window(list, WM_KEYUP, 0x10, 0);
    assert_eq!(user.dispatch_message_on_display(release_shift, gdi, dc), Ok(0));
    assert_eq!(user.send_message(list, LB_GETSEL, 5, 0), Ok(0));
    assert_eq!(user.send_message(list, LB_GETSEL, 6, 0), Ok(0));

    use dcpu32_win_user::{LB_RESETCONTENT, MAX_LIST_ITEMS};
    assert_eq!(user.send_message(list, LB_RESETCONTENT, 0, 0), Ok(0));
    let style = user.get_window_long(list, GWL_STYLE).unwrap();
    assert_eq!(user.set_window_long(list, GWL_STYLE, (style | 2) & !8), Ok(style));
    for call in 0..11 {
        if call == 4 {
            let style = user.get_window_long(list, GWL_STYLE).unwrap();
            user.set_window_long(list, GWL_STYLE, style | dcpu32_win_user::WS_VSCROLL).unwrap();
            user.set_scroll_pos(list, 75, false).unwrap();
            user.set_window_procedure(parent, |user, message| {
                if message.id == WM_CTLCOLOR && message.lparam == ControlColor::ListBox as i32 {
                    let list = message.source_window.unwrap();
                    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(2));
                    assert_eq!(user.get_scroll_pos(list), Ok(75));
                    let parent = message.window.unwrap();
                    let previous = user.window_data(parent).unwrap();
                    if previous != 0 {
                        assert_eq!(message.wparam, previous);
                    }
                    user.set_window_data(parent, message.wparam).unwrap();
                }
                user.def_window_proc(message)
            }).unwrap();
        }
        if call == 10 {
            // A nearby insertion refreshes even the selected row before the insertion point.
            assert_eq!(gdi.get_pixel(dc, first), Ok(marker));
            gdi.set_pixel(dc, first, background).unwrap();
            user.set_window_data(list, 0).unwrap();
        }
        assert_eq!(poll(&mut fds, -1), Ok(1));
        assert_eq!(incoming.dispatch_on_display(user, gdi, dc), Ok(true));
        if call == 4 {
            let client = user.window_data(parent).unwrap();
            assert_ne!(client, 0);
            assert_ne!(client, dc.raw());
            assert_eq!(gdi.dc_from_raw(client), Err(dcpu32_gdi::Error::InvalidHandle));
            assert_eq!(user.get_scroll_pos(list), Ok(33));
            user.set_window_procedure(parent, User::def_window_proc).unwrap();
            let style = user.get_window_long(list, GWL_STYLE).unwrap();
            user.set_window_long(list, GWL_STYLE, style & !dcpu32_win_user::WS_VSCROLL).unwrap();
            user.paint(list, gdi, dc, |_, _, _| unreachable!()).unwrap();
        }
        assert_eq!(user.get_update_rect(list), Ok(None));
        if call == 3 {
            assert_eq!(gdi.get_pixel(dc, second), Ok(marker));
        }
        if matches!(call, 4 | 7) {
            assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(1));
            assert_eq!(gdi.get_pixel(dc, first), Ok(marker));
            assert_eq!(gdi.get_pixel(dc, second), Ok(background));
        }
        if call == 10 {
            assert_eq!(gdi.get_pixel(dc, first), Ok(marker));
            assert_eq!(user.window_data(list), Ok(0));
        }
    }
    assert_eq!(user.send_message(list, LB_GETCOUNT, 0, 0), Ok(4));
    for _ in 4..MAX_LIST_ITEMS {
        user.insert_listbox_string(list, None, b" ").unwrap();
    }
    assert_eq!(poll(&mut fds, -1), Ok(1));
    assert_eq!(incoming.dispatch(user), Ok(true));
    assert_eq!(user.send_message(list, LB_GETCOUNT, 0, 0), Ok(MAX_LIST_ITEMS as i32));
    for (selected, fill) in [(MAX_LIST_ITEMS as i32 - 1, marker), (-1, background)] {
        assert_eq!(poll(&mut fds, -1), Ok(1));
        assert_eq!(incoming.dispatch_on_display(user, gdi, dc), Ok(true));
        assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(selected));
        assert_eq!(user.get_update_rect(list), Ok(None));
        assert_eq!(gdi.get_pixel(dc, second), Ok(fill));
    }
    gdi.set_pixel(dc, second, marker).unwrap();
    user.set_window_data(list, 0).unwrap();
    assert_eq!(poll(&mut fds, -1), Ok(1));
    assert_eq!(incoming.dispatch_on_display(user, gdi, dc), Ok(true));
    assert_eq!(user.send_message(list, LB_GETCOUNT, 0, 0), Ok(0));
    assert_eq!(user.window_data(list), Ok(0));
    assert_eq!(user.get_update_rect(list), Ok(None));
    assert_eq!(gdi.get_pixel(dc, second), Ok(background));

    user.set_focus(Some(parent)).unwrap();
    let parent_session = user.session_window(parent).unwrap();
    assert_eq!(user.dispatch_message_on_display(Message::window(list, WM_LBUTTONDOWN, 1, 0), gdi, dc), Ok(0));
    assert_eq!(user.get_focus(), Some(parent));
    assert_eq!(dcpu32_programs::user_files::get_session_focus(), Ok(Some(parent_session)));
    assert_eq!(dcpu32_programs::user_files::get_session_capture(), Ok(None));
    user.set_window_data(parent, 0).unwrap();
    let previous_parent = user.set_window_procedure(parent, |user, message| {
        if message.id == dcpu32_win_user::WM_KILLFOCUS {
            let list = user.get_capture().unwrap();
            assert_eq!(user.get_parent(list), Ok(message.window));
            assert_eq!(dcpu32_programs::user_files::get_session_capture(), Ok(Some(user.session_window(list).unwrap())));
            user.set_window_data(message.window.unwrap(), 1).unwrap();
        }
        user.def_window_proc(message)
    }).unwrap();
    user.add_listbox_string(list, b" ").unwrap();
    assert_eq!(user.send_message(list, LB_SETCURSEL, 0, 0), Ok(0));
    let mut blank = Message::window(list, WM_LBUTTONDOWN, 1, 0);
    blank.client_point = Point::new(2, height + 1);
    assert_eq!(user.dispatch_message_on_display(blank, gdi, dc), Ok(0));
    assert_eq!(user.window_data(parent), Ok(1));
    user.set_window_procedure(parent, previous_parent).unwrap();
    assert_eq!(user.get_capture(), Some(list));
    assert_eq!(dcpu32_programs::user_files::get_session_capture(), Ok(Some(user.session_window(list).unwrap())));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(0));
    assert_eq!(user.dispatch_message_on_display(Message { id: WM_LBUTTONUP, wparam: 0, ..blank }, gdi, dc), Ok(0));
    assert_eq!(user.get_capture(), None);
    assert_eq!(dcpu32_programs::user_files::get_session_capture(), Ok(None));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(-1));

    let style = user.get_window_long(list, GWL_STYLE).unwrap();
    assert_eq!(user.set_window_long(list, GWL_STYLE, style | 8), Ok(style));
    assert_eq!(user.insert_listbox_string(list, Some(0), b"A"), Ok(0));
    user.paint(list, gdi, dc, |_, _, _| unreachable!()).unwrap();
    let glyph_origin = user.client_to_screen(list, Point::new(2, 0)).unwrap();
    let mut glyph_pixels = [None; 2];
    // The last scanline can contain the shared focus caret.
    for y in 0..height - 1 {
        for x in 0..8 {
            let point = Point::new(glyph_origin.x + x, glyph_origin.y + y);
            if gdi.get_pixel(dc, point) == Ok(marker) {
                glyph_pixels[((x + y) & 1) as usize] = Some(point);
            }
        }
    }
    let [retained_ink, masked_ink] = glyph_pixels.map(|pixel| {
        pixel.expect("enabled LISTBOX must draw ink in both checkerboard phases")
    });
    user.set_window_data(list, 0).unwrap();
    for (selected, fill) in [(0, background), (1, background), (1, background), (1, marker)] {
        assert_eq!(poll(&mut fds, -1), Ok(1));
        assert_eq!(incoming.dispatch_on_display(user, gdi, dc), Ok(true));
        assert_eq!(user.send_message(list, LB_GETSEL, 1, 0), Ok(selected));
        assert_eq!(gdi.get_pixel(dc, second), Ok(fill));
    }
    assert_eq!(user.window_data(list), Ok(0));
    assert_eq!(user.get_update_rect(list), Ok(None));

    for (enabled, fill) in [(true, marker), (true, marker), (false, background), (true, background)] {
        assert_eq!(poll(&mut fds, -1), Ok(1));
        assert_eq!(incoming.dispatch_on_display(user, gdi, dc), Ok(true));
        assert_eq!(user.is_window_enabled(list), enabled);
        assert_eq!(gdi.get_pixel(dc, second), Ok(fill));
        let visible_ink = ColorRef::from_raw(!fill.raw());
        assert_eq!(gdi.get_pixel(dc, retained_ink), Ok(visible_ink));
        assert_eq!(gdi.get_pixel(dc, masked_ink), Ok(if enabled { visible_ink } else { fill }));
    }
    assert_eq!(user.get_window_long(list, GWL_STYLE).unwrap() & 4, 0);
    assert_eq!(user.get_update_rect(list), Ok(None));

    verify_listbox_drag_space(user, gdi, dc, list, height);
    let style = user.get_window_long(list, GWL_STYLE).unwrap();
    user.set_window_long(list, GWL_STYLE, style & !8).unwrap();
    user.send_message(list, LB_SETCURSEL, 1, 0).unwrap();
    user.paint(list, gdi, dc, |_, _, _| unreachable!()).unwrap();
    for enabled in [false, true] {
        assert_eq!(poll(&mut fds, -1), Ok(1));
        assert_eq!(incoming.dispatch_on_display(user, gdi, dc), Ok(true));
        assert_eq!(user.is_window_enabled(list), enabled);
        assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(0));
        assert_eq!(gdi.get_pixel(dc, first), Ok(marker));
        assert_eq!(gdi.get_pixel(dc, second), Ok(background));
    }
    user.send_message(list, LB_SETCURSEL, u32::MAX, 0).unwrap();
    user.paint(list, gdi, dc, |_, _, _| unreachable!()).unwrap();

    user.set_window_procedure(parent, |user, message| {
        if message.id == dcpu32_win_user::WM_CTLCOLOR {
            assert_eq!(message.lparam, dcpu32_win_user::ControlColor::ListBox as i32);
            return dcpu32_gdi::BrushHandle::BLACK.raw() as i32;
        }
        user.def_window_proc(message)
    }).unwrap();
    let erase_dc = user.get_dc(Some(list), gdi, dc).unwrap();
    gdi.intersect_clip_rect(erase_dc, Rect::new(50, 0, 51, 1)).unwrap();
    let erase = Message::window(list, dcpu32_win_user::WM_ERASEBKGND, erase_dc.raw(), 0);
    assert_eq!(user.dispatch_message_on_display(erase, gdi, dc), Ok(1));
    assert_eq!(gdi.get_pixel(dc, first), Ok(marker));
    assert_eq!(gdi.get_pixel(dc, second), Ok(background));
    assert!(user.release_dc(Some(list), erase_dc, gdi).unwrap());
    user.set_window_procedure(parent, User::def_window_proc).unwrap();
    gdi.set_pixel(dc, first, marker).unwrap();
    let caption = user.create_child_window(WindowSpec {
        class: ClassHandle::STATIC, parent: Some(parent), rect: Rect::new(0, 40, 70, 56),
        title: b"", visible: true,
    }, 2).unwrap();
    let mut pattern = *b"A:/bin/wC??\0";
    assert_eq!(user.dlg_dir_list_oem_on_display(
        parent, &mut pattern, 1, 2, dcpu32_win_user::DDL_DRIVES, DEMO_DOS_DRIVES,
        open_demo_dialog_directory, (gdi, dc),
    ), Ok(true));
    assert_eq!(user.get_window_text(caption), Ok(&b"A:\\bin"[..]));
    assert_eq!(&pattern[..5], b"wC??\0");
    assert_eq!(user.send_message(list, LB_GETCOUNT, 0, 0), Ok(2));
    let mut drive = [0; 6];
    assert_eq!(user.get_listbox_text(list, 1, &mut drive), Ok(5));
    assert_eq!(&drive, b"[-A-]\0");
    assert_eq!(user.get_update_rect(list), Ok(None));
    assert_eq!(gdi.get_pixel(dc, first), Ok(background));
    user.destroy_window(parent).unwrap();
    dcpu32_user::exit(0);
}

#[inline(never)]
fn verify_listbox_capture_transfer(user: &mut User, gdi: &mut Gdi<'_>, dc: DcHandle, class: ClassHandle) {
    use dcpu32_programs::user_files::get_session_capture;
    use dcpu32_win_user::{LBN_SELCHANGE, WH_CALLWNDPROC};

    const LIST_ID: u32 = 0x6269;
    let parent = user.create_window(WindowSpec {
        class, parent: None, rect: Rect::new(0, 0, 80, 60), title: b"", visible: true,
    }).unwrap();
    let height = gdi.text_metrics(dc).unwrap().height as i32;
    let list = user.create_listbox(dcpu32_win_user::ListBoxSpec {
        parent, rect: Rect::new(0, 0, 70, 2 * height), visible: true, id: LIST_ID,
        style: dcpu32_win_user::ListBoxStyle { notify: true, vertical_scroll: true, ..Default::default() },
    }).unwrap();
    for text in [b"a", b"b", b"c", b"d"] {
        user.add_listbox_string(list, text).unwrap();
    }
    user.send_message(list, LB_SETCURSEL, 0, 0).unwrap();
    user.paint(parent, gdi, dc, |_, _, _| Ok(())).unwrap();
    user.paint(list, gdi, dc, |_, _, _| unreachable!()).unwrap();

    let initial_owner = user.session_window(list).unwrap();
    let (begin, start) = dcpu32_user::pipe().unwrap();
    let (ready, announce) = dcpu32_user::pipe().unwrap();
    let child = fork().unwrap();
    if child == 0 {
        close(start).unwrap();
        close(ready).unwrap();
        let target = user.create_window(WindowSpec {
            class, parent: None, rect: Rect::new(120, 0, 200, 60), title: b"", visible: true,
        }).unwrap();
        for _ in 0..2 {
            assert_eq!(read(begin, &mut [0]), Ok(1));
            assert_eq!(user.set_session_capture(target), Ok(Some(initial_owner)));
            write_all(announce, b"r").unwrap();
        }
        assert_eq!(read(begin, &mut [0]), Ok(1));
        dcpu32_user::exit(0);
    }
    close(begin).unwrap();
    close(announce).unwrap();
    let previous_hook = user.set_windows_hook(WH_CALLWNDPROC, Some(|user, message, _| {
        if message.id == WM_COMMAND && message.wparam == LIST_ID && message.lparam == LBN_SELCHANGE {
            user.set_window_data(message.window.unwrap(), 1).unwrap();
        }
        false
    })).unwrap();
    for id in [WM_SYSTIMER, WM_LBUTTONUP] {
        let mut down = Message::window(list, WM_LBUTTONDOWN, 1, 0);
        down.client_point = Point::new(2, height + 1);
        assert_eq!(user.dispatch_message_on_display(down, gdi, dc), Ok(0));
        assert_eq!(get_session_capture(), Ok(Some(initial_owner)));
        let mut motion = Message::window(list, WM_MOUSEMOVE, 1, 0);
        motion.client_point = Point::new(2, 2 * height + 8);
        assert_eq!(user.dispatch_message_on_display(motion, gdi, dc), Ok(0));
        let position = user.get_scroll_pos(list).unwrap();
        write_all(start, b"s").unwrap();
        assert_eq!(read(ready, &mut [0]), Ok(1));
        let peer = get_session_capture().unwrap().unwrap();
        assert_eq!(peer.process, child as u32);
        let stale = Message { id, wparam: u32::from(id == WM_SYSTIMER), ..motion };
        assert_eq!(user.dispatch_message_on_display(stale, gdi, dc), Ok(0));
        assert_eq!(user.get_capture(), None);
        assert_eq!(user.kill_system_timer(Some(list), 1), Ok(false));
        assert_eq!(user.get_scroll_pos(list), Ok(position));
        assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(0));
        assert_eq!(user.window_data(parent), Ok(0));
        assert_eq!(get_session_capture(), Ok(Some(peer)));
    }
    write_all(start, b"q").unwrap();
    close(start).unwrap();
    close(ready).unwrap();
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    user.set_windows_hook(WH_CALLWNDPROC, previous_hook).unwrap();
    user.destroy_window(parent).unwrap();
}

#[inline(never)]
fn verify_listbox_drag_space(user: &mut User, gdi: &mut Gdi<'_>, dc: DcHandle, list: WindowHandle, height: i32) {
    use dcpu32_win_user::{LB_GETSEL, LB_SETSEL};

    let clear = Message::window(list, LB_SETSEL, 0, -1);
    assert_eq!(user.dispatch_message_on_display(clear, gdi, dc), Ok(0));
    let first = user.client_to_screen(list, Point::new(50, 0)).unwrap();
    let second = user.client_to_screen(list, Point::new(50, height)).unwrap();
    let background = gdi.get_pixel(dc, first).unwrap();
    let marker = ColorRef::from_raw(!background.raw());
    let mut button = Message::window(list, WM_LBUTTONDOWN, 1, 0);
    button.client_point = Point::new(2, 1);
    assert_eq!(user.dispatch_message_on_display(button, gdi, dc), Ok(0));
    assert_eq!(gdi.get_pixel(dc, first), Ok(marker));
    assert_eq!(user.send_message(list, LB_GETSEL, 0, 0), Ok(0));
    let probe = Point::new(first.x + 1, first.y);
    gdi.set_pixel(dc, probe, background).unwrap();
    let paints = user.window_data(list).unwrap();
    assert_eq!(user.dispatch_message_on_display(Message::window(list, WM_CHAR, b' ' as u32, 0), gdi, dc), Ok(0));
    assert_eq!(user.window_data(list), Ok(paints));
    assert_eq!(user.get_capture(), Some(list));
    assert_eq!(user.send_message(list, LB_GETSEL, 0, 0), Ok(1));
    assert_eq!(gdi.get_pixel(dc, first), Ok(background));
    assert_eq!(gdi.get_pixel(dc, probe), Ok(marker));
    let mut motion = Message::window(list, WM_MOUSEMOVE, 1, 0);
    motion.client_point = Point::new(2, height + 1);
    assert_eq!(user.dispatch_message_on_display(motion, gdi, dc), Ok(0));
    assert_eq!(user.dispatch_message_on_display(Message { id: WM_LBUTTONUP, wparam: 0, ..motion }, gdi, dc), Ok(0));
    assert_eq!(user.get_capture(), None);
    assert_eq!(user.send_message(list, LB_GETSEL, 0, 0), Ok(1));
    assert_eq!(user.send_message(list, LB_GETSEL, 1, 0), Ok(1));
    assert_eq!(gdi.get_pixel(dc, first), Ok(marker));
    assert_eq!(gdi.get_pixel(dc, second), Ok(marker));
}

#[inline(never)]
fn create_session_multiline_edit(user: &mut User, parent: WindowHandle) -> i32 {
    let edit = user.create_window_with_styles(WindowSpec {
        class: dcpu32_win_user::ClassHandle::EDIT,
        parent: Some(parent),
        rect: Rect::new(0, 0, 80, 48),
        title: b"Guest EDIT",
        visible: false,
    }, dcpu32_win_user::ES_MULTILINE | dcpu32_win_user::ES_AUTOVSCROLL | dcpu32_win_user::WS_VSCROLL).unwrap();
    user.set_oem_lead_bytes(dcpu32_win_user::OemLeadBytes::new([0x81, 0x9f], [0xe0, 0xfc]));
    user.set_window_text(edit, b"\x81\x82Z").unwrap();
    user.send_message(edit, WM_KEYDOWN, 0x27, 0).unwrap();
    assert_eq!(user.get_edit_selection(edit), Ok((2, 2)));
    user.send_message(edit, WM_CHAR, 8, 0).unwrap();
    assert_eq!(user.get_window_text(edit), Ok(&b"Z"[..]));
    user.set_window_text(edit, b"\x81").unwrap();
    user.send_message(edit, WM_KEYDOWN, 0x27, 0).unwrap();
    assert_eq!(user.get_edit_selection(edit), Ok((0, 0)));
    user.send_message(edit, WM_KEYDOWN, 0x2e, 0).unwrap();
    assert_eq!(user.get_window_text(edit), Ok(&b"\x81"[..]));
    assert_eq!(user.get_edit_selection(edit), Ok((0, 0)));
    assert_eq!(user.send_message(edit, dcpu32_win_user::EM_GETMODIFY, 0, 0), Ok(1));
    let mut clipboard = dcpu32_programs::user_files::open_clipboard(None).unwrap();
    let mut empty = [0xff; 2];
    assert_eq!(clipboard.get_clipboard_data(user, 1, &mut empty), Ok(1));
    assert_eq!(&empty, b"\0\xff");
    clipboard.close_clipboard(user).unwrap();
    user.set_edit_selection(edit, 0, 1).unwrap();
    user.send_message(edit, WM_KEYDOWN, 0x0c, 0).unwrap();
    assert_eq!(user.get_window_text(edit), Ok(&b""[..]));
    user.set_oem_lead_bytes(dcpu32_win_user::OemLeadBytes::SINGLE_BYTE);
    user.set_window_text(edit, b"a\r\nb\r\nc\r\nd\r\ne\r\nf").unwrap();
    assert_eq!(user.send_message(edit, WM_KEYDOWN, 0x22, 0), Ok(0));
    assert_eq!(user.get_edit_selection(edit), Ok((6, 6)));
    assert_eq!(user.send_message(edit, dcpu32_win_user::WM_VSCROLL, dcpu32_win_user::SB_LINEUP, 0), Ok(0x1ffff));
    assert_eq!(user.send_message(edit, dcpu32_win_user::WM_VSCROLL, dcpu32_win_user::SB_THUMBPOSITION, 100), Ok(0x10000));
    assert_eq!(user.get_scroll_pos_for(edit, dcpu32_win_user::ScrollBarTarget::Window(dcpu32_win_user::ScrollOrientation::Vertical)), Ok(100));
    user.set_window_text(edit, b"abcd\r\nxy").unwrap();
    let mut second_row = [0xff; 3];
    assert_eq!(user.get_edit_line(edit, 1, &mut second_row), Ok(2));
    assert_eq!(&second_row, b"xy\xff");
    user.set_edit_selection(edit, 3, 3).unwrap();
    user.send_message(edit, WM_KEYDOWN, 0x28, 0).unwrap();
    assert_eq!(user.get_edit_selection(edit), Ok((8, 8)));
    user.set_edit_selection(edit, 4, 6).unwrap();
    user.send_message(edit, dcpu32_win_user::WM_CLEAR, 0, 0).unwrap();
    assert_eq!(user.get_window_text(edit), Ok(&b"abcdxy"[..]));
    assert_eq!(user.send_message(edit, dcpu32_win_user::EM_GETLINECOUNT, 0, 0), Ok(1));
    user.set_edit_selection(edit, 1, 3).unwrap();
    user.send_message(edit, WM_KEYDOWN, 0x2e, 0).unwrap();
    assert_eq!(user.get_window_text(edit), Ok(&b"adxy"[..]));
    user.send_message(edit, WM_KEYDOWN, 0x2d, 0).unwrap();
    assert_eq!(user.get_window_text(edit), Ok(&b"abcdxy"[..]));
    user.set_edit_selection(edit, 0, 1).unwrap();
    let mut clear = Message::window(edit, WM_KEYDOWN, 0x2e, 0);
    clear.modifiers.shift = true;
    user.dispatch_message(clear).unwrap();
    assert_eq!(user.get_window_text(edit), Ok(&b"bcdxy"[..]));
    user.set_window_text(edit, b"abcdxy").unwrap();
    user.set_edit_selection(edit, 1, 3).unwrap();
    user.send_message(edit, WM_KEYDOWN, 0x0c, 0).unwrap();
    assert_eq!(user.get_window_text(edit), Ok(&b"adxy"[..]));
    user.send_message(edit, dcpu32_win_user::WM_PASTE, 0, 0).unwrap();
    assert_eq!(user.get_window_text(edit), Ok(&b"abcdxy"[..]));
    user.set_edit_selection(edit, 0, 6).unwrap();
    user.replace_edit_selection(edit, b"Guest EDIT").unwrap();
    user.session_window(edit).unwrap().id as i32
}

#[inline(never)]
fn verify_session_edit_text(user: &mut User, parent: dcpu32_win_user::SessionWindow) -> dcpu32_win_user::SessionWindow {
    use dcpu32_programs::user_files::{
        get_session_edit_line, get_session_edit_rect, get_session_edit_selection, get_session_parent,
        get_session_window_text, get_session_window_text_length, is_session_window_visible,
        replace_session_edit_selection, send_window_message, set_session_edit_rect, set_session_edit_selection, set_session_window_text,
    };
    use dcpu32_win_user::{Error, SessionWindow, EM_CANUNDO, EM_FMTLINES, EM_LINELENGTH, EM_SETSEL, EM_UNDO, MAX_EDIT_BYTES};

    let id = send_window_message(user, parent, SENT_CREATE_EDIT, 1, 0).unwrap();
    let edit = SessionWindow { id: id as u32, ..parent };
    let mut clipboard = dcpu32_programs::user_files::open_clipboard(None).unwrap();
    let mut copied = [0xff; 3];
    assert_eq!(clipboard.get_clipboard_data(user, 1, &mut copied), Ok(3));
    assert_eq!(&copied, b"bc\0");
    clipboard.close_clipboard(user).unwrap();
    assert_eq!(get_session_parent(user, edit), Ok(Some(parent)));
    let mut output = [0xff; MAX_EDIT_BYTES + 2];
    assert_eq!(send_window_message(user, edit, EM_CANUNDO, 0, 0), Ok(1));
    assert_eq!(send_window_message(user, edit, EM_UNDO, 0, 0), Ok(1));
    assert_eq!(get_session_window_text(user, edit, &mut output), Ok(6));
    assert_eq!(&output[..7], b"abcdxy\0");
    assert_eq!(send_window_message(user, edit, dcpu32_win_user::EM_GETSEL, 0, 0), Ok(6 << 16));
    assert_eq!(send_window_message(user, edit, EM_UNDO, 0, 0), Ok(1));
    assert_eq!(get_session_window_text_length(user, edit), Ok(10));
    let default = get_session_edit_rect(user, edit).unwrap();
    let rows = send_window_message(user, edit, dcpu32_win_user::EM_GETLINECOUNT, 0, 0).unwrap();
    let formatting = Rect::new(-2, 4, 17, 44);
    set_session_edit_rect(user, edit, formatting, false).unwrap();
    assert_eq!(get_session_edit_rect(user, edit), Ok(formatting));
    assert_eq!(send_window_message(user, edit, dcpu32_win_user::EM_GETLINECOUNT, 0, 0), Ok(rows));
    assert_eq!(is_session_window_visible(user, edit), Ok(false));
    set_session_edit_rect(user, edit, default, false).unwrap();
    output.fill(0xff);
    assert_eq!(get_session_window_text(user, edit, &mut output[..0]), Ok(0));
    assert_eq!(output[0], 0xff);
    assert_eq!(get_session_window_text(user, edit, &mut output[..1]), Ok(0));
    assert_eq!(&output[..2], b"\0\xff");
    assert_eq!(get_session_window_text(user, edit, &mut output[..5]), Ok(4));
    assert_eq!(&output[..6], b"Gues\0\xff");
    assert_eq!(send_window_message(user, edit, dcpu32_win_user::EM_SETSEL, 0, 5 << 16), Ok(0));
    assert_eq!(replace_session_edit_selection(user, edit, b"A\0B"), Err(Error::InvalidParameter));
    assert_eq!(replace_session_edit_selection(user, edit, b"Remote"), Ok(true));
    assert_eq!(get_session_window_text(user, edit, &mut output), Ok(11));
    assert_eq!(&output[..12], b"Remote EDIT\0");
    assert_eq!(send_window_message(user, edit, EM_UNDO, 0, 0), Ok(1));
    assert_eq!(get_session_window_text(user, edit, &mut output), Ok(10));
    assert_eq!(&output[..11], b"Guest EDIT\0");

    let raw = b"AAA BBBB CCCC";
    let formatted = b"AAA BBBB \r\r\nCCCC";
    set_session_window_text(user, edit, raw).unwrap();
    let mut line = [0xff; 8];
    assert_eq!(get_session_edit_line(user, edit, 0, &mut line[..3]), Ok(3));
    assert_eq!(&line, b"AAA\xff\xff\xff\xff\xff");
    assert_eq!(get_session_edit_line(user, edit, 1, &mut line), Ok(4));
    assert_eq!(&line, b"CCCC\xff\xff\xff\xff");
    assert_eq!(send_window_message(user, edit, EM_SETSEL, 0, 1 | (10 << 16)), Ok(0));
    assert_eq!(send_window_message(user, edit, EM_LINELENGTH, u32::MAX, 0), Ok(6));
    assert_eq!(send_window_message(user, edit, EM_FMTLINES, 1, 0), Ok(1));
    assert_eq!(send_window_message(user, edit, EM_SETSEL, 0, 1 | (13 << 16)), Ok(0));
    assert_eq!(send_window_message(user, edit, EM_LINELENGTH, u32::MAX, 0), Ok(3));
    assert_eq!(get_session_edit_line(user, edit, 1, &mut line), Ok(4));
    assert_eq!(get_session_edit_line(user, edit, u32::MAX, &mut line), Ok(0));
    assert_eq!(get_session_edit_line(user, edit, 0, &mut []), Ok(0));
    assert_eq!(&line, b"CCCC\xff\xff\xff\xff");
    assert_eq!(get_session_window_text_length(user, edit), Ok(formatted.len() as u32));
    assert_eq!(get_session_window_text(user, edit, &mut output), Ok(formatted.len() as u32));
    assert_eq!(&output[..formatted.len()], formatted);
    assert_eq!(send_window_message(user, edit, EM_FMTLINES, 0, 0), Ok(0));
    assert_eq!(get_session_window_text(user, edit, &mut output), Ok(raw.len() as u32));
    assert_eq!(&output[..raw.len()], raw);

    output.fill(0xff);
    let text = [0xc9; MAX_EDIT_BYTES];
    assert_eq!(set_session_window_text(user, edit, &text), Ok(()));
    assert_eq!(get_session_window_text_length(user, edit), Ok(MAX_EDIT_BYTES as u32));
    assert_eq!(get_session_window_text(user, edit, &mut output), Ok(MAX_EDIT_BYTES as u32));
    assert_eq!(&output[..MAX_EDIT_BYTES], &text);
    assert_eq!(&output[MAX_EDIT_BYTES..], b"\0\xff");
    assert_eq!(get_session_edit_line(user, edit, 0, &mut line[..1]), Ok(1));
    assert_eq!(&line[..2], b"\xc9C");
    assert_eq!(send_window_message(user, edit, dcpu32_win_user::EM_SETSEL, 0, 0), Ok(0));
    assert_eq!(replace_session_edit_selection(user, edit, b"x"), Err(Error::Capacity));
    assert_eq!(set_session_window_text(user, edit, &[b'A'; MAX_EDIT_BYTES + 1]), Err(Error::InvalidParameter));
    assert_eq!(set_session_window_text(user, edit, b"A\0B"), Err(Error::InvalidParameter));
    assert_eq!(set_session_window_text(user, edit, b""), Ok(()));
    assert_eq!(get_session_window_text_length(user, edit), Ok(0));
    assert_eq!(get_session_window_text(user, edit, &mut output), Ok(0));
    assert_eq!(output[0], 0);
    assert_eq!(get_session_edit_line(user, edit, 0, &mut line), Ok(0));
    assert_eq!(&line[..2], b"\xc9C");
    assert_eq!(set_session_window_text(user, edit, b"abcd\r\nxy"), Ok(()));
    assert_eq!(get_session_edit_line(user, edit, 1, &mut line), Ok(2));
    assert_eq!(&line, b"xyCC\xff\xff\xff\xff");
    assert_eq!(send_window_message(user, edit, dcpu32_win_user::EM_GETLINECOUNT, 0, 0), Ok(2));
    assert_eq!(send_window_message(user, edit, dcpu32_win_user::EM_LINEINDEX, 1, 0), Ok(6));
    assert_eq!(send_window_message(user, edit, dcpu32_win_user::EM_LINELENGTH, 5, 0), Ok(4));
    assert_eq!(send_window_message(user, edit, dcpu32_win_user::EM_LINELENGTH, 6, 0), Ok(2));
    assert_eq!(set_session_edit_selection(user, edit, 0x1_0000, 1), Ok(()));
    assert_eq!(get_session_edit_selection(user, edit), Ok((1, 8)));
    assert_eq!(send_window_message(user, edit, dcpu32_win_user::EM_GETSEL, 0, 0), Ok(1 | (8 << 16)));
    assert_eq!(set_session_edit_selection(user, edit, 2, 0x8000_0000), Ok(()));
    assert_eq!(get_session_edit_selection(user, edit), Ok((2, 8)));
    assert_eq!(get_session_edit_selection(user, parent), Err(Error::InvalidWindow));
    assert_eq!(send_window_message(user, edit, dcpu32_win_user::EM_SETSEL, 0, 8 | (8 << 16)), Ok(0));
    assert_eq!(send_window_message(user, edit, dcpu32_win_user::EM_LINEINDEX, u32::MAX, 0), Ok(6));
    assert_eq!(send_window_message(user, edit, dcpu32_win_user::EM_GETSEL, 0, 0), Ok(8 | (8 << 16)));
    assert_eq!(send_window_message(user, edit, dcpu32_win_user::WM_HSCROLL, dcpu32_win_user::SB_LINEDOWN, 0), Ok(0x10001));
    assert_eq!(send_window_message(user, edit, dcpu32_win_user::WM_HSCROLL, WM_USER + 14, 0), Ok(0x10021));
    assert_eq!(send_window_message(user, edit, dcpu32_win_user::WM_HSCROLL, dcpu32_win_user::SB_THUMBPOSITION, 100), Ok(0x10000));
    assert_eq!(send_window_message(user, edit, dcpu32_win_user::WM_HSCROLL, WM_USER + 14, 0), Ok(0x10064));
    assert_eq!(send_window_message(user, edit, dcpu32_win_user::EM_GETSEL, 0, 0), Ok(8 | (8 << 16)));
    assert_eq!(send_window_message(user, edit, dcpu32_win_user::WM_HSCROLL, dcpu32_win_user::SB_THUMBPOSITION, 0), Ok(0x10000));
    set_session_window_text(user, edit, b"abcd\r\nxy\r\nzz\r\nw").unwrap();
    let vertical = |user: &mut User, command, argument| {
        send_window_message(user, edit, dcpu32_win_user::WM_VSCROLL, command, argument)
    };
    assert_eq!(vertical(user, dcpu32_win_user::SB_LINEUP, 0), Ok(0x1ffff));
    assert_eq!(vertical(user, dcpu32_win_user::SB_LINEDOWN, 0), Ok(0x10001));
    assert_eq!(vertical(user, dcpu32_win_user::SB_LINEDOWN, 0), Ok(0x10001));
    assert_eq!(vertical(user, dcpu32_win_user::SB_LINEDOWN, 0), Ok(0x10000));
    assert_eq!(vertical(user, WM_USER + 14, 0), Ok(0x10064));
    assert_eq!(vertical(user, dcpu32_win_user::SB_THUMBPOSITION, 100), Ok(0x10000));
    assert_eq!(vertical(user, WM_USER + 14, 0), Ok(0x10096));
    assert_eq!(vertical(user, dcpu32_win_user::SB_THUMBPOSITION, 0), Ok(0x10000));
    assert_eq!(vertical(user, WM_USER + 14, 0), Ok(0x10000));
    set_session_window_text(user, edit, b"abcd\r\nxy").unwrap();
    assert_eq!(send_window_message(user, edit, dcpu32_win_user::EM_SETSEL, 0, 8 | (8 << 16)), Ok(0));
    assert_eq!(send_window_message(user, edit, dcpu32_win_user::EM_SETFONT, 13, 0), Ok(0));
    assert_eq!(send_window_message(user, edit, dcpu32_win_user::EM_SETCOLOR, 0, 0x00123456), Ok(0));
    assert_eq!(send_window_message(user, edit, dcpu32_win_user::EM_SETCOLOR, 0, -1), Ok(0));
    write_all(1, b"USER multiline edit verified\n").unwrap();
    edit
}

#[inline(never)]
fn verify_clipboard_viewers(user: &mut User) {
    use dcpu32_programs::user_files::{
        change_clipboard_chain, forward_clipboard_message, get_clipboard_owner, get_clipboard_viewer, get_clipboard_viewer_successor,
        open_clipboard, send_window_message, set_clipboard_viewer,
    };
    use dcpu32_user::{
        ninep::{CLIPBOARD_VIEWER_PATH, SessionMessage, USER_MESSAGE_BYTES, USER_SEND_PATH, USER_VIEWER_SEND_BYTES},
        pipe, write, EPERM, O_RDWR,
    };
    use dcpu32_win_user::{Error, SessionWindow, WM_CHANGECBCHAIN, WM_DRAWCLIPBOARD};

    const SYNC_PROBE: u32 = u32::MAX - 1;
    const SYNC_ACK: u32 = 0x475;
    let class = user.register_class(b"ViewerProbe", Class { procedure: |user, message| {
        if message.id == SYNC_ACK {
            user.set_window_data(message.window.unwrap(), message.wparam).unwrap();
            return 97;
        }
        if message.id == WM_DRAWCLIPBOARD {
            let window = message.window.unwrap();
            if user.window_data(window) == Ok(0) {
                assert_eq!(get_clipboard_viewer(), Ok(Some(user.session_window(window).unwrap())));
                get_clipboard_viewer_successor(user, window).unwrap();
            }
            if user.window_data(window) == Ok(SYNC_PROBE) {
                let mut clipboard = open_clipboard(None).unwrap();
                let mut data = [0; 5];
                assert_eq!(clipboard.get_clipboard_data(user, 1, &mut data), Ok(5));
                assert_eq!(&data, b"sync\0");
                clipboard.close_clipboard(user).unwrap();
                let owner = get_clipboard_owner().unwrap().unwrap();
                assert_eq!(owner.window, message.wparam);
                let target = SessionWindow { process: owner.process, id: owner.window };
                assert_eq!(send_window_message(user, target, SYNC_ACK, message.wparam, 0), Ok(97));
            }
            user.set_window_data(window, message.wparam).unwrap();
            return (window.raw() ^ message.id ^ message.wparam ^ message.lparam as u32) as i32;
        }
        if message.id == WM_CHANGECBCHAIN {
            let window = message.window.unwrap();
            let cached_next = user.window_data(window).unwrap();
            let next = get_clipboard_viewer_successor(user, window).unwrap();
            user.set_window_data(window, message.wparam).unwrap();
            if cached_next == message.wparam {
                assert_eq!(next.map_or(0, |next| next.id), message.lparam as u32);
                return 0;
            }
            let next = next.unwrap();
            assert_eq!(next.id, cached_next);
            return forward_clipboard_message(user, message, next).unwrap();
        }
        user.def_window_proc(message)
    } }).unwrap();

    let make_window = |user: &mut User| user.create_window(WindowSpec {
        class,
        parent: None,
        rect: Rect::new(0, 0, 8, 8),
        title: b"",
        visible: false,
    }).unwrap();
    let filter = MessageFilter { window: None, range: Some((WM_DRAWCLIPBOARD, WM_CHANGECBCHAIN)) };
    assert_eq!(get_clipboard_viewer(), Ok(None));
    let raw = make_window(user);
    let raw_id = user.session_window(raw).unwrap();
    let fd = open(CLIPBOARD_VIEWER_PATH, O_RDWR).unwrap();
    assert_eq!(write(fd, &raw_id.id.to_le_bytes()), Ok(4));
    let mut previous = [0xff; 8];
    assert_eq!(read(fd, &mut previous), Ok(previous.len()));
    assert_eq!(previous, [0; 8]);
    close(fd).unwrap();
    receive_session_messages(user).unwrap();
    let draw = user.peek_message(filter, true).unwrap();
    assert_eq!((draw.window, draw.id), (Some(raw), WM_DRAWCLIPBOARD));
    user.destroy_window(raw).unwrap();

    let first = make_window(user);
    let first_id = user.session_window(first).unwrap();
    let mut clipboard = open_clipboard(Some((user, first))).unwrap();
    clipboard.empty_clipboard(user).unwrap();
    clipboard.close_clipboard(user).unwrap();
    assert_eq!(set_clipboard_viewer(user, first), Ok(None));
    assert_eq!(user.window_data(first), Ok(first_id.id));
    assert_eq!(get_clipboard_viewer(), Ok(Some(first_id)));
    let middle = make_window(user);
    let middle_id = user.session_window(middle).unwrap();
    assert_eq!(set_clipboard_viewer(user, middle), Ok(Some(first_id)));
    assert_eq!(user.window_data(middle), Ok(first_id.id));
    receive_session_messages(user).unwrap();
    assert!(user.peek_message(filter, true).is_none());

    let local = make_window(user);
    let local_id = user.session_window(local).unwrap();
    assert_eq!(set_clipboard_viewer(user, local), Ok(Some(middle_id)));
    user.set_window_data(local, middle_id.id).unwrap();
    assert_eq!(change_clipboard_chain(user, middle, Some(first_id)), Ok(false));
    assert_eq!(get_clipboard_viewer_successor(user, local), Ok(Some(first_id)));
    assert_eq!(get_clipboard_viewer(), Ok(Some(local_id)));
    assert_eq!(change_clipboard_chain(user, local, Some(first_id)), Ok(true));
    assert_eq!(get_clipboard_viewer(), Ok(Some(first_id)));
    assert_eq!(change_clipboard_chain(user, local, Some(first_id)), Ok(false));
    user.destroy_window(local).unwrap();
    assert_eq!(set_clipboard_viewer(user, middle), Ok(Some(first_id)));
    receive_session_messages(user).unwrap();
    assert!(user.peek_message(filter, true).is_none());

    let update = |user: &mut User| {
        let mut clipboard = open_clipboard(Some((user, first))).unwrap();
        clipboard.empty_clipboard(user).unwrap();
        clipboard.set_clipboard_data(1, b"sync\0").unwrap();
        clipboard
    };
    user.set_window_data(middle, SYNC_PROBE).unwrap();
    let clipboard = update(user);
    clipboard.close_clipboard(user).unwrap();
    assert_eq!(user.window_data(middle), Ok(first_id.id));
    receive_session_messages(user).unwrap();
    assert!(user.peek_message(filter, true).is_none());

    let clipboard = update(user);
    let (release, shared) = pipe().unwrap();
    let holder = fork().unwrap();
    if holder == 0 {
        close(shared).unwrap();
        assert_eq!(read(release, &mut [0]), Ok(1));
        dcpu32_user::exit(0);
    }
    close(release).unwrap();
    clipboard.close_clipboard(user).unwrap();
    assert!(matches!(open_clipboard(None), Err(dcpu32_user::EBUSY)));
    receive_session_messages(user).unwrap();
    assert!(user.peek_message(filter, true).is_none());
    write_all(shared, &[1]).unwrap();
    close(shared).unwrap();
    assert_eq!(waitpid(holder, 0), Ok((holder, 0)));
    receive_session_messages(user).unwrap();
    let draw = user.peek_message(filter, true).unwrap();
    assert_eq!((draw.window, draw.id, draw.wparam), (Some(middle), WM_DRAWCLIPBOARD, first_id.id));
    assert!(user.peek_message(filter, true).is_none());

    let (report, announce) = pipe().unwrap();
    let (wait, send) = pipe().unwrap();
    let child = fork().unwrap();
    if child == 0 {
        close(report).unwrap();
        close(send).unwrap();
        let second = make_window(user);
        let second_id = user.session_window(second).unwrap();
        assert_eq!(set_clipboard_viewer(user, second), Ok(Some(middle_id)));
        assert_eq!(user.window_data(second), Ok(first_id.id));
        user.set_window_data(second, u32::MAX).unwrap();
        assert_eq!(set_clipboard_viewer(user, second), Ok(Some(second_id)));
        assert_eq!(user.window_data(second), Ok(first_id.id));
        assert_eq!(get_clipboard_viewer_successor(user, second), Ok(Some(middle_id)));
        assert_eq!(get_clipboard_viewer(), Ok(Some(second_id)));
        assert_eq!(change_clipboard_chain(user, second, None), Err(EINVAL));
        let fd = open(USER_SEND_PATH, O_RDWR).unwrap();
        let mut foreign = [0; 8];
        foreign[..4].copy_from_slice(&first_id.id.to_le_bytes());
        assert_eq!(write(fd, &foreign), Err(dcpu32_user::ENOENT));
        close(fd).unwrap();
        receive_session_messages(user).unwrap();
        assert!(user.peek_message(filter, true).is_none());
        write_all(announce, &second_id.id.to_le_bytes()).unwrap();

        for _ in 0..2 {
            assert_eq!(read(wait, &mut [0]), Ok(1));
            receive_session_messages(user).unwrap();
            assert!(user.peek_message(filter, true).is_none());
            write_all(announce, &[1]).unwrap();
        }
        assert_eq!(read(wait, &mut [0]), Ok(1));
        receive_session_messages(user).unwrap();
        let draw = user.peek_message(filter, true).unwrap();
        assert_eq!((draw.window, draw.id, draw.wparam), (Some(second), WM_DRAWCLIPBOARD, first_id.id));
        assert_eq!(send_window_message(user, middle_id, draw.id, draw.wparam, 0), Err(Error::WindowSession(EINVAL)));
        assert_eq!(forward_clipboard_message(user, draw, first_id), Err(Error::WindowSession(EPERM)));
        let outsider = make_window(user);
        let forged = Message { window: Some(outsider), ..draw };
        assert_eq!(forward_clipboard_message(user, forged, middle_id), Err(Error::WindowSession(EPERM)));
        user.destroy_window(outsider).unwrap();

        let fd = open(USER_SEND_PATH, O_RDWR).unwrap();
        let mut request = [0; USER_VIEWER_SEND_BYTES];
        request[..USER_MESSAGE_BYTES].copy_from_slice(&SessionMessage {
            process: first_id.process, window: first_id.id, id: draw.id, wparam: draw.wparam, lparam: draw.lparam,
        }.to_bytes());
        request[USER_MESSAGE_BYTES..].copy_from_slice(&middle_id.id.to_le_bytes());
        assert_eq!(write(fd, &request), Err(EPERM));
        close(fd).unwrap();

        assert_eq!(forward_clipboard_message(user, draw, middle_id), Ok((middle.raw() ^ draw.id ^ draw.wparam) as i32));
        write_all(announce, &[1]).unwrap();
        assert_eq!(read(wait, &mut [0]), Ok(1));
        user.set_window_data(second, SYNC_PROBE).unwrap();
        let incoming = SentMessageSource::open(user).unwrap();
        write_all(announce, &[1]).unwrap();
        let mut fds = [PollFd::new(incoming.fd(), POLLIN)];
        assert_eq!(poll(&mut fds, -1), Ok(1));
        assert!(incoming.dispatch(user).unwrap());
        assert_eq!(user.window_data(second), Ok(first_id.id));
        receive_session_messages(user).unwrap();
        assert!(user.peek_message(filter, true).is_none());
        write_all(announce, &[1]).unwrap();
        assert_eq!(read(wait, &mut [0]), Ok(1));
        user.set_window_data(second, middle_id.id).unwrap();
        write_all(announce, &[1]).unwrap();
        assert_eq!(poll(&mut fds, -1), Ok(1));
        assert!(incoming.dispatch(user).unwrap());
        assert_eq!(user.window_data(second), Ok(first_id.id));
        receive_session_messages(user).unwrap();
        assert!(user.peek_message(filter, true).is_none());
        dcpu32_user::exit(0);
    }

    close(wait).unwrap();
    close(announce).unwrap();
    let mut second_id = [0; 4];
    assert_eq!(read(report, &mut second_id), Ok(4));
    let second_id = SessionWindow { process: child as u32, id: u32::from_le_bytes(second_id) };
    assert_eq!(get_clipboard_viewer(), Ok(Some(second_id)));
    let incoming = SentMessageSource::open(user).unwrap();
    let dispatch_forwarded = |user: &mut User| {
        let mut fds = [PollFd::new(incoming.fd(), POLLIN), PollFd::new(report, POLLIN)];
        assert_eq!(poll(&mut fds, -1), Ok(1));
        assert_eq!(fds[0].revents, POLLIN);
        assert!(incoming.dispatch(user).unwrap());
    };
    open_clipboard(None).unwrap().close_clipboard(user).unwrap();
    write_all(send, &[1]).unwrap();
    assert_eq!(read(report, &mut [0]), Ok(1));

    let mut clipboard = open_clipboard(Some((user, first))).unwrap();
    clipboard.empty_clipboard(user).unwrap();
    clipboard.set_clipboard_data(1, b"viewer\0").unwrap();
    write_all(send, &[1]).unwrap();
    assert_eq!(read(report, &mut [0]), Ok(1));
    drop(clipboard);
    write_all(send, &[1]).unwrap();
    dispatch_forwarded(user);
    assert_eq!(read(report, &mut [0]), Ok(1));
    user.set_window_data(first, 0).unwrap();
    write_all(send, &[1]).unwrap();
    assert_eq!(read(report, &mut [0]), Ok(1));
    let clipboard = update(user);
    clipboard.close_clipboard(user).unwrap();
    assert_eq!(user.window_data(first), Ok(first_id.id));
    assert_eq!(read(report, &mut [0]), Ok(1));
    write_all(send, &[1]).unwrap();
    assert_eq!(read(report, &mut [0]), Ok(1));
    assert_eq!(change_clipboard_chain(user, first, None), Ok(false));
    assert_eq!(get_clipboard_viewer_successor(user, middle), Ok(None));
    assert_eq!(change_clipboard_chain(user, first, None), Ok(false));
    close(send).unwrap();
    close(report).unwrap();
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    assert_eq!(get_clipboard_viewer(), Ok(Some(middle_id)));
    user.destroy_window(middle).unwrap();
    assert_eq!(get_clipboard_viewer(), Ok(None));

    assert_eq!(set_clipboard_viewer(user, first), Ok(None));
    user.destroy_window(first).unwrap();
    assert_eq!(get_clipboard_viewer(), Ok(None));
    receive_session_messages(user).unwrap();
    assert!(user.peek_message(filter, true).is_none());
    open_clipboard(None).unwrap().empty_clipboard(user).unwrap();
    verify_clipboard_viewer_expiry(user, class);
    verify_clipboard_viewer_promotion(user, class);
    write_all(1, b"USER clipboard viewers verified\n").unwrap();
}

#[inline(never)]
fn verify_clipboard_viewer_expiry(user: &mut User, class: ClassHandle) {
    use dcpu32_programs::user_files::{get_clipboard_viewer, get_clipboard_viewer_successor, set_clipboard_viewer};
    use dcpu32_user::{pipe, WNOHANG};
    use dcpu32_win_user::{WM_CHANGECBCHAIN, WM_DRAWCLIPBOARD};

    let make_window = |user: &mut User| user.create_window(WindowSpec {
        class, parent: None, rect: Rect::new(0, 0, 8, 8), title: b"", visible: false,
    }).unwrap();
    let tail = make_window(user);
    let tail_id = user.session_window(tail).unwrap();
    assert_eq!(set_clipboard_viewer(user, tail), Ok(None));
    let notifications = MessageFilter { window: None, range: Some((WM_DRAWCLIPBOARD, WM_CHANGECBCHAIN)) };
    for destroy in [true, false] {
        let (report, announce) = pipe().unwrap();
        let (wait, send) = pipe().unwrap();
        let child = fork().unwrap();
        if child == 0 {
            close(report).unwrap();
            close(send).unwrap();
            let window = make_window(user);
            let identity = user.session_window(window).unwrap();
            assert_eq!(set_clipboard_viewer(user, window), Ok(Some(tail_id)));
            write_all(announce, &identity.id.to_le_bytes()).unwrap();
            assert_eq!(read(wait, &mut [0]), Ok(1));
            if destroy {
                user.destroy_window(window).unwrap();
                write_all(announce, &[1]).unwrap();
                assert_eq!(read(wait, &mut [0]), Ok(0));
            }
            dcpu32_user::exit(0);
        }

        close(announce).unwrap();
        close(wait).unwrap();
        let mut removed = [0; 4];
        assert_eq!(read(report, &mut removed), Ok(4));
        let removed = u32::from_le_bytes(removed);
        let previous = make_window(user);
        let successor = set_clipboard_viewer(user, previous).unwrap().unwrap();
        assert_eq!((successor.process, successor.id), (child as u32, removed));
        let head = make_window(user);
        let head_id = user.session_window(head).unwrap();
        assert_eq!(set_clipboard_viewer(user, head), Ok(Some(user.session_window(previous).unwrap())));
        receive_session_messages(user).unwrap();
        while let Some(message) = user.peek_message(notifications, true) {
            assert_eq!(message.id, WM_DRAWCLIPBOARD);
        }
        write_all(send, &[1]).unwrap();
        if destroy {
            assert_eq!(read(report, &mut [0]), Ok(1));
            assert_eq!(waitpid(child, WNOHANG), Ok((0, 0)));
        } else {
            assert_eq!(waitpid(child, 0), Ok((child, 0)));
        }

        receive_session_messages(user).unwrap();
        let change = user.peek_message(notifications, true).unwrap();
        assert_eq!((change.window, change.id, change.wparam, change.lparam),
            (Some(previous), WM_CHANGECBCHAIN, removed, tail_id.id as i32));
        assert!(user.peek_message(notifications, true).is_none());
        assert_eq!(get_clipboard_viewer(), Ok(Some(head_id)));
        assert_eq!(get_clipboard_viewer_successor(user, previous), Ok(Some(tail_id)));
        close(send).unwrap();
        close(report).unwrap();
        if destroy {
            assert_eq!(waitpid(child, 0), Ok((child, 0)));
        }
        user.destroy_window(head).unwrap();
        user.destroy_window(previous).unwrap();
    }
    user.destroy_window(tail).unwrap();
    assert_eq!(get_clipboard_viewer(), Ok(None));
}

#[inline(never)]
fn verify_clipboard_viewer_promotion(user: &mut User, class: ClassHandle) {
    use dcpu32_programs::user_files::{get_clipboard_viewer, get_clipboard_viewer_successor, set_clipboard_viewer};
    use dcpu32_win_user::WM_CHANGECBCHAIN;

    let [tail, promoted, head] = [(); 3].map(|()| user.create_window(WindowSpec {
        class, parent: None, rect: Rect::new(0, 0, 8, 8), title: b"", visible: false,
    }).unwrap());
    let [tail_id, promoted_id, head_id] = [tail, promoted, head].map(|window| user.session_window(window).unwrap());
    assert_eq!(set_clipboard_viewer(user, tail), Ok(None));
    assert_eq!(set_clipboard_viewer(user, promoted), Ok(Some(tail_id)));
    assert_eq!(set_clipboard_viewer(user, head), Ok(Some(promoted_id)));
    user.set_window_data(promoted, u32::MAX).unwrap();
    assert_eq!(set_clipboard_viewer(user, promoted), Ok(Some(head_id)));
    assert_eq!(get_clipboard_viewer(), Ok(Some(promoted_id)));
    assert_eq!(user.window_data(promoted), Ok(0));
    assert_eq!(get_clipboard_viewer_successor(user, promoted), Ok(Some(head_id)));
    assert_eq!(get_clipboard_viewer_successor(user, head), Ok(Some(tail_id)));
    receive_session_messages(user).unwrap();
    let filter = MessageFilter { window: None, range: Some((WM_CHANGECBCHAIN, WM_CHANGECBCHAIN)) };
    let change = user.peek_message(filter, true).unwrap();
    assert_eq!((change.window, change.wparam, change.lparam), (Some(head), promoted_id.id, tail_id.id as i32));
    assert!(user.peek_message(filter, true).is_none());
    assert_eq!(set_clipboard_viewer(user, None), Ok(Some(promoted_id)));
    assert_eq!(get_clipboard_viewer(), Ok(None));
    assert_eq!(get_clipboard_viewer_successor(user, head), Ok(None));
    assert_eq!(set_clipboard_viewer(user, None), Ok(None));
    for window in [promoted, head, tail] {
        user.destroy_window(window).unwrap();
    }
    assert_eq!(get_clipboard_viewer(), Ok(None));
}

#[inline(never)]
fn verify_class_dc(
    user: &mut User,
    gdi: &mut Gdi<'_>,
    display: DcHandle,
    back: WindowHandle,
    front: WindowHandle,
) {
    let dc = user.get_dc(Some(back), gdi, display).unwrap();
    gdi.set_text_color(dc, ColorRef::WHITE).unwrap();
    gdi.set_window_origin(dc, Point::new(2, 1)).unwrap();
    assert!(user.release_dc(Some(back), dc, gdi).unwrap());
    assert_eq!(user.get_dc(Some(front), gdi, display), Ok(dc));
    assert_eq!(gdi.text_color(dc), Ok(ColorRef::WHITE));
    assert_eq!(gdi.window_origin(dc), Ok(Point::default()));
    assert_eq!(
        gdi.dc_origin(dc).unwrap(),
        user.client_to_screen(front, Point::default()).unwrap()
    );
    assert!(user.release_dc(Some(front), dc, gdi).unwrap());
    use dcpu32_win_user::{CS_CLASSDC, CS_OWNDC, GCW_STYLE};
    let previous = user.get_class_word(back, GCW_STYLE).unwrap();
    assert_ne!(previous & CS_CLASSDC, 0);
    let common_style = previous & !(CS_CLASSDC | CS_OWNDC);
    assert_eq!(user.set_class_word(back, GCW_STYLE, common_style), Ok(previous));
    let common = user.get_dc(Some(front), gdi, display).unwrap();
    assert_ne!(common, dc);
    user.set_class_word(front, GCW_STYLE, common_style | CS_OWNDC).unwrap();
    assert_eq!(user.get_dc(Some(front), gdi, display), Err(dcpu32_gdi::Error::InvalidHandle.into()));
    assert!(user.release_dc(Some(front), common, gdi).unwrap());
    user.set_class_word(front, GCW_STYLE, previous).unwrap();
    assert_eq!(user.get_dc(Some(back), gdi, display), Ok(dc));
    assert!(user.release_dc(Some(back), dc, gdi).unwrap());
    write_all(1, b"USER class DC handover verified\n").unwrap();
}

#[inline(never)]
fn verify_key_state(user: &mut User, window: WindowHandle) {
    fn read_state(user: &mut User, message: Message) -> i32 {
        if matches!(message.id, WM_KEYDOWN | WM_KEYUP) {
            return user.get_key_state(message.wparam);
        }
        user.def_window_proc(message)
    }

    let previous_procedure = user.set_window_procedure(window, read_state).unwrap();
    let previous_focus = user.set_focus(Some(window)).unwrap();
    let filter = MessageFilter {
        window: Some(window),
        range: Some((WM_KEYDOWN, WM_KEYUP)),
    };
    let key = u32::from(b'K');
    for (pressed, expected) in [
        (true, -127),
        (true, -127),
        (false, 1),
        (true, -128),
        (false, 0),
    ] {
        user.post_key(key, pressed).unwrap();
        assert_eq!(user.get_key_state(key), expected);
        let message = user.peek_message(filter, true).unwrap();
        assert_eq!(user.dispatch_message(message), Ok(expected));
    }
    use dcpu32_win_user::{KeyTranslation, WM_SYSDEADCHAR, WM_SYSKEYDOWN, WM_SYSKEYUP};
    let system = MessageFilter { window: Some(window), range: Some((WM_SYSKEYDOWN, WM_SYSDEADCHAR)) };
    user.post_key_scan(0x12, 0x38, KeyModifiers::default()).unwrap();
    user.post_key_scan(0x12, 0x38, KeyModifiers::default()).unwrap();
    let alt = user.peek_message(system, true).unwrap();
    assert_eq!((alt.id, alt.lparam), (WM_SYSKEYDOWN, 0x0038_0002));
    user.translate_message_with_layout(&alt, |_| KeyTranslation::DeadCharacters(&['^'])).unwrap();
    let accent = user.peek_message(system, true).unwrap();
    assert_eq!((accent.id, accent.wparam), (WM_SYSDEADCHAR, u32::from('^')));
    user.post_key_scan(0x12, 0xb8, KeyModifiers::default()).unwrap();
    let release = user.peek_message(system, true).unwrap();
    assert_eq!((release.id, release.lparam as u32, user.alt_key_scan()), (WM_SYSKEYUP, 0xe038_0001, 0xb8));
    user.set_window_procedure(window, previous_procedure)
        .unwrap();
    user.set_focus(previous_focus).unwrap();
    assert_eq!(user.set_capture(window), Ok(None));
    let position = user.client_to_screen(window, Point::new(6, 8)).unwrap();
    user.post_mouse(WM_MOUSEMOVE, Point::new(position.x - 1, position.y), 0).unwrap();
    user.post_mouse(WM_MOUSEMOVE, position, 0).unwrap();
    let motion = MessageFilter { window: Some(window), range: Some((WM_MOUSEMOVE, WM_MOUSEMOVE)) };
    assert_eq!(user.peek_message(motion, true).unwrap().screen_point, position);
    assert!(user.peek_message(motion, true).is_none());
    let capacity = dcpu32_win_user::MAX_MESSAGE_QUEUE as u32;
    let occupied = capacity - user.available_message_slots();
    user.set_message_queue_capacity(occupied + 1).unwrap();
    let marker = WM_USER + 0x7f;
    user.post_message(Message::application(marker, 1, 0)).unwrap();
    user.post_mouse(WM_MOUSEMOVE, Point::new(position.x - 1, position.y), 0).unwrap();
    user.post_mouse(WM_MOUSEMOVE, position, 0).unwrap();
    assert_eq!(user.available_message_slots(), 0);
    assert_eq!(user.peek_message(motion, true).unwrap().screen_point, position);
    let posted = MessageFilter::application_messages(Some((marker, marker)));
    assert_eq!(user.peek_message(posted, true).unwrap().wparam, 1);
    assert!(user.peek_message(motion, true).is_none());
    user.set_message_queue_capacity(capacity).unwrap();
    use dcpu32_win_user::MAX_DEVICE_MESSAGE_QUEUE;
    for _ in 0..MAX_DEVICE_MESSAGE_QUEUE {
        user.post_mouse(WM_LBUTTONUP, position, 0).unwrap();
    }
    user.post_mouse(WM_MOUSEMOVE, position, 0).unwrap();
    use dcpu32_programs::user_files::{post_window_message, register_window_message};
    let id = register_window_message(b"dcpu32 queue priority").unwrap();
    post_window_message(user.session_window(window).unwrap(), id, 0x1234, 0).unwrap();
    receive_session_messages(user).unwrap();
    let both = MessageFilter { window: Some(window), range: Some((WM_MOUSEMOVE, id)) };
    let posted = user.peek_message(both, true).unwrap();
    assert_eq!((posted.id, posted.wparam), (id, 0x1234));
    assert!(user.peek_message(motion, false).is_none());
    let release = MessageFilter { window: Some(window), range: Some((WM_LBUTTONUP, WM_LBUTTONUP)) };
    for _ in 0..MAX_DEVICE_MESSAGE_QUEUE {
        assert_eq!(user.peek_message(release, true).unwrap().id, WM_LBUTTONUP);
    }
    assert_eq!(user.peek_message(motion, true).unwrap().screen_point, position);
    verify_capture_mode(user, window, position);
    write_all(1, b"USER key state verified\n").unwrap();
}

#[inline(never)]
fn verify_capture_mode(user: &mut User, window: WindowHandle, position: Point) {
    use dcpu32_win_user::{CS_DBLCLKS, GCW_STYLE};

    assert_eq!(user.get_class_word(window, GCW_STYLE).unwrap() & CS_DBLCLKS, 0);
    assert_eq!(user.set_capture_mode(Some(window), 1), Ok(Some(window)));
    let filter = MessageFilter {
        window: Some(window),
        range: Some((WM_LBUTTONDOWN, WM_LBUTTONDBLCLK)),
    };
    for second_down in [WM_LBUTTONDBLCLK, WM_LBUTTONDOWN] {
        for expected in [WM_LBUTTONDOWN, WM_LBUTTONUP, second_down, WM_LBUTTONUP] {
            let (id, buttons) = if expected == WM_LBUTTONUP {
                (WM_LBUTTONUP, 0)
            } else {
                (WM_LBUTTONDOWN, MK_LBUTTON)
            };
            user.post_mouse(id, position, buttons).unwrap();
            assert_eq!(user.peek_message(filter, true).unwrap().id, expected);
        }
        if second_down == WM_LBUTTONDBLCLK {
            assert_eq!(user.release_capture(), Some(window));
        }
    }
    let end = Message::window(window, WM_LBUTTONUP, 0, 0);
    user.post_message(end).unwrap();
    let mut calls = 0;
    user.track_capture(
        Message::window(window, WM_LBUTTONDOWN, MK_LBUTTON, 0), 1, 2,
        |user, message| {
            calls += 1;
            if message.id == WM_LBUTTONUP {
                assert_eq!(user.release_capture(), Some(window));
            }
        },
        |_| -> Result<bool, dcpu32_win_user::Error> { panic!("missing tracking event") },
        |_, _| panic!("unexpected tracking dispatch"),
    ).unwrap();
    assert_eq!(calls, 2);
}

#[inline(never)]
fn verify_class_cursor(
    user: &mut User,
    class: ClassHandle,
    window: WindowHandle,
    cursor: CursorHandle,
) {
    use dcpu32_win_user::GCW_HCURSOR;

    assert_eq!(
        user.set_class_word(window, GCW_HCURSOR, cursor.raw()),
        Ok(0)
    );
    assert_eq!(user.get_class_word(window, GCW_HCURSOR), Ok(cursor.raw()));
    user.set_cursor(None).unwrap();
    let move_pointer = |user: &mut User| {
        user.post_mouse(WM_MOUSEMOVE, Point::new(BACK.left + 20, BACK.top + 25), 0)
            .unwrap();
        let message = user
            .peek_message(
                MessageFilter {
                    window: Some(window),
                    range: Some((WM_MOUSEMOVE, WM_MOUSEMOVE)),
                },
                true,
            )
            .unwrap();
        assert_eq!(message.window, Some(window));
    };
    user.set_capture(window).unwrap();
    move_pointer(user);
    user.post_relative_mouse(Point::new(2, 1), 2, Point::new(1, 1)).unwrap();
    let motion = user.peek_message(MessageFilter {
        window: Some(window), range: Some((WM_MOUSEMOVE, WM_MOUSEMOVE)),
    }, true).unwrap();
    assert_eq!(motion.screen_point, Point::new(BACK.left + 22, BACK.top + 27));
    // One callback reports the left button down/up before the absolute move.
    user.post_mouse_driver_packet(0x8007, Point::new(0x8000, 0x8000), 1, 1, Point::new(0, 0)).unwrap();
    for expected in [WM_LBUTTONDOWN, WM_LBUTTONUP] {
        let edge = user.peek_message(MessageFilter {
            window: Some(window), range: Some((WM_MOUSEMOVE, WM_LBUTTONUP)),
        }, true).unwrap();
        assert_eq!((edge.id, edge.screen_point), (expected, motion.screen_point));
    }
    let absolute = user.peek_message(MessageFilter {
        window: Some(window), range: Some((WM_MOUSEMOVE, WM_MOUSEMOVE)),
    }, true).unwrap();
    assert_eq!(absolute.screen_point, Point::new(WIDTH as i32 / 2, HEIGHT as i32 / 2));
    assert_eq!(user.set_cursor(None), Ok(None));
    assert_eq!(user.release_capture(), Some(window));
    move_pointer(user);
    assert_eq!(user.set_cursor(Some(cursor)), Ok(Some(cursor)));
    assert_eq!(user.set_class_cursor(class, Some(cursor)), Ok(Some(cursor)));
    write_all(1, b"USER class cursor verified\n").unwrap();
}

#[inline(never)]
fn verify_class_background(
    user: &mut User,
    gdi: &mut Gdi<'_>,
    display: DcHandle,
    window: WindowHandle,
) {
    let sample = user.client_to_screen(window, Point::new(1, 1)).unwrap();
    assert_eq!(gdi.get_pixel(display, sample), Ok(ColorRef::BLACK));
    let paint = user.begin_paint_dc(window, gdi, display).unwrap();
    assert!(!paint.erase_background);
    assert_eq!(gdi.get_pixel(display, sample), Ok(ColorRef::WHITE));
    user.end_paint(&paint, gdi).unwrap();
    let area = Rect::new(1, 1, 2, 2);
    let outside = user.client_to_screen(window, Point::new(2, 1)).unwrap();
    gdi.set_pixel(display, sample, ColorRef::BLACK).unwrap();
    gdi.set_pixel(display, outside, ColorRef::BLACK).unwrap();
    user.invalidate_rect(window, Some(area), true).unwrap();
    assert_eq!(user.get_update_rect_with_erase(window, false, gdi, display), Ok(Some(area)));
    assert_eq!(gdi.get_pixel(display, sample), Ok(ColorRef::BLACK));
    assert_eq!(user.get_update_rect_with_erase(window, true, gdi, display), Ok(Some(area)));
    assert_eq!(gdi.get_pixel(display, sample), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(display, outside), Ok(ColorRef::BLACK));
    let paint = user.begin_paint_dc(window, gdi, display).unwrap();
    assert_eq!(paint.rect, area);
    assert!(!paint.erase_background);
    user.end_paint(&paint, gdi).unwrap();
    let color_index = dcpu32_win_user::COLOR_WINDOW;
    let previous_color = user.get_sys_color(color_index);
    user.set_sys_colors(&[(color_index, ColorRef::rgb(64, 64, 64))]).unwrap();
    user.invalidate_rect(window, Some(Rect::new(1, 1, 3, 2)), true).unwrap();
    let paint = user.begin_paint_dc(window, gdi, display).unwrap();
    assert!(!paint.erase_background);
    assert_eq!(gdi.get_pixel(display, sample), Ok(ColorRef::BLACK));
    assert_eq!(gdi.get_pixel(display, outside), Ok(ColorRef::WHITE));
    user.end_paint(&paint, gdi).unwrap();
    user.set_sys_colors(&[(color_index, previous_color)]).unwrap();
    user.invalidate_rect(window, None, true).unwrap();
    write_all(1, b"USER class background verified\n").unwrap();
    write_all(1, b"USER update erase verified\n").unwrap();
}

#[inline(never)]
fn verify_paint_caret(
    user: &mut User,
    gdi: &mut Gdi<'_>,
    display: DcHandle,
    window: WindowHandle,
) {
    let update = Rect::new(1, 1, 2, 2);
    let sample = user.client_to_screen(window, Point::new(1, 1)).unwrap();
    user.create_caret(
        window,
        CaretShape::Solid {
            width: 1,
            height: 1,
        },
        gdi,
    )
    .unwrap();
    user.set_caret_pos(Point::new(1, 1)).unwrap();
    assert!(user.show_caret(Some(window)));
    user.paint(window, gdi, display, |gdi, dc, paint| {
        gdi.pat_blt(dc, paint.rect, Rop3::WHITENESS)
    })
    .unwrap();
    assert_eq!(gdi.get_pixel(display, sample), Ok(ColorRef::BLACK));
    user.invalidate_rect(window, Some(update), true).unwrap();
    assert_eq!(
        user.get_update_rect_with_erase(window, true, gdi, display),
        Ok(Some(update)),
    );
    assert_eq!(gdi.get_pixel(display, sample), Ok(ColorRef::BLACK));
    let paint = user.begin_paint_dc(window, gdi, display).unwrap();
    assert_eq!(gdi.get_pixel(display, sample), Ok(ColorRef::WHITE));
    user.end_paint(&paint, gdi).unwrap();
    assert_eq!(gdi.get_pixel(display, sample), Ok(ColorRef::BLACK));
    assert!(user.destroy_caret());
    user.invalidate_rect(window, None, true).unwrap();
    write_all(1, b"USER paint caret verified\n").unwrap();
}

#[inline(never)]
fn verify_retired_paint(
    user: &mut User,
    gdi: &mut Gdi<'_>,
    display: DcHandle,
    class: ClassHandle,
) {
    let window = user
        .create_window(WindowSpec {
            class,
            parent: None,
            rect: Rect::new(8, 8, 24, 24),
            title: b"",
            visible: true,
        })
        .unwrap();
    let paint = user.begin_paint_dc(window, gdi, display).unwrap();
    let view = paint.dc();
    user.destroy_window(window).unwrap();
    user.end_paint(&paint, gdi).unwrap();
    assert_eq!(gdi.clip_box(view).unwrap().0, dcpu32_gdi::RegionKind::Empty);
    write_all(1, b"USER retired paint verified\n").unwrap();
}

#[inline(never)]
fn verify_window_queries(
    user: &mut User,
    gdi: &mut Gdi<'_>,
    display: DcHandle,
    class: ClassHandle,
    back: WindowHandle,
    front: WindowHandle,
    child: WindowHandle,
) {
    assert_eq!(
        user.find_window(Some(b"panel"), Some(b"controls")),
        Some(front)
    );
    let point = Point::new(CHILD.left + 1, CHILD.top + 1);
    assert_eq!(user.child_window_from_point(back, point), Ok(Some(child)));
    let mut descendants = 0;
    assert_eq!(
        user.enum_child_windows(back, 0x1234_5678, |_, handle, argument| {
            assert_eq!((handle, argument), (child, 0x1234_5678));
            descendants += 1;
            true
        }),
        Ok(true)
    );
    assert_eq!(descendants, 1);
    let popup = user
        .create_popup_window(
            WindowSpec {
                class,
                parent: None,
                rect: Rect::new(8, 8, 24, 24),
                title: b"Query popup",
                visible: true,
            },
            Some(back),
        )
        .unwrap();
    assert!(user.any_popup());
    let mut count = 0;
    assert!(user.enum_windows(0, |_, handle, _| {
        assert_eq!(Some(&handle), [front, back, popup].get(count));
        count += 1;
        true
    }));
    assert_eq!(count, 3);
    assert_eq!(user.find_window(None, None), Some(front));

    use dcpu32_user::ninep::{USER_TOP_LEVEL_PATH, USER_TOP_LEVEL_SNAPSHOT_BYTES};
    use dcpu32_win_user::SessionWindow;
    let front_id = user.session_window(front).unwrap();
    let back_id = user.session_window(back).unwrap();
    let popup_id = user.session_window(popup).unwrap();
    let check_snapshot = |expected: &[(SessionWindow, u32)]| {
        let mut bytes = [0; USER_TOP_LEVEL_SNAPSHOT_BYTES];
        let count = dcpu32_programs::io::input(USER_TOP_LEVEL_PATH, |fd| read(fd, &mut bytes)).unwrap();
        assert_eq!(count, 4 + expected.len() * 16);
        assert_eq!(u32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize, expected.len());
        for record in bytes[4..count].chunks_exact(16) {
            let [pid, id, group, rank]: [u32; 4] = core::array::from_fn(|index| {
                u32::from_le_bytes(record[index * 4..][..4].try_into().unwrap())
            });
            assert_eq!(expected[rank as usize], (SessionWindow { process: pid, id }, group));
        }
    };
    check_snapshot(&[(front_id, 0), (back_id, 0), (popup_id, 2)]);
    assert_eq!(user.window_data(popup), Ok(1));
    assert_eq!(user.close_window(popup), Ok(true));
    assert_eq!(user.window_data(popup), Ok(123));
    check_snapshot(&[(front_id, 0), (back_id, 0), (popup_id, 3)]);
    assert_eq!(user.show_window(popup, true), Ok(false));
    assert_eq!(user.window_data(popup), Ok(1231));
    check_snapshot(&[(front_id, 0), (back_id, 0), (popup_id, 2)]);
    write_all(1, b"USER popup visibility order verified\n").unwrap();
    let active = user.get_active_window();
    user.close_window(back).unwrap();
    assert!(!user.is_window_visible(back));
    assert_eq!(user.window_data(popup), Ok(1231423));
    check_snapshot(&[(front_id, 0), (back_id, 1), (popup_id, 3)]);
    user.open_icon(back).unwrap();
    assert!(user.is_window_visible(back));
    assert_eq!(user.window_data(popup), Ok(123142351));
    check_snapshot(&[(back_id, 0), (front_id, 0), (popup_id, 2)]);
    write_all(1, b"USER owner popup visibility verified\n").unwrap();
    user.set_window_data(popup, 0).unwrap();
    let zoom = Message::window(front, WM_SYSCOMMAND, SC_ZOOM, 0);
    user.dispatch_message_on_display(zoom, gdi, display).unwrap();
    assert!(user.is_fullscreen(front));
    assert_eq!(user.window_data(popup), Ok(623));
    check_snapshot(&[(front_id, 0), (back_id, 0), (popup_id, 3)]);
    user.dispatch_message_on_display(zoom, gdi, display).unwrap();
    assert!(!user.is_fullscreen(front));
    assert_eq!(user.window_data(popup), Ok(62371));
    check_snapshot(&[(front_id, 0), (back_id, 0), (popup_id, 2)]);
    write_all(1, b"USER zoom popup visibility verified\n").unwrap();
    verify_move_window_pixels(user, gdi, display, popup);
    user.destroy_window(popup).unwrap();
    user.set_active_window(active).unwrap();
    assert!(!user.any_popup());
    check_snapshot(&[(front_id, 0), (back_id, 0)]);
    write_all(1, b"USER window queries verified\n").unwrap();
}

#[inline(never)]
fn verify_move_window_pixels(user: &mut User, gdi: &mut Gdi<'_>, display: DcHandle, window: WindowHandle) {
    let original = Point::new(10, 10);
    let destination = Point::new(18, 14);
    gdi.set_pixel(display, original, ColorRef::WHITE).unwrap();
    gdi.set_pixel(display, destination, ColorRef::BLACK).unwrap();
    user.validate_rect(window, None).unwrap();
    let retained = user.get_dc(Some(window), gdi, display).unwrap();
    user.move_window_on_display(window, Rect::new(16, 12, 32, 28), gdi, display).unwrap();
    assert_eq!(user.client_to_screen(window, Point::new(2, 2)), Ok(destination));
    assert_eq!(gdi.get_pixel(display, destination), Ok(ColorRef::WHITE));
    gdi.set_pixel(retained, Point::new(2, 2), ColorRef::BLACK).unwrap();
    assert_eq!(gdi.get_pixel(display, destination), Ok(ColorRef::BLACK));
    assert!(user.release_dc(Some(window), retained, gdi).unwrap());
    assert_eq!(user.get_update_rect(window), Ok(None));
}

#[inline(never)]
fn verify_window_properties(user: &mut User, back: WindowHandle, front: WindowHandle) {
    use PropertyKey::{IntegerAtom, Name};

    user.set_prop(back, Name(b"Panel"), 0x8765_4321).unwrap();
    user.set_prop(back, Name(b"#65578"), 17).unwrap();
    assert_eq!(user.get_prop(back, IntegerAtom(42)), Ok(Some(17)));
    user.set_prop(front, Name(b"panel"), 0).unwrap();
    assert_eq!(user.get_prop(front, Name(b"PANEL")), Ok(Some(0)));
    let mut oem_count = 0;
    assert_eq!(
        user.enum_props_oem(back, |_, _, _, value| {
            oem_count += 1;
            if oem_count == 1 { 0 } else { value as i32 }
        }),
        Ok(17)
    );
    assert_eq!(oem_count, 2);
    let mut count = 0;
    assert_eq!(
        user.enum_props(back, |user, window, name, value| {
            assert_eq!(window, back);
            let expected = [(b"Panel".as_slice(), 0x8765_4321), (b"#42".as_slice(), 17)];
            assert_eq!(expected[count], (name, value));
            count += 1;
            assert_eq!(user.remove_prop(window, Name(name)), Ok(Some(value)));
            value as i32
        }),
        Ok(17)
    );
    assert_eq!(count, 2);
    assert_eq!(user.get_prop(back, IntegerAtom(42)), Ok(None));
    assert_eq!(user.remove_prop(front, Name(b"panel")), Ok(Some(0)));
    use dcpu32_programs::user_files::{
        enum_window_props_compudata, find_window_property_atom, get_clipboard_format_name,
        get_window_prop_atom, register_window_message, remove_window_prop_atom, set_window_prop_atom,
    };
    assert_eq!(find_window_property_atom(b"transientprop"), Ok(None));
    user.set_prop(back, Name(b"TransientProp"), 41).unwrap();
    let transient = find_window_property_atom(b"transientprop").unwrap().unwrap();
    user.set_prop(front, Name(b"TRANSIENTPROP"), 42).unwrap();
    assert_eq!(find_window_property_atom(b"TRANSIENTPROP"), Ok(Some(transient)));
    assert_eq!(remove_window_prop_atom(user, back, transient), Ok(Some(41)));
    assert_eq!(find_window_property_atom(b"TransientProp"), Ok(Some(transient)));
    assert_eq!(get_window_prop_atom(user, front, transient), Ok(Some(42)));
    let mut name = [0; 14];
    assert_eq!(get_clipboard_format_name(transient, &mut name), Ok(13));
    assert_eq!(&name, b"TransientProp\0");
    assert_eq!(remove_window_prop_atom(user, front, transient), Ok(Some(42)));
    user.set_prop(back, Name(b"TRANSIENTPROP"), 43).unwrap();
    let replacement = find_window_property_atom(b"transientprop").unwrap().unwrap();
    assert_ne!(replacement, transient);
    assert_eq!(get_window_prop_atom(user, back, transient), Ok(None));
    assert_eq!(register_window_message(b"transientprop"), Ok(replacement));
    assert_eq!(remove_window_prop_atom(user, back, replacement), Ok(Some(43)));
    assert_eq!(find_window_property_atom(b"TransientProp"), Ok(Some(replacement)));

    user.set_prop(front, Name(b"LastPropertyReference"), 44).unwrap();
    let last = find_window_property_atom(b"LastPropertyReference").unwrap().unwrap();
    assert_eq!(remove_window_prop_atom(user, front, last), Ok(Some(44)));
    assert_eq!(find_window_property_atom(b"LastPropertyReference"), Ok(None));
    assert_eq!(get_window_prop_atom(user, front, last), Ok(None));

    let atom = register_window_message(b"PropertyAtomProbe").unwrap();
    set_window_prop_atom(user, back, atom, 0x8123_4567).unwrap();
    assert_eq!(user.get_prop(back, Name(b"propertyatomprobe")), Ok(Some(0x8123_4567)));
    user.set_prop(back, Name(b"PROPERTYATOMPROBE"), 0).unwrap();
    assert_eq!(get_window_prop_atom(user, back, atom), Ok(Some(0)));
    assert_eq!(remove_window_prop_atom(user, back, atom), Ok(Some(0)));
    assert_eq!(get_window_prop_atom(user, back, atom), Ok(None));
    set_window_prop_atom(user, back, 0xbfff, 23).unwrap();
    assert_eq!(user.get_prop(back, Name(b"#49151")), Ok(Some(23)));
    assert_eq!(remove_window_prop_atom(user, back, 0xbfff), Ok(Some(23)));
    assert_eq!(get_window_prop_atom(user, back, 0xffff), Ok(None));
    assert_eq!(remove_window_prop_atom(user, back, 0xffff), Ok(None));
    assert_eq!(set_window_prop_atom(user, back, 0xffff, 1), Err(dcpu32_win_user::Error::InvalidParameter));
    assert_eq!(get_window_prop_atom(user, back, 0xffff), Ok(None));
    let values = [
        (b"Zero".as_slice(), b"".as_slice(), 0),
        (b"Numeric".as_slice(), b"#49151".as_slice(), 0xbfff),
        (b"Named".as_slice(), b"PropertyAtomProbe".as_slice(), atom),
        (b"Unknown".as_slice(), b"".as_slice(), 0xffff),
        (b"Wide".as_slice(), b"".as_slice(), 0x8123_4567),
    ];
    for &(key, _, value) in &values {
        user.set_prop(back, Name(key), value).unwrap();
    }
    let mut index = 0;
    assert_eq!(
        enum_window_props_compudata(user, back, |user, window, name, value| {
            assert_eq!(window, back);
            let (key, expected_name, expected_value) = values[index];
            assert_eq!((name, value), (expected_name, expected_value));
            assert_eq!(user.remove_prop(window, Name(key)), Ok(Some(value)));
            index += 1;
            value as i32
        }),
        Ok(0x8123_4567_u32 as i32)
    );
    assert_eq!(index, values.len());
    write_all(1, b"USER window properties verified\n").unwrap();
}

#[inline(never)]
fn verify_window_metadata(user: &mut User, cursor: CursorHandle, gdi: &mut Gdi<'_>, dc: DcHandle) {
    use dcpu32_win_user::{ClassLong, GCL_MENUNAME, GCL_WNDPROC, GCW_HINSTANCE, GWW_HINSTANCE, WM_CREATE, WM_DESTROY, WM_NCCREATE, WM_NCDESTROY};

    const CLASS_INSTANCE: u32 = 0xcafe_1234;
    const CLASS_STYLE: u32 = 0x8000_0010 | dcpu32_win_user::CS_OWNDC | dcpu32_win_user::CS_CLASSDC;

    fn base(user: &mut User, message: Message) -> i32 {
        let window = message.window.unwrap();
        if matches!(message.id, WM_NCCREATE | WM_CREATE) {
            let creation = user.window_creation(window).unwrap();
            assert_eq!(user.get_class_word(window, GCW_HINSTANCE), Ok(CLASS_INSTANCE));
            assert_eq!(user.get_class_word(window, dcpu32_win_user::GCW_STYLE), Ok(CLASS_STYLE));
            assert_eq!(user.get_window_word(window, GWW_HINSTANCE), Ok(creation.instance));
            assert_eq!(user.get_window_long(window, GWW_HINSTANCE), Ok(creation.instance));
            assert!(!user.is_window_visible(window));
            if creation.spec.title == b"Denied" {
                assert_eq!(message.id, WM_NCCREATE);
                assert!(creation.menu.is_some());
                assert_eq!(creation.menu, user.get_menu(window).unwrap());
                let expected = dcpu32_win_user::WS_DISABLED | dcpu32_win_user::WS_SYSMENU;
                assert_eq!(creation.style & expected, expected);
                assert!(!user.is_window_enabled(window));
                return 0;
            }
        }
        if matches!(message.id, WM_DESTROY | WM_NCDESTROY)
            && user.get_window_text(window) == Ok(&b"Denied"[..])
        {
            assert_eq!(message.id, WM_NCDESTROY);
            write_all(1, b"USER non-client creation veto verified\n").unwrap();
        }
        if message.id == WM_USER {
            return 0x1234_5678;
        }
        user.def_window_proc(message)
    }

    fn subclass(user: &mut User, message: Message) -> i32 {
        user.call_window_proc(base, message) + i32::from(message.id == WM_USER)
    }

    const MODULE_PATH: &[u8] = b"/tmp/class-menu.ne";

    fn load_class_menu(user: &mut User, instance: u32, id: ResourceId<'_>)
        -> Result<Option<dcpu32_win_user::MenuHandle>, dcpu32_win_user::Error>
    {
        if instance != CLASS_INSTANCE {
            return Ok(None);
        }
        let mut storage = [0; MODULE.len()];
        let resources = load_resources(MODULE_PATH, &mut storage)
            .map_err(|_| dcpu32_win_user::Error::InvalidResource)?;
        user.load_menu(&resources, id)
    }

    let class = user
        .register_class_with_module_menu(
            dcpu32_win_user::ClassSelector::Name(b"Metadata"),
            Class { procedure: base },
            dcpu32_win_user::ClassRegistration {
                background: 1,
                style: CLASS_STYLE,
                instance: CLASS_INSTANCE,
                cursor: Some(cursor),
                class_bytes: 5,
                window_bytes: 8,
                ..Default::default()
            },
            ResourceId::Number(1),
            load_class_menu,
        )
        .unwrap();
    let menu = user.create_menu().unwrap();
    assert_eq!(
        user.create_window_with_menu(WindowSpec {
            class,
            parent: None,
            rect: Rect::new(0, 0, 20, 20),
            title: b"Denied",
            visible: true,
        }, dcpu32_win_user::WS_DISABLED | dcpu32_win_user::WS_SYSMENU, menu),
        Err(dcpu32_win_user::Error::InvalidParameter)
    );
    assert_eq!(user.destroy_menu(menu), Err(dcpu32_win_user::Error::InvalidMenu));
    assert_eq!(user.find_window(Some(b"Metadata"), Some(b"Denied")), None);
    let fd = open_mode(MODULE_PATH, O_WRONLY | O_CREAT | O_EXCL, 0o600).unwrap();
    write_all(fd, MODULE).unwrap();
    close(fd).unwrap();
    let new_window = |user: &mut User, instance| {
        user.create_window_with_instance(WindowSpec {
            class,
            parent: None,
            rect: Rect::new(0, 0, 20, 20),
            title: b"",
            visible: false,
        }, instance)
        .unwrap()
    };
    let first = new_window(user, 0);
    assert_eq!(user.set_class_long(first, dcpu32_win_user::GCL_MENUNAME, 0), Ok(1));
    let plain = new_window(user, 0);
    assert_eq!(user.get_menu(plain), Ok(None));
    user.destroy_window(plain).unwrap();
    assert_eq!(user.set_class_long(first, dcpu32_win_user::GCL_MENUNAME, 1), Ok(0));
    let sibling = new_window(user, 0x8765_4321);
    unlink(MODULE_PATH).unwrap();
    let mut named = [0; MODULE.len()];
    named.copy_from_slice(MODULE);
    // Replace RT_MENU's numeric ID with the fixture's length-prefixed name X.
    named[0xd8..0xda].copy_from_slice(&0x0065_u16.to_le_bytes());
    let fd = open_mode(MODULE_PATH, O_WRONLY | O_CREAT | O_EXCL, 0o600).unwrap();
    write_all(fd, &named).unwrap();
    close(fd).unwrap();
    assert_eq!(
        user.replace_class_menu_name(first, ResourceId::Name(b"X"), &mut []),
        Ok(Some(ResourceId::Number(1)))
    );
    let named_window = new_window(user, 0);
    let named_menu = user.get_menu(named_window).unwrap().unwrap();
    assert_eq!(user.menu_item(named_menu, MenuSelector::Command(1)).unwrap().label, b"Close");
    assert!(matches!(user.get_class_long_value(first, GCL_MENUNAME),
                     Ok(ClassLong::MenuName(Some(ResourceId::Name(b"X"))))));
    assert_eq!(
        user.replace_class_menu_name(first, ResourceId::Number(0), &mut [0]),
        Ok(Some(ResourceId::Name(b"X")))
    );
    assert_eq!(user.get_class_menu_name(sibling), Ok(None));
    assert_eq!(user.get_menu(named_window), Ok(Some(named_menu)));
    user.destroy_window(named_window).unwrap();
    unlink(MODULE_PATH).unwrap();
    let previous_class = user.set_class_procedure(first, subclass).unwrap();
    let future = new_window(user, 0);
    assert_eq!(user.send_message(future, WM_USER, 0, 0), Ok(0x1234_5679));
    assert_eq!(user.send_message(sibling, WM_USER, 0, 0), Ok(0x1234_5678));
    let query = Message::window(future, WM_USER, 0, 0);
    assert_eq!(user.call_window_proc(previous_class, query), 0x1234_5678);
    user.set_class_procedure(first, previous_class).unwrap();
    let parent_index = dcpu32_win_user::GWW_HWNDPARENT;
    let identity = user.session_window(future).unwrap();
    let first_id = user.session_window(first).unwrap();
    let sibling_id = user.session_window(sibling).unwrap();
    let bounds = user.get_window_rect(future).unwrap();
    let probe = b"Reparented metadata window";
    user.set_window_text(future, probe).unwrap();
    let find = dcpu32_programs::user_files::find_session_window;
    let parent = dcpu32_programs::user_files::get_session_parent;
    assert_eq!(find(user, Some(b"Metadata"), Some(probe)), Ok(Some(identity)));
    assert_eq!(user.set_window_word(future, parent_index, first.raw()), Ok(0));
    assert_eq!(parent(user, identity), Ok(Some(first_id)));
    assert_eq!(find(user, Some(b"Metadata"), Some(probe)), Ok(None));
    assert_eq!(user.set_window_word(future, parent_index, sibling.raw()), Ok(first.raw()));
    assert_eq!(parent(user, identity), Ok(Some(sibling_id)));
    assert_eq!(user.get_window_rect(future), Ok(bounds));
    assert_eq!(user.set_window_word(future, parent_index, 0), Ok(sibling.raw()));
    assert_eq!(parent(user, identity), Ok(None));
    assert_eq!(find(user, Some(b"Metadata"), Some(probe)), Ok(Some(identity)));
    user.show_window_mode(future, dcpu32_win_user::ShowWindowMode::Fullscreen).unwrap();
    assert!(user.is_fullscreen(future));
    assert_eq!(user.set_window_word(future, parent_index, first.raw()), Ok(0));
    assert!(!user.is_fullscreen(future));
    assert_eq!(user.get_window_rect(future), Ok(bounds));
    assert_eq!(parent(user, identity), Ok(Some(first_id)));
    user.destroy_window(future).unwrap();
    let edit_spec = WindowSpec {
        class: ClassHandle::EDIT, parent: Some(first), rect: Rect::new(0, 0, 20, 20),
        title: b"", visible: false,
    };
    let old_edit = user.create_window(edit_spec).unwrap();
    let old_edit_cursor = user.set_class_word(old_edit, dcpu32_win_user::GCW_HCURSOR, cursor.raw()).unwrap();
    let old_edit_window_bytes = user.set_class_word(old_edit, dcpu32_win_user::GCW_CBWNDEXTRA, 8).unwrap();
    let old_edit_class_bytes = user.set_class_word(old_edit, dcpu32_win_user::GCW_CBCLSEXTRA, 8).unwrap();
    assert_eq!(user.set_class_word(old_edit, 4, 0x8765_4321), Ok(0));
    let old_edit_proc = user.set_class_procedure(old_edit, |user, message| {
        if message.id == WM_USER { 0x1234_5679 } else { user.def_window_proc(message) }
    }).unwrap();
    assert_eq!(user.set_class_long(old_edit, dcpu32_win_user::GCL_MENUNAME, u32::MAX), Ok(0));
    let new_edit = user.create_window(edit_spec).unwrap();
    assert_eq!(user.get_class_word(new_edit, dcpu32_win_user::GCW_HCURSOR), Ok(cursor.raw()));
    assert_eq!(user.get_class_word(new_edit, 4), Ok(0x8765_4321));
    assert_eq!(user.set_window_long(new_edit, 4, 1), Ok(0));
    assert_eq!(user.set_window_long(old_edit, 4, 1), Err(dcpu32_win_user::Error::InvalidParameter));
    assert_eq!(user.get_class_long(new_edit, dcpu32_win_user::GCL_MENUNAME), Ok(u32::MAX));
    let query = |window| Message::window(window, WM_USER, 0, 0);
    let Ok(ClassLong::Procedure(selected)) = user.get_class_long_value(old_edit, GCL_WNDPROC) else {
        panic!("expected the current EDIT class procedure");
    };
    assert_eq!(user.call_window_proc(selected, query(old_edit)), 0x1234_5679);
    assert_eq!(user.dispatch_message_on_display(query(new_edit), gdi, dc), Ok(0x1234_5679));
    assert_ne!(user.dispatch_message_on_display(query(old_edit), gdi, dc), Ok(0x1234_5679));
    user.set_class_procedure(old_edit, old_edit_proc).unwrap();
    assert_eq!(user.set_class_word(old_edit, dcpu32_win_user::GCW_HCURSOR, old_edit_cursor), Ok(cursor.raw()));
    assert_eq!(user.set_class_word(old_edit, dcpu32_win_user::GCW_CBWNDEXTRA, old_edit_window_bytes), Ok(8));
    assert_eq!(user.set_class_word(old_edit, dcpu32_win_user::GCW_CBCLSEXTRA, old_edit_class_bytes), Ok(8));
    assert_eq!(user.set_class_long(old_edit, dcpu32_win_user::GCL_MENUNAME, 0), Ok(u32::MAX));
    user.destroy_window(old_edit).unwrap();
    user.destroy_window(new_edit).unwrap();
    let styles = dcpu32_win_user::WS_CLIPCHILDREN | dcpu32_win_user::WS_SYSMENU | 0xd008;
    let styled = user.create_window_with_styles(WindowSpec {
        class, parent: None, rect: Rect::new(0, 0, 32, 24), title: b"", visible: false,
    }, styles).unwrap();
    assert_eq!(user.get_window_long(styled, dcpu32_win_user::GWL_STYLE), Ok(styles));
    let changed = (styles ^ dcpu32_win_user::WS_CLIPCHILDREN ^ 0x5010) | dcpu32_win_user::WS_DISABLED;
    assert_eq!(user.set_window_long(styled, dcpu32_win_user::GWL_STYLE, changed), Ok(styles));
    assert_eq!(user.get_window_long(styled, dcpu32_win_user::GWL_STYLE), Ok(changed));
    let identity = user.session_window(styled).unwrap();
    assert_eq!(dcpu32_programs::user_files::is_session_window_enabled(user, identity), Ok(false));
    user.destroy_window(styled).unwrap();
    assert_eq!(user.set_class_word(first, dcpu32_win_user::GCW_STYLE, dcpu32_win_user::CS_OWNDC), Ok(CLASS_STYLE));
    assert_eq!(user.get_class_word(sibling, dcpu32_win_user::GCW_STYLE), Ok(dcpu32_win_user::CS_OWNDC));
    assert_eq!(user.get_class_word(first, dcpu32_win_user::GCW_HBRBACKGROUND), Ok(1));
    let original_menu = user.get_menu(first).unwrap().unwrap();
    let restored_menu = user.get_menu(sibling).unwrap().unwrap();
    assert_ne!(original_menu, restored_menu);
    assert_eq!(user.menu_item(restored_menu, MenuSelector::Command(1)).unwrap().label, b"Close");
    user.set_class_menu_resource(class, None).unwrap();
    assert_eq!(user.get_class_word(first, dcpu32_win_user::GCW_HCURSOR), Ok(cursor.raw()));
    assert_eq!(user.set_class_word(first, GCW_HINSTANCE, 0x1234_5678), Ok(CLASS_INSTANCE));
    assert_eq!(user.get_class_word(sibling, GCW_HINSTANCE), Ok(0x1234_5678));
    assert_eq!(user.set_window_long(sibling, GWW_HINSTANCE, 1), Ok(0x8765_4321));
    let style = user.get_window_long(sibling, dcpu32_win_user::GWL_STYLE).unwrap();
    let changed = style ^ dcpu32_win_user::WS_GROUP;
    assert_eq!(user.set_window_word(sibling, dcpu32_win_user::GWL_STYLE, changed), Ok(style));
    assert_eq!(user.get_window_long(sibling, dcpu32_win_user::GWL_STYLE), Ok(changed));
    user.set_window_long(sibling, dcpu32_win_user::GWL_STYLE, style).unwrap();
    assert_eq!(user.get_window_word(first, GWW_HINSTANCE), Ok(0));
    assert_eq!(user.set_class_long(first, 1, 0xf876_4321), Ok(0));
    assert!(matches!(user.get_class_long_value(sibling, 1), Ok(ClassLong::Scalar(0xf876_4321))));
    assert_eq!(user.set_window_word(sibling, 4, 0x8765_4321), Ok(0));
    assert_eq!(user.get_window_long(first, 4), Ok(0));
    assert_eq!(user.get_window_long(sibling, 4), Ok(0x8765_4321));
    let previous = user.set_window_long_value(
        first, dcpu32_win_user::GWL_WNDPROC, dcpu32_win_user::WindowLong::Procedure(subclass),
    ).unwrap();
    let dcpu32_win_user::WindowLong::Procedure(selected) =
        user.get_window_long_value(first, dcpu32_win_user::GWL_WNDPROC).unwrap()
    else { panic!("GWL_WNDPROC must return a procedure") };
    assert_eq!(user.call_window_proc(selected, Message::window(first, WM_USER, 0, 0)), 0x1234_5679);
    assert_eq!(user.send_message(first, WM_USER, 0, 0), Ok(0x1234_5679));
    assert_eq!(user.send_message(sibling, WM_USER, 0, 0), Ok(0x1234_5678));
    user.set_window_long_value(first, dcpu32_win_user::GWL_WNDPROC, previous).unwrap();
    assert_eq!(user.send_message(first, WM_USER, 0, 0), Ok(0x1234_5678));
    user.destroy_window(first).unwrap();
    user.destroy_window(sibling).unwrap();
    write_all(1, b"USER window metadata verified\n").unwrap();
}

#[inline(never)]
fn verify_control_brush(user: &mut User, gdi: &mut Gdi<'_>, dc: DcHandle) {
    let saved = gdi.save_dc(dc).unwrap();
    let class = user
        .register_class(
            b"ControlColor",
            Class {
                procedure: |user, message| {
                    if message.id == WM_CTLCOLOR {
                        let source = message.source_window.unwrap();
                        assert_eq!(user.get_parent(source), Ok(message.window));
                        assert_eq!(message.lparam, ControlColor::Edit as i32);
                        user.set_control_colors(
                            source,
                            message.wparam,
                            ColorRef::WHITE,
                            ColorRef::BLACK,
                        )
                        .unwrap();
                        return BrushHandle::BLACK.raw() as i32;
                    }
                    user.def_window_proc(message)
                },
            },
        )
        .unwrap();
    let parent = user
        .create_window(WindowSpec {
            class,
            parent: None,
            rect: Rect::new(620, 50, 700, 100),
            title: b"",
            visible: true,
        })
        .unwrap();
    let edit = user
        .create_edit(EditSpec {
            parent,
            rect: Rect::new(2, 2, 62, 27),
            text: b"A",
            visible: true,
            id: 1,
        })
        .unwrap();
    assert_eq!(
        user.get_control_brush(edit, ControlColor::Edit, gdi, dc),
        Ok(Some(BrushHandle::BLACK))
    );
    user.paint(edit, gdi, dc, |_, _, _| unreachable!()).unwrap();
    assert_eq!(gdi.get_pixel(dc, Point::new(650, 60)), Ok(ColorRef::BLACK));
    let mut ink = false;
    for y in 54..68 {
        for x in 624..632 {
            ink |= gdi.get_pixel(dc, Point::new(x, y)).unwrap() == ColorRef::WHITE;
        }
    }
    assert!(ink);
    let edit_dc = user.get_dc(Some(edit), gdi, dc).unwrap();
    gdi.fill_solid_rect(edit_dc, Rect::new(0, 0, 60, 25), ColorRef::WHITE)
        .unwrap();
    user.fill_window(
        Some(parent),
        edit,
        gdi,
        edit_dc,
        PaintBrush::Control(ControlColor::Edit),
    )
    .unwrap();
    assert_eq!(gdi.get_pixel(edit_dc, Point::new(25, 8)), Ok(ColorRef::BLACK));
    user.paint_rect(
        parent,
        edit,
        gdi,
        edit_dc,
        Rect::new(25, 8, 26, 9),
        PaintBrush::Brush(BrushHandle::WHITE),
    )
    .unwrap();
    assert_eq!(gdi.get_pixel(dc, Point::new(647, 60)), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(edit_dc, Point::new(26, 8)), Ok(ColorRef::BLACK));
    assert!(user.release_dc(Some(edit), edit_dc, gdi).unwrap());
    verify_update_regions(user, parent, edit, gdi, dc);
    user.destroy_window(edit).unwrap();
    let edit = user.create_window_with_styles(WindowSpec {
        class: ClassHandle::EDIT,
        parent: Some(parent),
        rect: Rect::new(2, 2, 62, 27),
        title: b"AAAA",
        visible: true,
    }, dcpu32_win_user::WS_HSCROLL).unwrap();
    user.paint(edit, gdi, dc, |_, _, _| unreachable!()).unwrap();
    let cell = gdi.text_metrics(dc).unwrap().average_width as i32;
    let destination = Point::new(662, 57);
    assert_eq!(gdi.get_pixel(dc, destination), Ok(ColorRef::BLACK));
    gdi.set_pixel(dc, Point::new(destination.x + cell, destination.y), ColorRef::WHITE).unwrap();
    let arrow = Point::new(677, 74);
    refresh_user_clock(user).unwrap();
    user.set_cursor_pos(arrow).unwrap();
    user.post_mouse(WM_LBUTTONDOWN, arrow, 1).unwrap();
    let filter = MessageFilter::from_oem_bounds(Some(edit), WM_NCLBUTTONDOWN, WM_NCLBUTTONDOWN);
    let press = user.peek_message(filter, true).unwrap();
    assert_eq!(press.wparam, dcpu32_win_user::HTHSCROLL as u32);
    user.dispatch_message_on_display(press, gdi, dc).unwrap();
    assert_eq!(user.get_capture(), Some(edit));
    assert_eq!(gdi.get_pixel(dc, destination), Ok(ColorRef::WHITE));
    user.paint(edit, gdi, dc, |_, _, _| unreachable!()).unwrap();
    gdi.set_pixel(dc, destination, ColorRef::BLACK).unwrap();
    gdi.set_pixel(dc, Point::new(destination.x + cell, destination.y), ColorRef::WHITE).unwrap();
    write_all(1, b"USER EDIT repeat waiting\n").unwrap();
    poll(&mut [], 250).unwrap();
    refresh_user_clock(user).unwrap();
    let filter = MessageFilter::from_oem_bounds(Some(edit), WM_SYSTIMER, WM_SYSTIMER);
    let repeat = user.peek_message(filter, true).unwrap();
    assert_eq!(repeat.wparam, 0xfffe);
    assert_eq!(user.get_message_pos(), arrow);
    assert_eq!(user.dispatch_message_on_display(repeat, gdi, dc), Ok(0));
    assert_eq!(gdi.get_pixel(dc, destination), Ok(ColorRef::WHITE));
    user.post_mouse(WM_LBUTTONUP, arrow, 0).unwrap();
    let filter = MessageFilter::from_oem_bounds(Some(edit), WM_LBUTTONUP, WM_LBUTTONUP);
    let release = user.peek_message(filter, true).unwrap();
    user.dispatch_message_on_display(release, gdi, dc).unwrap();
    assert_eq!(user.get_capture(), None);
    verify_edit_scroll_keys(user, gdi, dc, edit);
    user.destroy_window(parent).unwrap();
    gdi.restore_dc(dc, saved).unwrap();
    write_all(1, b"USER control brush verified\n").unwrap();
    write_all(1, b"USER window fill verified\n").unwrap();
}

#[inline(never)]
fn verify_edit_scroll_keys(user: &mut User, gdi: &mut Gdi<'_>, dc: DcHandle, edit: WindowHandle) {
    user.set_window_text(edit, b"AAAAAA").unwrap();
    let focus = user.get_focus();
    user.set_focus(Some(edit)).unwrap();
    user.post_key(0x27, true).unwrap();
    user.post_key(0x27, true).unwrap();
    user.post_key(0x23, true).unwrap();
    let scroll = Message::window(edit, dcpu32_win_user::WM_HSCROLL, WM_USER + 6, 1);
    assert_eq!(user.dispatch_message_on_display(scroll, gdi, dc), Ok(0x10001));
    assert_eq!(user.get_edit_selection(edit), Ok((1, 1)));
    let percent = Message::window(edit, dcpu32_win_user::WM_HSCROLL, WM_USER + 14, 0);
    assert_eq!(user.dispatch_message_on_display(percent, gdi, dc), Ok(0x10028));
    let keys = MessageFilter::from_oem_bounds(Some(edit), WM_KEYDOWN, WM_KEYUP);
    let next = user.peek_message(keys, true).unwrap();
    assert_eq!((next.id, next.wparam), (WM_KEYDOWN, 0x23));
    for key in [0x27, 0x23] {
        user.post_key(key, false).unwrap();
        let next = user.peek_message(keys, true).unwrap();
        assert_eq!((next.id, next.wparam), (WM_KEYUP, key));
    }
    verify_edit_device_repeat(user, edit);
    user.set_focus(focus).unwrap();
}

#[inline(never)]
fn verify_edit_device_repeat(user: &mut User, edit: WindowHandle) {
    use dcpu32_user::ninep::USER_KEYBOARD_PATH;
    use dcpu32_win_user::WM_HSCROLL;

    // Import records from earlier mouse probes before staging the two key samples.
    SessionKeyboardSource::open_combined(user).unwrap().receive(user).unwrap();
    user.set_window_text(edit, b"AAAAAA").unwrap();
    let keys = MessageFilter::from_oem_bounds(Some(edit), WM_KEYDOWN, WM_KEYUP);
    user.post_key(0x27, true).unwrap();
    assert_eq!(user.peek_message(keys, true).unwrap().id, WM_KEYDOWN);
    let keyboard = open(USER_KEYBOARD_PATH, O_WRONLY).unwrap();
    let mut sample = [0; 12];
    sample[..4].copy_from_slice(&0x27u32.to_le_bytes());
    for scan in [0x4du32, 0xcd] {
        sample[4..8].copy_from_slice(&scan.to_le_bytes());
        write_all(keyboard, &sample).unwrap();
    }
    close(keyboard).unwrap();
    assert_eq!(user.send_message(edit, WM_HSCROLL, WM_USER + 6, 1), Ok(0x10001));
    assert_eq!(user.send_message(edit, WM_HSCROLL, WM_USER + 14, 0), Ok(0x10028));
    assert_eq!(user.get_edit_selection(edit), Ok((1, 1)));
    let release = user.peek_message(keys, true).unwrap();
    assert_eq!((release.id, release.wparam), (WM_KEYUP, 0x27));
}

#[inline(never)]
fn verify_menu_item_state(user: &mut User, menu: dcpu32_win_user::MenuHandle) {
    use dcpu32_win_user::{MenuAvailability, MF_BYPOSITION, MF_CHECKED, MF_DISABLED, MF_GRAYED};
    let unavailable = MF_GRAYED | MF_DISABLED;
    let mask = unavailable | MF_CHECKED;
    let old = user.menu_item_state(menu, 1, mask, mask).unwrap();
    assert_eq!(user.menu_item_state(menu, 1, MF_BYPOSITION, mask), Ok(mask));
    assert_eq!(user.menu_item_state(menu, 1, old, mask), Ok(0));
    let missing = MenuSelector::Position(0x1_0001);
    let mut output = [0xaa; 4];
    assert_eq!(user.get_menu_string(menu, missing, &mut output), Ok(0));
    assert_eq!(output, [0xaa; 4]);
    assert_eq!(user.check_menu_item(menu, missing, true), Ok(false));
    assert_eq!(user.enable_menu_item(menu, missing, MenuAvailability::Disabled), Ok(MenuAvailability::Enabled));
    write_all(1, b"USER menu item state verified\n").unwrap();
}

#[inline(never)]
fn verify_bitmap_menu(user: &mut User, gdi: &mut Gdi<'static>, dc: DcHandle, window: WindowHandle) {
    use dcpu32_win_user::{MenuAvailability, MenuBitmap, MenuChange, MenuItem, MenuItemKind};
    let storage = unsafe { &mut *core::ptr::addr_of_mut!(MENU_BITMAP_BITS) };
    let handle = gdi.create_packed_bitmap(2, 2, 1, 1, storage).unwrap();
    let bitmap = MenuBitmap::new(gdi, handle).unwrap();
    let menu = user.create_menu().unwrap();
    let bitmap_item = MenuItem {
        kind: MenuItemKind::BitmapCommand(0x1_0001, bitmap),
        label: b"",
        availability: MenuAvailability::Enabled,
        checked: false,
    };
    user.change_menu(menu, MenuChange::Append(bitmap_item)).unwrap();
    assert!(user.set_menu_oem(window, Some(menu), gdi, dc));
    let bar = user.menu_bar_bounds(window).unwrap();
    assert_eq!(bar.bottom - bar.top, 3);
    let point = Point::new(bar.left + 16, bar.top);
    assert_eq!(gdi.get_pixel(dc, point), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(dc, Point::new(point.x + 1, point.y)), Ok(ColorRef::BLACK));
    let text_item = MenuItem { kind: MenuItemKind::Command(33), label: b"AAA\tShortcut", ..bitmap_item };
    user.change_menu(menu, MenuChange::Append(text_item)).unwrap();
    let added_cell = Point::new(bar.left + 18, bar.top + 1);
    assert_eq!(user.menu_bar_item_at(window, added_cell), Ok(None));
    let view = user.get_dc(Some(window), gdi, dc).unwrap();
    let old_origin = gdi.dc_origin(view).unwrap();
    assert!(user.draw_menu_bar_oem(window, gdi, dc));
    assert_eq!(user.menu_bar_item_at(window, added_cell), Ok(Some(1)));
    let metrics = gdi.text_metrics(dc).unwrap();
    let text_height = (metrics.height + metrics.external_leading) as i32;
    assert_eq!(user.menu_bar_bounds(window).unwrap().bottom, bar.top + text_height.max(2) + 1);
    assert_ne!(gdi.dc_origin(view), Ok(old_origin));
    assert_eq!(gdi.dc_origin(view), Ok(user.client_to_screen(window, Point::default()).unwrap()));
    assert!(user.release_dc(Some(window), view, gdi).unwrap());
    let text_end = bar.left + 18 + gdi.text_extent(dc, b"AAA").unwrap().x + 16;
    assert_eq!(user.menu_bar_item_at(window, Point::new(text_end - 1, bar.top + 1)), Ok(Some(1)));
    assert_eq!(user.menu_bar_item_at(window, Point::new(text_end, bar.top + 1)), Ok(None));
    user.change_menu(menu, MenuChange::Delete(MenuSelector::Position(1))).unwrap();
    let item = MenuSelector::Position(0);
    user.enable_menu_item(menu, item, MenuAvailability::Grayed).unwrap();
    user.draw_menu_bar(window, gdi, dc).unwrap();
    for y in 0..2 {
        for x in 0..2 {
            assert_eq!(gdi.get_pixel(dc, Point::new(point.x + x, point.y + y)), Ok(ColorRef::WHITE));
        }
    }
    user.enable_menu_item(menu, item, MenuAvailability::Enabled).unwrap();
    let busy_dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(busy_dc, handle).unwrap();
    user.draw_menu_bar(window, gdi, dc).unwrap();
    assert_eq!(gdi.get_pixel(dc, Point::new(point.x + 1, point.y)), Ok(ColorRef::WHITE));
    gdi.delete_dc(busy_dc).unwrap();
    user.enable_menu_item(menu, item, MenuAvailability::GrayedAndDisabled).unwrap();
    user.draw_menu_bar(window, gdi, dc).unwrap();
    assert_eq!(gdi.get_pixel(dc, Point::new(point.x + 1, point.y)), Ok(ColorRef::BLACK));
    user.enable_menu_item(menu, item, MenuAvailability::Enabled).unwrap();
    user.draw_menu_bar(window, gdi, dc).unwrap();
    user.hilite_menu_item_on_display(window, menu, item, true, gdi, dc).unwrap();
    assert_eq!(gdi.get_pixel(dc, point), Ok(ColorRef::BLACK));
    user.hilite_menu_item_on_display(window, menu, item, true, gdi, dc).unwrap();
    assert_eq!(gdi.get_pixel(dc, point), Ok(ColorRef::BLACK));
    user.change_menu(menu, MenuChange::Replace(MenuSelector::Position(0x1_0001), bitmap_item)).unwrap();
    user.draw_menu_bar(window, gdi, dc).unwrap();
    assert_eq!(gdi.get_pixel(dc, point), Ok(ColorRef::BLACK));
    let detached = user.create_menu().unwrap();
    user.change_menu(detached, MenuChange::Append(bitmap_item)).unwrap();
    for (highlight, color) in [(true, ColorRef::WHITE), (false, ColorRef::BLACK)] {
        assert_eq!(user.hilite_menu_item_on_display(window, detached, item, highlight, gdi, dc), Ok(highlight));
        assert_eq!(gdi.get_pixel(dc, point), Ok(color));
    }
    assert_eq!(user.get_menu(window), Ok(Some(menu)));
    user.destroy_menu(detached).unwrap();

    let child = user.create_menu().unwrap();
    let nested = user.create_menu().unwrap();
    let popup_item = |submenu| MenuItem { kind: MenuItemKind::Popup(submenu), label: b"More", ..bitmap_item };
    user.change_menu(menu, MenuChange::Append(popup_item(child))).unwrap();
    let duplicate = MenuSelector::Command(0x1_0001);
    user.change_menu(child, MenuChange::Append(bitmap_item)).unwrap();
    assert_eq!(user.hilite_menu_item(window, menu, duplicate, true), Ok(true));
    user.change_menu(child, MenuChange::Append(popup_item(nested))).unwrap();
    user.change_menu(nested, MenuChange::Append(bitmap_item)).unwrap();
    assert_eq!(user.hilite_menu_item(window, menu, duplicate, true), Err(dcpu32_win_user::Error::InvalidParameter));
    let stale_dc = gdi.create_compatible_dc().unwrap();
    gdi.delete_dc(stale_dc).unwrap();
    assert!(user.set_menu_oem(window, None, gdi, stale_dc));
    assert_eq!(user.get_menu(window), Ok(None));
    assert!(user.set_menu_oem(window, Some(menu), gdi, dc));
    assert!(user.set_menu_oem(window, None, gdi, dc));
    user.destroy_menu(menu).unwrap();
    assert_eq!(gdi.delete_packed_bitmap(handle).unwrap(), [0x80, 0, 0x40, 0]);

    let wide = user.create_menu().unwrap();
    let label = [b'W'; 60];
    user.change_menu(wide, MenuChange::Append(MenuItem {
        kind: MenuItemKind::Command(33), label: &label, ..bitmap_item
    })).unwrap();
    assert!(user.set_menu_oem(window, Some(wide), gdi, dc));
    let bar = user.menu_bar_bounds(window).unwrap();
    assert!(gdi.text_extent(dc, &label).unwrap().x > bar.right - bar.left);
    let edge = Point::new(bar.right - 1, bar.top);
    let inside = Point::new(edge.x - 1, edge.y);
    gdi.fill_solid_rect(dc, Rect::new(inside.x, edge.y, bar.right, edge.y + 1), ColorRef::WHITE).unwrap();
    assert_eq!(user.hilite_menu_item_on_display(window, wide, item, true, gdi, dc), Ok(true));
    assert_eq!(gdi.get_pixel(dc, inside), Ok(ColorRef::BLACK));
    assert_eq!(gdi.get_pixel(dc, edge), Ok(ColorRef::WHITE));
    assert!(user.set_menu_oem(window, None, gdi, dc));
    user.destroy_menu(wide).unwrap();
    write_all(1, b"USER bitmap menu verified\n").unwrap();
}

#[inline(never)]
fn verify_popup_checkmark(user: &mut User, gdi: &mut Gdi<'_>, dc: DcHandle) {
    use dcpu32_programs::user_files::get_session_capture;
    use dcpu32_win_user::{MenuAvailability, MenuBreak, MenuChange, MenuItem, MenuItemKind, CS_HREDRAW, CS_VREDRAW, GCW_STYLE, HTMENU};
    let class = user.register_class_with_style(b"MenuProbe", Class { procedure: |user, message| {
        let window = message.window.unwrap();
        match message.id {
            dcpu32_win_user::WM_ACTIVATEAPP => {
                let other = message.lparam as u32;
                assert_eq!(message.wparam, u32::from(other == 0xaaaa_aaaa));
                user.set_window_data(window, other).unwrap();
            }
            dcpu32_win_user::WM_NCCALCSIZE => {
                assert_eq!((message.wparam, message.lparam), (0, 0));
                assert_eq!(user.non_client_calc_rect(window), user.get_window_rect(window));
                user.def_window_proc(message);
                let mut client = user.non_client_calc_rect(window).unwrap();
                client.left += 2;
                user.set_non_client_calc_rect(window, client).unwrap();
            }
            dcpu32_win_user::WM_NCPAINT => {
                assert_eq!((message.wparam, message.lparam), (0, 0));
                user.set_non_client_paint(window, |_, _, gdi, dc, _| {
                    gdi.fill_solid_rect(dc, Rect::new(1, 2, 2, 3), ColorRef::BLACK)
                }).unwrap();
                return user.def_window_proc(message);
            }
            dcpu32_win_user::WM_MOVE => {
                assert_eq!(message.client_point, user.client_to_screen(window, Point::new(0, 0)).unwrap());
                user.set_window_data(window, user.window_data(window).unwrap() + 1).unwrap();
            }
            WM_SIZE => {
                let rect = user.get_client_rect(window).unwrap();
                assert_eq!(message.client_point, Point::new(rect.right, rect.bottom));
                assert_eq!(user.window_data(window).unwrap() % 3, 1);
                user.set_window_data(window, user.window_data(window).unwrap() + 2).unwrap();
            }
            _ => return user.def_window_proc(message),
        }
        0
    }}, CS_HREDRAW).unwrap();
    let window = user.create_window(WindowSpec {
        class,
        parent: None,
        rect: Rect::new(FRONT.left, FRONT.top, FRONT.left + 132, FRONT.bottom),
        title: b"",
        visible: true,
    }).unwrap();
    let owner = user.session_window(window).unwrap().process;
    let original_data = user.window_data(window).unwrap();
    for (old, new, other) in [(0xaaaa_aaaa, owner, 0xaaaa_aaaa), (owner, 0xbbbb_bbbb, 0xbbbb_bbbb)] {
        assert!(user.notify_app_activation(window, old, new).unwrap());
        assert_eq!(user.window_data(window), Ok(other));
    }
    user.set_window_data(window, original_data).unwrap();
    let root = user.create_menu().unwrap();
    let popup = user.create_menu().unwrap();
    let neighbor = user.create_menu().unwrap();
    for (menu, kind, label, break_before) in [
        (root, MenuItemKind::Popup(neighbor), &b"Extra"[..], MenuBreak::None),
        (root, MenuItemKind::Popup(popup), &b"Menu"[..], MenuBreak::Plain),
        (root, MenuItemKind::Command(44), &b"D"[..], MenuBreak::None),
        (neighbor, MenuItemKind::Command(10), &b"Extra"[..], MenuBreak::None),
        (popup, MenuItemKind::Command(42), &b"Option"[..], MenuBreak::None),
        (popup, MenuItemKind::Command(43), &b"Again"[..], MenuBreak::Divider),
    ] {
        user.change_menu_with_break(menu, MenuChange::Append(MenuItem {
            kind,
            label,
            availability: MenuAvailability::Enabled,
            checked: false,
        }), break_before).unwrap();
    }
    user.set_menu(window, Some(root)).unwrap();
    assert_eq!(user.window_data(window), Ok(3));
    use dcpu32_win_user::{MF_BYPOSITION, MF_MENUBREAK};
    assert_eq!(user.menu_item_state(root, 1, MF_BYPOSITION, MF_MENUBREAK), Ok(MF_MENUBREAK));
    assert_eq!(user.menu_bar_bounds(window).unwrap().bottom - FRONT.top, 36);
    assert_eq!(user.window_data(window), Ok(3));
    let preserved = Point::new(32, 30);
    user.paint(window, gdi, dc, |gdi, dc, _| {
        gdi.set_pixel(dc, preserved, ColorRef::WHITE).map(|_| ())
    }).unwrap();
    let old = user.client_to_screen(window, preserved).unwrap();
    let destination = Point::new(old.x, old.y - 18);
    gdi.set_pixel(dc, destination, ColorRef::BLACK).unwrap();
    user.draw_menu_bar(window, gdi, dc).unwrap();
    assert_eq!(user.client_to_screen(window, preserved), Ok(destination));
    assert_eq!(gdi.get_pixel(dc, destination), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(dc, Point::new(FRONT.left + 1, FRONT.top + 2)), Ok(ColorRef::BLACK));
    assert_eq!(user.menu_bar_bounds(window).unwrap().bottom - FRONT.top, 18);
    assert_eq!(user.window_data(window), Ok(6));
    assert_eq!(user.menu_item_state(root, 1, MF_BYPOSITION | MF_MENUBREAK, MF_MENUBREAK), Ok(0));
    assert_eq!(user.set_class_word(window, GCW_STYLE, CS_HREDRAW | CS_VREDRAW), Ok(CS_HREDRAW));
    user.validate_rect(window, None).unwrap();
    gdi.set_pixel(dc, old, ColorRef::BLACK).unwrap();
    user.draw_menu_bar(window, gdi, dc).unwrap();
    assert_eq!(user.client_to_screen(window, preserved), Ok(old));
    assert_eq!(gdi.get_pixel(dc, old), Ok(ColorRef::BLACK));
    assert_eq!(user.get_update_rect(window), user.get_client_rect(window).map(Some));
    assert_eq!(user.window_data(window), Ok(9));
    let bar = user.menu_bar_bounds(window).unwrap();
    assert_eq!(bar.bottom - bar.top, 36);
    assert_eq!(user.client_to_screen(window, Point::new(0, 0)).unwrap(), Point::new(FRONT.left + 2, bar.bottom));
    let mut activate = Message::window(window, WM_NCLBUTTONDOWN, HTMENU as u32, 0);
    activate.screen_point = Point::new(bar.left + 5, bar.top + 23);
    user.dispatch_message(activate).unwrap();
    let tracked = user.get_capture().unwrap();
    assert_eq!(user.get_class_name(WindowHandle::DESKTOP), Ok(&b"#32769"[..]));
    assert_eq!(user.get_class_word(WindowHandle::DESKTOP, GCW_STYLE), Ok(0x000b));
    assert_eq!(user.get_class_word(tracked, GCW_STYLE), Ok(0x0080));
    for system_window in [WindowHandle::DESKTOP, tracked] {
        assert_eq!(user.get_class_long(system_window, dcpu32_win_user::GCL_MENUNAME), Ok(0));
        assert_eq!(user.get_class_long(system_window, GCW_STYLE), user.get_class_word(system_window, GCW_STYLE));
        assert_eq!(user.get_class_word(system_window, dcpu32_win_user::GCW_CBCLSEXTRA), Ok(0));
        assert_eq!(user.get_class_word(system_window, dcpu32_win_user::GCW_CBWNDEXTRA), Ok(0));
        assert_eq!(user.get_window_word(system_window, 0), Err(dcpu32_win_user::Error::InvalidParameter));
    }
    let menu_class = dcpu32_win_user::ClassSelector::IntegerAtom(0x8000);
    let identity = user.session_window(tracked).unwrap();
    assert_eq!(dcpu32_programs::user_files::find_session_window_by_class(user, Some(menu_class), None), Ok(Some(identity)));
    let bounds = user.get_window_rect(tracked).unwrap();
    assert_eq!(bounds.top, bar.bottom);
    assert_eq!(bounds.right - bounds.left, 141);
    let tip = Point::new(bounds.left + 75 + 12, bounds.top + 1);
    let divider = Point::new(bounds.left + 74, bounds.top + 6);
    let command = MenuSelector::Command(43);
    assert_eq!(user.check_menu_item(root, command, true), Ok(false));
    assert_eq!(user.dispatch_message_on_display(Message::window(tracked, WM_PAINT, 0, 0), gdi, dc), Ok(0));
    assert_eq!(user.get_update_rect(tracked), Ok(None));
    assert_eq!(gdi.get_pixel(dc, tip), Ok(ColorRef::BLACK));
    assert_eq!(gdi.get_pixel(dc, divider), Ok(ColorRef::BLACK));
    for enabled in [true, true, false] {
        assert_eq!(user.hilite_menu_item_on_display(tracked, popup, command, enabled, gdi, dc), Ok(enabled));
        assert_eq!(gdi.get_pixel(dc, tip), Ok(if enabled { ColorRef::WHITE } else { ColorRef::BLACK }));
        assert_eq!(gdi.get_pixel(dc, divider), Ok(ColorRef::BLACK));
    }
    assert_eq!(user.check_menu_item(root, command, false), Ok(true));
    user.change_menu(popup, MenuChange::Append(MenuItem {
        kind: MenuItemKind::Command(0x1_0153),
        label: b"Shown after layout",
        availability: MenuAvailability::Enabled,
        checked: false,
    })).unwrap();
    assert_eq!(user.get_capture(), Some(tracked));
    assert_eq!(get_session_capture(), Ok(Some(identity)));
    assert_eq!(user.get_window_rect(tracked), Ok(bounds));
    user.paint(tracked, gdi, dc, |_, _, _| unreachable!()).unwrap();
    assert_eq!(gdi.get_pixel(dc, tip), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(dc, divider), Ok(ColorRef::BLACK));
    user.change_menu(popup, MenuChange::Delete(MenuSelector::Command(0x1_0153))).unwrap();
    let mut motion = Message::window(tracked, WM_MOUSEMOVE, 0, 0);
    motion.screen_point = Point::new(bar.left + 5, bar.top + 5);
    user.dispatch_message(motion).unwrap();
    let switched = user.get_capture().unwrap();
    assert_ne!(switched, tracked);
    assert!(!user.is_window(tracked));
    assert_eq!(get_session_capture(), Ok(Some(user.session_window(switched).unwrap())));
    user.dispatch_message(Message::window(switched, WM_KEYDOWN, 0x27, 0)).unwrap();
    let revisited = user.get_capture().unwrap();
    assert_ne!(revisited, switched);
    assert!(!user.is_window(switched));
    assert_eq!(get_session_capture(), Ok(Some(user.session_window(revisited).unwrap())));
    user.dispatch_message(Message::window(revisited, WM_KEYDOWN, 0x27, 0)).unwrap();
    assert!(!user.is_window(revisited));
    assert_eq!(user.get_capture(), Some(window));
    assert_eq!(get_session_capture(), Ok(Some(user.session_window(window).unwrap())));
    user.dispatch_message(Message::window(window, dcpu32_win_user::WM_SYSKEYDOWN, 0x12, 0)).unwrap();
    assert_eq!(user.get_capture(), Some(window));
    user.dispatch_message(Message::window(window, dcpu32_win_user::WM_SYSKEYUP, 0x12, 1 << 29)).unwrap();
    assert!(user.is_window(window));
    assert_eq!(get_session_capture(), Ok(None));
    user.set_window_procedure_on_display(window, Some(User::def_window_proc_on_display)).unwrap();
    user.dispatch_message_on_display(activate, gdi, dc).unwrap();
    let tracked = user.get_capture().unwrap();
    let measured = user.get_window_rect(tracked).unwrap();
    let metrics = gdi.text_metrics(dc).unwrap();
    assert_eq!(measured.bottom - measured.top, (metrics.height + metrics.external_leading) as i32 + 1);
    let captions = gdi.text_extent(dc, b"OptionAgain").unwrap().x;
    assert_eq!(measured.right - measured.left, captions + 65);
    assert_eq!(get_session_capture(), Ok(Some(user.session_window(tracked).unwrap())));
    user.paint(tracked, gdi, dc, |_, _, _| unreachable!()).unwrap();
    user.dispatch_message(Message::window(tracked, WM_KEYDOWN, 0x03, 0)).unwrap();
    assert_eq!(get_session_capture(), Ok(None));
    assert!(!user.is_window(tracked));
    user.destroy_window(window).unwrap();
    write_all(1, b"USER popup checkmark verified\n").unwrap();
}

#[inline(never)]
fn verify_session_system_menu(user: &mut User, class: ClassHandle) {
    use dcpu32_programs::user_files::{session_layout_counts, system_menu_session};
    use dcpu32_user::{ninep::{USER_TOP_LEVEL_PATH, USER_TOP_LEVEL_TILE, USER_TOP_LEVEL_TILE_ORIGINS}, pipe};
    use dcpu32_win_user::{MenuAvailability, MenuChange, MenuHandle, MenuItem, MenuItemKind, MF_CHECKED, MF_HILITE, MF_MENUBARBREAK};

    let session = system_menu_session();
    let close_slot = 4;
    let original_items = (session.read_items)().unwrap();
    let original_label = original_items[close_slot].label(close_slot);
    let changed_label = b"Close application and return to the desktop";
    let updated_label = b"Leave the application";
    let original_flags = (session.read_flags)().unwrap()[close_slot];
    let display_flags = MF_HILITE | MF_MENUBARBREAK;
    let changed_flags = (original_flags ^ MF_CHECKED) | display_flags;
    let original = session_layout_counts(user).unwrap();
    let (ready, announce) = pipe().unwrap();
    let (wait, resume) = pipe().unwrap();
    let child = fork().unwrap();
    if child == 0 {
        close(ready).unwrap();
        close(resume).unwrap();
        register_session_test_window();
        let id = register_session_test_window();
        let fd = open(USER_TOP_LEVEL_PATH, dcpu32_user::O_WRONLY).unwrap();
        let mut record = [0; 20];
        record[..4].copy_from_slice(&(USER_TOP_LEVEL_TILE_ORIGINS | 1).to_le_bytes());
        record[4..8].copy_from_slice(&id);
        record[8..12].copy_from_slice(&USER_TOP_LEVEL_TILE.to_le_bytes());
        assert_eq!(dcpu32_user::write(fd, &record), Ok(record.len()));
        close(fd).unwrap();
        assert_eq!((session.replace_item)(close_slot, original_flags, changed_flags, changed_label), Ok(true));
        assert_eq!((session.replace_flags)(close_slot, original_flags, original_flags), Ok(false));
        write_all(announce, b"r").unwrap();
        assert_eq!(read(wait, &mut [0]), Ok(1));
        let current = (session.read_flags)().unwrap()[close_slot];
        assert_eq!((session.replace_item)(close_slot, current, current, updated_label), Ok(true));
        write_all(announce, b"r").unwrap();
        close(announce).unwrap();
        assert_eq!(read(wait, &mut [0]), Ok(1));
        dcpu32_user::exit(0);
    }
    close(announce).unwrap();
    close(wait).unwrap();
    assert_eq!(read(ready, &mut [0]), Ok(1));
    assert_eq!(session_layout_counts(user), Ok((original.0 + 1, original.1 + 1)));
    let window = user.create_window(WindowSpec {
        class, parent: None, rect: Rect::new(0, 0, 120, 80), title: b"", visible: true,
    }).unwrap();
    user.set_window_procedure(window, |user, message| {
        if message.id == WM_INITMENUPOPUP {
            user.set_window_data(message.window.unwrap(), message.wparam).unwrap();
        }
        user.def_window_proc(message)
    }).unwrap();
    user.set_system_menu_enabled(window, true).unwrap();
    user.send_message(window, WM_SYSCOMMAND, SC_MOUSEMENU, 0).unwrap();
    let captured = user.get_capture().unwrap();
    let split = user.get_window_rect(captured).unwrap();
    let shared = MenuHandle::from_raw(user.window_data(window).unwrap());
    let close_command = MenuSelector::Command(SC_CLOSE);
    let mut caption = [0; 96];
    let length = user.get_menu_string(shared, close_command, &mut caption).unwrap() as usize;
    assert_eq!(&caption[..length], changed_label);
    assert_eq!(user.menu_item(shared, close_command).unwrap().label, changed_label);
    write_all(resume, b"u").unwrap();
    assert_eq!(read(ready, &mut [0]), Ok(1));
    close(ready).unwrap();
    let length = user.get_menu_string(shared, close_command, &mut caption).unwrap() as usize;
    assert_eq!(&caption[..length], updated_label);
    assert_eq!(user.get_window_rect(captured), Ok(split));
    assert_eq!(user.menu_item(shared, close_command).unwrap().checked, changed_flags & MF_CHECKED != 0);
    let private = user.get_system_menu(window, false).unwrap().unwrap();
    assert!(!user.menu_item(private, close_command).unwrap().checked);
    assert_eq!(user.menu_item(private, close_command).unwrap().label, b"Close");
    assert_eq!(
        user.check_menu_item(shared, close_command, original_flags & MF_CHECKED != 0),
        Ok(changed_flags & MF_CHECKED != 0),
    );
    assert_eq!(
        user.menu_item_state(private, SC_CLOSE, 0, display_flags),
        Ok(0),
    );
    assert_eq!(
        user.menu_item_state(shared, SC_CLOSE, original_flags, display_flags),
        Ok(display_flags),
    );
    user.change_menu(shared, MenuChange::Replace(close_command, MenuItem {
        kind: MenuItemKind::Command(SC_CLOSE),
        label: original_label,
        availability: MenuAvailability::Enabled,
        checked: original_flags & MF_CHECKED != 0,
    })).unwrap();
    assert_eq!((session.read_items)().unwrap()[close_slot].label(close_slot), original_label);
    assert_eq!(user.get_capture(), Some(captured));
    assert_eq!(user.get_window_rect(captured), Ok(split));
    assert!(user.end_menu());
    assert_eq!(user.get_system_menu(window, true), Ok(None));
    user.send_message(window, WM_SYSCOMMAND, SC_MOUSEMENU, 0).unwrap();
    let joined = user.get_window_rect(user.get_capture().unwrap()).unwrap();
    assert!(joined.bottom - joined.top > split.bottom - split.top);
    assert!(joined.right - joined.left < split.right - split.left);
    assert!(user.end_menu());
    user.destroy_window(window).unwrap();
    write_all(resume, b"q").unwrap();
    close(resume).unwrap();
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    assert_eq!(session_layout_counts(user), Ok(original));
    assert_eq!(
        (session.read_flags)().unwrap()[close_slot] & (display_flags | MF_CHECKED),
        original_flags & (display_flags | MF_CHECKED),
    );
}

#[inline(never)]
fn verify_update_regions(
    user: &mut User, parent: WindowHandle, child: WindowHandle, gdi: &mut Gdi<'_>, dc: DcHandle,
) {
    user.validate_rect(parent, None).unwrap();
    user.validate_rect(child, None).unwrap();
    let rect = Rect::new(0, 0, 8, 8);
    user.invalidate_rect_oem(Some(parent), Some(rect), false, gdi, dc).unwrap();
    assert_eq!(user.get_update_rect(parent), Ok(Some(rect)));
    assert_eq!(user.get_update_rect(child), Ok(Some(Rect::new(0, 0, 6, 6))));
    let region = Region::rectangle(Rect::new(2, 2, 8, 4));
    user.validate_rgn_oem(parent, Some(&region)).unwrap();
    assert_eq!(user.get_update_rect(child), Ok(Some(Rect::new(0, 2, 6, 6))));
    user.invalidate_rgn_oem(parent, Some(&region), true).unwrap();
    assert_eq!(user.get_update_rect(child), Ok(Some(Rect::new(0, 0, 6, 6))));
    assert_eq!(region.bounds(), Rect::new(2, 2, 8, 4));
    user.validate_rect_oem(Some(parent), Some(region.bounds()), gdi, dc).unwrap();
    assert_eq!(user.get_update_rect(child), Ok(Some(Rect::new(0, 2, 6, 6))));
    write_all(1, b"USER update regions verified\n").unwrap();
}

#[inline(never)]
fn verify_child_modal_session_input(user: &mut User, class: ClassHandle) {
    let parent = user.create_popup_window(WindowSpec {
        class,
        parent: None,
        rect: Rect::new(20, 40, 220, 220),
        title: b"",
        visible: true,
    }, None).unwrap();
    let parent_identity = user.session_window(parent).unwrap();
    assert_eq!(user.set_sys_modal_window(Some(parent)), Ok(None));
    let mut module = [0; DIALOG_MODULE.len()];
    module.copy_from_slice(DIALOG_MODULE);
    // Keep absolute alignment and place the child at its parent's client origin.
    module[0x93] = 0x50;
    module[0x95..0x99].fill(0);
    let resources = Resources::parse(&module).unwrap();
    let input = SessionKeyboardSource::open_combined(user).unwrap();
    let mut tab_requested = false;
    let mut click_requested = false;
    let result = user.dialog_box::<dcpu32_win_user::Error>(
        &resources, ResourceId::Number(9),
        DialogSpec {
            owner: Some(parent), units: DialogUnits::new(4, 8).unwrap(),
            procedure: Some(|user, message| {
                if message.id == WM_COMMAND && message.wparam == IDOK {
                    let dialog = message.window.unwrap();
                    assert_eq!(message.source_window, user.get_dlg_item(dialog, IDOK).unwrap());
                    user.end_dialog(dialog, 93).unwrap();
                    return 1;
                }
                i32::from(message.id == WM_INITDIALOG)
            }),
        },
        |user| {
            let dialog = user.children(parent).next().unwrap();
            assert_eq!(dcpu32_programs::user_files::get_session_system_modal(),
                Ok(Some(user.session_window(dialog)?)));
            let focus = user.get_focus().unwrap();
            let session_focus = dcpu32_programs::user_files::get_session_focus().unwrap();
            assert_eq!(session_focus, Some(user.session_window(focus)?));
            assert!(!user.is_window_enabled(parent));
            if !tab_requested {
                assert_eq!(Some(focus), user.get_dlg_item(dialog, 0x1234)?);
                tab_requested = true;
                write_all(1, b"USER child modal keyboard waiting\n").unwrap();
            } else if Some(focus) == user.get_dlg_item(dialog, IDOK)? && !click_requested {
                let button = user.get_window_rect(focus)?;
                assert!(button.contains(Point::new(26, 73)));
                click_requested = true;
                write_all(1, b"USER child modal pointer waiting\n").unwrap();
            }
            assert_eq!(poll(&mut [PollFd::new(input.fd(), POLLIN)], -1), Ok(1));
            input.receive_one(user)?;
            Ok(true)
        },
        |user, message| {
            if message.id == WM_PAINT {
                return user.validate_rect(message.window.unwrap(), None);
            }
            user.dispatch_message(message).map(|_| ())
        },
    ).unwrap();
    assert!(tab_requested && click_requested);
    assert_eq!(result, Some(93));
    assert!(user.is_window_enabled(parent));
    assert_eq!(user.children(parent).count(), 0);
    assert_eq!(dcpu32_programs::user_files::get_session_system_modal(), Ok(Some(parent_identity)));
    user.destroy_window(parent).unwrap();
    assert_eq!(dcpu32_programs::user_files::get_session_system_modal(), Ok(None));
    write_all(1, b"USER child modal session input verified\n").unwrap();
}

#[inline(never)]
fn verify_custom_dialog_text(
    user: &mut User,
    resources: &Resources<'_>,
    application: &Resources<'_>,
    gdi: &mut Gdi<'_>,
    display: DcHandle,
) {
    const INIT: [u8; 3] = [0xfe, 0, 0x84];
    let class = user
        .register_class(
            b"TextProbe",
            Class {
                procedure: |user, message| {
                    use dcpu32_win_user::{WM_CREATE, WM_NCCREATE, WS_DISABLED, WS_GROUP, WS_TABSTOP};
                    if matches!(message.id, WM_NCCREATE | WM_CREATE) {
                        let window = message.window.unwrap();
                        let creation = user.window_creation(window).unwrap();
                        if let Some(parent) = creation.spec.parent {
                            let menu = user.get_menu(parent).unwrap().unwrap();
                            assert_eq!(user.menu_item(menu, MenuSelector::Position(0)).unwrap().label, b"Actions");
                            let expected = WS_DISABLED | WS_GROUP | WS_TABSTOP;
                            assert_eq!(creation.style & expected, expected);
                            assert_eq!(creation.control_id, Some(0x1234));
                            assert_eq!(creation.creation_data, &INIT);
                            assert!(!user.is_window_enabled(window));
                        }
                    }
                    user.def_window_proc(message)
                },
            },
        )
        .unwrap();
    user.set_class_text_handlers(
        class,
        WindowTextHandlers {
            read: Some(|user, window| {
                let text = user.default_window_text(window)?;
                Ok(text.strip_prefix(b"#").unwrap_or(text))
            }),
            write: Some(|user, window, text| {
                if text != b"41" {
                    return Err(dcpu32_win_user::Error::InvalidParameter);
                }
                user.set_default_window_text(window, b"#42")
            }),
        },
    )
    .unwrap();
    let window = user.create_window(WindowSpec {
        class,
        parent: None,
        rect: Rect::new(0, 0, 24, 24),
        title: b"#Caption",
        visible: false,
    }).unwrap();
    assert_eq!(user.find_window(Some(b"textprobe"), Some(b"CAPTION")), Some(window));
    assert_eq!(user.find_window(None, Some(b"#Caption")), None);
    user.set_window_text(window, b"41").unwrap();
    assert_eq!(user.find_window(Some(b"textprobe"), Some(b"42")), Some(window));
    assert_eq!(user.find_window(Some(b"textprobe"), Some(b"Caption")), None);
    use dcpu32_win_user::OemLeadBytes;
    assert!(!user.sys_has_kanji());
    assert!(!user.is_two_byte_char_prefix(0x81));
    user.set_oem_lead_bytes(OemLeadBytes::new([0x90, 0x9f], [0x81, 0x83]));
    assert!(user.sys_has_kanji());
    assert!(user.is_two_byte_char_prefix(0x81));
    assert!(user.is_two_byte_char_prefix(0x84));
    user.set_default_window_text(window, b"#\x81A").unwrap();
    assert_eq!(user.find_window(Some(b"textprobe"), Some(b"\x81A")), Some(window));
    assert_eq!(user.find_window(Some(b"textprobe"), Some(b"\x81a")), None);
    user.set_oem_lead_bytes(OemLeadBytes::SINGLE_BYTE);
    let text = [b'A'; dcpu32_win_user::MAX_EDIT_BYTES];
    let edit = user.create_edit(EditSpec {
        parent: window,
        rect: Rect::new(0, 0, 16, 16),
        visible: false,
        text: &text,
        id: 17,
    }).unwrap();
    assert_eq!(user.get_window_text(edit), Ok(&text[..]));
    user.set_window_procedure(edit, |user, message| {
        if message.id == dcpu32_win_user::WM_NCDESTROY {
            let edit = message.window.unwrap();
            assert_eq!(user.get_window_text(edit), Ok(&[b'A'; dcpu32_win_user::MAX_EDIT_BYTES][..]));
            write_all(1, b"USER built-in control lifecycle verified\n").unwrap();
        }
        user.def_window_proc(message)
    }).unwrap();
    user.destroy_window(window).unwrap();
    let template = resources
        .find(ResourceId::Number(5), ResourceId::Number(9))
        .unwrap()
        .unwrap();
    // Replace the first EDIT class byte in this fixture with a NE class name.
    let edit_class = 0x38;
    assert_eq!(template[edit_class], 0x81);
    let name = b"TextProbe\0";
    let suffix = edit_class + name.len();
    let size = template.len() + name.len() - 1;
    let mut named = [0; DIALOG_MODULE.len() + 16];
    named[..edit_class].copy_from_slice(&template[..edit_class]);
    let style_bytes = &mut named[edit_class - 4..edit_class];
    let styles = u32::from_le_bytes(style_bytes.try_into().unwrap());
    let styles = styles | dcpu32_win_user::WS_DISABLED | dcpu32_win_user::WS_GROUP;
    style_bytes.copy_from_slice(&styles.to_le_bytes());
    named[edit_class..suffix].copy_from_slice(name);
    named[suffix..size].copy_from_slice(&template[edit_class + 1..]);
    assert_eq!(&named[suffix..suffix + 2], &[0, 0]);
    let data = suffix + 2;
    named.copy_within(data..size, data + INIT.len());
    named[data - 1] = INIT.len() as u8;
    named[data..data + INIT.len()].copy_from_slice(&INIT);
    let size = size + INIT.len();
    assert_eq!(named[13], 0);
    named.copy_within(14..size, 16);
    named[13..16].copy_from_slice(&[0xff, 1, 0]);
    let dialog = user
        .create_dialog_from_template(
            application,
            DialogTemplate::parse(&named[..size + 2]).unwrap(),
            DialogSpec {
                owner: None,
                units: DialogUnits::new(8, 14).unwrap(),
                procedure: Some(|user, msg| {
                    if msg.id == WM_CTLCOLOR {
                        assert_eq!(msg.lparam, ControlColor::Dialog as i32);
                        user.set_window_data(msg.window.unwrap(), msg.wparam).unwrap();
                        user.set_dialog_message_result(msg.window.unwrap(), BrushHandle::WHITE.raw() as i32).unwrap();
                        return 1;
                    }
                    if msg.id == WM_COMMAND && msg.wparam == IDCANCEL {
                        user.set_window_long(msg.window.unwrap(), dcpu32_win_user::DWL_USER, IDCANCEL).unwrap();
                        user.set_window_long(msg.window.unwrap(), dcpu32_win_user::DWL_MSGRESULT, 0x2345_6789).unwrap();
                        return 1;
                    }
                    if msg.id == WM_MOUSEMOVE {
                        user.set_dialog_message_result(msg.window.unwrap(), 718).unwrap();
                        return 1;
                    }
                    0
                }),
            },
        )
        .unwrap();
    let dc = user.get_dc(Some(dialog), gdi, display).unwrap();
    let erase = Message::window(dialog, dcpu32_win_user::WM_ERASEBKGND, dc.raw(), 0);
    assert_eq!(user.dispatch_message_on_display(erase, gdi, display), Ok(1));
    assert_eq!(user.window_data(dialog), Ok(dc.raw()));
    assert!(user.release_dc(Some(dialog), dc, gdi).unwrap());
    assert_ne!(user.send_message(dialog, WM_MOUSEMOVE, 0, 0), Ok(718));
    let previous_capture = user.set_capture(dialog).unwrap();
    assert_eq!(user.send_message(dialog, WM_MOUSEMOVE, 0, 0), Ok(718));
    user.release_capture();
    if let Some(previous) = previous_capture {
        user.set_capture(previous).unwrap();
    }
    let child = user.get_dlg_item(dialog, 0x1234).unwrap().unwrap();
    assert_eq!(user.get_class_name(child), Ok(&b"TextProbe"[..]));
    user.set_dlg_item_int(dialog, 0x1234, 41, false).unwrap();
    assert_eq!(user.get_dlg_item_int(dialog, 0x1234, false), Ok((42, true)));
    assert_eq!(user.get_window_text_length(child), Ok(2));
    let mut text = [0; 3];
    assert_eq!(user.get_dlg_item_text(dialog, 0x1234, &mut text), Ok(2));
    assert_eq!(&text, b"42\0");
    let okay = user.get_dlg_item(dialog, IDOK).unwrap();
    assert!(okay.is_some());
    user.set_focus(okay).unwrap();
    user.set_active_window(None).unwrap();
    user.set_focus(None).unwrap();
    user.set_active_window(Some(dialog)).unwrap();
    assert_eq!(user.get_focus(), okay);
    assert_eq!(user.send_message(dialog, WM_CLOSE, 0, 0), Ok(0x2345_6789));
    assert_eq!(user.window_data(dialog), Ok(IDCANCEL));
    user.destroy_window(dialog).unwrap();
    let size = size + 2;
    assert_eq!(named[16], 0);
    named.copy_within(17..size, 16 + name.len());
    named[16..16 + name.len()].copy_from_slice(name);
    let named_dialog = user.create_dialog_from_template(
        application,
        DialogTemplate::parse(&named[..size + name.len() - 1]).unwrap(),
        DialogSpec { owner: None, units: DialogUnits::new(8, 14).unwrap(), procedure: None },
    ).unwrap();
    assert_eq!(user.get_class_name(named_dialog), Ok(&b"TextProbe"[..]));
    user.destroy_window(named_dialog).unwrap();
    write_all(1, b"USER custom dialog text verified\n").unwrap();
}

#[inline(never)]
fn verify_rect_drawing(user: &mut User, gdi: &mut Gdi<'_>, display: DcHandle) {
    let dc = user.get_dc(None, gdi, display).unwrap();
    let area = Rect::new(660, 10, 672, 22);
    let corner = Point::new(660, 10);
    let inside = Point::new(662, 12);
    gdi.select_brush(dc, BrushHandle::NULL).unwrap();
    fill_rect(gdi, dc, area, BrushHandle::WHITE).unwrap();
    frame_rect(gdi, dc, area, BrushHandle::BLACK).unwrap();
    assert_eq!(gdi.get_pixel(dc, corner), Ok(ColorRef::BLACK));
    assert_eq!(gdi.get_pixel(dc, inside), Ok(ColorRef::WHITE));
    invert_rect(gdi, dc, area).unwrap();
    assert_eq!(gdi.get_pixel(dc, corner), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(dc, inside), Ok(ColorRef::BLACK));
    assert_eq!(
        gdi.select_brush(dc, BrushHandle::WHITE),
        Ok(BrushHandle::NULL)
    );
    gdi.save_dc(dc).unwrap();
    gdi.select_brush(dc, BrushHandle::BLACK).unwrap();
    gdi.save_dc(dc).unwrap();
    gdi.select_brush(dc, BrushHandle::NULL).unwrap();
    gdi.restore_dc(dc, 0).unwrap();
    assert_eq!(gdi.select_brush(dc, BrushHandle::BLACK), Ok(BrushHandle::WHITE));
    gdi.restore_dc(dc, 0).unwrap();
    assert!(user.release_dc(None, dc, gdi).unwrap());
    assert_eq!(user.get_dc(None, gdi, display), Ok(dc));
    assert!(user.release_dc_by_handle(dc, gdi).unwrap());
    write_all(1, b"USER rectangle drawing verified\n").unwrap();
}

#[inline(never)]
fn verify_gray_string(user: &mut User, gdi: &mut Gdi<'static>, display: DcHandle) {
    let workspace = unsafe { &mut *core::ptr::addr_of_mut!(GRAY_STRING_SCRATCH) };
    let mut scratch = Some(workspace.as_mut_slice());
    let dc = user.get_dc(None, gdi, display).unwrap();
    let origin = Point::new(670, 310);
    gdi.fill_solid_rect(dc, Rect::new(670, 310, 674, 313), ColorRef::BLACK)
        .unwrap();
    let mut output = |gdi: &mut Gdi<'static>, memory: DcHandle, _: &[u8], _| {
        gdi.fill_solid_rect(memory, Rect::new(0, 0, 3, 2), ColorRef::BLACK)?;
        user.blit_brush_mask(gdi, dc, Rect::new(670, 312, 674, 313), memory,
            Point::default(), Some(BrushHandle::WHITE), false)?;
        Ok(true)
    };
    assert!(user
        .gray_string(
            gdi,
            display,
            dc,
            GrayString {
                data: &[],
                count: 1,
                origin,
                size: Point::new(4, 2),
                brush: Some(BrushHandle::WHITE),
            },
            Some(&mut output),
            &mut scratch,
        )
        .unwrap());
    for (y, row) in [[true, false, true, false], [false, true, false, false]]
        .into_iter()
        .enumerate()
    {
        for (x, expected) in row.into_iter().enumerate() {
            assert_eq!(
                gdi.get_pixel(dc, Point::new(origin.x + x as i32, origin.y + y as i32))
                    .unwrap()
                    == ColorRef::WHITE,
                expected,
            );
        }
    }
    assert_eq!(
        gdi.get_pixel(dc, Point::new(origin.x, origin.y + 2)),
        Ok(ColorRef::BLACK),
    );
    assert_eq!(gdi.get_pixel(dc, Point::new(origin.x + 3, origin.y + 2)), Ok(ColorRef::WHITE));
    assert_eq!(scratch.unwrap().len(), 4);
    assert!(user.release_dc(None, dc, gdi).unwrap());
    write_all(1, b"USER gray string verified\n").unwrap();
}

fn verify_system_colors(
    user: &mut User,
    gdi: &mut Gdi<'_>,
    dc: DcHandle,
    window: WindowHandle,
) {
    use dcpu32_win_user::COLOR_WINDOWFRAME;
    let sample = Point::new(FRONT.right - 2, FRONT.top + 2);
    let original = user.get_sys_color(COLOR_MENU);
    let original_frame = user.get_sys_color(COLOR_WINDOWFRAME);
    assert_eq!(original, ColorRef::WHITE);
    user.set_sys_colors(&[
        (COLOR_MENU, ColorRef::rgb(64, 64, 64)),
        (COLOR_WINDOWFRAME, ColorRef::rgb(192, 192, 192)),
        (COLOR_BACKGROUND, ColorRef::WHITE),
    ])
    .unwrap();
    user.paint(WindowHandle::DESKTOP, gdi, dc, |_, _, _| Ok(()))
        .unwrap();
    assert_eq!(gdi.get_pixel(dc, Point::new(1, 1)), Ok(ColorRef::WHITE));
    user.draw_menu_bar(window, gdi, dc).unwrap();
    let bar = user.menu_bar_bounds(window).unwrap();
    for (y, rows) in [
        (bar.top, [0x88, 0x22]), (bar.top + 1, [0x88, 0x22]), (bar.bottom - 1, [0xdd, 0x77]),
    ] {
        for x in bar.right - 8..bar.right {
            let expected = if rows[y as usize & 1] & (0x80 >> (x & 7)) != 0 {
                ColorRef::WHITE
            } else {
                ColorRef::BLACK
            };
            assert_eq!(gdi.get_pixel(dc, Point::new(x, y)), Ok(expected));
        }
    }
    user.set_sys_colors(&[
        (COLOR_MENU, original),
        (COLOR_WINDOWFRAME, original_frame),
        (COLOR_BACKGROUND, ColorRef::BLACK),
    ]).unwrap();
    user.draw_menu_bar(window, gdi, dc).unwrap();
    assert_eq!(gdi.get_pixel(dc, sample), Ok(ColorRef::WHITE));
    write_all(1, b"USER system colors verified\n").unwrap();
}

#[inline(never)]
fn verify_system_metrics(user: &mut User, window: WindowHandle) {
    use dcpu32_win_user::{SM_CYFULLSCREEN, SM_DEBUG};

    assert_eq!(user.get_system_metrics(SM_CXSCREEN), WIDTH as u32);
    assert_eq!(user.get_system_metrics(SM_CYSCREEN), HEIGHT as u32);
    assert_eq!(user.get_system_metrics(SM_CYFULLSCREEN), HEIGHT as u32 - 16);
    assert_eq!(user.get_system_metrics(SM_DEBUG), 1);
    assert_eq!(user.get_system_metrics(SM_FULLSCREEN), 0x21);
    let bar = user.menu_bar_bounds(window).unwrap();
    assert_eq!(
        user.get_system_metrics(SM_CYMENU),
        (bar.bottom - bar.top) as u32
    );
    let origin = user.client_to_screen(window, Point::new(0, 0)).unwrap();
    let client = user.get_client_rect(window).unwrap();
    let mut adjusted = Rect::new(
        origin.x,
        origin.y,
        origin.x + client.right,
        origin.y + client.bottom,
    );
    user.adjust_window_rect(&mut adjusted, 0, true).unwrap();
    assert_eq!(adjusted, user.get_window_rect(window).unwrap());
    let mut adjusted = Rect::new(-70_000, 90_000, -69_960, 90_030);
    user.adjust_window_rect(&mut adjusted, WS_CAPTION, true)
        .unwrap();
    assert_eq!(adjusted, Rect::new(-70_001, 89_966, -69_959, 90_031));
    write_all(1, b"USER window rectangle verified\n").unwrap();
    assert_eq!(user.get_system_metrics(SM_MOUSEPRESENT), 1);
    assert!(!user.swap_mouse_button(true));
    assert_eq!(user.get_system_metrics(SM_SWAPBUTTON), 1);
    user.post_mouse(
        WM_RBUTTONDOWN,
        user.client_to_screen(window, Point::new(1, 1)).unwrap(),
        MK_RBUTTON,
    )
    .unwrap();
    let filter = MessageFilter {
        window: Some(window),
        range: Some((WM_LBUTTONDOWN, WM_LBUTTONDOWN)),
    };
    assert_eq!(user.peek_message(filter, true).unwrap().wparam, MK_LBUTTON);
    assert!(user.swap_mouse_button(false));
    assert_eq!(user.get_system_metrics(SM_SWAPBUTTON), 0);
    write_all(1, b"USER system metrics verified\n").unwrap();
}

#[inline(never)]
fn verify_window_frame(
    user: &mut User,
    gdi: &mut Gdi<'_>,
    dc: DcHandle,
    class: ClassHandle,
    bitmap: BitmapHandle,
    frame: &mut [u8; HGC_FRAME_BYTES],
) {
    let client = Rect::new(624, 50, 680, 75);
    let mut bounds = client;
    user.adjust_window_rect(&mut bounds, WS_CAPTION, false)
        .unwrap();
    let window = user
        .create_window_with_frame(
            WindowSpec {
                class,
                parent: None,
                rect: bounds,
                title: b"Frame",
                visible: true,
            },
            WS_CAPTION | WS_SIZEBOX,
        )
        .unwrap();
    assert_eq!(
        user.client_to_screen(window, Point::default()),
        Ok(Point::new(624, 50))
    );
    assert_eq!(user.get_window_rect(window), Ok(bounds));
    assert_eq!(user.get_client_rect(window), Ok(Rect::new(0, 0, 56, 25)));
    gdi.pat_blt(dc, bounds, Rop3::WHITENESS).unwrap();
    user.paint(window, gdi, dc, |gdi, dc, _| {
        gdi.pat_blt(dc, Rect::new(-4, -16, 60, 26), Rop3::WHITENESS)
    })
    .unwrap();
    assert_eq!(
        gdi.get_pixel(dc, Point::new(bounds.left, bounds.top)),
        Ok(ColorRef::BLACK)
    );
    assert_eq!(
        gdi.get_pixel(dc, Point::new(client.left, client.top)),
        Ok(ColorRef::WHITE)
    );
    assert_eq!(
        gdi.get_pixel(dc, Point::new(client.right, client.bottom)),
        Ok(ColorRef::BLACK)
    );
    let caption = Point::new(bounds.left + 3, bounds.top + 3);
    let caption_pixels: [Point; 8] =
        core::array::from_fn(|offset| Point::new(caption.x + offset as i32, caption.y));
    let before = caption_pixels.map(|point| gdi.get_pixel(dc, point).unwrap());
    let active = user.get_active_window();
    let focus = user.get_focus();
    assert_eq!(user.flash_window(window, true), Ok(false));
    user.paint(window, gdi, dc, |_, _, _| unreachable!()).unwrap();
    assert!(caption_pixels.into_iter().zip(before).any(|(point, color)| {
        color == ColorRef::WHITE && gdi.get_pixel(dc, point) == Ok(ColorRef::BLACK)
    }));
    assert_eq!(user.flash_window(window, false), Ok(true));
    user.paint(window, gdi, dc, |_, _, _| unreachable!()).unwrap();
    assert_eq!(caption_pixels.map(|point| gdi.get_pixel(dc, point).unwrap()), before);
    assert_eq!(user.get_active_window(), active);
    assert_eq!(user.get_focus(), focus);
    user.post_mouse(WM_MOUSEMOVE, caption, 0).unwrap();
    let mouse = user
        .peek_message(
            MessageFilter {
                window: Some(window),
                range: Some((WM_NCMOUSEMOVE, WM_NCMOUSEMOVE)),
            },
            true,
        )
        .unwrap();
    assert_eq!(
        (mouse.wparam, mouse.screen_point),
        (HTCAPTION as u32, caption)
    );
    user.set_capture(window).unwrap();
    user.post_mouse(WM_MOUSEMOVE, caption, 0).unwrap();
    let mouse = user
        .peek_message(
            MessageFilter {
                window: Some(window),
                range: Some((WM_MOUSEMOVE, WM_MOUSEMOVE)),
            },
            true,
        )
        .unwrap();
    assert_eq!(mouse.client_point, Point::new(2, -13));
    user.release_capture();
    let mouse = |user: &mut User, gdi: &mut Gdi<'_>, raw, delivered, point| {
        user.post_mouse(raw, point, 0).unwrap();
        let event = user
            .peek_message(
                MessageFilter {
                    window: Some(window),
                    range: Some((delivered, delivered)),
                },
                true,
            )
            .unwrap();
        user.dispatch_message_on_display(event, gdi, dc).unwrap();
    };
    let end = Point::new(caption.x + 12, caption.y + 9);
    let dest = Point::new(client.left + 12, client.top + 9);
    gdi.set_pixel(dc, dest, ColorRef::BLACK).unwrap();
    mouse(user, gdi, WM_LBUTTONDOWN, WM_NCLBUTTONDOWN, caption);
    mouse(user, gdi, WM_MOUSEMOVE, WM_MOUSEMOVE, end);
    let preview = Rect::new(
        bounds.left + 12,
        bounds.top + 9,
        bounds.right + 12,
        bounds.bottom + 9,
    );
    assert_eq!(user.get_window_rect(window), Ok(bounds));
    assert_eq!(user.window_move_outline(), Some(preview));
    assert!(pack_frame(gdi.bitmap_pixels(bitmap).unwrap(), frame));
    let index = preview.top as usize * (WIDTH / 8) + preview.left as usize / 8;
    let mask = 0x80 >> (preview.left as usize % 8);
    let before = frame[index];
    composite_window_move(user, frame);
    assert_eq!(frame[index] & mask, (before ^ mask) & mask);
    assert_eq!(gdi.get_pixel(dc, dest), Ok(ColorRef::BLACK));
    mouse(user, gdi, WM_LBUTTONUP, WM_LBUTTONUP, end);
    assert_eq!(user.get_window_rect(window), Ok(preview));
    assert_eq!(gdi.get_pixel(dc, dest), Ok(ColorRef::WHITE));
    assert_eq!(user.window_move_outline(), None);
    write_all(1, b"USER window move verified\n").unwrap();
    let anchor = Point::new(preview.right - 5, preview.top + 4);
    user.post_mouse(WM_LBUTTONDOWN, anchor, 0).unwrap();
    let down = user
        .peek_message(
            MessageFilter {
                window: Some(window),
                range: Some((WM_NCLBUTTONDOWN, WM_NCLBUTTONDOWN)),
            },
            true,
        )
        .unwrap();
    assert_eq!(down.wparam, HTGROWBOX as u32);
    user.dispatch_message(down).unwrap();
    let end = Point::new(anchor.x + 8, anchor.y - 5);
    let resized = Rect::new(
        preview.left,
        preview.top - 5,
        preview.right + 8,
        preview.bottom,
    );
    mouse(user, gdi, WM_MOUSEMOVE, WM_MOUSEMOVE, end);
    assert_eq!(user.get_window_rect(window), Ok(preview));
    assert_eq!(user.window_move_outline(), Some(resized));
    assert!(pack_frame(gdi.bitmap_pixels(bitmap).unwrap(), frame));
    let index = resized.top as usize * (WIDTH / 8) + resized.left as usize / 8;
    let mask = 0x80 >> (resized.left as usize % 8);
    let before = frame[index];
    composite_window_move(user, frame);
    assert_eq!(frame[index] & mask, (before ^ mask) & mask);
    mouse(user, gdi, WM_LBUTTONUP, WM_LBUTTONUP, end);
    assert_eq!(user.get_window_rect(window), Ok(resized));
    assert_eq!(user.get_client_rect(window), Ok(Rect::new(0, 0, 64, 30)));
    assert_eq!(user.window_move_outline(), None);
    user.validate_rect(window, None).unwrap();
    user.send_message(window, WM_SYSCOMMAND, SC_SIZE, 0)
        .unwrap();
    for key in [0x28, 0x28, 0x0d] {
        dispatch_sizing_key(user, gdi, dc, key);
    }
    assert_eq!(user.get_client_rect(window), Ok(Rect::new(0, 0, 64, 38)));
    assert_eq!(user.get_update_rect(window), Ok(Some(Rect::new(0, 30, 64, 38))));
    write_all(1, b"USER window size verified\n").unwrap();
    user.destroy_window(window).unwrap();
    write_all(1, b"USER non-client mouse verified\n").unwrap();
    write_all(1, b"USER window frame verified\n").unwrap();
}

fn dispatch_sizing_key(user: &mut User, gdi: &mut Gdi<'_>, display: DcHandle, key: u32) {
    for (pressed, id) in [(true, WM_KEYDOWN), (false, WM_KEYUP)] {
        user.post_key(key, pressed).unwrap();
        if let Some(event) = user.peek_message(
            MessageFilter {
                window: None,
                range: Some((id, id)),
            },
            true,
        ) {
            user.dispatch_message_on_display(event, gdi, display).unwrap();
        }
    }
}

#[inline(never)]
fn verify_standard_scrollbars(
    user: &mut User,
    gdi: &mut Gdi<'_>,
    dc: DcHandle,
    class: ClassHandle,
) {
    use dcpu32_win_user::{
        ScrollBarTarget, ScrollOrientation, HTHSCROLL, HTVSCROLL, SB_ENDSCROLL, SB_LINEUP,
        WM_HSCROLL, WS_VSCROLL,
    };

    let bounds = Rect::new(580, 70, 700, 180);
    let window = user
        .create_window_with_frame(
            WindowSpec {
                class,
                parent: None,
                rect: bounds,
                title: b"",
                visible: true,
            },
            WS_VSCROLL,
        )
        .unwrap();
    let horizontal = ScrollBarTarget::Window(ScrollOrientation::Horizontal);
    assert_eq!(user.get_scroll_range_for(window, horizontal), Ok((0, 100)));
    assert_eq!(user.get_client_rect(window), Ok(Rect::new(0, 0, 108, 110)));
    user.set_scroll_range_for(window, horizontal, 0, 100, false).unwrap();
    user.set_window_procedure(window, |user, message| {
        if matches!(message.id, WM_HSCROLL | WM_VSCROLL) {
            let window = message.window.unwrap();
            assert_eq!(message.source_window, user.get_dlg_item(window, 1).unwrap());
            if let Some(bar) = message.source_window {
                user.set_window_data(bar, message.lparam as u32).unwrap();
            }
            user.set_window_data(window, (message.id << 16) | message.wparam)
                .unwrap();
        }
        user.def_window_proc(message)
    })
    .unwrap();
    assert_eq!(user.get_client_rect(window), Ok(Rect::new(0, 0, 108, 98)));
    let mut corner = Message::window(window, WM_NCHITTEST, 0, 0);
    corner.screen_point = user.client_to_screen(window, Point::new(108, 98)).unwrap();
    assert_eq!(user.dispatch_message(corner), Ok(dcpu32_win_user::HTGROWBOX));
    gdi.pat_blt(dc, bounds, Rop3::WHITENESS).unwrap();
    user.paint(window, gdi, dc, |_, _, _| Ok(())).unwrap();
    for (border, interior) in [
        (Point::new(688, 73), Point::new(690, 72)),
        (Point::new(583, 168), Point::new(582, 170)),
    ] {
        assert_eq!(gdi.get_pixel(dc, border), Ok(ColorRef::BLACK));
        assert_eq!(gdi.get_pixel(dc, interior), Ok(ColorRef::WHITE));
    }
    for (point, hit, id) in [
        (Point::new(585, 173), HTHSCROLL, WM_HSCROLL),
        (Point::new(693, 73), HTVSCROLL, WM_VSCROLL),
    ] {
        user.post_mouse(WM_LBUTTONDOWN, point, 1).unwrap();
        let event = user
            .peek_message(
                MessageFilter {
                    window: Some(window),
                    range: Some((WM_NCLBUTTONDOWN, WM_NCLBUTTONDOWN)),
                },
                true,
            )
            .unwrap();
        assert_eq!(event.wparam, hit as u32);
        user.dispatch_message(event).unwrap();
        assert_eq!(user.window_data(window), Ok((id << 16) | SB_LINEUP));
        dispatch_move_pointer(user, gdi, dc, window, WM_LBUTTONUP, point);
        assert_eq!(user.window_data(window), Ok((id << 16) | SB_ENDSCROLL));
    }
    user.set_scroll_range_for(
        window,
        ScrollBarTarget::Window(ScrollOrientation::Vertical),
        0,
        0,
        false,
    )
    .unwrap();
    assert_eq!(user.get_client_rect(window), Ok(Rect::new(0, 0, 120, 98)));
    let bar = user.create_scrollbar(dcpu32_win_user::ScrollBarSpec {
        parent: window, rect: Rect::new(0, 0, 70, 12), visible: true, id: 1,
        orientation: ScrollOrientation::Horizontal,
    }).unwrap();
    let focus = user.get_focus();
    let point = user.client_to_screen(bar, Point::new(4, 4)).unwrap();
    refresh_user_clock(user).unwrap();
    user.set_cursor_pos(point).unwrap();
    user.set_timer(bar, 0xfffe, 10_000).unwrap();
    dispatch_move_pointer(user, gdi, dc, bar, WM_LBUTTONDOWN, point);
    assert_eq!(user.get_focus(), focus);
    assert_eq!(user.get_capture(), Some(bar));
    assert_eq!(user.window_data(window), Ok((WM_HSCROLL << 16) | SB_LINEUP));
    user.set_window_data(window, u32::MAX).unwrap();
    poll(&mut [], 250).unwrap();
    refresh_user_clock(user).unwrap();
    let repeat = user.peek_message(MessageFilter {
        window: Some(bar), range: Some((WM_SYSTIMER, WM_SYSTIMER)),
    }, true).unwrap();
    assert_eq!(repeat.wparam, 0xfffe);
    assert!(repeat.timer_proc.is_some());
    assert_eq!(user.get_message_pos(), point);
    user.set_cursor_pos(Point::new(point.x + 80, point.y)).unwrap();
    user.dispatch_message(repeat).unwrap();
    assert_eq!(user.window_data(window), Ok((WM_HSCROLL << 16) | SB_LINEUP));
    let border = user.client_to_screen(bar, Point::new(4, 0)).unwrap();
    dispatch_move_pointer(user, gdi, dc, bar, WM_MOUSEMOVE, border);
    user.set_window_data(window, u32::MAX).unwrap();
    dispatch_move_pointer(user, gdi, dc, bar, WM_MOUSEMOVE, point);
    assert_eq!(user.window_data(window), Ok((WM_HSCROLL << 16) | SB_LINEUP));
    dispatch_move_pointer(user, gdi, dc, bar, WM_LBUTTONUP, point);
    assert_eq!(user.window_data(window), Ok((WM_HSCROLL << 16) | SB_ENDSCROLL));
    assert_eq!(user.window_data(bar), Ok(1));
    assert_eq!(user.kill_system_timer(Some(bar), 0xfffe), Ok(false));
    assert_eq!(user.kill_timer(bar, 0xfffe), Ok(true));
    user.set_scroll_pos(bar, 50, false).unwrap();
    user.invalidate_rect(bar, None, false).unwrap();
    user.paint(bar, gdi, dc, |_, _, _| Ok(())).unwrap();
    let edge = user.client_to_screen(bar, Point::new(47, 0)).unwrap();
    let adjacent = Point::new(edge.x + 1, edge.y);
    let before = [gdi.get_pixel(dc, edge).unwrap(), gdi.get_pixel(dc, adjacent).unwrap()];
    let thumb = user.client_to_screen(bar, Point::new(35, 4)).unwrap();
    dispatch_move_pointer(user, gdi, dc, bar, WM_LBUTTONDOWN, thumb);
    assert_eq!(user.window_data(window), Ok((WM_HSCROLL << 16) | dcpu32_win_user::SB_THUMBTRACK));
    let release = user.client_to_screen(bar, Point::new(65, 4)).unwrap();
    dispatch_move_pointer(user, gdi, dc, bar, WM_MOUSEMOVE, release);
    assert_eq!(user.window_data(bar), Ok(100));
    user.paint(bar, gdi, dc, |_, _, _| Ok(())).unwrap();
    let after = [gdi.get_pixel(dc, edge).unwrap(), gdi.get_pixel(dc, adjacent).unwrap()];
    assert_ne!(before[0] == after[0], before[1] == after[1]);
    let outside = user.client_to_screen(bar, Point::new(65, 16)).unwrap();
    dispatch_move_pointer(user, gdi, dc, bar, WM_MOUSEMOVE, outside);
    assert_eq!(user.window_data(bar), Ok(50));
    dispatch_move_pointer(user, gdi, dc, bar, WM_LBUTTONUP, release);
    assert_eq!(user.window_data(bar), Ok(100));
    assert_eq!(user.window_data(window), Ok((WM_HSCROLL << 16) | dcpu32_win_user::SB_THUMBPOSITION));
    assert_eq!(user.get_capture(), None);
    assert_eq!(user.get_scroll_pos(bar), Ok(50));
    user.paint(bar, gdi, dc, |_, _, _| Ok(())).unwrap();
    assert_eq!([gdi.get_pixel(dc, edge).unwrap(), gdi.get_pixel(dc, adjacent).unwrap()], before);
    user.destroy_window(window).unwrap();
    write_all(1, b"USER standard scroll bars verified\n").unwrap();
}

fn dispatch_move_pointer(
    user: &mut User, gdi: &mut Gdi<'_>, display: DcHandle,
    window: WindowHandle, id: u32, point: Point,
) {
    user.post_mouse(id, point, 0).unwrap();
    let event = user
        .peek_message(
            MessageFilter {
                window: Some(window),
                range: Some((id, id)),
            },
            true,
        )
        .unwrap();
    user.dispatch_message_on_display(event, gdi, display).unwrap();
}

#[inline(never)]
fn verify_iconic_window(
    user: &mut User,
    gdi: &mut Gdi<'_>,
    display: DcHandle,
    class: ClassHandle,
    back: WindowHandle,
    front: WindowHandle,
    child: WindowHandle,
) {
    let normal = user.get_window_rect(back).unwrap();
    assert!(user.close_window(back).unwrap());
    assert!(user.is_iconic(back));
    assert_eq!(user.icon_window_at_slot(0), Some(back));
    assert!(!user.is_window_visible(back));
    assert!(!user.is_window_visible(child));
    let icon = user.get_window_rect(back).unwrap();
    let corner = Point::new(icon.left, icon.top);
    let icon_dc = user.get_dc(Some(back), gdi, display).unwrap();
    let origin = gdi.set_brush_origin(icon_dc, Point::new(4, 3)).unwrap();
    gdi.set_pixel(display, corner, ColorRef::BLACK).unwrap();
    assert_eq!(user.dispatch_message_on_display(
        Message::window(back, dcpu32_win_user::WM_ERASEBKGND, icon_dc.raw(), 0),
        gdi,
        display,
    ), Ok(1));
    assert_eq!(gdi.get_pixel(display, corner), Ok(ColorRef::WHITE));
    assert_eq!(gdi.brush_origin(icon_dc), Ok(Point::default()));
    gdi.set_brush_origin(icon_dc, origin).unwrap();
    user.release_dc(Some(back), icon_dc, gdi).unwrap();
    assert_eq!(user.window_from_point(Point::new(icon.left, icon.top)), Some(back));
    user.paint(back, gdi, display, |_, _, _| unreachable!())
        .unwrap();
    assert_eq!(
        gdi.get_pixel(display, Point::new(icon.left, icon.top)),
        Ok(ColorRef::WHITE)
    );
    assert_eq!(user.repaint_icon_slot(back, true, gdi, display), Ok(true));
    assert_eq!(gdi.get_pixel(display, corner), Ok(ColorRef::BLACK));
    user.set_sys_colors(&[(COLOR_BACKGROUND, ColorRef::rgb(64, 64, 64))]).unwrap();
    assert_eq!(user.repaint_icon_slot(back, true, gdi, display), Ok(true));
    let pattern: u8 = if corner.y % 2 == 0 { 0x88 } else { 0x22 };
    for x in corner.x..corner.x + 8 {
        let expected = if pattern & (0x80 >> (x & 7)) != 0 { ColorRef::WHITE } else { ColorRef::BLACK };
        assert_eq!(gdi.get_pixel(display, Point::new(x, corner.y)), Ok(expected));
    }
    user.set_sys_colors(&[(COLOR_BACKGROUND, ColorRef::BLACK)]).unwrap();
    assert_eq!(user.repaint_icon_slot(back, false, gdi, display), Ok(true));
    assert_eq!(gdi.get_pixel(display, corner), Ok(ColorRef::WHITE));
    let inner_edge = Point::new(icon.left + 1, icon.top + 1);
    assert_eq!(gdi.get_pixel(display, inner_edge), Ok(ColorRef::BLACK));
    assert_eq!(user.flash_window(back, true), Ok(false));
    user.paint(back, gdi, display, |_, _, _| unreachable!()).unwrap();
    assert_eq!(gdi.get_pixel(display, inner_edge), Ok(ColorRef::WHITE));
    assert_eq!(user.flash_window(back, false), Ok(true));
    user.paint(back, gdi, display, |_, _, _| unreachable!()).unwrap();
    assert_eq!(gdi.get_pixel(display, inner_edge), Ok(ColorRef::BLACK));
    write_all(1, b"USER window flash verified\n").unwrap();
    let width = icon.right - icon.left;
    let placed = Rect::new(
        icon.left + 2 * width,
        icon.top,
        icon.right + 2 * width,
        icon.bottom,
    );
    let destination = Point::new(placed.left + 1, placed.bottom - 2);
    user.send_message(back, WM_SYSCOMMAND, SC_MOVE, 0).unwrap();
    user.paint(back, gdi, display, |_, _, _| unreachable!()).unwrap();
    assert_eq!(gdi.get_pixel(display, corner), Ok(ColorRef::BLACK));
    dispatch_move_pointer(user, gdi, display, back, WM_MOUSEMOVE, destination);
    assert_eq!(user.window_move_outline(), Some(placed));
    assert_eq!(user.get_window_rect(back), Ok(icon));
    dispatch_move_pointer(user, gdi, display, back, WM_LBUTTONUP, destination);
    assert_eq!(user.get_window_rect(back), Ok(placed));
    user.paint(back, gdi, display, |_, _, _| unreachable!()).unwrap();
    assert_eq!(gdi.get_pixel(display, Point::new(placed.left, placed.top)), Ok(ColorRef::WHITE));
    assert_eq!(user.icon_window_at_slot(0), None);
    assert_eq!(user.icon_window_at_slot(2), Some(back));
    assert_eq!(user.icon_slot_at_point(destination), Some(2));
    let motion = MessageFilter {
        window: Some(back),
        range: Some((WM_MOUSEMOVE, WM_MOUSEMOVE)),
    };
    user.post_mouse_with_modifiers(
        WM_MOUSEMOVE, destination, 0, KeyModifiers { shift: true, control: false },
    ).unwrap();
    let event = user.peek_message(motion, true).unwrap();
    user.dispatch_message_on_display(event, gdi, display).unwrap();
    let label = user.children(WindowHandle::DESKTOP)
        .find(|&window| user.get_window_owner(window) == Ok(Some(back)))
        .unwrap();
    assert_eq!(
        user.dispatch_message_on_display(Message::window(label, WM_PAINT, 0, 0), gdi, display),
        Ok(1),
    );
    user.post_mouse(WM_MOUSEMOVE, destination, 0).unwrap();
    let event = user.peek_message(motion, true).unwrap();
    user.dispatch_message_on_display(event, gdi, display).unwrap();
    assert!(!user.is_window(label));
    write_all(1, b"USER icon move verified\n").unwrap();
    user.set_double_click_time(275);
    assert_eq!(user.get_double_click_time(), 275);
    let point = Point::new(placed.left + 1, placed.top + 1);
    for (id, buttons) in [
        (WM_LBUTTONDOWN, MK_LBUTTON),
        (WM_LBUTTONUP, 0),
        (WM_LBUTTONDOWN, MK_LBUTTON),
        (WM_LBUTTONUP, 0),
    ] {
        user.post_mouse(id, point, buttons).unwrap();
    }
    let mouse = MessageFilter {
        window: Some(back),
        range: Some((WM_LBUTTONDOWN, WM_LBUTTONDBLCLK)),
    };
    user.set_prop(back, VETO_ICON_OPEN, 1).unwrap();
    let mut reopen_event = None;
    for expected in [WM_LBUTTONDOWN, WM_LBUTTONUP, WM_LBUTTONDBLCLK, WM_LBUTTONUP] {
        let event = user.peek_message(mouse, true).unwrap();
        assert_eq!(event.id, expected);
        user.dispatch_message_on_display(event, gdi, display).unwrap();
        if expected == WM_LBUTTONDBLCLK {
            reopen_event = Some(event);
        }
    }
    assert!(user.is_iconic(back));
    assert_eq!(user.get_window_rect(back), Ok(placed));
    assert_eq!(user.remove_prop(back, VETO_ICON_OPEN), Ok(Some(1)));
    write_all(1, b"USER icon open veto verified\n").unwrap();
    user.dispatch_message_on_display(reopen_event.unwrap(), gdi, display).unwrap();
    assert!(!user.is_iconic(back));
    assert_eq!(user.icon_window_at_slot(2), None);
    assert!(user.is_window_visible(back));
    assert!(user.close_window(back).unwrap());
    assert_eq!(user.icon_window_at_slot(2), Some(back));
    user.dispatch_message_on_display(
        Message::window(back, WM_SYSKEYDOWN, 0x0d, 1 << 29), gdi, display,
    ).unwrap();
    assert!(!user.is_iconic(back));
    user.set_double_click_time(0);
    assert_eq!(user.get_double_click_time(), 500);
    write_all(1, b"USER double click reopened the icon\n").unwrap();
    assert_eq!(user.get_window_rect(back), Ok(normal));
    assert!(user.is_window_visible(child));
    assert!(user.close_window(back).unwrap());
    let mut shifted = reopen_event.unwrap();
    shifted.modifiers.shift = true;
    user.dispatch_message_on_display(shifted, gdi, display).unwrap();
    assert!(user.is_fullscreen(back));
    user.dispatch_message_on_display(Message::window(back, WM_SYSCOMMAND, SC_ZOOM, 0), gdi, display)
        .unwrap();
    assert_eq!(user.get_window_rect(back), Ok(normal));
    user.bring_window_to_top(front).unwrap();
    write_all(1, b"USER iconic window verified\n").unwrap();

    user.set_system_menu_enabled(back, true).unwrap();
    let normal_origin = user.client_to_screen(back, Point::default()).unwrap();
    let menu_height = normal_origin.y - normal.top;
    let retained = Point::new(120, 5);
    let retain_rect = Rect::new(retained.x, retained.y, retained.x + 1, retained.y + 1);
    let normal_pixel = user.client_to_screen(back, retained).unwrap();
    let fullscreen_pixel = Point::new(retained.x + 2, retained.y + menu_height);
    user.validate_rect(back, Some(retain_rect)).unwrap();
    gdi.set_pixel(display, normal_pixel, ColorRef::WHITE).unwrap();
    gdi.set_pixel(display, fullscreen_pixel, ColorRef::BLACK).unwrap();
    user.send_message(back, WM_SYSCOMMAND, SC_MOUSEMENU, 0).unwrap();
    let popup = user.get_capture().unwrap();
    let menu = user.get_window_rect(popup).unwrap();
    assert!(!menu.contains(normal_pixel));
    user.paint(popup, gdi, display, |_, _, _| unreachable!()).unwrap();
    let zoom = Point::new(menu.left + 3, menu.top + (menu.bottom - menu.top) * 7 / 10);
    dispatch_move_pointer(user, gdi, display, popup, WM_LBUTTONUP, zoom);
    assert!(!user.is_window(popup));
    assert!(user.is_fullscreen(back));
    assert_eq!(user.visible_fullscreen_window(), Some(back));
    assert!(user.is_window_visible(front));
    assert_eq!(user.set_focus(Some(front)), Err(dcpu32_win_user::Error::InvalidWindow));
    assert!(user.peek_message(MessageFilter {
        window: Some(front),
        range: Some((WM_PAINT, WM_PAINT)),
    }, false).is_none());
    let screen = user.get_client_rect(WindowHandle::DESKTOP).unwrap();
    assert_eq!(user.get_window_rect(back), Ok(screen));
    assert_eq!(user.client_to_screen(back, Point::default()), Ok(Point::new(2, menu_height)));
    assert_eq!(gdi.get_pixel(display, fullscreen_pixel), Ok(ColorRef::WHITE));
    let sample = Point::new(screen.right - 1, screen.bottom - 1);
    let client_sample = user.screen_to_client(back, sample).unwrap();
    user.paint(back, gdi, display, |gdi, dc, _| {
        gdi.pat_blt(
            dc,
            Rect::new(client_sample.x, client_sample.y, client_sample.x + 1, client_sample.y + 1),
            Rop3::WHITENESS,
        )
    })
    .unwrap();
    assert_eq!(gdi.get_pixel(display, sample), Ok(ColorRef::WHITE));
    user.invalidate_rect(back, None, true).unwrap();
    user.validate_rect(back, Some(retain_rect)).unwrap();
    gdi.set_pixel(display, normal_pixel, ColorRef::BLACK).unwrap();
    user.dispatch_message_on_display(Message::window(back, WM_SYSCOMMAND, SC_ZOOM, 0), gdi, display).unwrap();
    assert_eq!(user.visible_fullscreen_window(), None);
    assert_eq!(user.get_window_rect(back), Ok(normal));
    assert_eq!(user.client_to_screen(back, Point::default()), Ok(normal_origin));
    assert!(user.is_window_visible(front));
    assert_eq!(gdi.get_pixel(display, normal_pixel), Ok(ColorRef::WHITE));
    write_all(1, b"USER fullscreen client pixels verified\n").unwrap();
    user.set_system_menu_enabled(back, false).unwrap();
    assert_eq!(
        user.show_window_mode(front, ShowWindowMode::OpenWithoutActivation),
        Ok(true)
    );
    assert_eq!(user.get_active_window(), Some(back));
    let replacement = user
        .create_window(WindowSpec {
            class,
            parent: None,
            rect: Rect::new(5, 5, 40, 40),
            title: b"Replacement",
            visible: false,
        })
        .unwrap();
    assert_eq!(
        user.show_window_mode(replacement, ShowWindowMode::Swap(back)),
        Ok(false)
    );
    assert_eq!(user.get_window_rect(replacement), Ok(normal));
    assert_eq!(user.client_to_screen(replacement, Point::new(0, 0)), Ok(Point::new(normal.left + 2, normal.top)));
    assert!(user.is_iconic(back));
    assert!(!user.is_window_visible(child));
    user.destroy_window(replacement).unwrap();
    assert!(user.open_icon(back).unwrap());
    assert!(user.is_window_visible(child));
    user.bring_window_to_top(front).unwrap();
    write_all(1, b"USER show window modes verified\n").unwrap();
}

#[inline(never)]
fn verify_tiled_columns(
    user: &mut User,
    gdi: &mut Gdi<'_>,
    display: DcHandle,
    frame: &mut [u8; HGC_FRAME_BYTES],
) {
    let class = user.register_class(b"TileCalcProbe", Class { procedure: |user, message| {
        let result = user.def_window_proc(message);
        if message.id == dcpu32_win_user::WM_NCCALCSIZE {
            let window = message.window.unwrap();
            let mut client = user.non_client_calc_rect(window).unwrap();
            let width = client.right - client.left;
            if width > 3 {
                client.left += 2 + width / 8 % 2;
                user.set_non_client_calc_rect(window, client).unwrap();
            }
        }
        result
    }}).unwrap();
    let mut open = |column| {
        let window = user
            .create_window(WindowSpec {
                class,
                parent: None,
                rect: Rect::new(0, 0, 1, 1),
                title: b"",
                visible: false,
            })
            .unwrap();
        assert_eq!(
            user.show_window_mode(window, ShowWindowMode::Column(column)),
            Ok(false)
        );
        window
    };
    let first = open(TileColumn::Numbered(0));
    let second = open(TileColumn::NewRightmost);
    let third = open(TileColumn::Rightmost);
    assert_eq!(user.previous_tiled_window(1, Some(second)), None);
    assert_eq!(user.previous_tiled_window(1, Some(third)), Some(second));
    assert_eq!(user.previous_tiled_window(1, Some(first)), Some(third));
    assert_eq!(user.find_window(Some(b"TileCalcProbe"), Some(b"")), Some(first));
    for key in [b"TileProperty".as_slice(), &[b'p'; 255]] {
        let property = dcpu32_win_user::PropertyKey::Name(key);
        user.set_prop(first, property, 0).unwrap();
        user.set_prop(second, property, 1).unwrap();
        user.remove_prop(first, property).unwrap();
        assert_eq!(dcpu32_programs::user_files::find_session_window(user, Some(key), None), Ok(None));
        assert_eq!(user.remove_prop(second, property), Ok(Some(1)));
        assert_eq!(dcpu32_programs::user_files::find_session_window(user, Some(key), None), Ok(Some(user.session_window(first).unwrap())));
    }
    for key in [b"TileMessageAtom".as_slice(), &[b'x'; 255]] {
        assert!(dcpu32_programs::user_files::find_session_window(user, Some(key), None).unwrap().is_some());
        dcpu32_programs::user_files::register_window_message(key).unwrap();
        for caption in [None, Some(b"".as_slice())] {
            assert_eq!(dcpu32_programs::user_files::find_session_window(user, Some(key), caption), Ok(None));
        }
    }
    let first_identity = user.session_window(first).unwrap();
    for caption in [None, Some(b"".as_slice())] {
        assert_eq!(dcpu32_programs::user_files::find_session_window(user, Some(b"TileCalcProbe"), caption), Ok(Some(first_identity)));
    }
    let mut tile_order = [first, second, third].into_iter();
    assert!(!user.enum_windows(0, |_, window, _| {
        assert_eq!(tile_order.next(), Some(window));
        window != third
    }));
    let mut tile_order = [first, second, third].into_iter();
    assert_eq!(dcpu32_programs::user_files::enum_session_windows(user, 0, |user, window, _| {
        let local = user.session_handle(window).unwrap();
        assert_eq!(tile_order.next(), Some(local));
        local != third
    }), Ok(false));
    user.validate_rect(WindowHandle::DESKTOP, None).unwrap();
    let paints = MessageFilter { window: None, range: Some((WM_PAINT, WM_PAINT)) };
    assert_eq!(user.peek_message(paints, false).unwrap().window, Some(first));
    let left = WIDTH as i32 / 2;
    let right = WIDTH as i32;
    let bottom = user.get_window_rect(first).unwrap().bottom;
    let split = bottom / 2;
    assert_eq!(
        user.get_window_rect(second),
        Ok(Rect::new(left, 0, right, split))
    );
    assert_eq!(
        user.get_window_rect(third),
        Ok(Rect::new(left, split, right, bottom))
    );
    assert_eq!(
        user.client_to_screen(second, Point::new(0, 0)),
        Ok(Point::new(left + 3, 0))
    );
    assert_eq!(
        user.window_from_point(Point::new(right - 1, bottom - 1)),
        Some(third)
    );
    let sample = Point::new(4, 4);
    let valid_sample = Rect::new(sample.x, sample.y, sample.x + 1, sample.y + 1);
    let original_pixel = user.client_to_screen(second, sample).unwrap();
    let resized_pixel = Point::new(original_pixel.x - 9, original_pixel.y);
    user.validate_rect(second, Some(valid_sample)).unwrap();
    gdi.set_pixel(display, original_pixel, ColorRef::WHITE).unwrap();
    gdi.set_pixel(display, resized_pixel, ColorRef::BLACK).unwrap();
    user.send_message(second, WM_SYSCOMMAND, SC_SIZE, 0)
        .unwrap();
    dispatch_sizing_key(user, gdi, display, 0x25);
    dispatch_sizing_key(user, gdi, display, 0x25);
    let resized = Rect::new(left - 8, 0, right, split);
    assert_eq!(user.window_move_outline(), Some(resized));
    assert_eq!(
        user.get_window_rect(second),
        Ok(Rect::new(left, 0, right, split))
    );
    let x = resized.left as usize;
    let index = (split as usize + 2) * (WIDTH / 8) + x / 8;
    let mask = 0x80 >> (x % 8);
    let before = frame[index];
    composite_window_move(user, frame);
    assert_eq!(frame[index] & mask, (before ^ mask) & mask);
    dispatch_sizing_key(user, gdi, display, 0x0d);
    let left = resized.left;
    assert_eq!(
        user.get_window_rect(first),
        Ok(Rect::new(0, 0, left, bottom))
    );
    assert_eq!(user.get_window_rect(second), Ok(resized));
    assert_eq!(user.client_to_screen(second, sample), Ok(resized_pixel));
    assert_eq!(gdi.get_pixel(display, resized_pixel), Ok(ColorRef::WHITE));
    assert_eq!(
        user.client_to_screen(second, Point::new(0, 0)),
        Ok(Point::new(left + 2, 0))
    );
    assert_eq!(
        user.get_window_rect(third),
        Ok(Rect::new(left, split, right, bottom))
    );
    write_all(1, b"USER tiled divider verified\n").unwrap();
    let first_bounds = Rect::new(0, 0, left, bottom);
    for (window, color) in [(first, ColorRef::BLACK), (second, ColorRef::WHITE)] {
        user.validate_rect(window, Some(valid_sample)).unwrap();
        gdi.set_pixel(display, user.client_to_screen(window, sample).unwrap(), color).unwrap();
    }
    for (from, to) in [(first_bounds, resized), (resized, first_bounds)] {
        let center = Point::new((to.left + to.right) / 2, (to.top + to.bottom) / 2);
        user.send_message(first, WM_SYSCOMMAND, SC_MOVE, 0).unwrap();
        dispatch_move_pointer(user, gdi, display, first, WM_MOUSEMOVE, center);
        assert_eq!(user.window_move_outline(), Some(to));
        assert_eq!(user.get_window_rect(first), Ok(from));
        dispatch_move_pointer(user, gdi, display, first, WM_LBUTTONUP, center);
        assert_eq!(user.get_window_rect(first), Ok(to));
        assert_eq!(user.get_window_rect(second), Ok(from));
        for (window, color) in [(first, ColorRef::BLACK), (second, ColorRef::WHITE)] {
            assert_eq!(gdi.get_pixel(display, user.client_to_screen(window, sample).unwrap()), Ok(color));
        }
    }
    write_all(1, b"USER tiled move verified\n").unwrap();
    verify_icon_relayout(user, gdi, display, second, third);
    user.paint(third, gdi, display, |gdi, dc, paint| {
        gdi.pat_blt(
            dc,
            Rect::new(0, 0, paint.rect.right, paint.rect.bottom),
            Rop3::WHITENESS,
        )
    })
    .unwrap();
    assert_eq!(
        gdi.get_pixel(display, Point::new(right - 1, bottom - 1)),
        Ok(ColorRef::WHITE)
    );
    assert!(user.close_window(third).unwrap());
    assert_eq!(
        user.get_window_rect(second),
        Ok(Rect::new(left, 0, right, bottom))
    );
    assert!(user.open_icon(third).unwrap());
    assert_eq!(
        user.get_window_rect(third),
        Ok(Rect::new(0, split, left, bottom))
    );
    user.destroy_window(first).unwrap();
    assert_eq!(
        user.get_window_rect(third),
        Ok(Rect::new(0, 0, left, bottom))
    );
    let removed = user.session_window(third).unwrap();
    let source = user.client_to_screen(second, sample).unwrap();
    let destination = Point::new(2 + sample.x, sample.y);
    assert_ne!(source, destination);
    user.validate_rect(second, Some(valid_sample)).unwrap();
    gdi.set_pixel(display, source, ColorRef::WHITE).unwrap();
    gdi.set_pixel(display, destination, ColorRef::BLACK).unwrap();
    user.destroy_window_on_display(third, gdi, display).unwrap();
    assert_eq!(dcpu32_programs::user_files::is_session_window(user, removed), Ok(false));
    assert_eq!(
        user.get_window_rect(second),
        Ok(Rect::new(0, 0, right, bottom))
    );
    assert_eq!(user.client_to_screen(second, sample), Ok(destination));
    assert_eq!(gdi.get_pixel(display, destination), Ok(ColorRef::WHITE));
    verify_direct_tile_relayout(user, gdi, display, class, second);
    let exposed = Point::new(right - 2, 4);
    gdi.set_pixel(display, exposed, ColorRef::WHITE).unwrap();
    assert!(user.close_window_on_display(second, gdi, display).unwrap());
    assert_eq!(gdi.get_pixel(display, exposed), Ok(ColorRef::BLACK));
    assert!(user.open_icon_on_display(second, gdi, display).unwrap());
    gdi.set_pixel(display, exposed, ColorRef::WHITE).unwrap();
    user.destroy_window_on_display(second, gdi, display).unwrap();
    assert_eq!(gdi.get_pixel(display, exposed), Ok(ColorRef::BLACK));
    let popup = user.create_popup_window(WindowSpec {
        class, parent: None, rect: Rect::new(right - 12, 0, right, 12),
        title: b"", visible: true,
    }, None).unwrap();
    let beside = Point::new(right - 13, 4);
    for point in [beside, exposed] {
        gdi.set_pixel(display, point, ColorRef::WHITE).unwrap();
    }
    user.erase_tiled_background(Rect::new(beside.x, 4, right, 5), gdi, display).unwrap();
    assert_eq!(gdi.get_pixel(display, beside), Ok(ColorRef::BLACK));
    assert_eq!(gdi.get_pixel(display, exposed), Ok(ColorRef::WHITE));
    user.destroy_window(popup).unwrap();
    write_all(1, b"USER column tiling verified\n").unwrap();
}

#[inline(never)]
fn verify_icon_relayout(
    user: &mut User,
    gdi: &mut Gdi<'_>,
    display: DcHandle,
    upper: WindowHandle,
    lower: WindowHandle,
) {
    let sample = Point::new(4, 4);
    let bounds = user.get_window_rect(lower).unwrap();
    let original = user.client_to_screen(lower, sample).unwrap();
    let expanded = Point::new(original.x, sample.y);
    user.invalidate_rect(lower, None, true).unwrap();
    user.validate_rect(lower, Some(Rect::new(4, 4, 5, 5))).unwrap();
    gdi.set_pixel(display, original, ColorRef::WHITE).unwrap();
    gdi.set_pixel(display, expanded, ColorRef::BLACK).unwrap();

    user.send_message(upper, WM_SYSCOMMAND, SC_MOVE, 0).unwrap();
    dispatch_move_pointer(user, gdi, display, upper, WM_LBUTTONUP, Point::new(40, bounds.bottom + 5));
    assert!(user.is_iconic(upper));
    assert_eq!(user.client_to_screen(lower, sample), Ok(expanded));
    assert_eq!(gdi.get_pixel(display, expanded), Ok(ColorRef::WHITE));

    gdi.set_pixel(display, original, ColorRef::BLACK).unwrap();
    user.send_message(upper, WM_SYSCOMMAND, SC_MOVE, 0).unwrap();
    dispatch_move_pointer(user, gdi, display, upper, WM_LBUTTONUP, Point::new(bounds.left + 32, 2));
    assert!(!user.is_iconic(upper));
    assert_eq!(user.get_window_rect(lower), Ok(bounds));
    assert_eq!(gdi.get_pixel(display, original), Ok(ColorRef::WHITE));
    write_all(1, b"USER icon relayout pixels verified\n").unwrap();
}

#[inline(never)]
fn verify_direct_tile_relayout(
    user: &mut User,
    gdi: &mut Gdi<'_>,
    display: DcHandle,
    class: dcpu32_win_user::ClassHandle,
    left: WindowHandle,
) {
    let right = user.create_window(WindowSpec {
        class,
        parent: None,
        rect: Rect::new(0, 0, 1, 1),
        title: b"",
        visible: false,
    }).unwrap();
    let sample = Point::new(4, 4);
    let mark = Rect::new(4, 4, 5, 5);
    let expanded = user.client_to_screen(left, sample).unwrap();
    // The test class changes the client inset by one pixel on the split.
    let split = Point::new(expanded.x + 1, expanded.y);
    user.validate_rect(left, Some(mark)).unwrap();
    gdi.set_pixel(display, expanded, ColorRef::WHITE).unwrap();
    gdi.set_pixel(display, split, ColorRef::BLACK).unwrap();
    assert_eq!(
        user.show_window_mode_on_display(
            right, ShowWindowMode::Column(TileColumn::NewRightmost), gdi, display,
        ),
        Ok(false)
    );
    assert_eq!(user.client_to_screen(left, sample), Ok(split));
    assert_eq!(gdi.get_pixel(display, split), Ok(ColorRef::WHITE));

    user.validate_rect(right, Some(mark)).unwrap();
    gdi.set_pixel(display, user.client_to_screen(right, sample).unwrap(), ColorRef::WHITE).unwrap();
    gdi.set_pixel(display, expanded, ColorRef::BLACK).unwrap();
    assert_eq!(user.close_window_on_display(left, gdi, display), Ok(true));
    assert_eq!(user.client_to_screen(right, sample), Ok(expanded));
    assert_eq!(gdi.get_pixel(display, expanded), Ok(ColorRef::WHITE));

    assert_eq!(user.open_icon_on_display(left, gdi, display), Ok(true));
    user.paint(right, gdi, display, |gdi, dc, _| {
        assert!(gdi.get_pixel(dc, sample).is_err());
        Ok(())
    }).unwrap();
    user.destroy_window(right).unwrap();
    write_all(1, b"USER direct tile relayout verified\n").unwrap();
}

fn draw_resource_bitmap(
    application: &Resources<'_>,
    gdi: &mut Gdi<'static>,
    display: DcHandle,
    storage: &'static mut [u8],
) {
    let mut module = [0; BITMAP_MODULE.len()];
    let resources = load_demo_module(BITMAP_MODULE, &mut module);
    let bitmap = load_bitmap(
        Some(application),
        Some(&resources),
        ResourceId::Name(b"sample"),
        DeviceProfile::Hercules,
        gdi,
        storage,
    )
    .unwrap()
    .unwrap();
    assert_eq!(gdi.bitmap_dimensions(bitmap), Ok((4, 2)));
    let source = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(source, bitmap).unwrap();
    gdi.stretch_blt(
        display,
        Rect::new(20, 305, 52, 321),
        source,
        Rect::new(0, 0, 4, 2),
        Rop3::SRCCOPY,
        &mut [],
    )
    .unwrap();
    gdi.delete_dc(source).unwrap();
    gdi.delete_packed_bitmap(bitmap).unwrap();
}

fn publish_frame(
    user: &User,
    gdi: &Gdi<'_>,
    bitmap: BitmapHandle,
    fd: &mut dcpu32_user::sysmem::Collection,
    frame: &mut [u8; HGC_FRAME_BYTES],
) -> Result<(), u32> {
    write_frame(user, gdi, bitmap, fd, frame)?;
    write_all(1, b"USER frame published\n")
}

fn write_frame(
    user: &User,
    gdi: &Gdi<'_>,
    bitmap: BitmapHandle,
    fd: &mut dcpu32_user::sysmem::Collection,
    frame: &mut [u8; HGC_FRAME_BYTES],
) -> Result<(), u32> {
    assert!(pack_frame(gdi.bitmap_pixels(bitmap).unwrap(), frame));
    composite_window_move(user, frame);
    if let Some(cursor) = user.cursor_overlay() {
        let bounds =
            cursor
                .bounds()
                .intersection(Rect::new(0, 0, WIDTH as i32, HEIGHT as i32));
        for y in bounds.top..bounds.bottom {
            for x in bounds.left..bounds.right {
                let byte = &mut frame[y as usize * (WIDTH / 8) + x as usize / 8];
                let mask = 0x80 >> (x as usize % 8);
                let pixel = cursor.composite_bit(Point::new(x, y), *byte & mask != 0);
                *byte = (*byte & !mask) | (if pixel { mask } else { 0 });
            }
        }
    }
    dcpu32_programs::hgc::present_frame(fd, frame)
}

fn composite_window_move(user: &User, frame: &mut [u8; HGC_FRAME_BYTES]) {
    let Some((rect, divider)) = user.window_move_preview() else {
        return;
    };
    let screen = Rect::new(0, 0, WIDTH as i32, HEIGHT as i32);
    let top = rect.top + 1;
    let bottom = (rect.bottom - 1).max(top);
    let right = (rect.right - 1).max(rect.left + 1);
    let extensions = divider.map(|divider| {
        [
            Rect::new(divider.left, divider.top, divider.right, rect.top),
            Rect::new(divider.left, rect.bottom, divider.right, divider.bottom),
        ]
    });
    for edge in [
        Rect::new(rect.left, rect.top, rect.right, top),
        Rect::new(rect.left, bottom, rect.right, rect.bottom),
        Rect::new(rect.left, top, rect.left + 1, bottom),
        Rect::new(right, top, rect.right, bottom),
    ]
    .into_iter()
    .chain(extensions.into_iter().flatten())
    .map(|edge| edge.intersection(screen))
    .filter(|edge| !edge.is_empty())
    {
        for y in edge.top..edge.bottom {
            for x in edge.left..edge.right {
                let byte = &mut frame[y as usize * (WIDTH / 8) + x as usize / 8];
                *byte ^= 0x80 >> (x as usize % 8);
            }
        }
    }
}

#[inline(never)]
fn draw_resource_icon(user: &mut User, gdi: &mut Gdi<'_>, display: DcHandle) {
    let mut module = [0; ICON_MODULE.len()];
    let resources = load_demo_module(ICON_MODULE, &mut module);
    let icon = user
        .load_icon(
            Some(&resources),
            None,
            ResourceId::Name(b"glyph"),
            DeviceProfile::Hercules,
        )
        .unwrap()
        .unwrap();
    gdi.pat_blt(display, Rect::new(68, 310, 76, 314), Rop3::WHITENESS)
        .unwrap();
    user.draw_icon(icon, gdi, display, Point::new(68, 310))
        .unwrap();
}

#[inline(never)]
fn verify_directory_wait_cursor(
    user: &mut User,
    class: ClassHandle,
    gdi: &mut Gdi<'_>,
    dc: DcHandle,
    bitmap: BitmapHandle,
    fd: &mut dcpu32_user::sysmem::Collection,
    frame: &mut [u8; HGC_FRAME_BYTES],
) {
    use dcpu32_win_user::{DirectoryWaitCursor, Error, ListBoxSpec, DDL_DRIVES, IDC_WAIT};

    let mut cursor_module = [0; CURSOR_MODULE.len()];
    cursor_module.copy_from_slice(CURSOR_MODULE);
    // Give the test cursor a numeric driver ID and a different hotspot.
    cursor_module[0x90..0x92].copy_from_slice(&((IDC_WAIT as u16) | 0x8000).to_le_bytes());
    cursor_module[0xc2] = 6;
    let mut module = [0; CURSOR_MODULE.len()];
    let driver = load_demo_module(&cursor_module, &mut module);
    let wait = user.load_cursor(None, Some(&driver), ResourceId::Number(IDC_WAIT)).unwrap().unwrap();
    let position = user.get_cursor_pos();
    user.set_cursor_pos(Point::new(24, 24)).unwrap();
    let mut show_calls = 0;
    while user.cursor_overlay().is_none() {
        user.show_cursor(true);
        show_calls += 1;
    }
    let ordinary = user.cursor_overlay().unwrap().bounds();
    let parent = user.create_window(WindowSpec {
        class, parent: None, rect: Rect::new(0, 0, 80, 60), title: b"", visible: false,
    }).unwrap();
    let list = user.create_listbox(ListBoxSpec {
        parent,
        rect: Rect::new(0, 0, 70, 32),
        visible: false,
        id: 1,
        style: dcpu32_win_user::ListBoxStyle::default(),
    }).unwrap();
    let mut frames = 0;
    let mut present = |user: &User, gdi: &Gdi<'_>| {
        let current = user.cursor_overlay().unwrap().bounds();
        if frames == 0 {
            assert_eq!(current.left, ordinary.left - 4);
        } else {
            assert_eq!(current, ordinary);
            let mut item = [0; 8];
            assert_eq!(user.get_listbox_text(list, 0, &mut item), Ok(2));
            assert_eq!(&item[..3], b"wc\0");
            assert_eq!(user.get_listbox_text(list, 1, &mut item), Err(Error::InvalidParameter));
        }
        frames += 1;
        write_frame(user, gdi, bitmap, fd, frame).map_err(Error::WindowSession)
    };
    let mut directory = PosixDirectory::open(b"/bin").unwrap();
    assert_eq!(
        user.listbox_directory_oem_with_wait_cursor(
            list, b"wC??", DDL_DRIVES, &mut directory, 1, (gdi, dc),
            DirectoryWaitCursor { shape: wait, present: &mut present },
        ),
        Ok(Some(1)),
    );
    assert_eq!(frames, 2);
    let mut drive = [0; 6];
    assert_eq!(user.get_listbox_text(list, 1, &mut drive), Ok(5));
    assert_eq!(&drive, b"[-A-]\0");
    for _ in 0..show_calls {
        user.show_cursor(false);
    }
    user.set_cursor_pos(position).unwrap();
    user.destroy_window(parent).unwrap();
}

#[inline(never)]
fn verify_cursor_module_identity(user: &mut User) -> dcpu32_win_user::CursorHandle {
    let mut storage = [0; CURSOR_MODULE.len()];
    let mut load = |resources: &Resources<'_>| {
        user.load_cursor(Some(resources), None, ResourceId::Name(b"pointer"))
            .unwrap()
            .unwrap()
    };
    let module = load_demo_module(CURSOR_MODULE, &mut storage);
    let cursor = load(&module);
    assert_eq!(cursor, load(&module));
    let replacement = load_demo_module(CURSOR_MODULE, &mut storage);
    assert_ne!(cursor, load(&replacement));
    cursor
}

#[inline(never)]
fn load_demo_module<'a>(source: &[u8], module: &'a mut [u8]) -> Resources<'a> {
    const PATH: &[u8] = b"/tmp/user-demo.ne";
    let fd = open_mode(PATH, O_WRONLY | O_CREAT | O_EXCL, 0o600).unwrap();
    write_all(fd, source).unwrap();
    close(fd).unwrap();
    let resources = load_resources(PATH, module).unwrap();
    unlink(PATH).unwrap();
    resources
}

enum ConsoleEvent {
    Byte(u8),
    Wake,
    Closed,
}

fn refresh_user_clock(user: &mut User) -> Result<u32, u32> {
    let now_us = monotonic_micros()?;
    user.advance_monotonic_time(now_us).map_err(|_| EINVAL)?;
    Ok((now_us / 1_000) as u32)
}

fn verify_user_timers(user: &mut User) {
    use dcpu32_win_user::TimerKind::System;

    let resolution = u64::from(user.get_timer_resolution());
    assert_eq!(resolution, 54_925);
    let now_us = monotonic_micros().unwrap();
    user.advance_monotonic_time(now_us).unwrap();
    assert_eq!(user.get_oem_current_time(), (user.get_tick_count() & 0xffff) * 55);
    let timer = user
        .set_timer_oem(
            System,
            None,
            0,
            83,
            Some(|_, message| {
                assert_eq!(message.id, WM_SYSTIMER);
                assert_eq!(message.window, None);
                message.wparam as i32
            }),
        )
        .unwrap();
    let deadline_us = now_us - now_us % resolution + 2 * resolution;
    assert_eq!(user.next_timer_timeout(), Some((deadline_us - now_us).div_ceil(1_000) as u32));
    let filter = MessageFilter {
        window: None,
        range: Some((WM_SYSTIMER, WM_SYSTIMER)),
    };
    let message = user
        .get_message(filter, |user| {
            let timeout = user.next_timer_timeout().unwrap();
            poll(&mut [], timeout as i32)?;
            refresh_user_clock(user)?;
            Ok::<bool, u32>(true)
        })
        .unwrap()
        .unwrap();
    assert!(monotonic_micros().unwrap() >= deadline_us);
    assert_eq!(timer, 0x4eef);
    assert_eq!(message.wparam, timer);
    assert_eq!(user.dispatch_message(message), Ok(timer as i32));
    assert_eq!(user.kill_timer_oem(System, None, timer), Ok(0x4eef));
    verify_session_timer_pool(user, message);
    write_all(1, b"USER timers verified\n").unwrap();
}

#[inline(never)]
fn verify_session_timer_pool(user: &mut User, inherited: Message) {
    use dcpu32_win_user::TimerKind::{Application, System};

    let ordinary = dcpu32_win_user::APPLICATION_TIMER_SLOTS as u32;
    let ordinary_boundary = 0x4eef + ordinary * 16;
    let slot_offset = |id| 0x4eef + (id - 1) * 16;
    assert_eq!(user.set_timer_oem(Application, None, 0, 1_000, None), Ok(slot_offset(1)));
    assert_eq!(user.set_timer_oem(Application, None, slot_offset(1), 1_000, None), Ok(slot_offset(1)));
    for id in 2..=ordinary {
        assert_eq!(user.set_timer_with_proc(None, 0, 1_000, None), Ok(id));
    }
    let child = fork().unwrap();
    if child == 0 {
        assert_eq!(user.dispatch_message(inherited), Ok(0));
        assert_eq!(user.kill_timer_oem(Application, None, slot_offset(1)), Ok(0));
        assert_eq!(user.set_timer_with_proc(None, 0, 1_000, None), Err(dcpu32_win_user::Error::Capacity));
        assert_eq!(user.set_timer_oem(Application, None, 0, 1_000, None), Ok(0));
        assert_eq!(user.set_timer_oem(System, None, 0, 1_000, None), Ok(ordinary_boundary));
        assert_eq!(user.set_timer_oem(System, None, 0, 1_000, None), Ok(slot_offset(ordinary + 2)));
        assert_eq!(user.set_timer_oem(System, None, 0, 1_000, None), Ok(0));
        assert_eq!(user.kill_timer_oem(System, None, slot_offset(ordinary + 2)), Ok(slot_offset(ordinary + 2)));
        assert_eq!(user.timer_slot_limit(), ordinary + 1);
        assert_eq!(user.kill_timer_oem(Application, None, ordinary_boundary), Ok(0));
        assert_eq!(user.kill_timer_oem(System, None, ordinary_boundary), Ok(ordinary_boundary));
        dcpu32_user::exit(0);
    }
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    assert_eq!(user.timer_slot_limit(), ordinary);
    let system = user.set_timer2(System, None, 0, 1_000, None).unwrap();
    assert_eq!((system.index(), system.oem_offset()), (ordinary, 0x4fef));
    assert_eq!(user.kill_timer2(System, None, ordinary + 1), Ok(Some(ordinary)));
    assert_eq!(user.kill_timer_oem(System, None, ordinary_boundary), Ok(0));
    for id in 1..ordinary {
        assert_eq!(user.kill_timer_oem(Application, None, slot_offset(id)), Ok(ordinary_boundary));
    }
    assert_eq!(user.kill_timer_oem(Application, None, slot_offset(ordinary)), Ok(0x4eef));
    assert_eq!(user.timer_slot_limit(), 0);
    refresh_user_clock(user).unwrap();
}

fn read_console_event(
    user: &mut User, sends: &SentMessageSource,
    dispatch_sent: impl FnOnce(&mut User) -> Result<bool, dcpu32_win_user::Error>,
) -> Result<ConsoleEvent, u32> {
    use dcpu32_user::poll::POLLHUP;

    let errno = |error| match error {
        dcpu32_win_user::Error::WindowSession(errno) => errno,
        _ => dcpu32_user::EIO,
    };
    let sync_blink = |user: &mut User, blink: &SessionCaretBlinkSource| {
        blink.synchronize(user).map_err(errno)?;
        refresh_user_clock(user).map(|_| ())
    };
    let blink = SessionCaretBlinkSource::open().map_err(errno)?;
    sync_blink(user, &blink)?;
    if user.wait_message::<u32>(|_| Ok(false))? {
        return Ok(ConsoleEvent::Wake);
    }
    let sources = SessionMessageSource::open(user).and_then(|messages| {
        SessionKeyboardSource::open_combined(user).map(|input| (messages, input))
    });
    let (messages, input) = match sources {
        Ok(sources) => sources,
        Err(_) if sends.is_ready().map_err(errno)? => {
            dispatch_sent(user).map_err(errno)?;
            return Ok(ConsoleEvent::Wake);
        }
        Err(error) => return Err(errno(error)),
    };
    let timeout = user.next_timer_timeout().map_or(-1, |millis| (millis.min(i32::MAX as u32)) as i32);
    let mut fds = [
        PollFd::new(0, POLLIN), PollFd::new(messages.fd(), POLLIN), PollFd::new(sends.fd(), POLLIN),
        PollFd::new(if user.can_receive_device_message() { input.fd() } else { -1 }, POLLIN),
        PollFd::new(blink.fd(), POLLIN),
    ];
    if poll(&mut fds, timeout)? == 0 {
        refresh_user_clock(user)?;
        return Ok(ConsoleEvent::Wake);
    }
    if fds[2].revents != 0 {
        if fds[2].revents & (POLLIN | POLLHUP) == 0 {
            return Err(dcpu32_user::EIO);
        }
        refresh_user_clock(user)?;
        dispatch_sent(user).map_err(errno)?;
        return Ok(ConsoleEvent::Wake);
    }
    if fds[4].revents != 0 {
        if fds[4].revents & POLLIN == 0 {
            return Err(dcpu32_user::EIO);
        }
        sync_blink(user, &SessionCaretBlinkSource::open().map_err(errno)?)?;
        return Ok(ConsoleEvent::Wake);
    }
    if fds[1].revents != 0 {
        if fds[1].revents & POLLIN == 0 {
            return Err(dcpu32_user::EIO);
        }
        refresh_user_clock(user)?;
        messages.receive(user).map_err(errno)?;
        return Ok(ConsoleEvent::Wake);
    }
    if fds[3].revents != 0 {
        if fds[3].revents & POLLIN == 0 {
            return Err(dcpu32_user::EIO);
        }
        refresh_user_clock(user)?;
        input.receive_one(user).map_err(errno)?;
        return Ok(ConsoleEvent::Wake);
    }
    let mut byte = [0];
    if read(0, &mut byte)? == 0 {
        return Ok(ConsoleEvent::Closed);
    }
    refresh_user_clock(user)?;
    if !user.oem_input_enabled() {
        return Ok(ConsoleEvent::Wake);
    }
    Ok(ConsoleEvent::Byte(byte[0]))
}

fn dispatch_modal_demo(
    user: &mut User,
    gdi: &mut Gdi<'_>,
    dc: DcHandle,
    message: Message,
    publish: impl FnOnce(&User, &Gdi<'_>) -> Result<(), u32>,
) -> Result<(), u32> {
    if message.id == WM_PAINT {
        draw_window(user, gdi, dc, message.window.unwrap()).map_err(|_| EINVAL)?;
        let paints = MessageFilter {
            window: None,
            range: Some((WM_PAINT, WM_PAINT)),
        };
        if user.peek_message(paints, false).is_none() {
            publish(user, gdi)?;
        }
    } else {
        user.dispatch_message_on_display(message, gdi, dc).map_err(|_| EINVAL)?;
    }
    Ok(())
}

fn read_modal_input(user: &mut User, sends: &SentMessageSource, owner: WindowHandle) -> Result<bool, u32> {
    assert!(!user.is_window_enabled(owner));
    wait_dialog_input(user, sends)
}

// Keep resource loading outside the ordinary event loop's guest stack frame.
#[inline(never)]
fn show_credits(
    user: &mut User, gdi: &mut Gdi<'_>, dc: DcHandle, bitmap: BitmapHandle,
    fd: &mut dcpu32_user::sysmem::Collection, frame: &mut [u8; HGC_FRAME_BYTES], sends: &SentMessageSource,
) -> Result<(), u32> {
    const OEM_USER: &[u8] = b"/windows/USER.EXE";
    let length = usize::try_from(dcpu32_user::stat(OEM_USER)?.st_size).map_err(|_| EINVAL)?;
    let mut bytes = alloc::vec::Vec::new();
    bytes.try_reserve_exact(length).map_err(|_| dcpu32_user::ENOMEM)?;
    bytes.resize(length, 0);
    let module = load_resources(OEM_USER, &mut bytes).map_err(|error| match error {
        dcpu32_programs::user_files::ResourceFileError::Posix(errno) => errno,
        _ => EINVAL,
    })?;
    let units = DialogUnits::from_dc(gdi, dc).map_err(|_| EINVAL)?;
    let result = user.credits_dialog(&module, units,
        |user| wait_dialog_input(user, sends),
        |user, message| dispatch_modal_demo(user, gdi, dc, message, |user, gdi| {
            publish_frame(user, gdi, bitmap, fd, frame)
        }),
    ).map_err(|error| match error {
        dcpu32_win_user::DialogBoxError::Adapter(errno) => errno,
        _ => EINVAL,
    })?;
    if result == Some(1) {
        write_all(1, b"USER credits closed\n")?;
    }
    Ok(())
}

#[inline(always)]
fn wait_dialog_input(user: &mut User, sends: &SentMessageSource) -> Result<bool, u32> {
    match read_console_event(user, sends, |user| sends.dispatch(user))? {
        ConsoleEvent::Byte(byte) => dialog_input(user, byte).map(|_| true),
        ConsoleEvent::Wake => Ok(true),
        ConsoleEvent::Closed => Ok(false),
    }
}

fn dialog_input(user: &mut User, byte: u8) -> Result<(), u32> {
    match byte {
        b'\t' => user.post_key(9, true),
        b'\r' | b'\n' => user.post_key(0x0d, true),
        b' ' if user
            .get_focus()
            .is_some_and(|window| user.get_class_name(window) == Ok(&b"BUTTON"[..])) =>
        {
            user.post_key(0x20, true).map_err(|_| EINVAL)?;
            user.post_key(0x20, false)
        }
        0x1b => user.post_key(0x1b, true),
        0x7f => user.post_character('\u{8}'),
        byte => user.post_character(char::from(byte)),
    }
    .map_err(|_| EINVAL)
}

fn read_console(
    user: &mut User,
    sends: &SentMessageSource,
    workspace: WindowHandle,
    edit: WindowHandle,
    button: WindowHandle,
    gdi: &mut Gdi<'_>,
    dc: DcHandle,
) -> Result<bool, u32> {
    let byte = match read_console_event(user, sends, |user| sends.dispatch_on_display(user, gdi, dc))? {
        ConsoleEvent::Byte(byte) => byte,
        ConsoleEvent::Wake => return Ok(true),
        ConsoleEvent::Closed => return Ok(false),
    };
    if user
        .get_active_window()
        .is_some_and(|window| user.get_dialog_procedure(window).is_ok())
    {
        return dialog_input(user, byte).map(|_| true);
    }
    if user.get_focus() == Some(edit) {
        match byte {
            0x1b => {
                user.set_focus(user.get_active_window()).unwrap();
            }
            0x7f => {
                user.post_character('\u{8}').unwrap();
            }
            byte => {
                user.post_character(char::from(byte)).unwrap();
            }
        }
        return Ok(true);
    }
    match byte {
        b'e' => user.set_focus(Some(edit)).map(|_| ()),
        b'b' => {
            user.set_focus(Some(button)).unwrap();
            user.post_key(0x20, true).unwrap();
            user.post_key(0x20, false)
        }
        // The console has no mouse. Feed USER the same pointer event that a
        // pointing device would report at the first menu item.
        b'p' => user.post_mouse(WM_LBUTTONDOWN, Point::new(FRONT.left + 1, FRONT.top + 1), 1),
        b's' => {
            user.set_system_menu_enabled(workspace, true).unwrap();
            user.post_mouse(WM_LBUTTONDOWN, Point::new(BACK.left + 1, BACK.top + 1), 1)
        }
        b'x' => {
            user.post_key(0x26, true).unwrap();
            user.post_key(0x0d, true)
        }
        b't' => {
            if !user.destroy_caret() {
                if let Some(owner) = user.get_focus() {
                    user.create_caret(
                        owner,
                        CaretShape::Solid {
                            width: 2,
                            height: 12,
                        },
                        gdi,
                    )
                    .unwrap();
                    user.set_caret_pos(Point::new(20, 12)).unwrap();
                    user.show_caret(Some(owner));
                }
            }
            Ok(())
        }
        0x1b => user.post_key(0x1b, true),
        byte => user.post_character(char::from(byte)),
    }
    .unwrap();
    Ok(true)
}

fn setup_proc(user: &mut User, message: Message) -> i32 {
    let dialog = message.window.unwrap();
    match message.id {
        WM_ACTIVATE if message.wparam != 0 => {
            verify_setup_input(user, dialog);
            0
        }
        WM_VSCROLL => update_setup_scrollbar(user, dialog, message),
        WM_COMMAND if message.wparam == CUSTOM_BUTTON_ID => {
            custom_button_notice(user, dialog, message)
        }
        WM_INITDIALOG => {
            initialize_setup(user, dialog, message.wparam);
            write_all(1, b"USER dialog initialized verified\n").unwrap();
            1
        }
        WM_COMMAND if message.wparam == IDOK && message.lparam == BN_CLICKED => {
            if let Some(source) = message.source_window {
                assert_eq!(Some(source), user.get_dlg_item(dialog, IDOK).unwrap());
            }
            write_all(1, b"USER dialog button verified\n").unwrap();
            user.destroy_window(dialog).unwrap();
            1
        }
        WM_COMMAND if message.wparam == IDCANCEL => {
            user.destroy_window(dialog).unwrap();
            1
        }
        _ => 0,
    }
}

fn modal_setup_proc(user: &mut User, message: Message) -> i32 {
    let dialog = message.window.unwrap();
    match message.id {
        WM_ACTIVATE if message.wparam != 0 => {
            verify_setup_input(user, dialog);
            0
        }
        WM_VSCROLL => update_setup_scrollbar(user, dialog, message),
        WM_COMMAND if message.wparam == CUSTOM_BUTTON_ID => {
            custom_button_notice(user, dialog, message)
        }
        WM_INITDIALOG => {
            initialize_setup(user, dialog, message.wparam);
            write_all(1, b"USER modal initialized verified\n").unwrap();
            1
        }
        WM_SHOWWINDOW if message.lparam == SW_PARENTOPENING => {
            user.set_dialog_message_result(dialog, 0x2345_6789).unwrap();
            0
        }
        WM_SHOWWINDOW if message.wparam == 0 && message.lparam == 0
            && user.window_data(dialog) == Ok(1) => {
            user.set_window_data(dialog, 2).unwrap();
            user.end_dialog(dialog, 0x7654_3210).unwrap();
            0
        }
        WM_COMMAND if message.wparam == IDOK => {
            let owner = user.get_window_owner(dialog).unwrap().unwrap();
            assert!(!user.is_window_enabled(owner));
            user.set_window_data(dialog, 1).unwrap();
            user.end_dialog(dialog, 0x1234_5678).unwrap();
            assert_eq!(user.window_data(dialog), Ok(2));
            assert!(user.is_window(dialog));
            assert_eq!(user.send_message(dialog, WM_SHOWWINDOW, 1, SW_PARENTOPENING), Ok(0x2345_6789));
            assert!(!user.is_window_visible(dialog));
            assert!(user.is_window_enabled(owner));
            assert_eq!(user.get_active_window(), Some(owner));
            1
        }
        WM_COMMAND if message.wparam == IDCANCEL => {
            user.end_dialog(dialog, IDCANCEL as i32).unwrap();
            1
        }
        _ => 0,
    }
}

fn initialize_setup(user: &mut User, dialog: WindowHandle, initial: u32) {
    assert!(!user.is_window_visible(dialog));
    let custom = user
        .get_dlg_item(dialog, CUSTOM_BUTTON_ID)
        .unwrap()
        .unwrap();
    user.set_window_data(custom, CUSTOM_BUTTON_PANEL).unwrap();
    let frame = user.get_dlg_item(dialog, 8).unwrap().unwrap();
    let style = user.get_window_long(frame, dcpu32_win_user::GWL_STYLE).unwrap();
    let fill = (style & !0x1f) | 4;
    assert_eq!(user.set_window_long(frame, dcpu32_win_user::GWL_STYLE, fill), Ok(style));
    assert_eq!(user.set_window_word(frame, dcpu32_win_user::GWL_STYLE, style), Ok(fill));
    assert_eq!(
        user.send_message(frame, WM_NCHITTEST, 0, 0),
        Ok(HTTRANSPARENT)
    );
    let label = user.get_dlg_item(dialog, 0xffff).unwrap().unwrap();
    assert_eq!(user.get_class_name(label), Ok(&b"STATIC"[..]));
    let label_style = user.get_window_long(label, dcpu32_win_user::GWL_STYLE).unwrap();
    let user_item = (label_style & !0x1f) | 10;
    assert_eq!(user.set_window_long(label, dcpu32_win_user::GWL_STYLE, user_item), Ok(label_style));
    assert_eq!(user.get_window_long(label, dcpu32_win_user::GWL_STYLE), Ok(user_item));
    assert_eq!(user.set_window_word(label, dcpu32_win_user::GWL_STYLE, label_style), Ok(user_item));
    let edit = user.get_dlg_item(dialog, 0x1234).unwrap().unwrap();
    assert_eq!(initial, edit.raw());
    let format = user.get_edit_rect(edit).unwrap();
    assert!(format.right > format.left && format.bottom > format.top);
    user.send_message(edit, dcpu32_win_user::WM_SETREDRAW, 0, 0).unwrap();
    assert!(user.get_window_long(edit, dcpu32_win_user::GWL_STYLE).unwrap() & 0x1000_0000 != 0);
    user.send_message(edit, dcpu32_win_user::WM_SETREDRAW, 1, 0).unwrap();
    let style = user.get_window_long(edit, dcpu32_win_user::GWL_STYLE).unwrap();
    let client = user.get_client_rect(edit).unwrap();
    let toggled = style ^ (dcpu32_win_user::WS_BORDER | dcpu32_win_user::ES_NOHIDESEL);
    assert_eq!(user.set_window_word(edit, dcpu32_win_user::GWL_STYLE, toggled), Ok(style));
    assert_ne!(user.get_client_rect(edit).unwrap(), client);
    assert_eq!(user.set_window_long(edit, dcpu32_win_user::GWL_STYLE, style), Ok(toggled));
    assert_eq!(user.get_client_rect(edit), Ok(client));
    assert_eq!(user.get_window_text(edit), Ok(&b""[..]));
    user.set_dlg_item_int(dialog, 0x1234, i32::MIN as u32, true)
        .unwrap();
    assert_eq!(user.get_window_text(edit), Ok(&b"-2147483648"[..]));
    assert_eq!(
        user.get_dlg_item_int(dialog, 0x1234, true),
        Ok((i32::MIN as u32, true))
    );
    user.set_dlg_item_text(dialog, 0x1234, b"4294967295!")
        .unwrap();
    assert_eq!(
        user.get_dlg_item_int(dialog, 0x1234, false),
        Ok((u32::MAX, false))
    );
    user.set_dlg_item_text(dialog, 0x1234, b"").unwrap();
    write_all(1, b"USER dialog integers verified\n").unwrap();
    let mut pattern = *b"a:\\bin\\c*\0";
    assert_eq!(user.dlg_dir_list_oem(
        dialog, &mut pattern, 6, 0, dcpu32_win_user::DDL_DRIVES, DEMO_DOS_DRIVES,
        open_demo_dialog_directory,
    ), Ok(true));
    assert_eq!(&pattern[..3], b"c*\0");
    assert_eq!(getcwd(&mut [0; 32]).unwrap(), b"/bin");
    assert_eq!(
        user.send_dlg_item_message(dialog, 6, LB_GETCOUNT, 0, 0),
        Ok(4)
    );
    let list = user.get_dlg_item(dialog, 6).unwrap().unwrap();
    let mut missing = *b"/missing-user-dir\0";
    assert_eq!(user.dlg_dir_list_oem(
        dialog, &mut missing, 6, 0, 0, DEMO_DOS_DRIVES, open_demo_dialog_directory,
    ), Ok(false));
    assert_eq!(&missing, b"/missing-user-dir\0");
    assert_eq!(user.send_message(list, LB_GETCOUNT, 0, 0), Ok(4));
    let mut drive = [0; 6];
    assert_eq!(user.get_listbox_text(list, 3, &mut drive), Ok(5));
    assert_eq!(&drive, b"[-A-]\0");
    assert_eq!(user.delete_listbox_string(list, 3), Ok(3));
    assert_eq!(
        user.send_dlg_item_message(dialog, 6, LB_SETCURSEL, 0, 0),
        Ok(0)
    );
    let mut selected = [0; 4];
    assert_eq!(
        user.dlg_dir_select(dialog, 6, &mut selected),
        Ok(Some(false))
    );
    assert_eq!(&selected, b"cat\0");
    let mut selected_oem = [0; 5];
    assert_eq!(
        user.dlg_dir_select_oem(dialog, 6, &mut selected_oem),
        Ok(Some(false))
    );
    assert_eq!(&selected_oem, b"cat.\0");
    let mut missing_mask = *b"A:missing-user-dir/c*\0";
    assert_eq!(user.dlg_dir_list_oem(
        dialog, &mut missing_mask, 6, 0, 0, DEMO_DOS_DRIVES, open_demo_dialog_directory,
    ), Ok(true));
    assert_eq!(&missing_mask[..3], b"c*\0");
    assert_eq!(getcwd(&mut [0; 32]).unwrap(), b"/bin");
    assert_eq!(user.send_message(list, LB_GETCOUNT, 0, 0), Ok(3));
    let mut unavailable = *b"B:*.TXT\0";
    assert_eq!(user.dlg_dir_list_oem(
        dialog, &mut unavailable, 6, 0, 0, DEMO_DOS_DRIVES, open_demo_dialog_directory,
    ), Ok(true));
    assert_eq!(&unavailable, b"B:*.TXT\0");
    assert_eq!(user.send_message(list, LB_GETCOUNT, 0, 0), Ok(3));
    write_all(1, b"USER directory via POSIX 9P verified\n").unwrap();
}

fn open_demo_dialog_directory(drive: Option<u8>, path: &[u8]) -> Result<Option<PosixDirectory>, u32> {
    // Drive A uses the guest POSIX root and its current working directory.
    assert!(matches!(drive, None | Some(b'A')));
    PosixDirectory::open_for_dialog(path)
}

fn verify_setup_input(user: &mut User, dialog: WindowHandle) {
    let checked = PropertyKey::Name(b"setup-input-checked");
    if user.get_prop(dialog, checked).unwrap().is_some() {
        return;
    }
    assert_eq!(user.get_class_name(dialog), Ok(&b"#32770"[..]));
    user.set_prop(dialog, checked, 1).unwrap();
    assert_eq!(user.window_from_point(Point::new(610, 188)), Some(dialog));
    write_all(1, b"USER group box verified\n").unwrap();
    let edit = user.get_dlg_item(dialog, 0x1234).unwrap().unwrap();
    let list = user.get_dlg_item(dialog, 6).unwrap().unwrap();
    let style = user.get_window_long(list, dcpu32_win_user::GWL_STYLE).unwrap();
    assert_ne!(style & dcpu32_win_user::WS_VSCROLL, 0);
    let client = user.get_client_rect(list).unwrap();
    let toggled = style ^ dcpu32_win_user::WS_BORDER;
    assert_eq!(user.set_window_long(list, dcpu32_win_user::GWL_STYLE, toggled), Ok(style));
    assert_ne!(user.get_client_rect(list).unwrap(), client);
    assert_eq!(user.set_window_long(list, dcpu32_win_user::GWL_STYLE, style), Ok(toggled));
    assert_eq!(user.get_client_rect(list), Ok(client));
    assert_eq!(user.set_window_word(list, dcpu32_win_user::GWL_STYLE, style ^ 2), Ok(style));
    assert_eq!(user.set_window_long(list, dcpu32_win_user::GWL_STYLE, style), Ok(style ^ 2));
    let mut directory = PosixDirectory::open(b".").unwrap();
    assert_eq!(
        user.listbox_directory(list, b"w*", 0, &mut directory),
        Ok(1)
    );
    assert_eq!(user.get_scroll_range(list), Ok((0, 100)));
    assert_eq!(user.send_message(list, LB_SETCURSEL, 0, 0), Ok(0));
    verify_setup_drag(user, list);
    assert_eq!(user.send_message(list, WM_VSCROLL, SB_TOP, 0), Ok(0));
    assert_eq!(user.send_message(list, LB_SETCURSEL, 1, 0), Ok(1));
    assert!(user
        .is_dialog_message(dialog, Message::window(list, WM_KEYDOWN, 0x26, 0))
        .unwrap());
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(1));
    assert!(user
        .is_dialog_message(dialog, Message::window(list, WM_KEYUP, 0x26, 0))
        .unwrap());
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(0));
    let okay = user.get_dlg_item(dialog, IDOK).unwrap().unwrap();
    assert!(user
        .is_dialog_message(dialog, Message::window(okay, WM_KEYDOWN, 0x25, 0))
        .unwrap());
    assert_eq!(user.get_focus(), Some(edit));
    write_all(1, b"USER dialog navigation verified\n").unwrap();
    assert_eq!(user.send_message(list, LB_SETCURSEL, 1, 0), Ok(1));
    assert_eq!(user.send_message(list, WM_VSCROLL, SB_LINEDOWN, 0), Ok(0));
    assert_eq!(user.get_scroll_pos(list), Ok(100));
    write_all(1, b"USER listbox scroll verified\n").unwrap();
    let scrollbar = user.get_dlg_item(dialog, 7).unwrap().unwrap();
    assert_eq!(user.get_class_word(scrollbar, dcpu32_win_user::GCW_STYLE), Ok(0x000b));
    user.set_scroll_range(scrollbar, -100_000, 100_000, false)
        .unwrap();
    assert_eq!(user.send_message(scrollbar, WM_KEYDOWN, 0x22, 0), Ok(0));
    assert_eq!(user.get_scroll_pos(scrollbar), Ok(50_000));
    write_all(1, b"USER scrollbar notification verified\n").unwrap();
}

fn custom_button_notice(user: &mut User, dialog: WindowHandle, message: Message) -> i32 {
    assert_eq!(
        message.source_window,
        user.get_dlg_item(dialog, CUSTOM_BUTTON_ID).unwrap()
    );
    match message.lparam {
        BN_PAINT => write_all(1, b"USER custom button paint requested\n").unwrap(),
        BN_DISABLE => write_all(1, b"USER custom button disabled paint requested\n").unwrap(),
        _ => {}
    }
    1
}

fn verify_setup_drag(user: &mut User, list: WindowHandle) {
    use dcpu32_win_user::{GWL_STYLE, LBN_SELCHANGE, WH_CALLWNDPROC};

    let style = user.get_window_long(list, GWL_STYLE).unwrap();
    user.set_window_long(list, GWL_STYLE, style | 1).unwrap();
    user.set_window_data(list, 0).unwrap();
    let previous_hook = user.set_windows_hook(WH_CALLWNDPROC, Some(|user, message, _| {
        if message.id == WM_COMMAND && message.wparam == 6 && message.lparam == LBN_SELCHANGE {
            let list = message.source_window.unwrap();
            assert_eq!(user.get_parent(list), Ok(message.window));
            assert_eq!(user.get_capture(), None);
            assert_eq!(dcpu32_programs::user_files::get_session_capture(), Ok(None));
            let notifications = user.window_data(list).unwrap();
            assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(if notifications == 0 { 3 } else { -1 }));
            user.set_window_data(list, notifications + 1).unwrap();
        }
        false
    })).unwrap();
    refresh_user_clock(user).unwrap();
    let below = Point::new(2, user.get_client_rect(list).unwrap().bottom + 4);
    for (id, point) in [
        (WM_LBUTTONDOWN, Point::new(2, 2)),
        (WM_MOUSEMOVE, below),
    ] {
        let mut message = Message::window(list, id, u32::from(id == WM_LBUTTONDOWN), 0);
        message.client_point = point;
        assert_eq!(user.dispatch_message(message), Ok(0));
    }
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(0));
    assert_eq!(user.get_scroll_pos(list), Ok(0));
    verify_listbox_repeat(user, list);
    assert_eq!(user.get_scroll_pos(list), Ok(100));
    let mut release = Message::window(list, WM_LBUTTONUP, 0, 0);
    release.client_point = Point::new(-1, below.y);
    assert_eq!(user.dispatch_message(release), Ok(0));
    assert_eq!(user.kill_system_timer(Some(list), 1), Ok(false));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(3));
    assert_eq!(user.get_capture(), None);
    assert_eq!(user.window_data(list), Ok(1));
    for (id, x) in [(WM_LBUTTONDOWN, 2), (WM_MOUSEMOVE, -1)] {
        let mut message = Message::window(list, id, 1, 0);
        message.client_point = Point::new(x, 2);
        assert_eq!(user.dispatch_message(message), Ok(0));
    }
    verify_listbox_repeat(user, list);
    release.client_point = Point::new(2, 2);
    assert_eq!(user.dispatch_message(release), Ok(0));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(-1));
    assert_eq!(user.window_data(list), Ok(2));
    user.set_windows_hook(WH_CALLWNDPROC, previous_hook).unwrap();
    user.set_window_long(list, GWL_STYLE, style).unwrap();
    write_all(1, b"USER listbox drag verified\n").unwrap();
}

#[inline(never)]
fn verify_listbox_repeat(user: &mut User, list: WindowHandle) {
    let filter = MessageFilter::from_oem_bounds(Some(list), WM_SYSTIMER, WM_SYSTIMER);
    write_all(1, b"USER listbox repeat waiting\n").unwrap();
    let repeat = user.get_message(filter, |user| {
        poll(&mut [], user.next_timer_timeout().unwrap() as i32)?;
        refresh_user_clock(user)?;
        Ok::<bool, u32>(true)
    }).unwrap().unwrap();
    assert_eq!(repeat.wparam, 1);
    assert_eq!(user.dispatch_message(repeat), Ok(0));
}

fn update_setup_scrollbar(user: &mut User, dialog: WindowHandle, message: Message) -> i32 {
    let scrollbar = user.get_dlg_item(dialog, 7).unwrap().unwrap();
    assert_eq!(message.source_window, Some(scrollbar));
    assert_eq!(message.wparam, SB_PAGEDOWN);
    assert_eq!(user.set_scroll_pos(scrollbar, 50_000, true), Ok(0));
    1
}

// The demo uses the same 8×14 glyphs as Hercules text mode. GDI takes a
// Windows 1.x FNT, whose bitmap stores all glyphs side by side in each row.
const fn menu_font() -> [u8; FONT_BITS + MDA_GLYPHS.len()] {
    let mut bytes = [0; FONT_BITS + MDA_GLYPHS.len()];
    bytes[1] = 1;
    let size = (bytes.len() as u16).to_le_bytes();
    bytes[2] = size[0];
    bytes[3] = size[1];
    bytes[68] = 14;
    bytes[70] = 96;
    bytes[72] = 96;
    bytes[74] = 12;
    bytes[83] = 0x90;
    bytes[84] = 1;
    bytes[86] = 8;
    bytes[88] = 14;
    bytes[91] = 8;
    bytes[93] = 8;
    bytes[96] = 255;
    bytes[97] = b'?';
    bytes[98] = b' ';
    bytes[100] = 1;
    bytes[105] = 117;
    bytes[113] = FONT_BITS as u8;
    bytes[117] = b'M';
    bytes[118] = b'D';
    bytes[119] = b'A';
    let mut glyph = 0;
    while glyph < 256 {
        let mut row = 0;
        while row < 14 {
            bytes[FONT_BITS + row * 256 + glyph] = MDA_GLYPHS[glyph * 14 + row];
            row += 1;
        }
        glyph += 1;
    }
    bytes
}

fn panel_proc(user: &mut User, message: Message) -> i32 {
    panel_proc_impl(user, message, None)
}

fn panel_proc_on_display(user: &mut User, message: Message, gdi: &mut Gdi<'_>, dc: DcHandle) -> i32 {
    panel_proc_impl(user, message, Some((gdi, dc)))
}

fn panel_proc_impl(
    user: &mut User,
    message: Message,
    display: Option<(&mut Gdi<'_>, DcHandle)>,
) -> i32 {
    if matches!(message.id, WM_SHOWWINDOW | WM_SETVISIBLE) {
        let window = message.window.unwrap();
        if user.get_window_text(window) == Ok(&b"Query popup"[..]) {
            let event = match (message.id, message.wparam, message.lparam, user.is_window_visible(window)) {
                (WM_SETVISIBLE, 1, 0, true) => 1,
                (WM_SHOWWINDOW, 0, 0, true) => 2,
                (WM_SETVISIBLE, 0, 0, false) => 3,
                (WM_SHOWWINDOW, 0, SW_PARENTCLOSING, true) => 4,
                (WM_SHOWWINDOW, 1, SW_PARENTOPENING, false) => 5,
                (WM_SHOWWINDOW, 0, SW_OTHERZOOM, true) => 6,
                (WM_SHOWWINDOW, 1, SW_OTHERUNZOOM, false) => 7,
                _ => panic!("unexpected popup visibility notification"),
            };
            let history = user.window_data(window).unwrap();
            user.set_window_data(window, history * 10 + event).unwrap();
        }
    }
    if message.id == dcpu32_win_user::WM_QUERYOPEN {
        let window = message.window.unwrap();
        assert!(user.is_iconic(window));
        assert_eq!((message.wparam, message.lparam), (0, 0));
        if user.get_prop(window, VETO_ICON_OPEN) == Ok(Some(1)) {
            return 0;
        }
    }
    if message.id == dcpu32_win_user::WM_NCCALCSIZE {
        let window = message.window.unwrap();
        let proposed = user.non_client_calc_rect(window).unwrap();
        if user.get_client_rect(WindowHandle::DESKTOP) == Ok(proposed)
            || user.get_window_text(window) == Ok(&b"Replacement"[..])
        {
            let result = user.def_window_proc(message);
            let mut client = user.non_client_calc_rect(window).unwrap();
            client.left += 2;
            user.set_non_client_calc_rect(window, client).unwrap();
            return result;
        }
    }
    if message.id == WM_SIZE && matches!(message.wparam, SIZEZOOMHIDE | SIZEZOOMSHOW) {
        let window = message.window.unwrap();
        if user.window_data(window) == Ok(FRONT_PANEL) {
            let client = user.get_client_rect(window).unwrap();
            assert_eq!(
                message.client_point,
                Point::new(client.right, client.bottom)
            );
            let zooming = message.wparam == SIZEZOOMHIDE;
            assert!(user.is_window_visible(window));
            let label = if zooming {
                &b"USER zoom peer hidden\n"[..]
            } else {
                &b"USER zoom peer shown\n"[..]
            };
            write_all(1, label).unwrap();
        }
    }
    if message.id == WM_COMMAND && message.wparam == BUTTON_ID && message.lparam == BN_CLICKED
    {
        let button = message.source_window.unwrap();
        if user.send_message(button, BM_GETCHECK, 0, 0) == Ok(1) {
            write_all(1, b"USER button checked verified\n").unwrap();
        }
    }
    if message.id == WM_COMMAND && message.wparam == EDIT_ID && message.lparam == EN_CHANGE {
        let edit = message.source_window.unwrap();
        if user.get_window_text(edit) == Ok(&b"X"[..]) {
            write_all(1, b"USER edit text verified\n").unwrap();
        }
    }
    if message.id == WM_INITMENUPOPUP {
        let label = if message.lparam >> 16 == 1 {
            &b"USER system popup initialization verified\n"[..]
        } else {
            &b"USER popup initialization verified\n"[..]
        };
        write_all(1, label).unwrap();
    }
    if message.id == WM_SYSCOMMAND && message.wparam == SC_CLOSE {
        write_all(1, b"USER system menu close verified\n").unwrap();
        return user
            .send_message(message.window.unwrap(), WM_CLOSE, 0, 0)
            .unwrap();
    }
    if message.id == WM_COMMAND && message.lparam == 1 << 16 {
        match message.wparam {
            CLOSE_PANEL => {
                write_all(1, b"USER accelerator command verified\n").unwrap();
                let _ = user.send_message(message.window.unwrap(), WM_CLOSE, 0, 0);
            }
            QUIT_DEMO => user.post_quit_message(0),
            MODIFIED_KEY_DEMO => write_all(1, b"USER Shift accelerator verified\n").unwrap(),
            _ => {}
        }
        return 0;
    }
    if let Some((gdi, dc)) = display {
        user.def_window_proc_on_display(message, gdi, dc)
    } else {
        user.def_window_proc(message)
    }
}

fn draw_window(
    user: &mut User,
    gdi: &mut Gdi<'_>,
    dc: DcHandle,
    window: WindowHandle,
) -> Result<(), dcpu32_win_user::Error> {
    let panel = match user.window_data(window) {
        Ok(panel) => panel,
        Err(dcpu32_win_user::Error::InvalidParameter) => 0, // No application storage on this window.
        Err(error) => return Err(error),
    };
    let bounds = user.get_client_rect(window)?;
    if panel == CUSTOM_BUTTON_PANEL {
        user.send_message(window, WM_PAINT, 0, 0)?;
        user.paint(window, gdi, dc, |gdi, dc, _| {
            gdi.pat_blt(dc, bounds, Rop3::BLACKNESS)?;
            gdi.pat_blt(
                dc,
                Rect::new(3, 3, bounds.right - 3, bounds.bottom - 3),
                Rop3::WHITENESS,
            )?;
            gdi.set_text_color(dc, ColorRef::BLACK)?;
            draw_text(
                gdi,
                dc,
                Rect::new(4, 4, bounds.right - 4, bounds.bottom - 3),
                b"A\tA",
                TextFormat {
                    tab_columns: core::num::NonZeroU32::new(3),
                    ..TextFormat::default()
                },
            )?;
            Ok(())
        })?;
        return scroll_demo_mark(user, window, gdi, dc);
    }
    user.paint(window, gdi, dc, |gdi, dc, paint| {
        if paint.erase_background && window != WindowHandle::DESKTOP {
            let fill = if panel != 0 {
                Rop3::BLACKNESS
            } else {
                Rop3::WHITENESS
            };
            gdi.pat_blt(dc, bounds, fill)?;
        }
        match panel {
            FRONT_PANEL => {
                gdi.pat_blt(dc, Rect::new(0, 0, bounds.right, 9), Rop3::WHITENESS)?;
                for x in [30, 110, 190, 270] {
                    gdi.pat_blt(dc, Rect::new(x, 63, x + 58, 133), Rop3::WHITENESS)?;
                }
            }
            CHILD_PANEL => {
                gdi.pat_blt(dc, Rect::new(12, 11, 120, 17), Rop3::WHITENESS)?;
                gdi.pat_blt(dc, Rect::new(12, 27, 87, 33), Rop3::WHITENESS)?;
            }
            _ if window != WindowHandle::DESKTOP => {
                gdi.pat_blt(dc, Rect::new(0, 0, bounds.right, 9), Rop3::BLACKNESS)?;
            }
            _ => {}
        }
        Ok(())
    })
}

#[inline(never)]
fn scroll_demo_mark(
    user: &mut User,
    window: WindowHandle,
    gdi: &mut Gdi<'_>,
    dc: DcHandle,
) -> Result<(), dcpu32_win_user::Error> {
    let strip = Rect::new(6, 17, 22, 19);
    let client = user.get_dc(Some(window), gdi, dc)?;
    let mark = gdi.pat_blt(client, Rect::new(8, 17, 9, 18), Rop3::BLACKNESS);
    user.release_dc(Some(window), client, gdi)?;
    mark?;
    let outer = user.get_window_dc(window, gdi, dc)?;
    let mark = gdi.pat_blt(outer, Rect::new(8, 18, 9, 19), Rop3::BLACKNESS);
    user.release_dc_by_handle(outer, gdi)?;
    mark?;
    user.scroll_window(
        window,
        ScrollWindowSpec {
            delta: Point::new(4, 0),
            area: Some(strip),
            clip: None,
        },
        gdi,
        dc,
    )?;
    let paint = user.begin_paint_dc(window, gdi, dc)?;
    let drawn = gdi.pat_blt(paint.dc(), strip, Rop3::WHITENESS);
    let ended = user.end_paint(&paint, gdi);
    drawn?;
    ended
}
