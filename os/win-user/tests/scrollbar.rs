use dcpu32_win_user::*;

const HORIZONTAL: ScrollBarTarget = ScrollBarTarget::Window(ScrollOrientation::Horizontal);
const VERTICAL: ScrollBarTarget = ScrollBarTarget::Window(ScrollOrientation::Vertical);

fn framed(user: &mut User, style: u32, procedure: WindowProc) -> WindowHandle {
    let class = user.register_class(b"Frame", Class { procedure }).unwrap();
    user.create_window_with_frame(
        WindowSpec {
            class,
            parent: None,
            rect: Rect::new(20, 20, 140, 140),
            title: b"",
            visible: true,
        },
        style,
    )
    .unwrap()
}

fn frame_press(user: &mut User, window: WindowHandle, point: Point, expected_hit: i32) {
    user.post_mouse(WM_LBUTTONDOWN, point, MK_LBUTTON).unwrap();
    let event = user
        .peek_message(
            MessageFilter {
                window: Some(window),
                range: Some((WM_NCLBUTTONDOWN, WM_NCLBUTTONDBLCLK)),
            },
            true,
        )
        .unwrap();
    assert_eq!(event.wparam, expected_hit as u32);
    assert_eq!(event.screen_point, point);
    user.dispatch_message(event).unwrap();
}

#[test]
fn hit_testing_uses_the_client_edges_and_horizontal_bar_for_the_lower_corner() {
    for style in [0, WS_HSCROLL, WS_HSCROLL | WS_VSCROLL, WS_VSCROLL] {
        let mut user = User::new(200, 160);
        let window = framed(&mut user, style | WS_BORDER, User::def_window_proc);
        let rect = user.get_client_rect(window).unwrap();
        let edge = user.client_to_screen(window, Point::new(rect.right, rect.bottom)).unwrap();
        let horizontal = style & WS_HSCROLL != 0;
        let vertical = style & WS_VSCROLL != 0;
        for (x, y, expected) in [
            (-1, -1, HTCLIENT),
            (0, -1, if vertical { HTVSCROLL } else { HTCLIENT }),
            (-1, 0, if horizontal { HTHSCROLL } else { HTNOWHERE }),
            (0, 0, if horizontal { HTGROWBOX } else { HTNOWHERE }),
        ] {
            let mut query = Message::window(window, WM_NCHITTEST, 0, 0);
            query.screen_point = Point::new(edge.x + x, edge.y + y);
            assert_eq!(user.dispatch_message(query), Ok(expected), "style {style:#x}, offset ({x}, {y})");
        }
    }
}

#[test]
fn standard_bar_ranges_add_remove_and_restore_client_geometry() {
    let mut user = User::new(200, 160);
    let window = framed(&mut user, WS_CAPTION | WS_VSCROLL, |user, msg| {
        if msg.id == WM_SIZE {
            let window = msg.window.unwrap();
            let client = user.get_client_rect(window).unwrap();
            assert_eq!(msg.client_point, Point::new(client.right, client.bottom));
            user.set_window_data(window, user.window_data(window).unwrap() + 1)
                .unwrap();
        }
        user.def_window_proc(msg)
    });
    assert_eq!(user.get_scroll_range_for(window, VERTICAL), Ok((0, 100)));
    assert_eq!(user.get_scroll_range_for(window, HORIZONTAL), Ok((0, 100)));
    assert_eq!(
        user.set_scroll_pos_for(window, HORIZONTAL, 77, false),
        Ok(0)
    );
    assert_eq!(user.get_client_rect(window), Ok(Rect::new(0, 0, 106, 103)));
    assert_eq!(
        user.client_to_screen(window, Point::default()),
        Ok(Point::new(21, 36))
    );
    user.set_scroll_range_for(window, HORIZONTAL, -100_000, 200_000, false)
        .unwrap();
    assert_eq!(user.get_client_rect(window), Ok(Rect::new(0, 0, 106, 91)));
    assert_eq!(
        user.set_scroll_pos_for(window, HORIZONTAL, 500_000, false),
        Ok(0)
    );
    assert_eq!(user.get_scroll_pos_for(window, HORIZONTAL), Ok(200_000));
    user.set_scroll_range_for(window, VERTICAL, -40, -40, false)
        .unwrap();
    assert_eq!(user.get_client_rect(window), Ok(Rect::new(0, 0, 118, 91)));
    assert_eq!(user.get_scroll_range_for(window, VERTICAL), Ok((0, 100)));
    assert_eq!(
        user.get_window_long(window, GWL_STYLE).unwrap() & (WS_HSCROLL | WS_VSCROLL),
        WS_HSCROLL
    );
    user.set_scroll_range_for(window, VERTICAL, 0, 90, false)
        .unwrap();
    assert_eq!(user.get_client_rect(window), Ok(Rect::new(0, 0, 106, 91)));
    assert_eq!(user.window_data(window), Ok(3));
    user.set_scroll_range_for(window, VERTICAL, 0, 0, false)
        .unwrap();
    user.set_scroll_range_for(window, HORIZONTAL, 0, 0, false)
        .unwrap();
    assert_eq!(user.get_scroll_range_for(window, VERTICAL), Ok((0, 0)));
    assert_eq!(user.get_scroll_range_for(window, HORIZONTAL), Ok((0, 0)));
}

