#![no_std]
#![no_main]

use dcpu32_gdi::{
    font::RasterFont, BitmapHandle, BrushHandle, ColorRef, DcHandle, DeviceProfile,
    DeviceRequest, DeviceTarget, Gdi, Rect, Rop3,
};
use dcpu32_programs::{
    hgc::{activate_device, pack_frame},
    io::{number, write_all},
    startup::Startup,
    user_files::{load_resources, receive_session_messages, PosixDirectory, SentMessageSource, SessionMessageSource},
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
    draw_text, get_current_time, load_accelerators,
    rects::{fill_rect, frame_rect, invert_rect},
    resources::{load_bitmap, load_string, ResourceId, Resources},
    ButtonKind, ButtonSpec, CaretShape, Class, ClassDcStyle, ClassHandle, CursorHandle,
    DialogSpec, DialogTemplate, DialogUnits, EditSpec, KeyModifiers, MenuSelector, Message,
    MessageFilter, Point, PropertyKey, User, WindowHandle, WindowSpec, WindowTextHandlers,
    BM_GETCHECK, BN_CLICKED, BN_DISABLE, BN_PAINT, EN_CHANGE, HTCAPTION, HTGROWBOX,
    HTTRANSPARENT, IDCANCEL, IDOK, LB_GETCOUNT, LB_GETCURSEL, LB_SETCURSEL, SB_LINEDOWN,
    SB_PAGEDOWN, SB_TOP, SC_CLOSE, SC_MOVE, SC_SIZE, WM_CHAR, WM_CLOSE, WM_COMMAND,
    WM_INITDIALOG, WM_INITMENUPOPUP, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCHITTEST, WM_NCLBUTTONDOWN, WM_NCMOUSEMOVE, WM_PAINT,
    WM_QUIT, WM_SYSCOMMAND, WM_SYSTIMER, WM_TIMER, WM_USER, WM_VSCROLL,
};
use dcpu32_win_user::{
    ControlColor, MessageBoxSpec, COLOR_BACKGROUND, COLOR_MENU, IDNO, MB_DEFBUTTON2,
    MB_ICONQUESTION, MB_SYSTEMMODAL, MB_YESNO, WM_CTLCOLOR,
};
use dcpu32_win_user::{
    ScrollWindowSpec, ShowWindowMode, TextFormat, TileColumn, MK_LBUTTON, MK_RBUTTON, SC_ZOOM,
    SIZEZOOMHIDE, SIZEZOOMSHOW, SM_CXSCREEN, SM_CYMENU, SM_CYSCREEN, SM_FULLSCREEN,
    SM_MOUSEPRESENT, SM_SWAPBUTTON, WM_RBUTTONDOWN, WM_SIZE, WS_CAPTION, WS_SIZEBOX,
};

const BACK: Rect = Rect::new(40, 30, 400, 250);
const FRONT: Rect = Rect::new(200, 100, 580, 300);
const CHILD: Rect = Rect::new(24, 54, 160, 100);
const FRONT_PANEL: u32 = 2;
const CHILD_PANEL: u32 = 3;
const CUSTOM_BUTTON_PANEL: u32 = 4;
const CUSTOM_BUTTON_ID: u32 = 5;
const CLOSE_PANEL: u32 = 1;
const QUIT_DEMO: u32 = 2;
const EDIT_ID: u32 = 0x1_0003;
const BUTTON_ID: u32 = 0x1_0004;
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

static mut WINDOWS: User = User::new(WIDTH as i32, HEIGHT as i32)
    .with_window_session(dcpu32_programs::user_files::window_session());
static mut GDI: Gdi<'static> = Gdi::new();
static mut PIXELS: [u32; WIDTH * HEIGHT] = [0; WIDTH * HEIGHT];
static mut FRAME: [u8; HGC_FRAME_BYTES] = [0; HGC_FRAME_BYTES];
static mut RESOURCE_BITMAP: [u8; 4] = [0; 4];
const CLIPBOARD_BITMAP_BITS: [u8; 12] = [0x81, 0x40, 0x80, 0, 0x42, 0x20, 0, 0, 0x24, 0x10, 0x80, 0];
const CLIPBOARD_RENDERED_BITS: [u8; 12] = [0x11, 0x22, 0x80, 0, 0x33, 0x44, 0, 0, 0x55, 0x66, 0x80, 0];
static mut CLIPBOARD_BITMAP_SOURCE: [u8; 12] = CLIPBOARD_BITMAP_BITS;
static mut CLIPBOARD_BITMAP_RENDER: [u8; 12] = CLIPBOARD_RENDERED_BITS;
static mut CLIPBOARD_BITMAP_RECEIVED: [u8; 64] = [0; 64];
static mut CLIPBOARD_BITMAP_RECEIVED_LATE: [u8; 64] = [0; 64];
static mut CLIPBOARD_RENDER_GDI: Gdi<'static> = Gdi::new();

dcpu32_programs::entry!(run);

