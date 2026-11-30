use dcpu32_win_user::*;

fn make_window(
    user: &mut User,
    name: &[u8],
    rect: Rect,
    procedure: WindowProc,
    frame: u32,
) -> WindowHandle {
    let class = user.register_class(name, Class { procedure }).unwrap();
    user.create_window_with_frame(
        WindowSpec {
            class,
            parent: None,
            rect,
            title: name,
            visible: true,
        },
        frame,
    )
    .unwrap()
}

fn read_mouse(user: &mut User) -> Option<Message> {
    user.peek_message(
        MessageFilter {
            window: None,
            range: Some((WM_NCMOUSEMOVE, WM_MBUTTONDBLCLK)),
        },
        true,
    )
    .filter(|message| {
        (WM_NCMOUSEMOVE..=WM_NCMBUTTONDBLCLK).contains(&message.id)
            || (WM_MOUSEMOVE..=WM_MBUTTONDBLCLK).contains(&message.id)
    })
}

#[test]
fn flash_window_delivers_ncactivate_and_paints_without_moving_focus() {
    use dcpu32_gdi::{ColorRef, DeviceProfile, Gdi};

    let mut user = User::new(200, 100);
    let active = make_window(
        &mut user,
        b"Active",
        Rect::new(100, 10, 195, 80),
        User::def_window_proc,
        WS_CAPTION,
    );
    user.set_active_window(Some(active)).unwrap();
    user.set_focus(Some(active)).unwrap();
    let mut pixels = vec![0; 200 * 100];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(200, 100, &mut pixels).unwrap();
    let dc = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    for (name, style) in [
        (b"Caption".as_slice(), WS_CAPTION),
        (b"FlashDialog", WS_DLGFRAME),
    ] {
        let target = make_window(
            &mut user,
            name,
            Rect::new(5, 5, 95, 80),
            |user, msg| {
                if msg.id == WM_NCACTIVATE {
                    assert_eq!(msg.lparam, 0);
                    assert!(msg.source_window.is_none());
                    let window = msg.window.unwrap();
                    let handled = user.window_data(window).unwrap();
                    user.set_window_data(window, (handled << 2) | (msg.wparam + 1))
                        .unwrap();
                }
                user.def_window_proc(msg)
            },
            style,
        );
        let point = Point::new(8, 8);
        let inactive = user.get_sys_color(COLOR_INACTIVECAPTION);
        user.paint(target, &mut gdi, dc, |_, _, _| Ok(())).unwrap();
        assert_eq!(gdi.get_pixel(dc, point), Ok(inactive));
        assert_eq!(user.flash_window(target, true), Ok(false));
        assert_eq!(user.window_data(target), Ok(2));
        assert_eq!(user.get_update_rect(target), Ok(None));
        user.paint(target, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
        assert_eq!(gdi.get_pixel(dc, point), Ok(ColorRef::BLACK));
        assert_eq!(user.flash_window(target, true), Ok(true));
        assert_eq!(user.window_data(target), Ok(9));
        user.paint(target, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
        assert_eq!(gdi.get_pixel(dc, point), Ok(inactive));
        assert_eq!(user.flash_window(target, true), Ok(false));
        assert_eq!(user.flash_window(target, false), Ok(true));
        assert_eq!(user.window_data(target), Ok(153));
        assert_eq!(user.get_active_window(), Some(active));
        assert_eq!(user.get_focus(), Some(active));
        user.destroy_window(target).unwrap();
        assert_eq!(user.flash_window(target, true), Err(Error::InvalidWindow));
    }

    assert_eq!(user.flash_window(active, true), Ok(true));
    assert_eq!(user.flash_window(active, false), Ok(false));
    assert_eq!(user.flash_window(active, false), Ok(true));
    user.set_system_menu_enabled(active, true).unwrap();
    user.send_message(active, WM_SYSCOMMAND, SC_MOUSEMENU, 0).unwrap();
    assert!(user.get_capture().is_some());
    assert_eq!(user.flash_window(active, true), Ok(true));
    assert!(user.end_menu());
    assert_eq!(user.flash_window(active, false), Ok(true));
    let custom = make_window(
        &mut user,
        b"Intercept",
        Rect::new(5, 5, 95, 80),
        |user, msg| {
            if msg.id == WM_NCACTIVATE {
                return 0;
            }
            user.def_window_proc(msg)
        },
        WS_CAPTION,
    );
    assert_eq!(user.flash_window(custom, true), Ok(false));
    assert_eq!(user.flash_window(custom, true), Ok(false));
    assert_eq!(user.flash_window(WindowHandle::DESKTOP, true), Err(Error::InvalidWindow));
}

#[test]
fn caption_menu_and_capture_keep_32_bit_coordinates_and_separate_message_ids() {
    let mut user = User::new(100_000, 100_000);
    let hwnd = make_window(
        &mut user,
        b"Frame",
        Rect::new(70_000, 80_000, 70_100, 80_090),
        User::def_window_proc,
        WS_CAPTION,
    );
    let menu = user.create_menu().unwrap();
    user.set_menu(hwnd, Some(menu)).unwrap();
    user.set_system_menu_enabled(hwnd, true).unwrap();

    let caption = Point::new(70_021, 80_002);
    let menu = Point::new(70_045, 80_020);
    let system_menu = Point::new(70_003, 80_025);
    for (point, id, hit, expected) in [
        (caption, WM_MOUSEMOVE, HTCAPTION, WM_NCMOUSEMOVE),
        (caption, WM_LBUTTONDOWN, HTCAPTION, WM_NCLBUTTONDOWN),
        (caption, WM_LBUTTONUP, HTCAPTION, WM_NCLBUTTONUP),
        (caption, WM_LBUTTONDOWN, HTCAPTION, WM_NCLBUTTONDBLCLK),
        (menu, WM_RBUTTONDOWN, HTMENU, WM_NCRBUTTONDOWN),
        (system_menu, WM_MBUTTONDOWN, HTSYSMENU, WM_NCMBUTTONDOWN),
    ] {
        user.post_mouse(id, point, 0).unwrap();
        let message = read_mouse(&mut user).unwrap();
        assert_eq!(
            (
                message.window,
                message.id,
                message.wparam,
                message.screen_point
            ),
            (Some(hwnd), expected, hit as u32, point)
        );
    }
    user.post_mouse(WM_MOUSEMOVE, Point::new(70_099, 80_062), 0)
        .unwrap();
    assert_eq!(read_mouse(&mut user), None);

    user.set_capture(hwnd).unwrap();
    user.post_mouse(WM_MOUSEMOVE, caption, MK_LBUTTON).unwrap();
    let message = read_mouse(&mut user).unwrap();
    assert_eq!(
        (
            message.id,
            message.wparam,
            message.client_point,
            message.screen_point
        ),
        (WM_MOUSEMOVE, MK_LBUTTON, Point::new(20, -32), caption)
    );
}

#[test]
fn synchronous_hit_test_skips_transparent_and_destroyed_candidates() {
    let mut user = User::new(200, 100);
    let rect = Rect::new(10, 10, 140, 90);
    let bottom = make_window(&mut user, b"Bottom", rect, User::def_window_proc, 0);
    let top = make_window(
        &mut user,
        b"Top",
        rect,
        |user, message| {
            if message.id == WM_NCHITTEST {
                let window = message.window.unwrap();
                if message.screen_point.x == 30 {
                    user.set_window_data(window, 1).unwrap();
                    return HTTRANSPARENT;
                }
                user.destroy_window(window).unwrap();
                return HTCLIENT;
            }
            user.def_window_proc(message)
        },
        0,
    );
    user.post_mouse(WM_MOUSEMOVE, Point::new(30, 20), 0)
        .unwrap();
    assert_eq!(read_mouse(&mut user).unwrap().window, Some(bottom));
    assert_eq!(user.window_data(top), Ok(1));
    user.post_mouse(WM_MOUSEMOVE, Point::new(40, 20), 0)
        .unwrap();
    assert!(!user.is_window(top));
    assert_eq!(read_mouse(&mut user).unwrap().window, Some(bottom));
}

fn move_mouse(user: &mut User, raw: u32, expected: u32, point: Point) {
    user.post_mouse(raw, point, 0).unwrap();
    let message = read_mouse(user).unwrap();
    assert_eq!(message.id, expected);
    user.dispatch_message(message).unwrap();
}

fn move_key(user: &mut User, key: u32) {
    user.post_key(key, true).unwrap();
    let message = user
        .peek_message(
            MessageFilter {
                window: None,
                range: Some((WM_KEYDOWN, WM_KEYDOWN)),
            },
            true,
        )
        .unwrap();
    user.dispatch_message(message).unwrap();
}

#[test]
fn caption_move_previews_then_commits_parent_relative_geometry_once() {
    let mut user = User::new(100_000, 100_000);
    let owner = make_window(
        &mut user,
        b"Owner",
        Rect::new(69_950, 70_000, 70_650, 70_500),
        User::def_window_proc,
        WS_CAPTION,
    );
    let class = user
        .register_class(
            b"Child",
            Class {
                procedure: |user, message| {
                    let handle = message.window.unwrap();
                    match message.id {
                        WM_SYSCOMMAND => {
                            assert_eq!(message.wparam, SC_MOVE | HTCAPTION as u32);
                            assert_eq!(message.screen_point, Point::new(70_000, 70_070));
                        }
                        WM_MOVE => {
                            let count = user.window_data(handle).unwrap();
                            user.set_window_data(handle, count + 1).unwrap();
                        }
                        _ => {}
                    }
                    user.def_window_proc(message)
                },
            },
        )
        .unwrap();
    let child = user
        .create_window_with_frame(
            WindowSpec {
                class,
                parent: Some(owner),
                rect: Rect::new(24, 48, 124, 118),
                title: b"Child",
                visible: true,
            },
            WS_CAPTION,
        )
        .unwrap();
    let original = Rect::new(69_975, 70_064, 70_075, 70_134);
    let anchor = Point::new(70_000, 70_070);
    let end = Point::new(70_040, 70_083);
    move_mouse(&mut user, WM_LBUTTONDOWN, WM_NCLBUTTONDOWN, anchor);
    assert_eq!(user.get_capture(), Some(child));
    move_mouse(&mut user, WM_MOUSEMOVE, WM_MOUSEMOVE, end);
    let preview = Rect::new(70_015, 70_077, 70_115, 70_147);
    assert_eq!(user.window_move_outline(), Some(preview));
    assert_eq!(user.get_window_rect(child), Ok(original));
    assert_eq!(user.window_data(child), Ok(0));
    move_mouse(&mut user, WM_LBUTTONUP, WM_LBUTTONUP, end);
    assert_eq!(user.window_move_outline(), None);
    assert_eq!(user.get_capture(), None);
    assert_eq!(user.get_window_rect(child), Ok(preview));
    assert_eq!(user.window_data(child), Ok(1));
}

#[test]
fn keyboard_move_supports_enter_escape_and_capture_loss() {
    let mut user = User::new(200, 140);
    let original = Rect::new(10, 10, 80, 90);
    let window = make_window(
        &mut user,
        b"Frame",
        original,
        User::def_window_proc,
        WS_CAPTION,
    );
    let other = make_window(
        &mut user,
        b"Other",
        Rect::new(110, 20, 180, 90),
        User::def_window_proc,
        0,
    );
    user.set_focus(Some(other)).unwrap();
    user.send_message(window, WM_SYSCOMMAND, SC_MOVE, 0)
        .unwrap();
    move_key(&mut user, 0x27);
    assert_eq!(user.window_move_outline(), Some(Rect::new(18, 10, 88, 90)));
    move_mouse(
        &mut user,
        WM_RBUTTONDOWN,
        WM_RBUTTONDOWN,
        Point::new(20, 20),
    );
    assert_eq!(user.get_capture(), Some(window));
    move_key(&mut user, 0x1b);
    assert_eq!(user.window_move_outline(), None);
    assert_eq!(user.get_capture(), None);
    assert_eq!(user.get_window_rect(window), Ok(original));

    user.send_message(window, WM_SYSCOMMAND, SC_MOVE, 0)
        .unwrap();
    move_key(&mut user, 0x26);
    user.set_capture(other).unwrap();
    assert_eq!(user.window_move_outline(), None);
    assert_eq!(user.get_window_rect(window), Ok(original));
    user.release_capture();

    user.send_message(window, WM_SYSCOMMAND, SC_MOVE, 0)
        .unwrap();
    move_key(&mut user, 0x28);
    move_key(&mut user, 0x0d);
    assert_eq!(user.get_window_rect(window), Ok(Rect::new(10, 18, 80, 98)));
    assert!(user.get_capture().is_none());
    assert_eq!(user.get_focus(), Some(other));
}

#[test]
fn keyboard_size_selects_edges_and_notifies_only_after_commit() {
    let mut user = User::new(200, 140);
    let original = Rect::new(10, 10, 80, 90);
    let window = make_window(
        &mut user,
        b"Sizing",
        original,
        |user, msg| {
            if msg.id == WM_SIZE {
                let window = msg.window.unwrap();
                assert_eq!(msg.client_point, Point::new(76, 71));
                user.set_window_data(window, user.window_data(window).unwrap() + 1)
                    .unwrap();
            }
            user.def_window_proc(msg)
        },
        WS_CAPTION,
    );
    user.send_message(window, WM_SYSCOMMAND, SC_SIZE, 0)
        .unwrap();
    move_key(&mut user, 0x25);
    move_key(&mut user, 0x28);
    assert_eq!(user.window_move_outline(), Some(original));
    move_key(&mut user, 0x25);
    move_key(&mut user, 0x28);
    let expanded = Rect::new(2, 10, 80, 98);
    assert_eq!(user.window_move_outline(), Some(expanded));
    assert_eq!(user.get_window_rect(window), Ok(original));
    assert_eq!(user.window_data(window), Ok(0));
    move_key(&mut user, 0x1b);
    assert_eq!(user.get_window_rect(window), Ok(original));

    user.send_message(window, WM_SYSCOMMAND, SC_SIZE, 0)
        .unwrap();
    for key in [0x25, 0x25, 0x28, 0x28, 0x0d] {
        move_key(&mut user, key);
    }
    assert_eq!(user.window_move_outline(), None);
    assert_eq!(user.get_capture(), None);
    assert_eq!(user.get_window_rect(window), Ok(expanded));
    assert_eq!(user.window_data(window), Ok(1));
}

#[test]
fn grow_box_hit_tracks_top_and_right_and_rejects_an_invalid_rectangle() {
    let mut user = User::new(200, 140);
    let original = Rect::new(10, 10, 80, 90);
    let window = make_window(
        &mut user,
        b"Grow",
        original,
        User::def_window_proc,
        WS_CAPTION,
    );
    let style = user.get_window_long(window, GWL_STYLE).unwrap();
    assert_eq!(
        user.set_window_long(window, GWL_STYLE, style | WS_SIZEBOX),
        Ok(style)
    );
    let anchor = Point::new(77, 14);
    user.post_mouse(WM_LBUTTONDOWN, anchor, 0).unwrap();
    let down = read_mouse(&mut user).unwrap();
    assert_eq!(down.id, WM_NCLBUTTONDOWN);
    assert_eq!(down.wparam, HTGROWBOX as u32);
    user.dispatch_message(down).unwrap();
    assert_eq!(user.get_capture(), Some(window));
    let valid = Point::new(87, 12);
    move_mouse(&mut user, WM_MOUSEMOVE, WM_MOUSEMOVE, valid);
    let expanded = Rect::new(10, 8, 90, 90);
    assert_eq!(user.window_move_outline(), Some(expanded));
    move_mouse(
        &mut user,
        WM_MOUSEMOVE,
        WM_MOUSEMOVE,
        Point::new(i32::MAX, 100),
    );
    assert_eq!(user.window_move_outline(), Some(expanded));
    assert_eq!(user.get_window_rect(window), Ok(original));
    move_mouse(&mut user, WM_LBUTTONUP, WM_LBUTTONUP, valid);
    assert_eq!(user.get_window_rect(window), Ok(expanded));
    assert_eq!(user.get_capture(), None);
}

#[test]
fn already_queued_caption_release_finishes_the_move() {
    let mut user = User::new(200, 140);
    let window = make_window(
        &mut user,
        b"Frame",
        Rect::new(10, 10, 80, 90),
        User::def_window_proc,
        WS_CAPTION,
    );
    for (id, point) in [
        (WM_LBUTTONDOWN, Point::new(12, 12)),
        (WM_MOUSEMOVE, Point::new(16, 14)),
        (WM_LBUTTONUP, Point::new(19, 16)),
    ] {
        user.post_mouse(id, point, 0).unwrap();
    }

    for id in [WM_NCLBUTTONDOWN, WM_NCMOUSEMOVE, WM_NCLBUTTONUP] {
        let event = read_mouse(&mut user).unwrap();
        assert_eq!(event.id, id);
        user.dispatch_message(event).unwrap();
    }
    assert_eq!(user.get_capture(), None);
    assert_eq!(user.get_window_rect(window), Ok(Rect::new(17, 14, 87, 94)));
}