#[test]
fn standard_bar_delivers_owner_requests_and_cancels_repeats_when_hidden() {
    let mut user = User::new(200, 160);
    let window = framed(&mut user, WS_HSCROLL | WS_VSCROLL, |user, msg| {
        if matches!(msg.id, WM_HSCROLL | WM_VSCROLL) {
            assert_eq!(msg.source_window, None);
            let window = msg.window.unwrap();
            if matches!(msg.wparam, SB_THUMBPOSITION | SB_THUMBTRACK) {
                assert_eq!(msg.id, WM_HSCROLL);
                let initial = msg.wparam == SB_THUMBTRACK && user.get_capture().is_none();
                assert_eq!(msg.lparam, if initial { i32::MIN } else { i32::MAX });
            }
            user.set_window_data(window, (msg.id << 16) | msg.wparam)
                .unwrap();
        }
        user.def_window_proc(msg)
    });
    let child = user
        .create_window(WindowSpec {
            class: user.find_class(b"Frame").unwrap(),
            parent: Some(window),
            rect: Rect::new(2, 2, 35, 30),
            title: b"",
            visible: true,
        })
        .unwrap();
    user.set_focus(Some(child)).unwrap();
    user.set_scroll_range_for(window, HORIZONTAL, i32::MIN, i32::MAX, false)
        .unwrap();
    user.set_scroll_pos_for(window, HORIZONTAL, i32::MIN, false)
        .unwrap();
    frame_press(&mut user, window, Point::new(34, 135), HTHSCROLL);
    assert_eq!(user.get_capture(), Some(window));
    assert_eq!(user.get_focus(), Some(child));
    mouse(&mut user, window, WM_MOUSEMOVE, Point::new(125, 135));
    assert_eq!(
        user.window_data(window),
        Ok((WM_HSCROLL << 16) | SB_THUMBTRACK)
    );
    mouse(&mut user, window, WM_LBUTTONUP, Point::new(125, 135));
    assert_eq!(
        user.window_data(window),
        Ok((WM_HSCROLL << 16) | SB_THUMBPOSITION)
    );
    assert_eq!(user.get_scroll_pos_for(window, HORIZONTAL), Ok(i32::MIN));

    let arrow = Point::new(135, 25);
    frame_press(&mut user, window, arrow, HTVSCROLL);
    let line_up = (WM_VSCROLL << 16) | SB_LINEUP;
    assert_eq!(user.window_data(window), Ok(line_up));
    let timer = MessageFilter {
        window: Some(window),
        range: Some((WM_SYSTIMER, WM_SYSTIMER)),
    };
    user.set_window_data(window, u32::MAX).unwrap();
    user.advance_time(200).unwrap();
    let repeat = user.peek_message(timer, true).unwrap();
    user.dispatch_message(repeat).unwrap();
    assert_eq!(user.window_data(window), Ok(line_up));
    user.set_scroll_range_for(window, VERTICAL, 9, 9, false)
        .unwrap();
    assert_eq!(user.get_capture(), None);
    user.advance_time(1000).unwrap();
    assert!(user.peek_message(timer, true).is_none());
}

