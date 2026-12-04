use core::cell::Cell;
use dcpu32_gdi::{font::RasterFont, ColorRef, Gdi};
use dcpu32_win_user::*;

const CONTROL_ID: u32 = 0xabcd_1234;

fn notice(user: &mut User, message: Message) -> i32 {
    if message.id == WM_COMMAND {
        let source = message.source_window.unwrap();
        let owner = message.window.unwrap();
        assert_eq!(message.wparam, CONTROL_ID);
        assert_eq!(user.get_parent(source), Ok(Some(owner)));
        assert_eq!(user.get_class_name(source), Ok(&b"LISTBOX"[..]));
        user.set_window_data(owner, message.lparam as u32).unwrap();
    }
    user.def_window_proc(message)
}

fn listbox(user: &mut User, style: ListBoxStyle) -> (WindowHandle, WindowHandle) {
    let class = user
        .register_class(b"Parent", Class { procedure: notice })
        .unwrap();
    let owner = user
        .create_window(WindowSpec {
            class,
            parent: None,
            rect: Rect::new(0, 0, 50, 40),
            title: b"",
            visible: true,
        })
        .unwrap();
    let list = user
        .create_listbox(ListBoxSpec {
            parent: owner,
            rect: Rect::new(4, 4, 44, 17),
            visible: true,
            id: CONTROL_ID,
            style,
        })
        .unwrap();
    (owner, list)
}

#[test]
fn listbox_ignores_empty_clicks_and_captures_before_focusing() {
    let mut user = User::new(50, 40);
    let (parent, list) = listbox(&mut user, ListBoxStyle::default());
    user.set_focus(Some(parent)).unwrap();
    user.set_window_procedure(parent, |user, message| {
        if message.id == WM_KILLFOCUS {
            let capture = user.get_capture().unwrap();
            assert_eq!(user.get_parent(capture), Ok(message.window));
            user.set_window_data(capture, 1).unwrap();
        }
        user.def_window_proc(message)
    }).unwrap();
    for id in [WM_LBUTTONDOWN, WM_LBUTTONUP, WM_LBUTTONDBLCLK, WM_LBUTTONUP] {
        assert_eq!(user.dispatch_message(Message::window(list, id, 0, 0)), Ok(0));
        assert_eq!(user.get_focus(), Some(parent));
        assert_eq!(user.get_capture(), None);
    }
    assert_eq!(user.kill_system_timer(Some(list), 1), Ok(false));
    user.add_listbox_string(list, b"A").unwrap();
    assert_eq!(user.dispatch_message(Message::window(list, WM_LBUTTONDOWN, 1, 0)), Ok(0));
    assert_eq!(user.get_focus(), Some(list));
    assert_eq!(user.get_capture(), Some(list));
    assert_eq!(user.window_data(list), Ok(1));
    for (id, key) in [(WM_KEYDOWN, 0x24), (WM_KEYDOWN, 0x23), (WM_KEYDOWN, 0x28), (WM_KEYUP, 0x28)] {
        assert_eq!(user.send_message(list, id, key, 0), Ok(0));
    }
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(LB_ERR));
    assert_eq!(user.dispatch_message(Message::window(list, WM_LBUTTONUP, 0, 0)), Ok(0));
    assert_eq!(user.get_capture(), None);
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(0));

    user.set_focus(Some(parent)).unwrap();
    user.set_window_procedure(parent, |user, message| {
        if message.id == WM_KILLFOCUS {
            user.release_capture();
        }
        user.def_window_proc(message)
    }).unwrap();
    assert_eq!(user.dispatch_message(Message::window(list, WM_LBUTTONDOWN, 1, 0)), Ok(0));
    assert_eq!(user.get_capture(), None);
    assert_eq!(user.kill_system_timer(Some(list), 1), Ok(false));
}

#[test]
fn live_style_controls_insertion_selection_scroll_range_and_redraw() {
    let mut user = User::new(50, 40);
    let (_, list) = listbox(&mut user, ListBoxStyle::default());
    let base = user.get_window_long(list, GWL_STYLE).unwrap();
    let client = user.get_client_rect(list).unwrap();
    let outer = user.get_window_rect(list).unwrap();
    let style = base | WS_VSCROLL | WS_BORDER | 15;
    assert_eq!(user.set_window_long(list, GWL_STYLE, style), Ok(base));
    let bordered = user.get_client_rect(list).unwrap();
    assert!(bordered.right < client.right && bordered.bottom < client.bottom);
    assert_eq!(user.get_window_rect(list), Ok(outer));
    assert_eq!(user.add_listbox_string(list, b"B"), Ok(0));
    assert_eq!(user.add_listbox_string(list, b"A"), Ok(0));
    assert_eq!(user.get_scroll_range(list), Ok((0, 100)));
    user.send_message(list, LB_SETSEL, 1, -1).unwrap();
    user.send_message(list, WM_SETREDRAW, 1, 0).unwrap();
    assert_eq!(user.get_window_word(list, GWL_STYLE), Ok(style & !4));
    assert_eq!(user.set_window_word(list, GWL_STYLE, base), Ok(style & !4));
    assert_eq!(user.get_client_rect(list), Ok(client));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(0));
    assert_eq!(user.send_message(list, LB_GETSEL, 1, 0), Ok(0));
    assert_eq!(user.add_listbox_string(list, b"0"), Ok(2));
}

#[test]
fn single_selection_refresh_uses_the_oem_caller_argument() {
    let mut user = User::new(50, 40);
    let (owner, list) = listbox(
        &mut user,
        ListBoxStyle {
            notify: true,
            sorted: true,
            ..ListBoxStyle::default()
        },
    );
    assert_eq!(user.add_listbox_string(list, b"Beta"), Ok(0));
    assert_eq!(user.add_listbox_string(list, b"alpha"), Ok(0));
    assert_eq!(user.add_listbox_string(list, b"Gamma"), Ok(2));
    assert_eq!(user.send_message(list, LB_SETCURSEL, 2, 0), Ok(2));
    assert_eq!(user.insert_listbox_string(list, Some(0), b"Zulu"), Ok(0));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(1));
    assert_eq!(user.send_message(list, LB_GETSEL, 1, 0), Ok(1));
    assert_eq!(user.send_message(list, LB_GETTEXTLEN, 1, 0), Ok(5));
    let mut text = [0xff; 6];
    assert_eq!(user.get_listbox_text(list, 1, &mut text), Ok(5));
    assert_eq!(&text, b"alpha\0");
    assert_eq!(user.send_message(list, LB_DELETESTRING, 0, 0), Ok(3));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(1));
    assert_eq!(user.send_message(list, LB_SETCURSEL, 2, 0), Ok(2));
    assert_eq!(user.delete_listbox_string(list, 2), Ok(2));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(1));
    assert_eq!(user.delete_listbox_string(list, 1), Ok(1));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(1));
    assert_eq!(user.get_listbox_text(list, 1, &mut text), Err(Error::InvalidParameter));
    assert_eq!(user.add_listbox_string(list, b"Beta"), Ok(1));
    assert_eq!(user.add_listbox_string(list, b"Gamma"), Ok(2));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(1));
    user.send_message(list, WM_SETREDRAW, 0, 0).unwrap();
    assert_eq!(user.send_message(list, LB_SETCURSEL, 2, 0), Ok(2));
    user.insert_listbox_string(list, Some(0), b"X").unwrap();
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(2));
    assert_eq!(user.enable_window(list, false), Ok(true));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(0));
    assert_eq!(user.enable_window(list, true), Ok(false));
    assert_eq!(
        user.select_listbox_string(list, Some(2), b"AL"),
        Ok(Some(1))
    );
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(1));
    assert_eq!(user.send_message(list, LB_RESETCONTENT, 0, 0), Ok(0));
    assert_eq!(user.send_message(list, LB_GETCOUNT, 0, 0), Ok(0));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(1));
    user.send_message(list, WM_SETREDRAW, 0, 0).unwrap();
    for _ in 0..8 {
        user.insert_listbox_string(list, None, b"more").unwrap();
    }
    assert_eq!(user.send_message(list, LB_SETCURSEL, 0, 0), Ok(0));
    user.send_message(list, WM_SETREDRAW, 1, 0).unwrap();
    assert_eq!(user.insert_listbox_string(list, None, b"outside"), Ok(8));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(0));
    assert_eq!(user.window_data(owner), Ok(0));
}

#[test]
fn listbox_sorted_add_uses_oem_ansi_order_and_inserts_before_equal_items() {
    let mut user = User::new(50, 40);
    let (_, list) = listbox(&mut user, ListBoxStyle {
        sorted: true,
        ..ListBoxStyle::default()
    });
    assert_eq!(user.add_listbox_string(list, b"Alpha"), Ok(0));
    assert_eq!(user.add_listbox_string(list, b"ALPHA"), Ok(0));
    assert_eq!(user.add_listbox_string(list, b"Al"), Ok(0));
    assert_eq!(user.add_listbox_string(list, b"\xe9"), Ok(0));
    assert_eq!(user.add_listbox_string(list, b"\xc9"), Ok(0));
    assert_eq!(user.add_listbox_string(list, b"\xe9"), Ok(1));
    assert_eq!(user.add_listbox_string(list, b"["), Ok(6));
    assert_eq!(user.insert_listbox_string(list, Some(1), b"Z"), Ok(1));
    let mut bytes = [0; 8];
    for (index, expected) in [&b"\xc9"[..], b"Z", b"\xe9", b"\xe9", b"Al", b"ALPHA", b"Alpha", b"["].into_iter().enumerate() {
        let copied = user.get_listbox_text(list, index as u32, &mut bytes).unwrap() as usize;
        assert_eq!(&bytes[..copied], expected);
    }
}

