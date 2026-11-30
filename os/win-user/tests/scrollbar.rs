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
    assert_eq!(user.get_scroll_range_for(window, HORIZONTAL), Ok((0, 0)));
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
                assert!(msg.id == WM_HSCROLL && msg.lparam == i32::MAX);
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
    mouse(&mut user, window, WM_MOUSEMOVE, Point::new(180, 135));
    assert_eq!(
        user.window_data(window),
        Ok((WM_HSCROLL << 16) | SB_THUMBTRACK)
    );
    mouse(&mut user, window, WM_LBUTTONUP, Point::new(180, 135));
    assert_eq!(
        user.window_data(window),
        Ok((WM_HSCROLL << 16) | SB_ENDSCROLL)
    );
    assert_eq!(user.get_scroll_pos_for(window, HORIZONTAL), Ok(i32::MIN));

    let arrow = Point::new(135, 25);
    frame_press(&mut user, window, arrow, HTVSCROLL);
    let line_up = (WM_VSCROLL << 16) | SB_LINEUP;
    assert_eq!(user.window_data(window), Ok(line_up));
    let timer = MessageFilter {
        window: Some(window),
        range: Some((WM_TIMER, WM_TIMER)),
    };
    user.set_window_data(window, u32::MAX).unwrap();
    user.advance_time(350).unwrap();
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
    mouse(&mut user, bar, WM_LBUTTONDOWN, thumb);
    assert_eq!(user.get_capture(), Some(bar));
    mouse(&mut user, bar, WM_LBUTTONUP, thumb);
    assert_eq!(user.window_data(bar), Ok(initial as u32));

    user.post_mouse(WM_LBUTTONDOWN, thumb, MK_LBUTTON).unwrap();
    let press = user.peek_message(MessageFilter::default(), true).unwrap();
    assert_eq!((press.window, press.id), (Some(bar), WM_LBUTTONDBLCLK));
    user.dispatch_message(press).unwrap();
    mouse(&mut user, bar, WM_MOUSEMOVE, Point::new(-100, 10));
    assert_eq!(
        user.window_data(parent),
        Ok((WM_HSCROLL << 16) | SB_THUMBTRACK)
    );
    assert_eq!(user.window_data(bar), Ok(i32::MIN as u32));
    assert_eq!(user.send_message(bar, SBM_GETPOS, 0, 0), Ok(initial));
    mouse(&mut user, bar, WM_LBUTTONUP, Point::new(200, 10));
    assert_eq!(
        user.window_data(parent),
        Ok((WM_HSCROLL << 16) | SB_ENDSCROLL)
    );
    assert_eq!(user.window_data(bar), Ok(i32::MAX as u32));
    assert_eq!(user.get_capture(), None);
    assert_eq!(user.get_scroll_pos(bar), Ok(initial));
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
    let arrow = Point::new(7, 5);
    let timer = MessageFilter {
        window: Some(bar),
        range: Some((WM_TIMER, WM_TIMER)),
    };
    mouse(&mut user, bar, WM_LBUTTONDOWN, arrow);
    let line_up = (WM_VSCROLL << 16) | SB_LINEUP;
    assert_eq!(user.window_data(parent), Ok(line_up));
    user.set_window_data(parent, u32::MAX).unwrap();
    user.advance_time(349).unwrap();
    assert!(user.peek_message(timer, true).is_none());
    user.advance_time(350).unwrap();
    let repeat = user.peek_message(timer, true).unwrap();
    user.dispatch_message(repeat).unwrap();
    assert_eq!(user.window_data(parent), Ok(line_up));

    mouse(&mut user, bar, WM_MOUSEMOVE, Point::new(90, 5));
    user.set_window_data(parent, u32::MAX).unwrap();
    user.advance_time(410).unwrap();
    let repeat = user.peek_message(timer, true).unwrap();
    user.dispatch_message(repeat).unwrap();
    assert_eq!(user.window_data(parent), Ok(u32::MAX));
    user.set_capture(parent).unwrap();
    user.release_capture();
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