#[test]
fn the_intersection_size_box_resizes_the_bottom_and_right_edges() {
    let mut user = User::new(200, 170);
    let window = framed(
        &mut user,
        WS_HSCROLL | WS_VSCROLL | WS_SIZEBOX,
        User::def_window_proc,
    );
    frame_press(&mut user, window, Point::new(134, 134), HTGROWBOX);
    mouse(&mut user, window, WM_MOUSEMOVE, Point::new(148, 146));
    assert_eq!(
        user.window_move_outline(),
        Some(Rect::new(20, 20, 154, 152))
    );
    mouse(&mut user, window, WM_LBUTTONUP, Point::new(148, 146));
    assert_eq!(
        user.get_window_rect(window),
        Ok(Rect::new(20, 20, 154, 152))
    );
    assert_eq!(user.get_client_rect(window), Ok(Rect::new(0, 0, 122, 120)));
}

fn parent_proc(user: &mut User, message: Message) -> i32 {
    if matches!(message.id, WM_HSCROLL | WM_VSCROLL) {
        let parent = message.window.unwrap();
        let bar = message.source_window.unwrap();
        assert_eq!(user.get_parent(bar), Ok(Some(parent)));
        assert_eq!(user.get_class_name(bar), Ok(&b"SCROLLBAR"[..]));
        user.set_window_data(parent, (message.id << 16) | message.wparam)
            .unwrap();
        if matches!(message.wparam, SB_THUMBPOSITION | SB_THUMBTRACK) {
            user.set_window_data(bar, message.lparam as u32).unwrap();
        }
    }
    user.def_window_proc(message)
}

fn parent(user: &mut User) -> WindowHandle {
    let class = user
        .register_class(
            b"Parent",
            Class {
                procedure: parent_proc,
            },
        )
        .unwrap();
    user.create_window(WindowSpec {
        class,
        parent: None,
        rect: Rect::new(0, 0, 120, 120),
        title: b"",
        visible: true,
    })
    .unwrap()
}

fn mouse(user: &mut User, window: WindowHandle, id: u32, point: Point) {
    user.post_mouse(id, point, u32::from(id != WM_LBUTTONUP))
        .unwrap();
    let message = user.peek_message(MessageFilter::default(), true).unwrap();
    assert_eq!(message.window, Some(window));
    assert_eq!(message.id, id);
    user.dispatch_message(message).unwrap();
}

#[test]
fn horizontal_thumb_reports_exact_signed_positions_without_mutating_the_model() {
    let mut user = User::new(120, 120);
    let parent = parent(&mut user);
    let class = user.find_class(b"ScrollBar").unwrap();
    assert_eq!(class, ClassHandle::SCROLLBAR);
    let bar = user
        .create_window(WindowSpec {
            class,
            parent: Some(parent),
            rect: Rect::new(4, 4, 104, 16),
            title: b"",
            visible: true,
        })
        .unwrap();
    assert_eq!(user.get_scroll_range(bar), Ok((0, 100)));
    assert_eq!(
        user.send_message(bar, SBM_SETRANGE, i32::MIN as u32, i32::MAX),
        Ok(0)
    );
    assert_eq!(user.get_scroll_range(bar), Ok((i32::MIN, i32::MAX)));
    let initial = 123_456_789;
    assert_eq!(user.send_message(bar, SBM_SETPOS, initial as u32, 0), Ok(0));
    let thumb = Point::new(55, 10);
    user.set_focus(Some(parent)).unwrap();
    mouse(&mut user, bar, WM_LBUTTONDOWN, thumb);
    assert_eq!(user.get_focus(), Some(parent));
    assert_eq!(user.get_capture(), Some(bar));
    mouse(&mut user, bar, WM_LBUTTONUP, thumb);
    assert_eq!(user.window_data(bar), Ok(initial as u32));

    user.post_mouse(WM_LBUTTONDOWN, thumb, MK_LBUTTON).unwrap();
    let press = user.peek_message(MessageFilter::default(), true).unwrap();
    assert_eq!((press.window, press.id), (Some(bar), WM_LBUTTONDBLCLK));
    user.dispatch_message(press).unwrap();
    mouse(&mut user, bar, WM_MOUSEMOVE, Point::new(4, 10));
    assert_eq!(
        user.window_data(parent),
        Ok((WM_HSCROLL << 16) | SB_THUMBTRACK)
    );
    assert_eq!(user.window_data(bar), Ok(i32::MIN as u32));
    assert_eq!(user.send_message(bar, SBM_GETPOS, 0, 0), Ok(initial));
    mouse(&mut user, bar, WM_MOUSEMOVE, Point::new(111, 19));
    assert_eq!(user.window_data(bar), Ok(i32::MAX as u32));
    mouse(&mut user, bar, WM_MOUSEMOVE, Point::new(111, 20));
    // The starting pixel is offset 34 on a track with 64 pixels of travel.
    let snapped = (i64::from(i32::MIN) + (34 * i64::from(u32::MAX) + 32) / 64) as u32;
    assert_eq!(user.window_data(bar), Ok(snapped));
    mouse(&mut user, bar, WM_MOUSEMOVE, Point::new(111, 19));
    assert_eq!(user.window_data(bar), Ok(i32::MAX as u32));
    mouse(&mut user, bar, WM_LBUTTONUP, Point::new(112, 19));
    assert_eq!(
        user.window_data(parent),
        Ok((WM_HSCROLL << 16) | SB_THUMBPOSITION)
    );
    assert_eq!(user.window_data(bar), Ok(snapped));
    assert_eq!(user.get_capture(), None);
    assert_eq!(user.get_scroll_pos(bar), Ok(initial));
}