#[test]
fn multiple_selection_preserves_high_bits_and_notifies_on_input() {
    let mut user = User::new(50, 40);
    let (owner, list) = listbox(
        &mut user,
        ListBoxStyle {
            notify: true,
            multiple: true,
            ..ListBoxStyle::default()
        },
    );
    for index in 0..MAX_LIST_ITEMS as u32 {
        assert_eq!(user.add_listbox_string(list, b"A"), Ok(index));
    }
    assert_eq!(user.add_listbox_string(list, b"full"), Err(Error::Capacity));
    assert_eq!(user.window_data(owner), Ok(LBN_ERRSPACE as u32));
    assert_eq!(user.send_message(list, LB_SETSEL, 1, -1), Ok(0));
    assert_eq!(user.send_message(list, LB_SETSEL, 0, 30), Ok(0));
    assert_eq!(user.send_message(list, LB_DELETESTRING, 0, 0), Ok(31));
    assert_eq!(user.send_message(list, LB_GETSEL, 29, 0), Ok(0));
    assert_eq!(user.send_message(list, LB_GETSEL, 30, 0), Ok(1));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(LB_ERR));
    user.set_windows_hook(WH_CALLWNDPROC, Some(|user, message, _| {
        if message.id == WM_COMMAND {
            let source = message.source_window.unwrap();
            let parent = message.window.unwrap();
            assert_eq!(message.wparam, CONTROL_ID);
            assert_eq!(user.get_parent(source), Ok(Some(parent)));
            assert_eq!(user.get_capture(), None);
            let trace = user.window_data(source).unwrap();
            let previous = match trace {
                0 => LBN_ERRSPACE,
                112 => LBN_DBLCLK,
                _ => LBN_SELCHANGE,
            };
            assert_eq!(user.window_data(parent), Ok(previous as u32));
            user.set_window_data(source, 10 * trace + message.lparam as u32).unwrap();
        }
        false
    })).unwrap();
    let inside = Point::new(5, 5);
    let outside = Point::new(48, 5);
    for (id, point, expected) in [
        (WM_LBUTTONDOWN, inside, LBN_ERRSPACE),
        (WM_LBUTTONUP, inside, LBN_SELCHANGE),
        (WM_LBUTTONDBLCLK, inside, LBN_SELCHANGE),
        (WM_LBUTTONUP, outside, LBN_DBLCLK),
    ] {
        user.post_mouse(id, point, 0).unwrap();
        let message = user.peek_message(MessageFilter::default(), true).unwrap();
        assert_eq!(message.window, Some(list));
        assert_eq!(message.id, id);
        user.dispatch_message(message).unwrap();
        assert_eq!(user.window_data(owner), Ok(expected as u32));
    }
    assert_eq!(user.get_capture(), None);
    assert_eq!(user.window_data(list), Ok(112));
    assert_eq!(user.send_message(list, LB_GETSEL, 0, 0), Ok(1));
    for (id, point) in [
        (WM_LBUTTONDOWN, inside), (WM_MOUSEMOVE, outside), (WM_LBUTTONUP, inside),
    ] {
        user.post_mouse(id, point, u32::from(id != WM_LBUTTONUP)).unwrap();
        let message = user.peek_message(MessageFilter::default(), true).unwrap();
        assert_eq!(message.window, Some(list));
        user.dispatch_message(message).unwrap();
    }
    assert_eq!(user.window_data(list), Ok(1121));
    assert_eq!(user.send_message(list, LB_GETSEL, 0, 0), Ok(1));
}

#[test]
fn space_toggles_the_tracked_multiple_listbox_row_without_releasing_capture() {
    let mut user = User::new(50, 60);
    let (parent, list) = listbox(&mut user, ListBoxStyle {
        notify: true,
        multiple: true,
        ..Default::default()
    });
    user.move_window(list, Rect::new(4, 4, 44, 52)).unwrap();
    for text in [b"A", b"B", b"C"] {
        user.add_listbox_string(list, text).unwrap();
    }
    user.send_message(list, LB_SETSEL, 1, 2).unwrap();
    assert_eq!(user.dispatch_message(Message::window(list, WM_LBUTTONDOWN, 1, 0)), Ok(0));
    assert_eq!(user.send_message(list, LB_GETSEL, 0, 0), Ok(0));
    assert_eq!(user.send_message(list, LB_GETSEL, 2, 0), Ok(0));
    assert_eq!(user.send_message(list, WM_CHAR, b' ' as u32, 0), Ok(0));
    assert_eq!(user.send_message(list, LB_GETSEL, 0, 0), Ok(1));
    assert_eq!(user.window_data(parent), Ok(LBN_SELCHANGE as u32));
    assert_eq!(user.get_capture(), Some(list));

    let mut motion = Message::window(list, WM_MOUSEMOVE, 1, 0);
    motion.client_point = Point::new(2, 15);
    assert_eq!(user.dispatch_message(motion), Ok(0));
    assert_eq!(user.send_message(list, LB_GETSEL, 1, 0), Ok(0));
    assert_eq!(user.dispatch_message(Message { id: WM_LBUTTONUP, wparam: 0, ..motion }), Ok(0));
    assert_eq!(user.get_capture(), None);
    assert_eq!(user.send_message(list, LB_GETSEL, 0, 0), Ok(1));
    assert_eq!(user.send_message(list, LB_GETSEL, 1, 0), Ok(1));
    assert_eq!(user.send_message(list, LB_GETSEL, 2, 0), Ok(0));

    let mut shift_down = Message::window(list, WM_LBUTTONDOWN, 1, 0);
    shift_down.modifiers.shift = true;
    assert_eq!(user.dispatch_message(shift_down), Ok(0));
    motion.client_point = Point::new(2, 29);
    assert_eq!(user.dispatch_message(motion), Ok(0));
    assert_eq!(user.send_message(list, WM_CHAR, b' ' as u32, 0), Ok(0));
    assert_eq!(user.send_message(list, LB_GETSEL, 2, 0), Ok(1));
    motion.client_point = Point::new(2, 1);
    assert_eq!(user.dispatch_message(motion), Ok(0));
    assert_eq!(user.dispatch_message(Message { id: WM_LBUTTONUP, wparam: 0, ..motion }), Ok(0));
    assert_eq!(user.send_message(list, LB_GETSEL, 0, 0), Ok(0));
    assert_eq!(user.send_message(list, LB_GETSEL, 1, 0), Ok(1));
    assert_eq!(user.send_message(list, LB_GETSEL, 2, 0), Ok(1));
}

#[test]
fn listbox_item_changes_queue_partial_damage_and_refresh_the_visible_client_on_display() {
    let mut user = User::new(50, 40);
    let (_, list) = listbox(&mut user, ListBoxStyle {
        vertical_scroll: true,
        ..ListBoxStyle::default()
    });
    for text in [b"A", b"B", b"C", b"D"] {
        user.add_listbox_string(list, text).unwrap();
    }
    let mut pixels = [0; 50 * 40];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(50, 40, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let font = RasterFont::parse(include_bytes!("../../gdi/tests/fixtures/probe.fnt")).unwrap();
    let font = gdi.create_raster_font(font).unwrap();
    gdi.select_font(dc, font).unwrap();
    let height = gdi.text_metrics(dc).unwrap().height as i32;
    let paint = |user: &mut User, gdi: &mut Gdi<'_>| {
        user.paint(list, gdi, dc, |_, _, _| unreachable!()).unwrap();
    };
    user.send_message(list, LB_SETCURSEL, 0, 0).unwrap();
    paint(&mut user, &mut gdi);
    user.send_message(list, LB_SETCURSEL, 1, 0).unwrap();
    paint(&mut user, &mut gdi);
    assert_eq!(user.get_scroll_range(list), Ok((0, 100)));
    let first = Point::new(18, 4);
    let second = Point::new(18, 4 + height);
    let first_color = gdi.get_pixel(dc, first).unwrap();
    let background = gdi.get_pixel(dc, second).unwrap();
    let marker = ColorRef::rgb(7, 61, 93);
    gdi.set_pixel(dc, first, marker).unwrap();
    gdi.set_pixel(dc, second, marker).unwrap();

    assert_eq!(user.add_listbox_string(list, b"E"), Ok(4));
    assert_eq!(user.get_scroll_range(list), Ok((0, 100)));
    assert_eq!(user.get_update_rect(list), Ok(None));
    paint(&mut user, &mut gdi);
    assert_eq!(gdi.get_pixel(dc, first), Ok(marker));
    assert_eq!(gdi.get_pixel(dc, second), Ok(marker));

    assert_eq!(user.insert_listbox_string(list, Some(1), b"X"), Ok(1));
    paint(&mut user, &mut gdi);
    assert_eq!(gdi.get_pixel(dc, first), Ok(marker));
    assert_eq!(gdi.get_pixel(dc, second), Ok(background));

    gdi.set_pixel(dc, second, marker).unwrap();
    user.set_windows_hook(WH_CALLWNDPROC, Some(|_, message, _| {
        assert_ne!(message.id, WM_PAINT);
        false
    })).unwrap();
    let delete = Message::window(list, LB_DELETESTRING, 1, 0);
    assert_eq!(user.dispatch_message_on_display(delete, &mut gdi, dc), Ok(5));
    assert_eq!(user.get_update_rect(list), Ok(None));
    assert_eq!(gdi.get_pixel(dc, first), Ok(first_color));
    assert_eq!(gdi.get_pixel(dc, second), Ok(background));
}

