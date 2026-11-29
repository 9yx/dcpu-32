#![no_std]
#![no_main]

use dcpu32_gdi::{
    font::RasterFont, BitmapHandle, DcHandle, DeviceRequest, DeviceTarget, Gdi, Rect, Rop3,
};
use dcpu32_programs::{
    hgc::{activate_device, pack_frame},
    io::write_all,
    startup::Startup,
    user_files::{load_resources, PosixDirectory},
};
use dcpu32_user::ninep::{HGC_FRAME_BYTES, HGC_HEIGHT as HEIGHT, HGC_WIDTH as WIDTH};
use dcpu32_user::{
    close, getcwd, open, open_mode,
    poll::{poll, PollFd, POLLIN},
    read, tcgetattr, tcsetattr,
    termios::{ECHO, ICANON, TCSANOW},
    time::monotonic_micros,
    unlink, EINVAL, O_CREAT, O_EXCL, O_WRONLY,
};
use dcpu32_win_user::{
    load_accelerators,
    resources::{load_string, ResourceId, Resources},
    ButtonKind, ButtonSpec, CaretShape, Class, ClassHandle, DialogSpec, DialogUnits, EditSpec,
    KeyModifiers, MenuSelector, Message, MessageFilter, Point, User, WindowHandle, WindowSpec,
    BM_GETCHECK, BN_CLICKED, EN_CHANGE, IDCANCEL, IDOK, LB_GETCOUNT, LB_GETCURSEL, LB_SETCURSEL,
    SB_LINEDOWN, SB_PAGEDOWN, SB_TOP, SC_CLOSE, WM_CHAR, WM_CLOSE, WM_COMMAND, WM_INITDIALOG,
    WM_INITMENUPOPUP, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT, WM_QUIT,
    WM_SYSCOMMAND, WM_TIMER, WM_VSCROLL,
};

const BACK: Rect = Rect::new(40, 30, 400, 250);
const FRONT: Rect = Rect::new(200, 100, 580, 300);
const CHILD: Rect = Rect::new(24, 54, 160, 100);
const FRONT_PANEL: u32 = 2;
const CHILD_PANEL: u32 = 3;
const CLOSE_PANEL: u32 = 1;
const QUIT_DEMO: u32 = 2;
const EDIT_ID: u32 = 0x1_0003;
const BUTTON_ID: u32 = 0x1_0004;
const MODULE: &[u8] = include_bytes!("../../../win-user/tests/fixtures/string-table.ne");
const DIALOG_MODULE: &[u8] = include_bytes!("../../../win-user/tests/fixtures/dialog.ne");
const MDA_GLYPHS: &[u8; 256 * 14] = include_bytes!("../../../../crates/hgc/assets/mda9.f14");
const FONT_BITS: usize = 122;
static DEMO_FONT: [u8; FONT_BITS + MDA_GLYPHS.len()] = menu_font();

static mut WINDOWS: User = User::new(WIDTH as i32, HEIGHT as i32);
static mut GDI: Gdi<'static> = Gdi::new();
static mut PIXELS: [u32; WIDTH * HEIGHT] = [0; WIDTH * HEIGHT];
static mut FRAME: [u8; HGC_FRAME_BYTES] = [0; HGC_FRAME_BYTES];

dcpu32_programs::entry!(run);