#[test]
fn thumb_release_reports_final_motion_before_releasing_capture() {
    thread_local! {
        static EVENTS: std::cell::RefCell<Vec<(u32, i32, bool)>> = const {
            std::cell::RefCell::new(Vec::new())
        };
    }
    let mut user = User::new(120, 120);
    let parent = parent(&mut user);
    user.set_window_procedure(parent, |user, message| {
        if message.id == WM_HSCROLL {
            EVENTS.with(|events| events.borrow_mut().push((
                message.wparam, message.lparam, user.get_capture() == message.source_window,
            )));
        }
        user.def_window_proc(message)
    }).unwrap();
    let bar = user.create_scrollbar(ScrollBarSpec {
        parent, rect: Rect::new(4, 4, 104, 16), visible: true, id: 1,
        orientation: ScrollOrientation::Horizontal,
    }).unwrap();
    user.set_scroll_pos(bar, 50, false).unwrap();
    let thumb = Point::new(54, 10);
    for (release, expected) in [(thumb, 50), (Point::new(99, 10), 100)] {
        mouse(&mut user, bar, WM_LBUTTONDOWN, thumb);
        EVENTS.with(|events| {
            assert_eq!(events.take(), [(SB_THUMBTRACK, 50, false)]);
        });
        mouse(&mut user, bar, WM_LBUTTONUP, release);
        EVENTS.with(|events| {
            let events = events.take();
            if release == thumb {
                assert_eq!(&*events, &[(SB_THUMBPOSITION, expected, false)]);
            } else {
                assert_eq!(&*events, &[(SB_THUMBTRACK, expected, true), (SB_THUMBPOSITION, expected, false)]);
            }
        });
        user.advance_time(1000).unwrap();
    }
    user.set_window_procedure(parent, |user, message| {
        if message.id == WM_HSCROLL && message.wparam == SB_THUMBTRACK {
            user.destroy_window(message.source_window.unwrap()).unwrap();
        }
        user.def_window_proc(message)
    }).unwrap();
    user.advance_time(2000).unwrap();
    mouse(&mut user, bar, WM_LBUTTONDOWN, thumb);
    assert!(!user.is_window(bar));
    assert_eq!(user.get_capture(), None);
}