#[test]
fn display_scroll_moves_visible_listbox_pixels_without_copying_the_scrollbar() {
    let mut user = User::new(80, 100);
    let (owner, list) = listbox(&mut user, ListBoxStyle {
        vertical_scroll: true,
        no_redraw: true,
        ..ListBoxStyle::default()
    });
    user.move_window(owner, Rect::new(0, 0, 80, 100)).unwrap();
    user.move_window(list, Rect::new(4, 4, 44, 64)).unwrap();
    for _ in 0..18 {
        user.add_listbox_string(list, b" ").unwrap();
    }
    user.send_message(list, WM_SETREDRAW, 1, 0).unwrap();
    let mut pixels = [0; 80 * 100];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(80, 100, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let font = RasterFont::parse(include_bytes!("../../gdi/tests/fixtures/probe.fnt")).unwrap();
    let font = gdi.create_raster_font(font).unwrap();
    gdi.select_font(dc, font).unwrap();
    let height = gdi.text_metrics(dc).unwrap().height as i32;
    user.set_focus(Some(list)).unwrap();
    user.paint(list, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    user.set_windows_hook(WH_CALLWNDPROC, Some(|user, message, _| {
        if message.id == WM_PAINT {
            let list = message.window.unwrap();
            user.set_window_data(list, user.window_data(list).unwrap() + 1).unwrap();
        }
        false
    })).unwrap();

    let destination = Point::new(18, 4);
    let source = Point::new(18, 4 + height);
    let exposed = Point::new(18, 64 - height);
    let bar = Point::new(36, 20 + height);
    let background = gdi.get_pixel(dc, exposed).unwrap();
    let marker = ColorRef::rgb(7, 61, 93);
    for point in [source, exposed, bar] {
        gdi.set_pixel(dc, point, marker).unwrap();
    }
    let scroll = Message::window(list, WM_VSCROLL, SB_LINEDOWN, 0);
    assert_eq!(user.dispatch_message_on_display(scroll, &mut gdi, dc), Ok(0));
    assert_eq!(user.get_scroll_pos(list), Ok(12));
    assert_eq!(user.get_update_rect(list), Ok(None));
    assert_eq!(gdi.get_pixel(dc, destination), Ok(marker));
    assert_eq!(gdi.get_pixel(dc, exposed), Ok(background));
    assert_ne!(gdi.get_pixel(dc, Point::new(bar.x, bar.y - height)), Ok(marker));
    assert!(user.take_display_redraw());
    assert_eq!(user.window_data(list), Ok(1));

    // The embedded arrow sends the same command with the display attached.
    gdi.set_pixel(dc, source, marker).unwrap();
    let mut down = Message::window(list, WM_LBUTTONDOWN, 1, 0);
    down.client_point = Point::new(31, 54);
    assert_eq!(user.dispatch_message_on_display(down, &mut gdi, dc), Ok(0));
    assert_eq!(user.get_scroll_pos(list), Ok(25));
    assert_eq!(user.get_update_rect(list), Ok(None));
    assert_eq!(gdi.get_pixel(dc, destination), Ok(marker));
    assert_eq!(user.get_capture(), Some(list));
    assert_eq!(user.window_data(list), Ok(2));

    let mut up = Message::window(list, WM_LBUTTONUP, 0, 0);
    up.client_point = down.client_point;
    user.dispatch_message_on_display(up, &mut gdi, dc).unwrap();
    assert_eq!(user.get_capture(), None);
    user.paint(list, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();

    gdi.set_pixel(dc, source, marker).unwrap();
    user.invalidate_rect(list, Some(Rect::new(14, height, 15, height + 1)), true).unwrap();
    user.dispatch_message_on_display(scroll, &mut gdi, dc).unwrap();
    assert_eq!(user.get_scroll_pos(list), Ok(37));
    assert_eq!(user.get_update_rect(list), Ok(None));
    assert_eq!(gdi.get_pixel(dc, destination), Ok(background));

    user.send_message(list, WM_SETREDRAW, 0, 0).unwrap();
    gdi.set_pixel(dc, source, marker).unwrap();
    user.dispatch_message_on_display(scroll, &mut gdi, dc).unwrap();
    assert_eq!(user.get_scroll_pos(list), Ok(50));
    assert_eq!(gdi.get_pixel(dc, source), Ok(marker));
    assert_eq!(gdi.get_pixel(dc, destination), Ok(background));

    user.send_message(list, WM_SETREDRAW, 1, 0).unwrap();
    let thumb = Message::window(list, WM_VSCROLL, SB_THUMBPOSITION, 75);
    assert_eq!(user.dispatch_message_on_display(thumb, &mut gdi, dc), Ok(0));
    assert_eq!(user.get_scroll_pos(list), Ok(75));
    assert_eq!(user.insert_listbox_string(list, Some(7), b"X"), Ok(7));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(1));
    assert_eq!(user.get_scroll_pos(list), Ok(11));
    user.paint(list, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    assert_eq!(user.get_scroll_pos(list), Ok(11));
    assert_eq!(user.dispatch_message_on_display(scroll, &mut gdi, dc), Ok(0));
    assert_eq!(user.get_scroll_pos(list), Ok(22));

    assert_eq!(user.send_message(list, LB_SETCURSEL, 0, 0), Ok(0));
    assert_eq!(user.dispatch_message_on_display(thumb, &mut gdi, dc), Ok(0));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(0));
    let space = Message::window(list, WM_CHAR, b' ' as u32, 0);
    assert_eq!(user.dispatch_message_on_display(space, &mut gdi, dc), Ok(0));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(6));
}

#[test]
fn keyboard_scroll_preserves_clean_rows_and_repaints_selection_before_notification() {
    let mut user = User::new(50, 40);
    let (owner, list) = listbox(&mut user, ListBoxStyle {
        notify: true,
        ..ListBoxStyle::default()
    });
    let mut pixels = [0; 50 * 40];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(50, 40, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    let font = RasterFont::parse(include_bytes!("../../gdi/tests/fixtures/probe.fnt")).unwrap();
    let font = gdi.create_raster_font(font).unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    gdi.select_font(dc, font).unwrap();
    let height = gdi.text_metrics(dc).unwrap().height as i32;
    user.move_window(list, Rect::new(4, 4, 44, 4 + 4 * height)).unwrap();
    for _ in 0..6 {
        user.add_listbox_string(list, b" ").unwrap();
    }
    user.send_message(list, LB_SETCURSEL, 0, 0).unwrap();
    user.set_focus(Some(list)).unwrap();
    user.paint(list, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    let select = Message::window(list, LB_SETCURSEL, 3, 0);
    assert_eq!(user.dispatch_message_on_display(select, &mut gdi, dc), Ok(3));
    assert_eq!(user.get_update_rect(list), Ok(None));
    let point = |row| Point::new(18, 4 + row * height);
    let marker = ColorRef::rgb(7, 61, 93);
    gdi.set_pixel(dc, point(2), marker).unwrap();
    user.set_window_procedure(owner, |user, message| {
        if message.id == WM_COMMAND {
            assert_eq!(user.get_update_rect(message.source_window.unwrap()), Ok(None));
        }
        notice(user, message)
    }).unwrap();

    let key = Message::window(list, WM_KEYDOWN, 0x28, 0);
    assert_eq!(user.dispatch_message_on_display(key, &mut gdi, dc), Ok(0));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(3));
    assert_eq!(user.window_data(owner), Ok(0));
    assert_eq!(user.get_update_rect(list), Ok(None));
    assert_eq!(gdi.get_pixel(dc, point(1)), Ok(marker));
    assert_eq!(gdi.get_pixel(dc, point(2)), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(dc, point(3)), Ok(ColorRef::BLACK));

    let up = Message { id: WM_KEYUP, ..key };
    assert_eq!(user.dispatch_message_on_display(up, &mut gdi, dc), Ok(0));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(4));
    assert_eq!(user.window_data(owner), Ok(LBN_SELCHANGE as u32));

    let style = user.get_window_long(list, GWL_STYLE).unwrap();
    user.set_window_long(list, GWL_STYLE, style | 8).unwrap();
    user.paint(list, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    gdi.set_pixel(dc, point(1), marker).unwrap();
    let space = Message::window(list, WM_KEYDOWN, 0x20, 0);
    assert_eq!(user.dispatch_message_on_display(space, &mut gdi, dc), Ok(0));
    assert_eq!(user.send_message(list, LB_GETSEL, 4, 0), Ok(1));
    assert_eq!(user.translate_message(&space, |_, _| Some(' ')), Ok(true));
    let character = user.peek_message(MessageFilter::from_oem_bounds(Some(list), WM_CHAR, WM_CHAR), true)
        .unwrap();
    assert_eq!(user.dispatch_message_on_display(character, &mut gdi, dc), Ok(0));
    assert_eq!(user.send_message(list, LB_GETSEL, 4, 0), Ok(0));
    assert_eq!(user.get_update_rect(list), Ok(None));
    assert_eq!(gdi.get_pixel(dc, point(1)), Ok(marker));
    assert_eq!(gdi.get_pixel(dc, point(3)), Ok(ColorRef::WHITE));

    user.set_window_data(owner, 0).unwrap();
    let select = Message::window(list, LB_SETSEL, 1, -1);
    assert_eq!(user.dispatch_message_on_display(select, &mut gdi, dc), Ok(0));
    assert_eq!(user.get_update_rect(list), Ok(None));
    assert_eq!(gdi.get_pixel(dc, point(3)), Ok(ColorRef::BLACK));
    assert_eq!(user.window_data(owner), Ok(0));
    user.send_message(list, WM_SETREDRAW, 0, 0).unwrap();
    let clear = Message { wparam: 0, ..select };
    assert_eq!(user.dispatch_message_on_display(clear, &mut gdi, dc), Ok(0));
    assert_eq!(user.send_message(list, LB_GETSEL, 4, 0), Ok(0));
    assert_eq!(gdi.get_pixel(dc, point(3)), Ok(ColorRef::BLACK));
    user.send_message(list, WM_SETREDRAW, 1, 0).unwrap();
    user.paint(list, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    assert_eq!(gdi.get_pixel(dc, point(3)), Ok(ColorRef::WHITE));

    user.send_message(list, WM_SETREDRAW, 0, 0).unwrap();
    assert_eq!(user.dispatch_message_on_display(select, &mut gdi, dc), Ok(0));
    assert_eq!(gdi.get_pixel(dc, point(3)), Ok(ColorRef::WHITE));
    assert_eq!(user.enable_window(list, false), Ok(true));
    assert_eq!(user.get_window_long(list, GWL_STYLE).unwrap() & 4, 0);
    user.paint(list, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    assert_eq!(gdi.get_pixel(dc, point(3)), Ok(ColorRef::BLACK));
}

#[test]
fn listbox_keyboard_preview_commits_at_the_oem_release() {
    let mut user = User::new(50, 40);
    let (owner, list) = listbox(&mut user, ListBoxStyle {
        notify: true,
        multiple: true,
        ..ListBoxStyle::default()
    });
    for text in [b"A", b"B", b"C", b"D", b"E"] {
        user.add_listbox_string(list, text).unwrap();
    }
    user.set_focus(Some(list)).unwrap();
    user.send_message(list, LB_SETSEL, 1, 0).unwrap();
    let mut down = Message::window(list, WM_KEYDOWN, 0x28, 0);
    down.modifiers.shift = true;
    for _ in 0..2 {
        assert_eq!(user.dispatch_message(down), Ok(0));
    }
    assert_eq!(user.dispatch_message(Message { id: WM_KEYUP, ..down }), Ok(0));
    assert_eq!(user.send_message(list, LB_GETSEL, 0, 0), Ok(0));
    assert_eq!(user.send_message(list, LB_GETSEL, 2, 0), Ok(0));
    assert_eq!(user.window_data(owner), Ok(0));
    user.set_focus(Some(owner)).unwrap();
    assert_eq!(user.send_message(list, LB_GETSEL, 0, 0), Ok(0));
    assert_eq!(user.window_data(owner), Ok(0));
    user.set_focus(Some(list)).unwrap();
    for id in [WM_LBUTTONDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONUP] {
        assert_eq!(user.dispatch_message(Message::window(list, id, 0, 0)), Ok(0));
        assert_eq!(user.get_capture(), None);
    }
    assert_eq!(user.window_data(owner), Ok(0));
    assert_eq!(user.send_message(list, WM_KEYUP, 0x10, 0), Ok(0));
    for row in 0..=2 {
        assert_eq!(user.send_message(list, LB_GETSEL, row, 0), Ok(1));
    }
    assert_eq!(user.window_data(owner), Ok(LBN_SELCHANGE as u32));

    user.set_window_data(owner, 0).unwrap();
    down.modifiers.shift = false;
    down.modifiers.control = true;
    assert_eq!(user.dispatch_message(down), Ok(0));
    assert_eq!(user.dispatch_message(Message { id: WM_KEYUP, ..down }), Ok(0));
    assert_eq!(user.send_message(list, LB_GETSEL, 3, 0), Ok(0));
    assert_eq!(user.window_data(owner), Ok(0));
    down.modifiers.control = false;
    assert_eq!(user.dispatch_message(down), Ok(0));
    assert_eq!(user.send_message(list, LB_GETSEL, 2, 0), Ok(0));
    assert_eq!(user.send_message(list, LB_GETSEL, 4, 0), Ok(0));
    assert_eq!(user.dispatch_message(Message { id: WM_KEYUP, ..down }), Ok(0));
    assert_eq!(user.send_message(list, LB_GETSEL, 4, 0), Ok(1));
    assert_eq!(user.send_message(list, LB_GETSEL, 2, 0), Ok(0));
    assert_eq!(user.window_data(owner), Ok(LBN_SELCHANGE as u32));
    assert_eq!(user.get_capture(), None);
}

#[test]
fn listbox_character_search_reveals_matches_and_uses_oem_keyboard_rules() {
    let mut user = User::new(50, 40);
    let (owner, list) = listbox(&mut user, ListBoxStyle {
        notify: true,
        ..ListBoxStyle::default()
    });
    for text in [b"\xC0", b"A", b"B", b"C", b"\xC0", b"D", b"@"] {
        user.add_listbox_string(list, text).unwrap();
    }
    user.send_message(list, LB_SETCURSEL, 0, 0).unwrap();
    let mut pixels = [0; 50 * 40];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(50, 40, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    let font = RasterFont::parse(include_bytes!("../../gdi/tests/fixtures/probe.fnt")).unwrap();
    let font = gdi.create_raster_font(font).unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    gdi.select_font(dc, font).unwrap();
    let height = gdi.text_metrics(dc).unwrap().height as i32;
    user.move_window(list, Rect::new(4, 4, 44, 4 + 4 * height)).unwrap();
    user.set_focus(Some(list)).unwrap();
    user.paint(list, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    assert_eq!(user.send_message(list, LB_SETCURSEL, 3, 0), Ok(3));
    user.paint(list, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    let point = |row| Point::new(18, 4 + row * height);
    let marker = ColorRef::rgb(7, 61, 93);
    gdi.set_pixel(dc, point(2), marker).unwrap();
    user.set_window_procedure(owner, |user, message| {
        if message.id == WM_COMMAND {
            assert_eq!(user.get_update_rect(message.source_window.unwrap()), Ok(None));
        }
        notice(user, message)
    }).unwrap();
    let different_high_byte = Message::window(list, WM_CHAR, 0xe0, 0);
    assert_eq!(user.dispatch_message_on_display(different_high_byte, &mut gdi, dc), Ok(0));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(3));
    let accented = Message::window(list, WM_CHAR, 0xc0, 0);
    assert_eq!(user.dispatch_message_on_display(accented, &mut gdi, dc), Ok(0));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(4));
    assert_eq!(user.window_data(owner), Ok(LBN_SELCHANGE as u32));
    assert_eq!(gdi.get_pixel(dc, point(1)), Ok(marker));
    assert_eq!(gdi.get_pixel(dc, point(3)), Ok(ColorRef::BLACK));

    user.set_window_data(owner, 0).unwrap();
    let mut forward_only = accented;
    forward_only.modifiers.shift = true;
    assert_eq!(user.dispatch_message_on_display(forward_only, &mut gdi, dc), Ok(0));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(4));
    assert_eq!(user.window_data(owner), Ok(0));
    assert_eq!(user.get_update_rect(list), Ok(None));

    assert_eq!(user.dispatch_message_on_display(accented, &mut gdi, dc), Ok(0));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(0));
    user.set_window_data(owner, 0).unwrap();
    let mut control_a = Message::window(list, WM_CHAR, 1, 0);
    control_a.modifiers.control = true;
    assert_eq!(user.dispatch_message_on_display(control_a, &mut gdi, dc), Ok(0));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(0));
    assert_eq!(gdi.get_pixel(dc, point(0)), Ok(ColorRef::BLACK));
    assert_eq!(gdi.get_pixel(dc, point(1)), Ok(ColorRef::WHITE));
    assert_eq!(user.get_caret_pos(), Some(Point::new(0, 2 * height - 1)));
    let control_at = Message { wparam: 0, ..control_a };
    assert_eq!(user.dispatch_message_on_display(control_at, &mut gdi, dc), Ok(0));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(0));
    assert_eq!(user.get_caret_pos(), Some(Point::new(0, 4 * height - 1)));
    assert_eq!(user.window_data(owner), Ok(0));
    assert_eq!(user.get_update_rect(list), Ok(None));

    let space = Message::window(list, WM_CHAR, b' ' as u32, 0);
    assert_eq!(user.dispatch_message_on_display(space, &mut gdi, dc), Ok(0));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(6));
    assert_eq!(user.window_data(owner), Ok(LBN_SELCHANGE as u32));

    user.set_window_data(owner, 0).unwrap();
    assert_eq!(user.select_listbox_string(list, Some(99), b"missing"), Ok(None));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(LB_ERR));
    assert_eq!(user.window_data(owner), Ok(0));
    assert_eq!(user.dispatch_message_on_display(space, &mut gdi, dc), Ok(0));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(6));
    assert_eq!(user.send_message(list, LB_SETCURSEL, u32::MAX, 0), Ok(LB_ERR));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(LB_ERR));
    assert_eq!(user.dispatch_message_on_display(space, &mut gdi, dc), Ok(0));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(6));

    let style = user.get_window_long(list, GWL_STYLE).unwrap();
    user.set_window_long(list, GWL_STYLE, style | 8).unwrap();
    user.paint(list, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    let plain_a = Message { wparam: b'a' as u32, ..accented };
    assert_eq!(user.dispatch_message_on_display(plain_a, &mut gdi, dc), Ok(0));
    assert_eq!(user.send_message(list, LB_GETSEL, 1, 0), Ok(1));
    assert_eq!(user.send_message(list, LB_GETSEL, 6, 0), Ok(0));

    let mut shift_c = Message { wparam: b'C' as u32, ..accented };
    shift_c.modifiers.shift = true;
    assert_eq!(user.dispatch_message_on_display(shift_c, &mut gdi, dc), Ok(0));
    for row in 1..=3 {
        assert_eq!(user.send_message(list, LB_GETSEL, row, 0), Ok(1));
    }

    user.set_window_data(owner, 0).unwrap();
    assert_eq!(user.dispatch_message_on_display(control_at, &mut gdi, dc), Ok(0));
    assert_eq!(user.send_message(list, LB_GETSEL, 6, 0), Ok(0));
    assert_eq!(user.window_data(owner), Ok(0));
    assert_eq!(user.get_update_rect(list), Ok(None));
    assert_eq!(user.get_caret_pos(), Some(Point::new(0, 4 * height - 1)));
    let bottom = 4 + 4 * height - 1;
    let pixels = [
        gdi.get_pixel(dc, Point::new(42, bottom)).unwrap(),
        gdi.get_pixel(dc, Point::new(43, bottom)).unwrap(),
    ];
    assert!(pixels.contains(&ColorRef::BLACK) && pixels.contains(&ColorRef::WHITE));

    let control_a = Message { wparam: 1, ..control_at };
    assert_eq!(user.dispatch_message_on_display(control_a, &mut gdi, dc), Ok(0));
    let control_accented = Message { wparam: 0xc0, ..control_at };
    assert_eq!(user.dispatch_message_on_display(control_accented, &mut gdi, dc), Ok(0));
    assert_eq!(user.send_message(list, LB_SETSEL, 1, 5), Ok(0));
    user.paint(list, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    let mut shift_control_at = control_at;
    shift_control_at.modifiers.shift = true;
    assert_eq!(user.dispatch_message_on_display(shift_control_at, &mut gdi, dc), Ok(0));
    for row in 4..=6 {
        assert_eq!(user.send_message(list, LB_GETSEL, row, 0), Ok(0));
    }
    assert_eq!(user.send_message(list, LB_GETSEL, 3, 0), Ok(1));
    assert_eq!(user.window_data(owner), Ok(LBN_SELCHANGE as u32));
    assert_eq!(user.get_capture(), None);
}

#[test]
fn keyboard_scrolls_selection_into_view_for_gdi_paint() {
    let mut user = User::new(50, 40);
    let (owner, list) = listbox(
        &mut user,
        ListBoxStyle {
            notify: true,
            ..ListBoxStyle::default()
        },
    );
    for text in [b"A", b"B", b"C", b"D"] {
        user.add_listbox_string(list, text).unwrap();
    }
    user.set_focus(Some(list)).unwrap();
    user.send_message(list, WM_KEYDOWN, 0x23, 0).unwrap();
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(3));
    assert_eq!(user.window_data(owner), Ok(LBN_SELCHANGE as u32));
    let mut pixels = [0; 50 * 40];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(50, 40, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let font = RasterFont::parse(include_bytes!("../../gdi/tests/fixtures/probe.fnt")).unwrap();
    let font = gdi.create_raster_font(font).unwrap();
    gdi.select_font(dc, font).unwrap();
    user.send_message(list, WM_SETREDRAW, 0, 0).unwrap();
    let filter = MessageFilter {
        window: Some(list),
        ..MessageFilter::default()
    };
    assert!(user.peek_message(filter, true).is_none());
    user.send_message(list, WM_SETREDRAW, 1, 0).unwrap();
    assert_eq!(user.peek_message(filter, true).unwrap().id, WM_PAINT);
    user.paint(list, &mut gdi, dc, |_, _, _| {
        unreachable!("LISTBOX owns its paint")
    })
    .unwrap();
    assert_eq!(gdi.get_pixel(dc, Point::new(5, 4)), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(dc, Point::new(5, 10)), Ok(ColorRef::BLACK));
    let background = ColorRef::rgb(10, 20, 30);
    let ink = ColorRef::rgb(40, 50, 60);
    user.set_sys_colors(&[(COLOR_WINDOW, background), (COLOR_WINDOWTEXT, ink)])
        .unwrap();
    user.paint(list, &mut gdi, dc, |_, _, _| unreachable!())
        .unwrap();
    assert_eq!(gdi.get_pixel(dc, Point::new(5, 4)), Ok(background));
    assert_eq!(gdi.get_pixel(dc, Point::new(5, 10)), Ok(ColorRef::from_raw(!background.raw())));
    user.send_message(list, LB_SETCURSEL, 0, 0).unwrap();
    for (id, committed) in [(WM_LBUTTONDOWN, 0), (WM_LBUTTONUP, 2)] {
        user.post_mouse(id, Point::new(5, 16), 0).unwrap();
        let message = user.peek_message(MessageFilter::default(), true).unwrap();
        assert_eq!(message.window, Some(list));
        user.dispatch_message_on_display(message, &mut gdi, dc).unwrap();
        assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(committed));
        if id == WM_LBUTTONDOWN {
            assert_eq!(gdi.get_pixel(dc, Point::new(18, 16)), Ok(ColorRef::from_raw(!background.raw())));
        }
    }
    assert_eq!(user.get_capture(), None);
}