fn run(_: &Startup<'_>) -> i32 {
    // The guest entry point is single-threaded. These workspaces are disjoint
    // and remain owned by this invocation.
    let user = unsafe { &mut *core::ptr::addr_of_mut!(WINDOWS) };
    let gdi = unsafe { &mut *core::ptr::addr_of_mut!(GDI) };
    let pixels = unsafe { &mut *core::ptr::addr_of_mut!(PIXELS) };
    let frame = unsafe { &mut *core::ptr::addr_of_mut!(FRAME) };

    let request = DeviceRequest::from_driver_name(b"DISPLAY").unwrap();
    let bitmap = gdi
        .create_bitmap(WIDTH as u32, HEIGHT as u32, pixels)
        .unwrap();
    let dc = gdi
        .open_device_context(request, DeviceTarget::Bitmap(bitmap), activate_device)
        .unwrap();
    let font = gdi
        .create_raster_font(RasterFont::parse(&DEMO_FONT).unwrap())
        .unwrap();
    gdi.select_font(dc, font).unwrap();
    let fd = open(b"/dev/hgc", O_WRONLY).unwrap();
    let class = user
        .register_class(
            b"Panel",
            Class {
                procedure: panel_proc,
            },
        )
        .unwrap();
    let mut title = [0; 32];
    let mut module = [0; MODULE.len()];
    let resources = load_demo_module(MODULE, &mut module);
    let mut dialog_module = [0; DIALOG_MODULE.len()];
    let dialog_resources = load_demo_module(DIALOG_MODULE, &mut dialog_module);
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
    user.set_window_data(front, FRONT_PANEL).unwrap();
    let menu = user
        .load_menu(&resources, ResourceId::Number(1))
        .unwrap()
        .unwrap();
    user.set_menu(front, Some(menu)).unwrap();
    user.hilite_menu_item(front, menu, MenuSelector::Position(0), true)
        .unwrap();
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
        b"USER controls: d opens setup, m opens modal setup, e edits text, b toggles checkbox, t toggles caret, p opens panel menu, Esc cancels, c closes panel, s opens system menu, x selects last item, q exits\n",
    )
    .unwrap();
    let started = monotonic_micros().unwrap();
    let mut changed = false;
    let mut dialog = None;
    loop {
        let filter = MessageFilter::default();
        let message = match user.peek_message(filter, true) {
            Some(message) => message,
            None => {
                if changed {
                    publish_frame(gdi, bitmap, fd, frame).unwrap();
                    changed = false;
                }
                let Some(message) = user
                    .get_message(filter, |user| {
                        read_console(user, back, edit, button, gdi, started)
                    })
                    .unwrap()
                else {
                    break;
                };
                message
            }
        };
        match message.id {
            WM_QUIT => break,
            WM_PAINT => {
                draw_window(user, gdi, dc, message.window.unwrap()).unwrap();
                changed = true;
            }
            _ => {
                dialog = dialog.filter(|&window| user.is_window(window));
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
                                |user| {
                                    assert!(!user.is_window_enabled(back));
                                    let dialog = user.get_active_window().ok_or(EINVAL)?;
                                    match read_console_event(user, started)? {
                                        ConsoleEvent::Byte(byte) => {
                                            dialog_input(user, dialog, byte).map(|_| true)
                                        }
                                        ConsoleEvent::Wake => Ok(true),
                                        ConsoleEvent::Closed => Ok(false),
                                    }
                                },
                                |user, message| {
                                    if message.id == WM_PAINT {
                                        draw_window(user, gdi, dc, message.window.unwrap())
                                            .map_err(|_| EINVAL)?;
                                        let paints = MessageFilter {
                                            window: None,
                                            range: Some((WM_PAINT, WM_PAINT)),
                                        };
                                        if user.peek_message(paints, false).is_none() {
                                            publish_frame(gdi, bitmap, fd, frame)?;
                                        }
                                    } else {
                                        user.dispatch_message(message).map_err(|_| EINVAL)?;
                                    }
                                    Ok(())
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
                let for_dialog =
                    dialog.is_some_and(|window| user.is_dialog_message(window, message).unwrap());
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
        if !user.is_window(back) {
            user.post_quit_message(0);
        }
    }
    close(fd).unwrap();
    tcsetattr(0, TCSANOW, &original_tty).unwrap();
    write_all(1, b"USER exited\n").unwrap();
    0
}

fn publish_frame(
    gdi: &Gdi<'_>,
    bitmap: BitmapHandle,
    fd: i32,
    frame: &mut [u8; HGC_FRAME_BYTES],
) -> Result<(), u32> {
    assert!(pack_frame(gdi.bitmap_pixels(bitmap).unwrap(), frame));
    write_all(fd, frame)?;
    write_all(1, b"USER frame published\n")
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

fn read_console_event(user: &mut User, started: u64) -> Result<ConsoleEvent, u32> {
    let advance = |user: &mut User| {
        let elapsed = monotonic_micros()?.saturating_sub(started) / 1_000;
        user.advance_time(elapsed as u32).map_err(|_| EINVAL)
    };
    advance(user)?;
    if user.peek_message(MessageFilter::default(), false).is_some() {
        return Ok(ConsoleEvent::Wake);
    }
    if let Some(timeout) = user.caret_blink_timeout() {
        if poll(&mut [PollFd::new(0, POLLIN)], timeout as i32)? == 0 {
            advance(user)?;
            return Ok(ConsoleEvent::Wake);
        }
    }
    let mut byte = [0];
    if read(0, &mut byte)? == 0 {
        return Ok(ConsoleEvent::Closed);
    }
    advance(user)?;
    Ok(ConsoleEvent::Byte(byte[0]))
}

fn dialog_input(user: &mut User, dialog: WindowHandle, byte: u8) -> Result<(), u32> {
    match byte {
        b'\t' => user.post_key(9, true),
        b'\r' | b'\n' => user.post_key(0x0d, true),
        b' ' if user.get_focus() == user.get_dlg_item(dialog, IDOK).map_err(|_| EINVAL)? => {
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
    started: u64,
) -> Result<bool, u32> {
    let byte = match read_console_event(user, started)? {
        ConsoleEvent::Byte(byte) => byte,
        ConsoleEvent::Wake => return Ok(true),
        ConsoleEvent::Closed => return Ok(false),
    };
    if let Some(dialog) = user
        .get_active_window()
        .filter(|&window| user.get_class_name(window) == Ok(&b"Dialog"[..]))
    {
        return dialog_input(user, dialog, byte).map(|_| true);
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
    let edit = user.get_dlg_item(dialog, 0x1234).unwrap().unwrap();
    assert_eq!(initial, edit.raw());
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
    if message.id == WM_COMMAND && message.wparam == BUTTON_ID && message.lparam == BN_CLICKED {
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
    user.paint(window, gdi, dc, |gdi, dc, paint| {
        if paint.erase_background {
            let fill = if window == WindowHandle::DESKTOP || panel != 0 {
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