#[test]
fn size_box_aligns_paints_and_sends_size_or_zoom_to_its_parent() {
    use dcpu32_gdi::{ColorRef, DeviceProfile, Gdi};
    let mut user = User::new(120, 120);
    let class = user.register_class(b"Size Box Owner", Class { procedure: |user, message| {
        if message.id == WM_SYSCOMMAND {
            let source = message.source_window.unwrap();
            let point = user.client_to_screen(source, Point::new(3, 3)).unwrap();
            assert_eq!(message.screen_point, point);
            user.set_window_data(message.window.unwrap(), message.wparam).unwrap();
            return 0;
        }
        user.def_window_proc(message)
    }}).unwrap();
    let parent = user.create_window(WindowSpec {
        class, parent: None, rect: Rect::new(10, 10, 100, 100), title: b"", visible: true,
    }).unwrap();
    let spec = WindowSpec {
        class: ClassHandle::SCROLLBAR, parent: Some(parent), rect: Rect::new(5, 6, 40, 35),
        title: b"", visible: true,
    };
    let near = user.create_window_with_styles(spec, SBS_SIZEBOX | 2).unwrap();
    assert_eq!(user.get_window_rect(near), Ok(Rect::new(15, 16, 27, 28)));
    let bar = user.create_window_with_styles(spec, SBS_SIZEBOX | 4).unwrap();
    let bounds = user.get_window_rect(bar).unwrap();
    assert_eq!(bounds, Rect::new(38, 33, 50, 45));
    let style = user.get_window_long(bar, GWL_STYLE).unwrap();
    assert_eq!(style & 0xf, SBS_SIZEBOX | 4);
    assert_eq!(user.get_scroll_range(bar), Ok((0, 0)));
    let mut pixels = [0; 120 * 120];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(120, 120, &mut pixels).unwrap();
    let dc = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    user.paint(bar, &mut gdi, dc, |_, _, _| unreachable!("USER paints the size box")).unwrap();
    assert_eq!(gdi.get_pixel(dc, Point::new(bounds.left, bounds.top)), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(dc, Point::new(bounds.left + 2, bounds.top + 2)), Ok(ColorRef::BLACK));

    for (event, code) in [(WM_LBUTTONDOWN, SC_SIZE), (WM_LBUTTONDBLCLK, SC_ZOOM)] {
        let mut message = Message::window(bar, event, MK_LBUTTON, 0);
        message.client_point = Point::new(3, 3);
        user.dispatch_message(message).unwrap();
        assert_eq!(user.window_data(parent), Ok(code | HTGROWBOX as u32));
        assert_eq!(user.get_capture(), None);
    }

    let normal = style & !SBS_SIZEBOX;
    assert_eq!(user.set_window_long(bar, GWL_STYLE, normal), Ok(style));
    user.set_scroll_range(bar, -200, 200, false).unwrap();
    user.set_scroll_pos(bar, 25, false).unwrap();
    assert_eq!(user.set_window_long(bar, GWL_STYLE, style), Ok(normal));
    assert_eq!(user.get_window_rect(bar), Ok(bounds));
    assert_eq!(user.get_scroll_range(bar), Ok((-200, 200)));
    assert_eq!(user.get_scroll_pos(bar), Ok(25));
}