#[test]
fn listbox_focus_uses_the_blinking_gray_caret_at_the_row_bottom() {
    let mut user = User::new(50, 40);
    let (_, list) = listbox(&mut user, ListBoxStyle::default());
    user.add_listbox_string(list, b"A").unwrap();
    user.add_listbox_string(list, b"B").unwrap();
    user.send_message(list, LB_SETCURSEL, 0, 0).unwrap();
    user.send_message(list, LB_SETCURSEL, u32::MAX, 0).unwrap();
    let mut pixels = [0; 50 * 40];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(50, 40, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let font = RasterFont::parse(include_bytes!("../../gdi/tests/fixtures/probe.fnt")).unwrap();
    let font = gdi.create_raster_font(font).unwrap();
    gdi.select_font(dc, font).unwrap();
    let height = gdi.text_metrics(dc).unwrap().height as i32;
    let before_caret = user.client_to_screen(list, Point::new(0, height - 2)).unwrap();
    let underline = user.client_to_screen(list, Point::new(0, height - 1)).unwrap();
    let neighbor = Point::new(underline.x + 1, underline.y);
    let draw = |user: &mut User, gdi: &mut Gdi<'_>| {
        user.paint(list, gdi, dc, |_, _, _| unreachable!()).unwrap();
    };

    user.set_focus(Some(list)).unwrap();
    assert!(user.get_caret_pos().is_some());
    draw(&mut user, &mut gdi);
    assert_eq!(user.get_caret_pos(), Some(Point::new(0, height - 1)));
    assert_eq!(gdi.get_pixel(dc, before_caret), Ok(ColorRef::WHITE));
    let pair = [gdi.get_pixel(dc, underline).unwrap(), gdi.get_pixel(dc, neighbor).unwrap()];
    assert!(pair.contains(&ColorRef::BLACK) && pair.contains(&ColorRef::WHITE));
    user.advance_time(user.caret_blink_timeout().unwrap()).unwrap();
    draw(&mut user, &mut gdi);
    assert_eq!(gdi.get_pixel(dc, underline), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(dc, neighbor), Ok(ColorRef::WHITE));

    let select = Message::window(list, LB_SETCURSEL, 1, 0);
    assert_eq!(user.dispatch_message_on_display(select, &mut gdi, dc), Ok(1));
    assert_eq!(user.get_caret_pos(), Some(Point::new(0, 2 * height - 1)));
    assert_eq!(gdi.get_pixel(dc, underline), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(dc, neighbor), Ok(ColorRef::WHITE));

    user.set_focus(None).unwrap();
    assert_eq!(user.get_caret_pos(), None);
    draw(&mut user, &mut gdi);
    let selected_bottom = Point::new(underline.x, underline.y + height);
    assert_eq!(gdi.get_pixel(dc, selected_bottom), Ok(ColorRef::BLACK));
    assert_eq!(gdi.get_pixel(dc, Point::new(selected_bottom.x + 1, selected_bottom.y)), Ok(ColorRef::BLACK));
}