fn run(_: &Startup<'_>) -> i32 {
    verify_registered_messages();
    // The guest entry point is single-threaded. These workspaces are disjoint
    // and remain owned by this invocation.
    let user = unsafe { &mut *core::ptr::addr_of_mut!(WINDOWS) };
    verify_clipboard_data(user);
    let gdi = unsafe { &mut *core::ptr::addr_of_mut!(GDI) };
    verify_clipboard_bitmap(user, gdi);
    verify_clipboard_rendering(user);
    let pixels = unsafe { &mut *core::ptr::addr_of_mut!(PIXELS) };
    let frame = unsafe { &mut *core::ptr::addr_of_mut!(FRAME) };
    let mut resource_bitmap = Some(unsafe { &mut *core::ptr::addr_of_mut!(RESOURCE_BITMAP) });

    let boot_millis = refresh_user_clock(user).unwrap();
    user.post_message(Message::application(WM_USER, 0, 0))
        .unwrap();
    let message = user.peek_message(MessageFilter::default(), true).unwrap();
    assert_eq!(
        (message.id, user.get_message_time()),
        (WM_USER, boot_millis)
    );
    let mut digits = [0; 20];
    write_all(1, b"USER boot clock ").unwrap();
    write_all(1, number(u64::from(boot_millis), &mut digits)).unwrap();
    write_all(1, b"\n").unwrap();
    verify_user_timers(user, boot_millis);

    let request = DeviceRequest::from_driver_name(b"DISPLAY").unwrap();
    let bitmap = gdi
        .create_bitmap(WIDTH as u32, HEIGHT as u32, pixels)
        .unwrap();
    let dc = gdi
        .open_device_context(request, DeviceTarget::Bitmap(bitmap), activate_device)
        .unwrap();
    user.set_sys_colors(&[(COLOR_BACKGROUND, ColorRef::BLACK)])
        .unwrap();
    let font = gdi
        .create_raster_font(RasterFont::parse(&DEMO_FONT).unwrap())
        .unwrap();
    gdi.select_font(dc, font).unwrap();
    let fd = open(b"/dev/hgc", O_WRONLY).unwrap();
    let class = user
        .register_class_with_dc_style(
            b"Panel",
            Class {
                procedure: panel_proc,
            },
            ClassDcStyle::Class,
        )
        .unwrap();
    verify_clipboard_window_lifecycle(user, class);
    verify_clipboard_exec(user);
    verify_posted_session_messages(user, class);
    verify_sent_session_messages(user);
    verify_clipboard_viewers(user);
    let mut title = [0; 32];
    let mut module = [0; MODULE.len()];
    let resources = load_demo_module(MODULE, &mut module);
    let mut cursor_module = [0; CURSOR_MODULE.len()];
    let cursor_resources = load_demo_module(CURSOR_MODULE, &mut cursor_module);
    let cursor = user
        .load_cursor(Some(&cursor_resources), None, ResourceId::Name(b"pointer"))
        .unwrap()
        .unwrap();
    user.set_cursor(Some(cursor)).unwrap();
    user.set_default_cursor(Some(cursor)).unwrap();
    let mut dialog_module = [0; DIALOG_MODULE.len()];
    let dialog_resources = load_demo_module(DIALOG_MODULE, &mut dialog_module);
    verify_custom_dialog_text(user, &dialog_resources);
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
    let front = user
        .create_window(WindowSpec {
            class,
            parent: None,
            rect: FRONT,
            title: b"Controls",
            visible: true,
        })
        .unwrap();
    verify_class_cursor(user, class, back, cursor);
    user.set_window_data(front, FRONT_PANEL).unwrap();
    let menu = user
        .load_menu(&resources, ResourceId::Number(1))
        .unwrap()
        .unwrap();
    user.set_menu(front, Some(menu)).unwrap();
    user.hilite_menu_item(front, menu, MenuSelector::Position(0), true)
        .unwrap();
    verify_system_colors(user, gdi, dc, front);
    verify_control_brush(user, gdi, dc);
    verify_rect_drawing(user, gdi, dc);
    verify_system_metrics(user, front);
    verify_window_frame(user, gdi, dc, class, bitmap, frame);
    verify_standard_scrollbars(user, gdi, dc, class);
    verify_key_state(user, back);
    verify_class_dc(user, gdi, dc, back, front);
    user.set_class_background_brush(class, Some(BrushHandle::WHITE), gdi)
        .unwrap();
    verify_class_background(user, gdi, dc, back);
    verify_paint_caret(user, gdi, dc, back);
    verify_retired_paint(user, gdi, dc, class);
    let child = user
        .create_window(WindowSpec {
            class,
            parent: Some(back),
            rect: CHILD,
            title: b"Indicator",
            visible: true,
        })
        .unwrap();
    user.set_window_data(child, CHILD_PANEL).unwrap();
    verify_window_queries(user, class, back, front, child);
    verify_window_properties(user, back, front);
    verify_window_metadata(user);
    verify_iconic_window(user, gdi, dc, class, back, front, child);
    verify_tiled_columns(user, gdi, dc, class, frame);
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
    loop {
        let filter = MessageFilter::default();
        let message = match user.peek_message(filter, true) {
            Some(message) => message,
            None => {
                if changed {
                    if let Some(storage) = resource_bitmap.take() {
                        draw_resource_bitmap(&resources, gdi, dc, storage);
                        draw_resource_icon(user, gdi, dc);
                    }
                    publish_frame(user, gdi, bitmap, fd, frame).unwrap();
                    changed = false;
                }
                if !user
                    .wait_message(|user| read_console(user, back, edit, button, gdi))
                    .unwrap()
                {
                    break;
                }
                user.peek_message(filter, true).unwrap()
            }
        };
        assert_eq!(user.get_message_time(), message.time);
        assert_eq!(user.get_message_pos(), message.screen_point);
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
                                read_modal_input(user, back)
                            },
                            |user, gdi, message| {
                                dispatch_modal_demo(user, gdi, dc, message, |user, gdi| {
                                    publish_frame(user, gdi, bitmap, fd, frame)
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
                                |user| read_modal_input(user, back),
                                |user, message| {
                                    dispatch_modal_demo(user, gdi, dc, message, |user, gdi| {
                                        publish_frame(user, gdi, bitmap, fd, frame)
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
                    }
                    continue;
                }
                let for_dialog = dialog
                    .is_some_and(|window| user.is_dialog_message(window, message).unwrap());
                let translated = !for_dialog
                    && user.get_active_window().is_some_and(|window| {
                        user.translate_accelerator(
                            window,
                            accelerators,
                            &message,
                            KeyModifiers::default(),
                        )
                        .unwrap()
                    });
                if !for_dialog && !translated {
                    user.dispatch_message(message).unwrap();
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
    user.release_display_dcs(gdi, dc).unwrap();
    close(fd).unwrap();
    tcsetattr(0, TCSANOW, &original_tty).unwrap();
    write_all(1, b"USER exited\n").unwrap();
    0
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
    write_all(1, b"USER clipboard data verified\n").unwrap();
}

#[inline(never)]
fn verify_clipboard_bitmap(user: &mut User, gdi: &mut Gdi<'static>) {
    use dcpu32_programs::user_files::{open_clipboard, set_rendered_clipboard_bitmap, CF_BITMAP};
    use dcpu32_user::{pipe, EBADF, EBUSY, ENOSPC};
    use dcpu32_win_user::WM_RENDERFORMAT;

    let class = user.register_class(b"ClipboardBitmapProbe", Class { procedure: |user, message| {
        if message.id != WM_RENDERFORMAT {
            return user.def_window_proc(message);
        }
        assert_eq!(message.wparam, CF_BITMAP);
        // This arena is used only by the single renderer procedure in this test.
        let renderer = unsafe { &mut *core::ptr::addr_of_mut!(CLIPBOARD_RENDER_GDI) };
        let source = unsafe { &mut *core::ptr::addr_of_mut!(CLIPBOARD_BITMAP_RENDER) };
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
    clipboard.close_clipboard(user).unwrap();

    let (report, announce) = pipe().unwrap();
    let (receive, resume) = pipe().unwrap();
    let child = fork().unwrap();
    if child == 0 {
        close(report).unwrap();
        close(resume).unwrap();
        let mut clipboard = open_clipboard(None).unwrap();
        assert_eq!(clipboard.enum_clipboard_formats(0), Ok(CF_BITMAP));
        assert_eq!(clipboard.get_clipboard_bitmap(user, gdi, &mut []), Err(ENOSPC));
        let storage = unsafe { &mut *core::ptr::addr_of_mut!(CLIPBOARD_BITMAP_RECEIVED) };
        let eager = clipboard.get_clipboard_bitmap(user, gdi, storage).unwrap();
        assert_ne!(eager, bitmap);
        assert_eq!(gdi.bitmap_dimensions(eager), Ok((17, 3)));
        clipboard.close_clipboard(user).unwrap();
        write_all(announce, &[1]).unwrap();
        assert_eq!(read(receive, &mut [0]), Ok(1));

        let mut clipboard = open_clipboard(None).unwrap();
        let storage = unsafe { &mut *core::ptr::addr_of_mut!(CLIPBOARD_BITMAP_RECEIVED_LATE) };
        let rendered = clipboard.get_clipboard_bitmap(user, gdi, storage).unwrap();
        assert_ne!(eager, rendered);
        clipboard.close_clipboard(user).unwrap();
        let mut bytes = [0; 12];
        assert_eq!(gdi.get_bitmap_bits(eager, &mut bytes), Ok(12));
        assert_eq!(bytes, CLIPBOARD_BITMAP_BITS);
        assert_eq!(gdi.get_bitmap_bits(rendered, &mut bytes), Ok(12));
        assert_eq!(bytes, CLIPBOARD_RENDERED_BITS);
        gdi.delete_packed_bitmap(eager).unwrap();
        gdi.delete_packed_bitmap(rendered).unwrap();
        dcpu32_user::exit(0);
    }
    close(announce).unwrap();
    close(receive).unwrap();
    assert_eq!(read(report, &mut [0]), Ok(1));
    close(report).unwrap();
    let mut clipboard = open_clipboard(Some((user, window))).unwrap();
    clipboard.defer_clipboard_data(CF_BITMAP).unwrap();
    clipboard.close_clipboard(user).unwrap();
    let incoming = SentMessageSource::open(user).unwrap();
    write_all(resume, &[1]).unwrap();
    close(resume).unwrap();
    assert_eq!(poll(&mut [PollFd::new(incoming.fd(), POLLIN)], -1), Ok(1));
    assert!(incoming.dispatch(user).unwrap());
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
fn verify_posted_session_messages(user: &mut User, class: ClassHandle) {
    use dcpu32_programs::user_files::{post_app_message, post_window_message, register_window_message};
    use dcpu32_user::{pipe, ENOENT};
    use dcpu32_user::poll::POLLHUP;
    use dcpu32_win_user::SessionWindow;

    const DELIVERY_DELAY_MS: i32 = 20;
    let id = register_window_message(b"dcpu32 posted message demo").unwrap();
    let (published, announce) = pipe().unwrap();
    let (wait, resume) = pipe().unwrap();
    let child = fork().unwrap();
    if child == 0 {
        close(published).unwrap();
        close(resume).unwrap();
        let window = user.create_window(WindowSpec {
            class,
            parent: None,
            rect: Rect::new(0, 0, 8, 8),
            title: b"",
            visible: false,
        }).unwrap();
        let identity = user.session_window(window).unwrap();
        let messages = SessionMessageSource::open(user).unwrap();
        let mut fds = [PollFd::new(wait, POLLIN), PollFd::new(messages.fd(), POLLIN)];
        assert_eq!(poll(&mut fds, 0), Ok(0));
        write_all(announce, &identity.id.to_le_bytes()).unwrap();
        close(announce).unwrap();
        assert_eq!(poll(&mut fds, -1), Ok(1));
        assert_eq!((fds[0].revents, fds[1].revents), (0, POLLIN));
        assert_eq!(poll(&mut [PollFd::new(messages.fd(), POLLIN)], 0), Ok(1));
        let mut times = [0; 8];
        assert_eq!(read(wait, &mut times), Ok(times.len()));
        close(wait).unwrap();
        let before = u32::from_le_bytes(times[..4].try_into().unwrap());
        let after = u32::from_le_bytes(times[4..].try_into().unwrap());
        let received = refresh_user_clock(user).unwrap();
        assert!(received.wrapping_sub(after) >= DELIVERY_DELAY_MS as u32);

        let filter = MessageFilter { window: None, range: Some((id, id)) };
        messages.receive(user).unwrap();
        let preview = user.peek_message(filter, false).unwrap();
        assert_eq!((preview.window, preview.wparam, preview.lparam), (Some(window), 0x8123_4567, i32::MIN));
        assert_eq!(user.get_message_time(), preview.time);
        assert_eq!(user.peek_message(filter, true), Some(preview));
        let app = user.get_message(filter, |_| Ok::<_, u32>(false)).unwrap().unwrap();
        assert_eq!((app.window, app.wparam, app.lparam), (None, 0xfedc_ba98, -7));
        assert_eq!(user.get_message_time(), app.time);
        assert!(preview.time.wrapping_sub(before) <= after.wrapping_sub(before));
        assert!(app.time.wrapping_sub(before) <= after.wrapping_sub(before));
        assert!(user.peek_message(filter, true).is_none());
        assert_eq!(poll(&mut [PollFd::new(messages.fd(), POLLIN)], 0), Ok(0));
        user.destroy_window(window).unwrap();
        let mut expired = [PollFd::new(messages.fd(), POLLIN)];
        assert_eq!(poll(&mut expired, 0), Ok(1));
        assert_eq!(expired[0].revents, POLLHUP);
        dcpu32_user::exit(0);
    }

    close(announce).unwrap();
    close(wait).unwrap();
    let mut window = [0; 4];
    assert_eq!(read(published, &mut window), Ok(4));
    close(published).unwrap();
    let target = SessionWindow { process: child as u32, id: u32::from_le_bytes(window) };
    let parent = user.session_window(WindowHandle::DESKTOP).unwrap().process;
    assert_eq!(post_window_message(SessionWindow { process: parent, ..target }, id, 0, 0), Err(ENOENT));
    assert_eq!(post_window_message(target, WM_CLOSE, 0, 0), Err(EINVAL));
    // Let the receiver enter its indefinite wait before either post.
    write_all(1, b"USER session reader waiting\n").unwrap();
    assert_eq!(poll(&mut [], DELIVERY_DELAY_MS), Ok(0));
    let before = refresh_user_clock(user).unwrap();
    post_window_message(target, id, 0x8123_4567, i32::MIN).unwrap();
    post_app_message(target.process, id, 0xfedc_ba98, -7).unwrap();
    let after = refresh_user_clock(user).unwrap();
    // Both messages are queued. Advance the clock before the receiver reads them.
    write_all(1, b"USER session messages queued\n").unwrap();
    assert_eq!(poll(&mut [], DELIVERY_DELAY_MS), Ok(0));
    let mut times = [0; 8];
    times[..4].copy_from_slice(&before.to_le_bytes());
    times[4..].copy_from_slice(&after.to_le_bytes());
    write_all(resume, &times).unwrap();
    close(resume).unwrap();
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    assert_eq!(post_window_message(target, id, 0, 0), Err(ENOENT));
    assert_eq!(post_app_message(target.process, id, 0, 0), Err(ENOENT));
    write_all(1, b"USER posted session messages verified\n").unwrap();
}

const SENT_RETURN: u32 = WM_USER + 40;
const SENT_NESTED: u32 = WM_USER + 41;
const SENT_EARLY: u32 = WM_USER + 42;
const SENT_EXIT: u32 = WM_USER + 43;

fn sent_probe_proc(user: &mut User, message: Message) -> i32 {
    use dcpu32_programs::user_files::send_window_message;
    use dcpu32_win_user::SessionWindow;

    match message.id {
        SENT_RETURN => message.lparam ^ message.wparam as i32,
        SENT_NESTED => {
            let target = SessionWindow { process: message.lparam as u32, id: message.wparam };
            send_window_message(user, target, SENT_RETURN, 0x8765_4321, -125).unwrap()
        }
        SENT_EARLY => {
            assert_eq!(user.reply_message(-77), Ok(true));
            assert_eq!(user.reply_message(-88), Ok(false));
            // The sender can unblock this read only after it receives ReplyMessage.
            assert_eq!(read(message.wparam as i32, &mut [0]), Ok(1));
            -88
        }
        SENT_EXIT => dcpu32_user::exit(0),
        _ => user.def_window_proc(message),
    }
}

#[inline(never)]
fn verify_sent_session_messages(user: &mut User) {
    use dcpu32_programs::user_files::send_window_message;
    use dcpu32_user::{pipe, ESRCH};
    use dcpu32_win_user::{Error, SessionWindow};

    let class = user.register_class(b"SentProbe", Class { procedure: sent_probe_proc }).unwrap();
    let make_window = |user: &mut User| user.create_window(WindowSpec {
        class,
        parent: None,
        rect: Rect::new(0, 0, 8, 8),
        title: b"",
        visible: false,
    }).unwrap();
    let parent_window = make_window(user);
    let parent_id = user.session_window(parent_window).unwrap();
    assert_eq!(user.reply_message(1), Ok(false));
    let (published, announce) = pipe().unwrap();
    let (unblock, signal) = pipe().unwrap();
    let child = fork().unwrap();
    if child == 0 {
        close(published).unwrap();
        close(signal).unwrap();
        let window = make_window(user);
        let identity = user.session_window(window).unwrap();
        let incoming = SentMessageSource::open(user).unwrap();
        write_all(announce, &identity.id.to_le_bytes()).unwrap();
        close(announce).unwrap();
        let mut fds = [PollFd::new(incoming.fd(), POLLIN)];
        let filter = MessageFilter { window: None, range: Some((SENT_RETURN, SENT_EXIT)) };
        loop {
            assert_eq!(poll(&mut fds, -1), Ok(1));
            assert_eq!(fds[0].revents, POLLIN);
            assert!(user.peek_message(filter, false).is_none());
            assert!(incoming.dispatch(user).unwrap());
        }
    }

    close(announce).unwrap();
    close(unblock).unwrap();
    let mut id = [0; 4];
    assert_eq!(read(published, &mut id), Ok(id.len()));
    close(published).unwrap();
    let target = SessionWindow { process: child as u32, id: u32::from_le_bytes(id) };
    assert_eq!(send_window_message(user, target, SENT_RETURN, 0xfedc_ba98, -19), Ok(-19 ^ 0xfedc_ba98_u32 as i32));
    assert_eq!(send_window_message(user, target, SENT_NESTED, parent_id.id, parent_id.process as i32), Ok(-125 ^ 0x8765_4321_u32 as i32));
    assert_eq!(send_window_message(user, target, SENT_EARLY, unblock as u32, 0), Ok(-77));
    write_all(signal, &[1]).unwrap();
    close(signal).unwrap();
    assert_eq!(send_window_message(user, target, SENT_EXIT, 0, 0), Err(Error::WindowSession(ESRCH)));
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    user.destroy_window(parent_window).unwrap();
    write_all(1, b"USER sent session messages verified\n").unwrap();
}

#[inline(never)]
fn verify_clipboard_viewers(user: &mut User) {
    use dcpu32_programs::user_files::{
        change_clipboard_chain, forward_clipboard_message, get_clipboard_owner, get_clipboard_viewer, open_clipboard,
        send_window_message, set_clipboard_viewer,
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
                // A registration made inside its own notification must not notify again.
                set_clipboard_viewer(user, window).unwrap();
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
            let next = set_clipboard_viewer(user, window).unwrap();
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
    assert_eq!(set_clipboard_viewer(user, local), Ok(Some(first_id)));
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
        assert_eq!(set_clipboard_viewer(user, second), Ok(Some(middle_id)));
        assert_eq!(user.window_data(second), Ok(u32::MAX));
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
    assert_eq!(set_clipboard_viewer(user, middle), Ok(None));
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
    write_all(1, b"USER clipboard viewers verified\n").unwrap();
}

#[inline(never)]
fn verify_clipboard_viewer_expiry(user: &mut User, class: ClassHandle) {
    use dcpu32_programs::user_files::{get_clipboard_viewer, set_clipboard_viewer};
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
        assert_eq!(set_clipboard_viewer(user, previous), Ok(Some(tail_id)));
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
    user.set_window_procedure(window, previous_procedure)
        .unwrap();
    user.set_focus(previous_focus).unwrap();
    write_all(1, b"USER key state verified\n").unwrap();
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
    user.invalidate_rect(window, None, true).unwrap();
    write_all(1, b"USER class background verified\n").unwrap();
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
    user.invalidate_rect(window, Some(update), false).unwrap();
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
    user.destroy_window(popup).unwrap();
    assert!(!user.any_popup());
    write_all(1, b"USER window queries verified\n").unwrap();
}

#[inline(never)]
fn verify_window_properties(user: &mut User, back: WindowHandle, front: WindowHandle) {
    use PropertyKey::{IntegerAtom, Name};

    user.set_prop(back, Name(b"Panel"), 0x8765_4321).unwrap();
    user.set_prop(back, IntegerAtom(42), 17).unwrap();
    user.set_prop(front, Name(b"panel"), 0).unwrap();
    assert_eq!(user.get_prop(front, Name(b"PANEL")), Ok(Some(0)));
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
    write_all(1, b"USER window properties verified\n").unwrap();
}

#[inline(never)]
fn verify_window_metadata(user: &mut User) {
    fn base(user: &mut User, message: Message) -> i32 {
        if message.id == WM_USER {
            return 0x1234_5678;
        }
        user.def_window_proc(message)
    }

    fn subclass(user: &mut User, message: Message) -> i32 {
        user.call_window_proc(base, message) + i32::from(message.id == WM_USER)
    }

    let class = user
        .register_class_with_extra(
            b"Metadata",
            Class { procedure: base },
            ClassDcStyle::Common,
            5,
            8,
        )
        .unwrap();
    let mut new_window = || {
        user.create_window(WindowSpec {
            class,
            parent: None,
            rect: Rect::new(0, 0, 20, 20),
            title: b"",
            visible: false,
        })
        .unwrap()
    };
    let first = new_window();
    let sibling = new_window();
    assert_eq!(user.set_class_word(first, 1, 0xf876_4321), Ok(0));
    assert_eq!(user.get_class_long(sibling, 1), Ok(0xf876_4321));
    assert_eq!(user.set_window_word(sibling, 4, 0x8765_4321), Ok(0));
    assert_eq!(user.get_window_long(first, 4), Ok(0));
    assert_eq!(user.get_window_long(sibling, 4), Ok(0x8765_4321));
    let previous = user.set_window_procedure(first, subclass).unwrap();
    assert_eq!(user.send_message(first, WM_USER, 0, 0), Ok(0x1234_5679));
    assert_eq!(user.send_message(sibling, WM_USER, 0, 0), Ok(0x1234_5678));
    user.set_window_procedure(first, previous).unwrap();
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
    user.destroy_window(parent).unwrap();
    gdi.restore_dc(dc, saved).unwrap();
    write_all(1, b"USER control brush verified\n").unwrap();
}

#[inline(never)]
fn verify_custom_dialog_text(user: &mut User, resources: &Resources<'_>) {
    let class = user
        .register_class(
            b"TextProbe",
            Class {
                procedure: User::def_window_proc,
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
    named[edit_class..suffix].copy_from_slice(name);
    named[suffix..size].copy_from_slice(&template[edit_class + 1..]);
    let dialog = user
        .create_dialog_from_template(
            resources,
            DialogTemplate::parse(&named[..size]).unwrap(),
            DialogSpec {
                owner: None,
                units: DialogUnits::new(8, 14).unwrap(),
                procedure: None,
            },
        )
        .unwrap();
    let child = user.get_dlg_item(dialog, 0x1234).unwrap().unwrap();
    assert_eq!(user.get_class_name(child), Ok(&b"TextProbe"[..]));
    user.set_dlg_item_int(dialog, 0x1234, 41, false).unwrap();
    assert_eq!(user.get_dlg_item_int(dialog, 0x1234, false), Ok((42, true)));
    assert_eq!(user.get_window_text_length(child), Ok(2));
    let mut text = [0; 3];
    assert_eq!(user.get_dlg_item_text(dialog, 0x1234, &mut text), Ok(2));
    assert_eq!(&text, b"42\0");
    user.destroy_window(dialog).unwrap();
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
    assert!(user.release_dc(None, dc, gdi).unwrap());
    write_all(1, b"USER rectangle drawing verified\n").unwrap();
}

#[inline(never)]
fn verify_system_colors(
    user: &mut User,
    gdi: &mut Gdi<'_>,
    dc: DcHandle,
    window: WindowHandle,
) {
    let sample = Point::new(FRONT.right - 2, FRONT.top + 2);
    let original = user.get_sys_color(COLOR_MENU);
    assert_eq!(original, ColorRef::WHITE);
    user.set_sys_colors(&[
        (COLOR_MENU, ColorRef::rgb(176, 0, 0)),
        (COLOR_BACKGROUND, ColorRef::WHITE),
    ])
    .unwrap();
    user.paint(WindowHandle::DESKTOP, gdi, dc, |_, _, _| Ok(()))
        .unwrap();
    assert_eq!(gdi.get_pixel(dc, Point::new(1, 1)), Ok(ColorRef::WHITE));
    user.draw_menu_bar(window, gdi, dc).unwrap();
    assert_eq!(gdi.get_pixel(dc, sample), Ok(ColorRef::BLACK));
    user.set_sys_colors(&[(COLOR_MENU, original), (COLOR_BACKGROUND, ColorRef::BLACK)])
        .unwrap();
    user.draw_menu_bar(window, gdi, dc).unwrap();
    assert_eq!(gdi.get_pixel(dc, sample), Ok(ColorRef::WHITE));
    write_all(1, b"USER system colors verified\n").unwrap();
}

#[inline(never)]
fn verify_system_metrics(user: &mut User, window: WindowHandle) {
    assert_eq!(user.get_system_metrics(SM_CXSCREEN), WIDTH as u32);
    assert_eq!(user.get_system_metrics(SM_CYSCREEN), HEIGHT as u32);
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
    assert_eq!(user.get_system_metrics(SM_MOUSEPRESENT), 0);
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
    let mouse = |user: &mut User, raw, delivered, point| {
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
        user.dispatch_message(event).unwrap();
    };
    let end = Point::new(caption.x + 12, caption.y + 9);
    mouse(user, WM_LBUTTONDOWN, WM_NCLBUTTONDOWN, caption);
    mouse(user, WM_MOUSEMOVE, WM_MOUSEMOVE, end);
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
    mouse(user, WM_LBUTTONUP, WM_LBUTTONUP, end);
    assert_eq!(user.get_window_rect(window), Ok(preview));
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
    mouse(user, WM_MOUSEMOVE, WM_MOUSEMOVE, end);
    assert_eq!(user.get_window_rect(window), Ok(preview));
    assert_eq!(user.window_move_outline(), Some(resized));
    assert!(pack_frame(gdi.bitmap_pixels(bitmap).unwrap(), frame));
    let index = resized.top as usize * (WIDTH / 8) + resized.left as usize / 8;
    let mask = 0x80 >> (resized.left as usize % 8);
    let before = frame[index];
    composite_window_move(user, frame);
    assert_eq!(frame[index] & mask, (before ^ mask) & mask);
    mouse(user, WM_LBUTTONUP, WM_LBUTTONUP, end);
    assert_eq!(user.get_window_rect(window), Ok(resized));
    assert_eq!(user.get_client_rect(window), Ok(Rect::new(0, 0, 64, 30)));
    assert_eq!(user.window_move_outline(), None);
    user.send_message(window, WM_SYSCOMMAND, SC_SIZE, 0)
        .unwrap();
    for key in [0x28, 0x28, 0x0d] {
        dispatch_sizing_key(user, key);
    }
    assert_eq!(user.get_client_rect(window), Ok(Rect::new(0, 0, 64, 38)));
    write_all(1, b"USER window size verified\n").unwrap();
    user.destroy_window(window).unwrap();
    write_all(1, b"USER non-client mouse verified\n").unwrap();
    write_all(1, b"USER window frame verified\n").unwrap();
}

fn dispatch_sizing_key(user: &mut User, key: u32) {
    for (pressed, id) in [(true, WM_KEYDOWN), (false, WM_KEYUP)] {
        user.post_key(key, pressed).unwrap();
        if let Some(event) = user.peek_message(
            MessageFilter {
                window: None,
                range: Some((id, id)),
            },
            true,
        ) {
            user.dispatch_message(event).unwrap();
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
        WM_HSCROLL, WS_HSCROLL, WS_VSCROLL,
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
            WS_HSCROLL | WS_VSCROLL,
        )
        .unwrap();
    user.set_window_procedure(window, |user, message| {
        if matches!(message.id, WM_HSCROLL | WM_VSCROLL) {
            assert_eq!(message.source_window, None);
            user.set_window_data(message.window.unwrap(), (message.id << 16) | message.wparam)
                .unwrap();
        }
        user.def_window_proc(message)
    })
    .unwrap();
    assert_eq!(user.get_client_rect(window), Ok(Rect::new(0, 0, 108, 98)));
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
        dispatch_move_pointer(user, window, WM_LBUTTONUP, point);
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
    user.destroy_window(window).unwrap();
    write_all(1, b"USER standard scroll bars verified\n").unwrap();
}

fn dispatch_move_pointer(user: &mut User, window: WindowHandle, id: u32, point: Point) {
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
    user.dispatch_message(event).unwrap();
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
    assert!(!user.is_window_visible(child));
    let icon = user.get_window_rect(back).unwrap();
    user.paint(back, gdi, display, |_, _, _| unreachable!())
        .unwrap();
    assert_eq!(
        gdi.get_pixel(display, Point::new(icon.left, icon.top)),
        Ok(ColorRef::WHITE)
    );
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
    dispatch_move_pointer(user, back, WM_MOUSEMOVE, destination);
    assert_eq!(user.window_move_outline(), Some(placed));
    assert_eq!(user.get_window_rect(back), Ok(icon));
    dispatch_move_pointer(user, back, WM_LBUTTONUP, destination);
    assert_eq!(user.get_window_rect(back), Ok(placed));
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
    for expected in [WM_LBUTTONDOWN, WM_LBUTTONUP, WM_LBUTTONDBLCLK, WM_LBUTTONUP] {
        let event = user.peek_message(mouse, true).unwrap();
        assert_eq!(event.id, expected);
        user.dispatch_message(event).unwrap();
    }
    assert!(!user.is_iconic(back));
    user.set_double_click_time(0);
    assert_eq!(user.get_double_click_time(), 500);
    write_all(1, b"USER double click reopened the icon\n").unwrap();
    assert_eq!(user.get_window_rect(back), Ok(normal));
    assert!(user.is_window_visible(child));
    user.bring_window_to_top(front).unwrap();
    write_all(1, b"USER iconic window verified\n").unwrap();

    assert_eq!(
        user.show_window_mode(back, ShowWindowMode::Fullscreen),
        Ok(true)
    );
    assert!(user.is_fullscreen(back));
    assert_eq!(user.get_system_metrics(SM_FULLSCREEN), back.raw());
    assert!(!user.is_window_visible(front));
    let screen = user.get_client_rect(WindowHandle::DESKTOP).unwrap();
    assert_eq!(user.get_window_rect(back), Ok(screen));
    let sample = Point::new(screen.right - 1, screen.bottom - 1);
    user.paint(back, gdi, display, |gdi, dc, _| {
        gdi.pat_blt(
            dc,
            Rect::new(sample.x, sample.y, screen.right, screen.bottom),
            Rop3::WHITENESS,
        )
    })
    .unwrap();
    assert_eq!(gdi.get_pixel(display, sample), Ok(ColorRef::WHITE));
    user.send_message(back, WM_SYSCOMMAND, SC_ZOOM, 0).unwrap();
    assert_eq!(user.get_system_metrics(SM_FULLSCREEN), 0);
    assert_eq!(user.get_window_rect(back), Ok(normal));
    assert!(user.is_window_visible(front));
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
    class: ClassHandle,
    frame: &mut [u8; HGC_FRAME_BYTES],
) {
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
        user.window_from_point(Point::new(right - 1, bottom - 1)),
        Some(third)
    );
    user.send_message(second, WM_SYSCOMMAND, SC_SIZE, 0)
        .unwrap();
    dispatch_sizing_key(user, 0x25);
    dispatch_sizing_key(user, 0x25);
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
    dispatch_sizing_key(user, 0x0d);
    let left = resized.left;
    assert_eq!(
        user.get_window_rect(first),
        Ok(Rect::new(0, 0, left, bottom))
    );
    assert_eq!(user.get_window_rect(second), Ok(resized));
    assert_eq!(
        user.get_window_rect(third),
        Ok(Rect::new(left, split, right, bottom))
    );
    write_all(1, b"USER tiled divider verified\n").unwrap();
    let first_bounds = Rect::new(0, 0, left, bottom);
    for (from, to) in [(first_bounds, resized), (resized, first_bounds)] {
        let center = Point::new((to.left + to.right) / 2, (to.top + to.bottom) / 2);
        user.send_message(first, WM_SYSCOMMAND, SC_MOVE, 0).unwrap();
        dispatch_move_pointer(user, first, WM_MOUSEMOVE, center);
        assert_eq!(user.window_move_outline(), Some(to));
        assert_eq!(user.get_window_rect(first), Ok(from));
        dispatch_move_pointer(user, first, WM_LBUTTONUP, center);
        assert_eq!(user.get_window_rect(first), Ok(to));
        assert_eq!(user.get_window_rect(second), Ok(from));
    }
    write_all(1, b"USER tiled move verified\n").unwrap();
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
    user.destroy_window(third).unwrap();
    assert_eq!(
        user.get_window_rect(second),
        Ok(Rect::new(0, 0, right, bottom))
    );
    user.destroy_window(second).unwrap();
    write_all(1, b"USER column tiling verified\n").unwrap();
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
    fd: i32,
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
    write_all(fd, frame)?;
    write_all(1, b"USER frame published\n")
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
    let now = get_current_time(|| monotonic_micros().map(|micros| micros / 1_000))?;
    user.advance_time(now).map_err(|_| EINVAL)?;
    Ok(now)
}

fn verify_user_timers(user: &mut User, start: u32) {
    assert_eq!(user.get_timer_resolution(), 1_000);
    let timer = user
        .set_system_timer(
            None,
            0,
            5,
            Some(|_, message| {
                assert_eq!(message.id, WM_SYSTIMER);
                assert_eq!(message.window, None);
                message.wparam as i32
            }),
        )
        .unwrap();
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
    assert!(message.time.wrapping_sub(start) >= 5);
    assert_eq!(user.dispatch_message(message), Ok(timer as i32));
    assert_eq!(user.kill_system_timer(None, timer), Ok(true));
    write_all(1, b"USER timers verified\n").unwrap();
}

fn read_console_event(user: &mut User) -> Result<ConsoleEvent, u32> {
    refresh_user_clock(user)?;
    if user.wait_message::<u32>(|_| Ok(false))? {
        return Ok(ConsoleEvent::Wake);
    }
    let errno = |error| match error {
        dcpu32_win_user::Error::WindowSession(errno) => errno,
        _ => dcpu32_user::EIO,
    };
    let messages = SessionMessageSource::open(user).map_err(errno)?;
    let sends = SentMessageSource::open(user).map_err(errno)?;
    let timeout = user.next_timer_timeout().map_or(-1, |millis| (millis.min(i32::MAX as u32)) as i32);
    let mut fds = [PollFd::new(0, POLLIN), PollFd::new(messages.fd(), POLLIN), PollFd::new(sends.fd(), POLLIN)];
    if poll(&mut fds, timeout)? == 0 {
        refresh_user_clock(user)?;
        return Ok(ConsoleEvent::Wake);
    }
    if fds[2].revents != 0 {
        if fds[2].revents & POLLIN == 0 {
            return Err(dcpu32_user::EIO);
        }
        refresh_user_clock(user)?;
        sends.dispatch(user).map_err(errno)?;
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
    let mut byte = [0];
    if read(0, &mut byte)? == 0 {
        return Ok(ConsoleEvent::Closed);
    }
    refresh_user_clock(user)?;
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
        user.dispatch_message(message).map_err(|_| EINVAL)?;
    }
    Ok(())
}

fn read_modal_input(user: &mut User, owner: WindowHandle) -> Result<bool, u32> {
    assert!(!user.is_window_enabled(owner));
    match read_console_event(user)? {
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
    workspace: WindowHandle,
    edit: WindowHandle,
    button: WindowHandle,
    gdi: &Gdi<'_>,
) -> Result<bool, u32> {
    let byte = match read_console_event(user)? {
        ConsoleEvent::Byte(byte) => byte,
        ConsoleEvent::Wake => return Ok(true),
        ConsoleEvent::Closed => return Ok(false),
    };
    if user
        .get_active_window()
        .is_some_and(|window| user.get_class_name(window) == Ok(&b"Dialog"[..]))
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
        WM_VSCROLL => update_setup_scrollbar(user, dialog, message),
        WM_COMMAND if message.wparam == CUSTOM_BUTTON_ID => {
            custom_button_notice(user, dialog, message)
        }
        WM_INITDIALOG => {
            initialize_setup(user, dialog, message.wparam);
            write_all(1, b"USER modal initialized verified\n").unwrap();
            1
        }
        WM_COMMAND if message.wparam == IDOK => {
            user.end_dialog(dialog, 0x1234_5678).unwrap();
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
    let custom = user
        .get_dlg_item(dialog, CUSTOM_BUTTON_ID)
        .unwrap()
        .unwrap();
    user.set_window_data(custom, CUSTOM_BUTTON_PANEL).unwrap();
    let frame = user.get_dlg_item(dialog, 8).unwrap().unwrap();
    assert_eq!(
        user.send_message(frame, WM_NCHITTEST, 0, 0),
        Ok(HTTRANSPARENT)
    );
    assert_eq!(user.window_from_point(Point::new(610, 188)), Some(dialog));
    write_all(1, b"USER group box verified\n").unwrap();
    let edit = user.get_dlg_item(dialog, 0x1234).unwrap().unwrap();
    assert_eq!(initial, edit.raw());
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
    let mut pattern = *b"/bin/c*\0";
    user.dlg_dir_list(dialog, &mut pattern, 6, 0, 0, PosixDirectory::open)
        .unwrap();
    assert_eq!(&pattern[..3], b"c*\0");
    assert_eq!(getcwd(&mut [0; 32]).unwrap(), b"/bin");
    assert_eq!(
        user.send_dlg_item_message(dialog, 6, LB_GETCOUNT, 0, 0),
        Ok(3)
    );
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
    write_all(1, b"USER directory via POSIX 9P verified\n").unwrap();
    let list = user.get_dlg_item(dialog, 6).unwrap().unwrap();
    let mut directory = PosixDirectory::open(b".").unwrap();
    assert_eq!(
        user.listbox_directory(list, b"w*", 0, &mut directory),
        Ok(1)
    );
    assert_eq!(user.get_scroll_range(list), Ok((0, 1)));
    verify_setup_drag(user, list);
    assert_eq!(user.send_message(list, WM_VSCROLL, SB_TOP, 0), Ok(0));
    assert_eq!(user.send_message(list, LB_SETCURSEL, 1, 0), Ok(1));
    assert!(user
        .is_dialog_message(dialog, Message::window(list, WM_KEYDOWN, 0x26, 0))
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
    assert_eq!(user.get_scroll_pos(list), Ok(1));
    write_all(1, b"USER listbox scroll verified\n").unwrap();
    let scrollbar = user.get_dlg_item(dialog, 7).unwrap().unwrap();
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
    let below = Point::new(2, user.get_client_rect(list).unwrap().bottom + 4);
    for (id, point) in [
        (WM_LBUTTONDOWN, Point::new(2, 2)),
        (WM_MOUSEMOVE, below),
        (WM_TIMER, Point::new(0, 0)),
        (WM_LBUTTONUP, below),
    ] {
        let mut message = Message::window(list, id, u32::from(id == WM_LBUTTONDOWN), 0);
        message.client_point = point;
        assert_eq!(user.dispatch_message(message), Ok(0));
        if id == WM_TIMER {
            assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(0));
            assert_eq!(user.get_scroll_pos(list), Ok(1));
        }
    }
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(3));
    assert_eq!(user.get_capture(), None);
    write_all(1, b"USER listbox drag verified\n").unwrap();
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
    if message.id == WM_SIZE && matches!(message.wparam, SIZEZOOMHIDE | SIZEZOOMSHOW) {
        let window = message.window.unwrap();
        if user.window_data(window) == Ok(FRONT_PANEL) {
            let client = user.get_client_rect(window).unwrap();
            assert_eq!(
                message.client_point,
                Point::new(client.right, client.bottom)
            );
            let zooming = message.wparam == SIZEZOOMHIDE;
            assert_eq!(user.is_window_visible(window), !zooming);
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
            _ => {}
        }
        return 0;
    }
    user.def_window_proc(message)
}

fn draw_window(
    user: &mut User,
    gdi: &mut Gdi<'_>,
    dc: DcHandle,
    window: WindowHandle,
) -> Result<(), dcpu32_win_user::Error> {
    let panel = user.window_data(window)?;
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
    user.release_dc(Some(window), outer, gdi)?;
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