#[test]
fn vertical_scrollbar_routes_keyboard_repeats_and_cancels_lost_capture() {
    let mut user = User::new(120, 120);
    let parent = parent(&mut user);
    let bar = user
        .create_scrollbar(ScrollBarSpec {
            parent,
            rect: Rect::new(4, 4, 16, 104),
            visible: true,
            id: 0xabcd_1234,
            orientation: ScrollOrientation::Vertical,
        })
        .unwrap();
    assert_eq!(user.get_class_word(bar, GCW_STYLE), Ok(CS_DBLCLKS | CS_HREDRAW | CS_VREDRAW));
    let style = user.get_window_long(bar, GWL_STYLE).unwrap();
    user.set_scroll_range(bar, -200, 200, false).unwrap();
    user.set_scroll_pos(bar, 25, false).unwrap();
    let horizontal = (style & !1) | 4;
    assert_eq!(user.set_window_long(bar, GWL_STYLE, horizontal), Ok(style));
    assert_eq!(user.get_window_long(bar, GWL_STYLE), Ok(horizontal));
    assert_eq!(user.get_scroll_range(bar), Ok((-200, 200)));
    assert_eq!(user.get_scroll_pos(bar), Ok(25));
    assert_eq!(user.set_window_long(bar, GWL_STYLE, style), Ok(horizontal));
    user.set_scroll_range(bar, 0, 100, false).unwrap();
    user.set_scroll_pos(bar, 0, false).unwrap();
    user.set_window_long(bar, GWL_STYLE, style | WS_TABSTOP).unwrap();
    let arrow = Point::new(7, 5);
    let timer = MessageFilter {
        window: Some(bar),
        range: Some((WM_SYSTIMER, WM_SYSTIMER)),
    };
    for id in 1..APPLICATION_TIMER_SLOTS as u32 {
        user.set_timer(bar, id, 10_000).unwrap();
    }
    user.set_timer(bar, 0xfffe, 10_000).unwrap();
    assert_eq!(user.set_timer(bar, 0x10000, 10_000), Err(Error::Capacity));
    mouse(&mut user, bar, WM_LBUTTONDOWN, arrow);
    let line_up = (WM_VSCROLL << 16) | SB_LINEUP;
    assert_eq!(user.window_data(parent), Ok(line_up));
    user.set_window_data(parent, u32::MAX).unwrap();
    user.advance_time(199).unwrap();
    assert!(user.peek_message(timer, true).is_none());
    user.advance_time(200).unwrap();
    let repeat = user.peek_message(timer, true).unwrap();
    assert_eq!(repeat.wparam, 0xfffe);
    assert!(repeat.timer_proc.is_some());
    user.set_cursor_pos(Point::new(90, 5)).unwrap();
    assert_eq!(user.get_message_pos(), arrow);
    user.dispatch_message(repeat).unwrap();
    assert_eq!(user.window_data(parent), Ok(line_up));

    mouse(&mut user, bar, WM_MOUSEMOVE, Point::new(90, 5));
    user.set_window_data(parent, u32::MAX).unwrap();
    user.advance_time(249).unwrap();
    assert!(user.peek_message(timer, true).is_none());
    user.advance_time(250).unwrap();
    let repeat = user.peek_message(timer, true).unwrap();
    user.dispatch_message(repeat).unwrap();
    assert_eq!(user.window_data(parent), Ok(u32::MAX));
    user.advance_time(275).unwrap();
    mouse(&mut user, bar, WM_MOUSEMOVE, arrow);
    assert_eq!(user.window_data(parent), Ok(line_up));
    user.advance_time(324).unwrap();
    assert!(user.peek_message(timer, true).is_none());
    user.advance_time(325).unwrap();
    let repeat = user.peek_message(timer, true).unwrap();
    user.dispatch_message(repeat).unwrap();
    user.set_capture(parent).unwrap();
    user.release_capture();
    assert_eq!(user.kill_system_timer(Some(bar), 0xfffe), Ok(false));
    assert_eq!(user.kill_timer(bar, 0xfffe), Ok(true));
    user.advance_time(1000).unwrap();
    assert!(user.peek_message(timer, true).is_none());
    assert_eq!(user.get_focus(), Some(bar));
    user.post_key(0x24, true).unwrap();
    let key = user.peek_message(MessageFilter::default(), true).unwrap();
    assert_eq!(key.window, Some(bar));
    user.dispatch_message(key).unwrap();
    assert_eq!(user.window_data(parent), Ok((WM_VSCROLL << 16) | SB_TOP));

    mouse(&mut user, bar, WM_LBUTTONDOWN, arrow);
    user.set_scroll_range(bar, -42, -42, false).unwrap();
    assert_eq!(user.get_capture(), None);
    assert_eq!(user.get_scroll_pos(bar), Ok(-42));
    user.advance_time(2000).unwrap();
    assert!(user.peek_message(timer, true).is_none());
}

#[test]
fn vertical_thumb_uses_screen_axis_margins_and_retains_its_starting_pixel() {
    let mut user = User::new(120, 120);
    let parent = parent(&mut user);
    let bar = user.create_scrollbar(ScrollBarSpec {
        parent, rect: Rect::new(4, 4, 16, 104), visible: true, id: 2,
        orientation: ScrollOrientation::Vertical,
    }).unwrap();
    user.set_scroll_pos(bar, 50, false).unwrap();
    mouse(&mut user, bar, WM_LBUTTONDOWN, Point::new(10, 54));
    mouse(&mut user, bar, WM_MOUSEMOVE, Point::new(23, 107));
    assert_eq!(user.window_data(bar), Ok(100));
    user.set_scroll_pos(bar, 80, false).unwrap();
    mouse(&mut user, bar, WM_MOUSEMOVE, Point::new(24, 107));
    assert_eq!(user.window_data(bar), Ok(50));
    mouse(&mut user, bar, WM_MOUSEMOVE, Point::new(23, 107));
    assert_eq!(user.window_data(bar), Ok(100));
    mouse(&mut user, bar, WM_LBUTTONUP, Point::new(23, 108));
    assert_eq!(user.window_data(bar), Ok(50));
    assert_eq!(user.window_data(parent), Ok((WM_VSCROLL << 16) | SB_THUMBPOSITION));
    assert_eq!(user.get_scroll_pos(bar), Ok(80));
}