#[test]
fn disabled_listbox_masks_glyphs_before_inverting_the_selected_row() {
    let mut user = User::new(50, 40);
    let (_, list) = listbox(&mut user, ListBoxStyle::default());
    user.add_listbox_string(list, b"A").unwrap();
    let background = ColorRef::rgb(20, 45, 70);
    let ink = ColorRef::rgb(30, 80, 120);
    user.set_sys_colors(&[(COLOR_WINDOW, background), (COLOR_WINDOWTEXT, ink)]).unwrap();
    let mut pixels = [0; 50 * 40];
    let mut font_bytes = *include_bytes!("../../gdi/tests/fixtures/probe.fnt");
    // Set neighboring ink pixels with opposite checkerboard phases in A.
    font_bytes[0x7c] = 0xc0;
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(50, 40, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let font = RasterFont::parse(&font_bytes).unwrap();
    let font = gdi.create_raster_font(font).unwrap();
    gdi.select_font(dc, font).unwrap();
    let paint = |user: &mut User, gdi: &mut Gdi<'_>| {
        user.paint(list, gdi, dc, |_, _, _| unreachable!()).unwrap();
    };
    paint(&mut user, &mut gdi);
    let origin = user.client_to_screen(list, Point::new(2, 0)).unwrap();
    let enabled: [[ColorRef; 16]; 6] = core::array::from_fn(|y| {
        core::array::from_fn(|x| gdi.get_pixel(dc, Point::new(origin.x + x as i32, origin.y + y as i32)).unwrap())
    });
    user.enable_window(list, false).unwrap();
    paint(&mut user, &mut gdi);
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(0));
    for selected in [true, false] {
        if !selected {
            user.send_message(list, LB_SETCURSEL, u32::MAX, 0).unwrap();
            paint(&mut user, &mut gdi);
        }
        let mut removed_ink = false;
        let mut retained_ink = false;
        for (y, row) in enabled.iter().enumerate() {
            for (x, &before) in row.iter().enumerate() {
                let keep = (x + y) % 2 == 0;
                let color = if keep { before } else { background };
                removed_ink |= !keep && before == ink;
                retained_ink |= keep && before == ink;
                let expected = if selected { ColorRef::from_raw(!color.raw()) } else { color };
                let point = Point::new(origin.x + x as i32, origin.y + y as i32);
                assert_eq!(gdi.get_pixel(dc, point), Ok(expected), "pixel ({x}, {y})");
            }
        }
        assert!(removed_ink && retained_ink);
    }
}

#[test]
fn embedded_scrollbar_moves_the_view_and_keeps_selection() {
    let mut user = User::new(80, 100);
    let (owner, list) = listbox(
        &mut user,
        ListBoxStyle {
            notify: true,
            vertical_scroll: true,
            ..ListBoxStyle::default()
        },
    );
    user.move_window(owner, Rect::new(0, 0, 80, 100)).unwrap();
    user.move_window(list, Rect::new(4, 4, 44, 64)).unwrap();
    assert_eq!(user.children(list).count(), 0);
    for _ in 0..18 {
        user.add_listbox_string(list, b"A").unwrap();
    }
    user.send_message(list, LB_SETCURSEL, 0, 0).unwrap();
    let mut pixels = [0; 80 * 100];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(80, 100, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let font = RasterFont::parse(include_bytes!("../../gdi/tests/fixtures/probe.fnt")).unwrap();
    let font = gdi.create_raster_font(font).unwrap();
    gdi.select_font(dc, font).unwrap();
    let paint = |user: &mut User, gdi: &mut Gdi<'_>| {
        user.paint(list, gdi, dc, |_, _, _| {
            unreachable!("LISTBOX owns its paint")
        })
        .unwrap();
    };
    paint(&mut user, &mut gdi);
    assert_eq!(user.get_scroll_range(list), Ok((0, 100)));
    assert_eq!(gdi.get_pixel(dc, Point::new(5, 4)), Ok(ColorRef::BLACK));
    assert_eq!(gdi.get_pixel(dc, Point::new(35, 16)), Ok(ColorRef::BLACK));
    assert_eq!(gdi.get_pixel(dc, Point::new(35, 17)), Ok(ColorRef::WHITE));

    let mouse = |user: &mut User, id, point| {
        user.post_mouse(id, point, u32::from(id != WM_LBUTTONUP))
            .unwrap();
        let message = user.peek_message(MessageFilter::default(), true).unwrap();
        assert_eq!(message.window, Some(list));
        assert_eq!(message.id, id);
        user.dispatch_message(message).unwrap();
    };
    let down = Point::new(35, 58);
    mouse(&mut user, WM_LBUTTONDOWN, down);
    mouse(&mut user, WM_LBUTTONDOWN, Point::new(5, 5));
    mouse(&mut user, WM_LBUTTONUP, down);
    assert_eq!(user.get_scroll_pos(list), Ok(12));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(0));
    paint(&mut user, &mut gdi);
    assert_eq!(user.get_scroll_pos(list), Ok(12));
    assert_eq!(gdi.get_pixel(dc, Point::new(5, 4)), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(dc, Point::new(35, 19)), Ok(ColorRef::BLACK));

    mouse(&mut user, WM_LBUTTONDOWN, Point::new(35, 22));
    mouse(&mut user, WM_MOUSEMOVE, down);
    assert_eq!(user.get_scroll_pos(list), Ok(12));
    mouse(&mut user, WM_MOUSEMOVE, Point::new(54, 95));
    assert_eq!(user.get_scroll_pos(list), Ok(12));
    mouse(&mut user, WM_LBUTTONUP, down);
    assert_eq!(user.get_capture(), None);
    assert_eq!(user.get_scroll_pos(list), Ok(100));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(0));
    assert_eq!(user.window_data(owner), Ok(0));

    let first_row = Point::new(5, 5);
    mouse(&mut user, WM_LBUTTONDOWN, first_row);
    mouse(&mut user, WM_LBUTTONUP, first_row);
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(8));
    assert_eq!(user.window_data(owner), Ok(LBN_SELCHANGE as u32));
    for index in (10..18).rev() {
        user.delete_listbox_string(list, index).unwrap();
    }
    assert_eq!(user.get_scroll_range(list), Ok((0, 0)));
    paint(&mut user, &mut gdi);
    assert_eq!(gdi.get_pixel(dc, Point::new(35, 22)), Ok(ColorRef::WHITE));
}

#[test]
fn dragging_outside_repeats_and_commits_only_on_release() {
    let mut user = User::new(50, 40);
    let (owner, list) = listbox(
        &mut user,
        ListBoxStyle {
            notify: true,
            vertical_scroll: true,
            ..ListBoxStyle::default()
        },
    );
    for _ in 0..6 {
        user.add_listbox_string(list, b"A").unwrap();
    }
    user.send_message(list, LB_SETCURSEL, 0, 0).unwrap();
    let mut pixels = [0; 50 * 40];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(50, 40, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let font = RasterFont::parse(include_bytes!("../../gdi/tests/fixtures/probe.fnt")).unwrap();
    let font = gdi.create_raster_font(font).unwrap();
    gdi.select_font(dc, font).unwrap();
    let paint = |user: &mut User, gdi: &mut Gdi<'_>| {
        user.paint(list, gdi, dc, |_, _, _| {
            unreachable!("LISTBOX owns its paint")
        })
        .unwrap();
    };
    paint(&mut user, &mut gdi);

    let timer = MessageFilter {
        window: Some(list),
        range: Some((WM_SYSTIMER, WM_SYSTIMER)),
    };
    for id in 1..=APPLICATION_TIMER_SLOTS as u32 {
        user.set_timer(list, id, 10_000).unwrap();
    }
    let mouse = |user: &mut User, gdi: &mut Gdi<'_>, id, point| {
        user.post_mouse(id, point, u32::from(id != WM_LBUTTONUP))
            .unwrap();
        let message = user.peek_message(MessageFilter::default(), true).unwrap();
        assert_eq!(message.id, id);
        assert_eq!(message.window, Some(list));
        user.dispatch_message_on_display(message, gdi, dc).unwrap();
    };
    mouse(&mut user, &mut gdi, WM_LBUTTONDOWN, Point::new(5, 10));
    assert_eq!(user.get_update_rect(list), Ok(None));
    assert_eq!(gdi.get_pixel(dc, Point::new(5, 10)), Ok(ColorRef::BLACK));
    let below = Point::new(5, 24);
    mouse(&mut user, &mut gdi, WM_MOUSEMOVE, below);
    assert_eq!(user.get_scroll_pos(list), Ok(0));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(0));
    assert_eq!(user.window_data(owner), Ok(0));
    assert_eq!(gdi.get_pixel(dc, Point::new(5, 10)), Ok(ColorRef::BLACK));
    user.advance_time(399).unwrap();
    assert!(user.peek_message(timer, true).is_none());
    for (time, top) in [(400, 1), (688, 2), (976, 3)] {
        user.advance_time(time).unwrap();
        let message = user.peek_message(timer, true).unwrap();
        assert_eq!(message.wparam, 1);
        user.dispatch_message_on_display(message, &mut gdi, dc).unwrap();
        assert_eq!(user.get_scroll_pos(list), Ok(top * 25));
        assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(0));
        assert_eq!(user.window_data(owner), Ok(0));
        assert_eq!(user.get_update_rect(list), Ok(None));
        assert_eq!(gdi.get_pixel(dc, Point::new(5, 4)), Ok(ColorRef::WHITE));
        assert_eq!(gdi.get_pixel(dc, Point::new(5, 10)), Ok(ColorRef::BLACK));
    }
    mouse(&mut user, &mut gdi, WM_LBUTTONUP, below);
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(4));
    assert_eq!(user.window_data(owner), Ok(LBN_SELCHANGE as u32));
    assert_eq!(user.get_capture(), None);
    assert_eq!(user.get_update_rect(list), Ok(None));
    user.advance_time(1100).unwrap();
    assert!(user.peek_message(timer, true).is_none());

    let above = Point::new(5, 1);
    mouse(&mut user, &mut gdi, WM_LBUTTONDOWN, Point::new(5, 5));
    mouse(&mut user, &mut gdi, WM_MOUSEMOVE, above);
    assert_eq!(user.get_scroll_pos(list), Ok(75));
    for (time, top) in [(1500, 2), (1852, 1), (2204, 0)] {
        user.advance_time(time).unwrap();
        let message = user.peek_message(timer, true).unwrap();
        user.dispatch_message_on_display(message, &mut gdi, dc).unwrap();
        assert_eq!(user.get_scroll_pos(list), Ok(top * 25));
    }
    user.advance_time(2556).unwrap();
    let message = user.peek_message(timer, true).unwrap();
    user.dispatch_message_on_display(message, &mut gdi, dc).unwrap();
    assert_eq!(user.get_scroll_pos(list), Ok(0));
    mouse(&mut user, &mut gdi, WM_LBUTTONUP, above);
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(0));
    user.advance_time(2956).unwrap();
    assert!(user.peek_message(timer, true).is_none());
    assert_eq!(user.kill_timer_for(Some(list), 1), Ok(true));

    mouse(&mut user, &mut gdi, WM_LBUTTONDOWN, Point::new(5, 5));
    assert_eq!(user.set_capture(owner), Ok(Some(list)));
    assert_eq!(user.kill_system_timer(Some(list), 1), Ok(false));
    user.advance_time(3456).unwrap();
    assert!(user.peek_message(timer, true).is_none());
}

#[test]
fn shift_drag_uses_the_anchor_state_and_capture_loss_discards_the_preview() {
    let mut user = User::new(50, 100);
    let (owner, list) = listbox(
        &mut user,
        ListBoxStyle {
            notify: true,
            multiple: true,
            ..ListBoxStyle::default()
        },
    );
    user.move_window(owner, Rect::new(0, 0, 50, 100)).unwrap();
    user.move_window(list, Rect::new(4, 4, 44, 88)).unwrap();
    for _ in 0..6 {
        user.add_listbox_string(list, b"A").unwrap();
    }
    user.send_message(list, LB_SETSEL, 1, 1).unwrap();
    user.send_message(list, LB_SETSEL, 1, 5).unwrap();
    let mouse = |user: &mut User, id, row| {
        user.post_mouse_with_modifiers(
            id,
            Point::new(5, 5 + row * 14),
            u32::from(id != WM_LBUTTONUP),
            KeyModifiers {
                shift: true,
                control: false,
            },
        )
        .unwrap();
        let message = user.peek_message(MessageFilter::default(), true).unwrap();
        assert_eq!(message.window, Some(list));
        user.dispatch_message(message).unwrap();
    };
    for (id, row) in [(WM_LBUTTONDOWN, 2), (WM_MOUSEMOVE, 4), (WM_LBUTTONUP, 4)] {
        mouse(&mut user, id, row);
    }
    for index in 0..6 {
        assert_eq!(
            user.send_message(list, LB_GETSEL, index, 0),
            Ok(i32::from(index != 0))
        );
    }
    user.set_window_data(owner, 0).unwrap();
    mouse(&mut user, WM_LBUTTONDOWN, 4);
    mouse(&mut user, WM_MOUSEMOVE, 1);
    user.set_capture(owner).unwrap();
    user.release_capture();
    assert_eq!(user.window_data(owner), Ok(0));
    assert_eq!(user.send_message(list, LB_GETSEL, 4, 0), Ok(1));
    for (id, row) in [(WM_LBUTTONDOWN, 4), (WM_MOUSEMOVE, 1), (WM_LBUTTONUP, 1)] {
        mouse(&mut user, id, row);
    }
    for index in 0..6 {
        assert_eq!(
            user.send_message(list, LB_GETSEL, index, 0),
            Ok(i32::from(index == 5))
        );
    }

    for (id, point) in [
        (WM_LBUTTONDOWN, Point::new(1, 29)),
        (WM_MOUSEMOVE, Point::new(-1, 29)),
        (WM_LBUTTONUP, Point::new(1, 29)),
    ] {
        let mut message = Message::window(list, id, u32::from(id != WM_LBUTTONUP), 0);
        message.client_point = point;
        message.modifiers.shift = true;
        user.dispatch_message(message).unwrap();
        if id == WM_MOUSEMOVE {
            user.advance_time(400).unwrap();
            let filter = MessageFilter::from_oem_bounds(Some(list), WM_SYSTIMER, WM_SYSTIMER);
            let tick = user.peek_message(filter, true).unwrap();
            user.dispatch_message(tick).unwrap();
        }
    }
    for index in 0..6 {
        assert_eq!(user.send_message(list, LB_GETSEL, index, 0), Ok(i32::from(index <= 2 || index == 5)));
    }
}

struct DirectoryProbe<'a> {
    entries: &'a [(&'a [u8], u32)],
    enter: &'a Cell<bool>,
    read_error: Option<u32>,
}

impl Directory for DirectoryProbe<'_> {
    fn next_entry(&mut self) -> Result<Option<DirectoryEntry<'_>>, u32> {
        if let Some((&(name, attributes), rest)) = self.entries.split_first() {
            self.entries = rest;
            return Ok(Some(DirectoryEntry { name, attributes }));
        }
        self.read_error.map_or(Ok(None), Err)
    }

    fn enter(&mut self, caption: Option<&mut [u8]>) -> Result<usize, u32> {
        self.enter.set(true);
        if let Some(caption) = caption {
            caption[..5].copy_from_slice(b"/data");
            return Ok(5);
        }
        Ok(0)
    }
}

#[test]
fn directory_list_keeps_navigation_entries_and_returns_safe_path_components() {
    use dcpu32_win_user::resources::{ResourceId, Resources};

    let mut user = User::new(720, 348);
    let resources = Resources::parse(include_bytes!("fixtures/dialog.ne")).unwrap();
    let dialog = user
        .create_dialog(
            &resources,
            ResourceId::Number(9),
            DialogSpec {
                owner: None,
                units: DialogUnits::new(8, 14).unwrap(),
                procedure: None,
            },
        )
        .unwrap()
        .unwrap();
    let list = user.get_dlg_item(dialog, 6).unwrap().unwrap();
    let entered = Cell::new(false);
    let mut pattern = *b"/data/*.TXT\0";
    let entries: &[(&[u8], u32)] = &[
        (b".", DDL_DIRECTORY),
        (b"Manuals", DDL_DIRECTORY),
        (b"alpha.txt", 0),
        (b"Hidden.txt", DDL_HIDDEN),
        (b".secret.txt", DDL_HIDDEN),
        (b"other", 0),
    ];
    user.dlg_dir_list(dialog, &mut pattern, 6, 0xffff, DDL_DIRECTORY, |path| {
        assert_eq!(path, b"/data");
        Ok(DirectoryProbe {
            entries,
            enter: &entered,
            read_error: None,
        })
    })
    .unwrap();
    assert!(entered.get());
    assert_eq!(&pattern[..6], b"*.TXT\0");
    let mut output = [0; 32];
    assert_eq!(user.get_dlg_item_text(dialog, 0xffff, &mut output), Ok(5));
    assert_eq!(&output[..6], b"/data\0");
    assert_eq!(user.send_message(list, LB_GETCOUNT, 0, 0), Ok(2));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(1));
    assert_eq!(user.dlg_dir_select(dialog, 6, &mut output), Ok(Some(true)));
    assert_eq!(&output[..9], b"Manuals/\0");
    assert_eq!(user.dlg_dir_select_oem(dialog, 6, &mut output), Ok(Some(true)));
    assert_eq!(&output[..9], b"Manuals\\\0");
    let mut control_a = Message::window(list, WM_CHAR, 1, 0);
    control_a.modifiers.control = true;
    assert_eq!(user.dispatch_message(control_a), Ok(0));
    assert_eq!(user.dlg_dir_select(dialog, 6, &mut output), Ok(Some(true)));
    assert_eq!(&output[..9], b"Manuals/\0");
    user.send_message(list, LB_SETCURSEL, 0, 0).unwrap();
    assert_eq!(user.dlg_dir_select(dialog, 6, &mut output), Ok(Some(false)));
    assert_eq!(&output[..10], b"alpha.txt\0");
    assert_eq!(user.dlg_dir_select_oem(dialog, 6, &mut output), Ok(Some(false)));
    assert_eq!(&output[..10], b"alpha.txt\0");

    let file = user
        .insert_listbox_string(list, None, b"[literal]")
        .unwrap();
    user.send_message(list, LB_SETCURSEL, file, 0).unwrap();
    assert_eq!(user.dlg_dir_select(dialog, 6, &mut output), Ok(Some(false)));
    assert_eq!(&output[..10], b"[literal]\0");

    user.set_oem_lead_bytes(dcpu32_win_user::OemLeadBytes::new([0x81, 0x9f], [0xe0, 0xfc]));
    for (item, expected, is_directory) in [
        (&b"[-C-]"[..], &b"C:\0"[..], true),
        (b"README", b"README.\0", false),
        (b"\x81.", b"\x81..\0", false),
    ] {
        let index = user.insert_listbox_string(list, None, item).unwrap();
        user.send_message(list, LB_SETCURSEL, index, 0).unwrap();
        let mut too_short = [0x55; 32];
        assert_eq!(
            user.dlg_dir_select_oem(dialog, 6, &mut too_short[..expected.len() - 1]),
            Err(Error::InvalidParameter)
        );
        assert_eq!(too_short, [0x55; 32]);
        assert_eq!(user.dlg_dir_select_oem(dialog, 6, &mut output), Ok(Some(is_directory)));
        assert_eq!(&output[..expected.len()], expected);
    }

    user.send_message(list, LB_SETCURSEL, u32::MAX, 0).unwrap();
    output.fill(0x55);
    assert_eq!(user.dlg_dir_select_oem(dialog, 6, &mut output), Ok(None));
    assert_eq!(output, [0x55; 32]);
}