#[test]
fn thumb_drag_paints_a_checker_frame_over_the_committed_scrollbar() {
    use dcpu32_gdi::{ColorRef, Gdi};

    let mut user = User::new(120, 120);
    let parent = parent(&mut user);
    let bar = user.create_scrollbar(ScrollBarSpec {
        parent, rect: Rect::new(4, 4, 104, 16), visible: true, id: 1,
        orientation: ScrollOrientation::Horizontal,
    }).unwrap();
    user.set_scroll_pos(bar, 50, true).unwrap();
    let mut pixels = [0; 120 * 120];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(120, 120, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let mut frame = |user: &mut User| {
        user.paint(bar, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
        (4..16).flat_map(|y| (4..104).map(move |x| Point::new(x, y)))
            .map(|p| gdi.get_pixel(dc, p).unwrap()).collect::<Vec<_>>()
    };
    let baseline = frame(&mut user);
    mouse(&mut user, bar, WM_LBUTTONDOWN, Point::new(54, 10));
    for left in [48, 80] {
        if left == 80 {
            mouse(&mut user, bar, WM_MOUSEMOVE, Point::new(99, 10));
        }
        let current = frame(&mut user);
        for (index, &original) in baseline.iter().enumerate() {
            let x = 4 + index % 100;
            let y = 4 + index / 100;
            let edge = (left..left + 12).contains(&x)
                && (y == 4 || y == 15 || x == left || x == left + 11);
            let expected = if edge && (x + y) % 2 == 1 {
                ColorRef::from_raw(original.raw() ^ 0x00ff_ffff)
            } else {
                original
            };
            assert_eq!(current[index], expected, "pixel ({x},{y}), frame at {left}");
        }
    }
    mouse(&mut user, bar, WM_LBUTTONUP, Point::new(99, 10));
    assert_eq!(frame(&mut user), baseline);
}

#[test]
fn page_requests_track_the_original_area_after_the_owner_moves_the_thumb() {
    thread_local! {
        static EVENTS: std::cell::RefCell<Vec<(u32, i32, bool)>> = const {
            std::cell::RefCell::new(Vec::new())
        };
    }
    let mut user = User::new(120, 120);
    let parent = parent(&mut user);
    user.set_window_procedure(parent, |user, msg| {
        if msg.id == WM_HSCROLL {
            let bar = msg.source_window.unwrap();
            EVENTS.with(|events| events.borrow_mut().push((msg.wparam, msg.lparam, user.get_capture() == Some(bar))));
            if msg.wparam == SB_PAGEDOWN {
                user.set_scroll_pos(bar, 100, true).unwrap();
            }
        }
        user.def_window_proc(msg)
    }).unwrap();
    let bar = user.create_scrollbar(ScrollBarSpec {
        parent, rect: Rect::new(4, 4, 104, 16), visible: true, id: 1,
        orientation: ScrollOrientation::Horizontal,
    }).unwrap();
    let page = Point::new(70, 10);
    for (time, release, hit) in [(0, page, 1), (1000, Point::new(70, 15), 0)] {
        user.advance_time(time).unwrap();
        user.set_scroll_pos(bar, 50, false).unwrap();
        mouse(&mut user, bar, WM_LBUTTONDOWN, page);
        mouse(&mut user, bar, WM_MOUSEMOVE, Point::new(70, 15));
        mouse(&mut user, bar, WM_MOUSEMOVE, page);
        mouse(&mut user, bar, WM_LBUTTONUP, release);
        EVENTS.with(|events| assert_eq!(events.take(), [
            (SB_PAGEDOWN, 0, true), (SB_PAGEDOWN, 0, true), (SB_ENDSCROLL, hit, false)
        ]));
    }
}