#[test]
fn oem_dlg_dir_list_separates_file_masks_from_directory_and_drive_listing() {
    use dcpu32_win_user::resources::{ResourceId, Resources};

    struct RestartingProbe<'a> {
        probe: DirectoryProbe<'a>,
        initial: &'a [(&'a [u8], u32)],
        rewinds: &'a Cell<u32>,
        caption_path: &'a [u8],
    }

    impl Directory for RestartingProbe<'_> {
        fn next_entry(&mut self) -> Result<Option<DirectoryEntry<'_>>, u32> {
            self.probe.next_entry()
        }

        fn enter(&mut self, caption: Option<&mut [u8]>) -> Result<usize, u32> {
            self.probe.enter.set(true);
            if let Some(output) = caption {
                output[..self.caption_path.len()].copy_from_slice(self.caption_path);
                return Ok(self.caption_path.len());
            }
            Ok(0)
        }
    }

    impl RewindableDirectory for RestartingProbe<'_> {
        fn rewind(&mut self) -> Result<(), u32> {
            assert!(self.probe.enter.get());
            self.probe.entries = self.initial;
            self.rewinds.set(self.rewinds.get() + 1);
            Ok(())
        }
    }

    let mut user = User::new(720, 348);
    let resources = Resources::parse(include_bytes!("fixtures/dialog.ne")).unwrap();
    let dialog = user.create_dialog(
        &resources,
        ResourceId::Number(9),
        DialogSpec { owner: None, units: DialogUnits::new(8, 14).unwrap(), procedure: None },
    ).unwrap().unwrap();
    let list = user.get_dlg_item(dialog, 6).unwrap().unwrap();
    let style = user.get_window_long(list, GWL_STYLE).unwrap();
    user.set_window_long(list, GWL_STYLE, style & !2).unwrap();
    user.add_listbox_string(list, b"old").unwrap();
    let entered = Cell::new(false);
    let entries: &[(&[u8], u32)] = &[
        (b"DOCS", DDL_DIRECTORY),
        (b"A.TXT", DDL_ARCHIVE),
        (b"OTHER.BIN", 0),
        (b"PRIVATE", DDL_DIRECTORY | DDL_HIDDEN),
        (b"H.TXT", DDL_HIDDEN),
    ];
    let mut search = *b"parent\\child\\*.TXT\0";
    let rewinds = Cell::new(0);
    let probe = || RestartingProbe {
        probe: DirectoryProbe { entries, enter: &entered, read_error: None },
        initial: entries,
        rewinds: &rewinds,
        caption_path: b"/data",
    };
    assert_eq!(user.dlg_dir_list_oem(dialog, &mut search, 6, 0xffff, DDL_DIRECTORY | DDL_DRIVES | DDL_HIDDEN, 4, |drive, path| {
        assert_eq!(drive, None);
        assert_eq!(path, b"parent/child");
        assert!(!entered.get());
        Ok(Some(probe()))
    }), Ok(true));
    assert_eq!(rewinds.get(), 1);
    assert!(entered.get());
    assert_eq!(&search[..6], b"*.TXT\0");
    let mut output = [0; 8];
    assert_eq!(user.get_dlg_item_text(dialog, 0xffff, &mut output), Ok(5));
    assert_eq!(&output[..6], b"/data\0");
    assert_eq!(user.send_message(list, LB_GETCOUNT, 0, 0), Ok(4));
    for (index, item) in [b"A.TXT".as_slice(), b"H.TXT", b"[DOCS]", b"[-C-]"].into_iter().enumerate() {
        assert_eq!(user.get_listbox_text(list, index as u32, &mut output), Ok(item.len() as u32));
        assert_eq!(&output[..item.len()], item);
    }

    let mut search = *b"c:\\parent\\child\0";
    user.show_window(dialog, true).unwrap();
    let mut pixels = vec![0; 720 * 348];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(720, 348, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let font = RasterFont::parse(include_bytes!("../../gdi/tests/fixtures/probe.fnt")).unwrap();
    let font = gdi.create_raster_font(font).unwrap();
    gdi.select_font(dc, font).unwrap();
    let caption = user.get_dlg_item(dialog, 0xffff).unwrap().unwrap();
    let short = b"C:\\...\\child";
    let text_width = gdi.text_extent(dc, short).unwrap().x;
    user.move_window(caption, Rect::new(0, 0, text_width, 16)).unwrap();
    let width = user.get_client_rect(list).unwrap().right;
    let point = user.client_to_screen(list, Point::new(width / 2, 1)).unwrap();
    let marker = ColorRef::rgb(7, 61, 93);
    gdi.set_pixel(dc, point, marker).unwrap();
    assert_eq!(user.dlg_dir_list_oem_on_display(
        dialog, &mut search, 6, 0xffff, DDL_DIRECTORY | DDL_EXCLUSIVE, 4,
        |drive, path| {
            assert_eq!(drive, Some(b'C'));
            assert_eq!(path, b"/parent/child");
            Ok(Some(RestartingProbe { caption_path: b"/long-parent/child", ..probe() }))
        },
        (&mut gdi, dc),
    ), Ok(true));
    assert_eq!(rewinds.get(), 2);
    assert_eq!(&search[..4], b"*.*\0");
    assert_eq!(user.send_message(list, LB_GETCOUNT, 0, 0), Ok(1));
    assert_eq!(user.get_listbox_text(list, 0, &mut output), Ok(6));
    assert_eq!(&output[..7], b"[DOCS]\0");
    assert_eq!(user.get_update_rect(list), Ok(None));
    assert_eq!(user.get_update_rect(caption), Ok(None));
    assert_eq!(user.get_window_text(caption), Ok(short.as_slice()));
    assert_ne!(gdi.get_pixel(dc, point), Ok(marker));

    entered.set(false);
    let mut missing = *b"missing\0";
    assert_eq!(user.dlg_dir_list_oem(dialog, &mut missing, 6, 0xffff, 0, 0, |drive, path| {
        assert_eq!(drive, None);
        assert_eq!(path, b"missing");
        Ok::<Option<RestartingProbe<'_>>, _>(None)
    }), Ok(false));
    assert_eq!(&missing, b"missing\0");
    assert!(!entered.get());
    assert_eq!(user.get_listbox_text(list, 0, &mut output), Ok(6));
    assert_eq!(&output[..7], b"[DOCS]\0");
    assert_eq!(user.get_window_text(caption), Ok(short.as_slice()));

    let mut paths = [b"missing".as_slice(), b".".as_slice()].into_iter();
    let mut missing_mask = *b"C:missing/*.TXT\0";
    assert_eq!(user.dlg_dir_list_oem(dialog, &mut missing_mask, 6, 0, 0, 4, |drive, path| {
        assert_eq!(drive, Some(b'C'));
        assert_eq!(Some(path), paths.next());
        Ok((path == b".").then(&probe))
    }), Ok(true));
    assert!(paths.next().is_none());
    assert_eq!(&missing_mask[..6], b"*.TXT\0");
    assert_eq!(user.send_message(list, LB_GETCOUNT, 0, 0), Ok(1));
    assert_eq!(user.get_listbox_text(list, 0, &mut output), Ok(5));
    assert_eq!(&output[..6], b"A.TXT\0");

    let mut denied = *b"denied/*.TXT\0";
    assert_eq!(user.dlg_dir_list_oem(dialog, &mut denied, 6, 0, 0, 0, |drive, path| {
        assert_eq!(drive, None);
        assert_eq!(path, b"denied");
        Err::<Option<RestartingProbe<'_>>, _>(13)
    }), Err(DirectoryError::Filesystem(13)));
    assert_eq!(&denied, b"denied/*.TXT\0");

    let mut unavailable = *b"B:*.TXT\0";
    assert_eq!(user.dlg_dir_list_oem::<RestartingProbe<'_>>(
        dialog, &mut unavailable, 6, 0, 0, 4, |_, _| panic!("unavailable drive was opened"),
    ), Ok(true));
    assert_eq!(&unavailable, b"B:*.TXT\0");
    assert_eq!(user.send_message(list, LB_GETCOUNT, 0, 0), Ok(1));
}

#[test]
fn lb_dir_appends_eligible_matches_and_preserves_the_list_on_read_error() {
    let mut user = User::new(50, 40);
    let (_, list) = listbox(&mut user, ListBoxStyle::default());
    user.add_listbox_string(list, b"existing").unwrap();
    let entered = Cell::new(false);
    let entries: &[(&[u8], u32)] = &[
        (b"README", DDL_READONLY),
        (b"readme.txt", 0),
        (b".readme", DDL_HIDDEN),
    ];
    let mut directory = DirectoryProbe {
        entries,
        enter: &entered,
        read_error: Some(5),
    };
    assert_eq!(
        user.listbox_directory(list, b"readme.*", DDL_READONLY, &mut directory),
        Err(DirectoryError::Filesystem(5))
    );
    assert_eq!(user.send_message(list, LB_GETCOUNT, 0, 0), Ok(1));
    directory.entries = entries;
    directory.read_error = None;
    assert_eq!(
        user.listbox_directory(
            list,
            b"readme.*",
            DDL_READONLY | DDL_EXCLUSIVE,
            &mut directory
        ),
        Ok(1)
    );
    assert_eq!(user.send_message(list, LB_GETCOUNT, 0, 0), Ok(2));
    let mut output = [0; 7];
    assert_eq!(user.get_listbox_text(list, 1, &mut output), Ok(6));
    assert_eq!(&output, b"README\0");
    assert!(!entered.get());
}

#[test]
fn oem_lb_dir_filters_attributes_and_returns_the_last_insertion_index() {
    let mut user = User::new(50, 40);
    let (_, list) = listbox(&mut user, ListBoxStyle { sorted: true, ..ListBoxStyle::default() });
    user.add_listbox_string(list, b"Z.TXT").unwrap();
    let entered = Cell::new(false);
    let entries: &[(&[u8], u32)] = &[
        (b"C.TXT", DDL_READONLY | DDL_ARCHIVE),
        (b"A.TXT", 0),
        (b"H.TXT", DDL_HIDDEN | DDL_ARCHIVE),
        (b"S.TXT", DDL_SYSTEM | DDL_ARCHIVE),
        (b"CDD", DDL_DIRECTORY),
    ];
    let mut directory = DirectoryProbe { entries, enter: &entered, read_error: None };

    assert_eq!(user.listbox_directory_oem(list, b"*.*", 0, &mut directory, 0), Ok(Some(0)));
    assert_eq!(user.send_message(list, LB_GETCOUNT, 0, 0), Ok(3));
    let mut output = [0; 8];
    assert_eq!(user.get_listbox_text(list, 0, &mut output), Ok(5));
    assert_eq!(&output[..6], b"A.TXT\0");

    directory.entries = entries;
    let flags = DDL_ARCHIVE | DDL_EXCLUSIVE;
    assert_eq!(user.listbox_directory_oem(list, b"*.*", flags, &mut directory, 0), Ok(Some(1)));
    assert_eq!(user.send_message(list, LB_GETCOUNT, 0, 0), Ok(4));
    assert_eq!(user.get_listbox_text(list, 1, &mut output), Ok(5));
    assert_eq!(&output[..6], b"C.TXT\0");

    directory.entries = entries;
    let flags = DDL_ARCHIVE | DDL_EXCLUSIVE | DDL_SYSTEM | DDL_HIDDEN;
    let last = user.listbox_directory_oem(list, b"*.*", flags, &mut directory, 0).unwrap().unwrap();
    assert_eq!(user.send_message(list, LB_GETCOUNT, 0, 0), Ok(7));
    assert_eq!(user.get_listbox_text(list, last, &mut output), Ok(5));
    assert_eq!(&output[..6], b"S.TXT\0");

    directory.entries = entries;
    let flags = DDL_DIRECTORY | DDL_DRIVES | DDL_EXCLUSIVE;
    let last = user.listbox_directory_oem(list, b"C*", flags, &mut directory, 0b101).unwrap().unwrap();
    assert_eq!(user.send_message(list, LB_GETCOUNT, 0, 0), Ok(10));
    assert_eq!(user.get_listbox_text(list, last - 1, &mut output), Ok(5));
    assert_eq!(&output[..6], b"[-A-]\0");
    assert_eq!(user.get_listbox_text(list, last, &mut output), Ok(5));
    assert_eq!(&output[..6], b"[-C-]\0");
    assert_eq!(user.get_listbox_text(list, last + 1, &mut output), Ok(5));
    assert_eq!(&output[..6], b"[CDD]\0");

    directory.entries = entries;
    assert_eq!(user.listbox_directory_oem(list, b"missing.*", 0, &mut directory, 0), Ok(None));
    assert!(!entered.get());
}

#[test]
fn oem_lb_dir_compares_dos_name_and_extension_fields() {
    let entries: &[(&[u8], u32)] = &[
        (b"A", 0), (b"Ab", 0), (b"ABC.TXT", 0), (b"AbC.BIN", 0), (b"AB.T", 0),
        (b".", DDL_DIRECTORY), (b"..", DDL_DIRECTORY),
        (b"LONGFILENAME.TXT", 0), (b"A.B.TXT", 0), (b"AB.", 0),
    ];
    let cases: &[(&[u8], &[&[u8]])] = &[
        (b"*", &[b"A", b"Ab", b"[..]"]),
        (b"*.*", &[b"A", b"Ab", b"ABC.TXT", b"AbC.BIN", b"AB.T", b"[..]"]),
        (b"a?.???", &[b"A", b"Ab", b"AB.T"]),
        (b"a?.", &[b"A", b"Ab"]),
        (b"a*Z.t*Z", &[b"ABC.TXT", b"AB.T"]),
        (b"*.t?", &[b"AB.T"]),
        (b"..", &[b"[..]"]),
        (b"LONGFILENAME.*", &[]),
    ];
    let entered = Cell::new(false);
    for &(pattern, expected) in cases {
        let mut user = User::new(50, 40);
        let (_, list) = listbox(&mut user, ListBoxStyle::default());
        let mut directory = DirectoryProbe { entries, enter: &entered, read_error: None };
        assert_eq!(
            user.listbox_directory_oem(list, pattern, DDL_DIRECTORY, &mut directory, 0),
            Ok(expected.len().checked_sub(1).map(|last| last as u32)),
            "pattern {pattern:?}",
        );
        assert_eq!(user.send_message(list, LB_GETCOUNT, 0, 0), Ok(expected.len() as i32));
        for (index, &name) in expected.iter().enumerate() {
            let mut output = [0; 16];
            assert_eq!(user.get_listbox_text(list, index as u32, &mut output), Ok(name.len() as u32));
            assert_eq!(&output[..name.len()], name);
        }
    }
}

#[test]
fn oem_lb_dir_reports_capacity_after_partial_insertion_before_redraw() {
    const LBS_NOREDRAW: u32 = 4;
    let mut user = User::new(50, 40);
    let (parent, list) = listbox(&mut user, ListBoxStyle::default());
    for _ in 1..MAX_LIST_ITEMS {
        user.add_listbox_string(list, b"old").unwrap();
    }
    user.validate_rect(list, None).unwrap();
    user.set_window_procedure(parent, |user, message| {
        if message.id == WM_COMMAND {
            assert_eq!(message.lparam, LBN_ERRSPACE);
            assert_eq!(message.wparam, CONTROL_ID);
            let list = message.source_window.unwrap();
            let mut last = [0; 8];
            assert_eq!(user.get_listbox_text(list, MAX_LIST_ITEMS as u32 - 1, &mut last), Ok(3));
            assert_eq!(&last[..4], b"new\0");
            assert_eq!(user.get_update_rect(list), Ok(None));
            assert_ne!(user.get_window_long(list, GWL_STYLE).unwrap() & LBS_NOREDRAW, 0);
            let count = user.window_data(message.window.unwrap()).unwrap();
            user.set_window_data(message.window.unwrap(), count + 1).unwrap();
        }
        user.def_window_proc(message)
    }).unwrap();
    let entered = Cell::new(false);
    let mut directory = DirectoryProbe {
        entries: &[(b"new", 0), (b"next", 0), (b"unread", 0)],
        enter: &entered,
        read_error: None,
    };
    assert_eq!(
        user.listbox_directory_oem(list, b"*", DDL_DRIVES, &mut directory, 1),
        Err(DirectoryError::User(Error::Capacity)),
    );
    assert_eq!(directory.entries, &[(b"unread".as_slice(), 0)]);
    assert_eq!(user.window_data(parent), Ok(1));
    assert_eq!(user.get_window_long(list, GWL_STYLE).unwrap() & LBS_NOREDRAW, 0);
    assert!(user.get_update_rect(list).unwrap().is_some());

    user.send_message(list, LB_DELETESTRING, MAX_LIST_ITEMS as u32 - 1, 0).unwrap();
    user.validate_rect(list, None).unwrap();
    directory.read_error = Some(5);
    assert_eq!(
        user.listbox_directory_oem(list, b"*", 0, &mut directory, 0),
        Err(DirectoryError::Filesystem(5)),
    );
    let mut last = [0; 8];
    assert_eq!(user.get_listbox_text(list, MAX_LIST_ITEMS as u32 - 1, &mut last), Ok(6));
    assert_eq!(&last[..7], b"unread\0");
    assert_eq!(user.window_data(parent), Ok(1));
    assert!(user.get_update_rect(list).unwrap().is_some());

    user.set_window_procedure(parent, |user, message| {
        if message.id == WM_COMMAND && message.lparam == LBN_ERRSPACE {
            user.destroy_window(message.source_window.unwrap()).unwrap();
        }
        user.def_window_proc(message)
    }).unwrap();
    directory.entries = &[(b"overflow", 0)];
    directory.read_error = None;
    assert_eq!(
        user.listbox_directory_oem(list, b"*", 0, &mut directory, 0),
        Err(DirectoryError::User(Error::Capacity)),
    );
    assert!(!user.is_window(list));
}

#[test]
fn oem_lb_dir_draws_on_the_supplied_dc_and_retains_damage_on_failure() {
    let mut user = User::new(50, 40);
    let (_, list) = listbox(&mut user, ListBoxStyle::default());
    let mut pixels = [0; 50 * 40];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(50, 40, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let font = RasterFont::parse(include_bytes!("../../gdi/tests/fixtures/probe.fnt")).unwrap();
    let font = gdi.create_raster_font(font).unwrap();
    gdi.select_font(dc, font).unwrap();
    user.paint(list, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();

    let point = user.client_to_screen(list, Point::new(30, 2)).unwrap();
    let background = gdi.get_pixel(dc, point).unwrap();
    gdi.set_pixel(dc, point, ColorRef::from_raw(!background.raw())).unwrap();
    user.set_windows_hook(WH_CALLWNDPROC, Some(|_, message, _| {
        assert_ne!(message.id, WM_PAINT);
        false
    })).unwrap();
    let entered = Cell::new(false);
    let mut directory = DirectoryProbe { entries: &[(b"FIRST", 0)], enter: &entered, read_error: None };
    assert_eq!(
        user.listbox_directory_oem_on_display(list, b"*", 0, &mut directory, 0, (&mut gdi, dc)),
        Ok(Some(0)),
    );
    assert_eq!(gdi.get_pixel(dc, point), Ok(background));
    assert_eq!(user.get_update_rect(list), Ok(None));
    assert!(user.take_display_redraw());

    let stale = gdi.create_compatible_dc().unwrap();
    gdi.delete_dc(stale).unwrap();
    directory.entries = &[(b"SECOND", 0)];
    assert_eq!(
        user.listbox_directory_oem_on_display(list, b"*", 0, &mut directory, 0, (&mut gdi, stale)),
        Err(DirectoryError::User(Error::Graphics(dcpu32_gdi::Error::InvalidHandle))),
    );
    assert_eq!(user.send_message(list, LB_GETCOUNT, 0, 0), Ok(2));
    assert!(user.get_update_rect(list).unwrap().is_some());
}

#[test]
fn oem_lb_dir_restores_the_cursor_after_search_or_presentation_fails() {
    use dcpu32_win_user::resources::{ResourceId, Resources};

    let mut user = User::new(50, 40);
    let (parent, list) = listbox(&mut user, ListBoxStyle::default());
    let source = include_bytes!("fixtures/cursor-resource.ne");
    let ordinary = user.load_cursor(
        Some(&Resources::parse(source).unwrap()), None, ResourceId::Name(b"pointer"),
    ).unwrap().unwrap();
    let mut driver = *source;
    driver[0x90..0x92].copy_from_slice(&((IDC_WAIT as u16) | 0x8000).to_le_bytes());
    driver[0xc2] = 6;
    let wait = user.load_cursor(
        None, Some(&Resources::parse(&driver).unwrap()), ResourceId::Number(IDC_WAIT),
    ).unwrap().unwrap();
    user.set_cursor(Some(ordinary)).unwrap();
    user.show_cursor(true);
    let bounds = user.cursor_overlay().unwrap().bounds();

    let mut pixels = [0; 50 * 40];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(50, 40, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let font = RasterFont::parse(include_bytes!("../../gdi/tests/fixtures/probe.fnt")).unwrap();
    let font = gdi.create_raster_font(font).unwrap();
    gdi.select_font(dc, font).unwrap();

    let entered = Cell::new(false);
    for (pattern, read_error, present_error, expected, calls) in [
        (&b"*.TXT"[..], Some(5), false, Err(DirectoryError::Filesystem(5)), 2),
        (b"*.BIN", None, false, Ok(None), 0),
        (b"*.TXT", None, true, Err(DirectoryError::User(Error::Capacity)), 2),
    ] {
        let mut directory = DirectoryProbe { entries: &[(b"FIRST.TXT", 0)], enter: &entered, read_error };
        let mut positions = Vec::new();
        let mut present = |user: &User, _: &Gdi<'_>| {
            positions.push(user.cursor_overlay().unwrap().bounds());
            if present_error && positions.len() == 1 { return Err(Error::Capacity); }
            Ok(())
        };
        assert_eq!(
            user.listbox_directory_oem_with_wait_cursor(
                list, pattern, DDL_ARCHIVE | DDL_EXCLUSIVE, &mut directory, 0, (&mut gdi, dc),
                DirectoryWaitCursor { shape: wait, present: &mut present },
            ),
            expected,
        );
        assert_eq!(positions.len(), calls);
        if calls != 0 {
            assert_eq!(positions[0].left, bounds.left - 4);
            assert_eq!(positions[1], bounds);
        }
        assert_eq!(user.cursor_overlay().unwrap().bounds(), bounds);
        assert_eq!(user.send_message(list, LB_GETCOUNT, 0, 0), Ok(0));
        assert_eq!(user.window_data(parent), Ok(0));
    }
}
