use dcpu32_win_user::*;

fn setup() -> (User, ClassHandle, WindowHandle, WindowHandle) {
    let mut user = User::new(150, 100);
    let class = user
        .register_class(
            b"Mouse",
            Class {
                procedure: User::def_window_proc,
            },
        )
        .unwrap();
    let mut window = |left, right| {
        user.create_window(WindowSpec {
            class,
            parent: None,
            rect: Rect::new(left, 0, right, 100),
            title: b"",
            visible: true,
        })
        .unwrap()
    };
    let left = window(0, 50);
    let right = window(50, 100);
    (user, class, left, right)
}

fn mouse(user: &mut User, event: u32, x: i32, y: i32, buttons: u32) -> Message {
    user.post_mouse(event, Point::new(x, y), buttons).unwrap();
    user.peek_message(
        MessageFilter {
            window: None,
            range: Some((WM_MOUSEMOVE, WM_MBUTTONDBLCLK)),
        },
        true,
    )
    .unwrap()
}

fn click(user: &mut User, x: i32, y: i32, expected: u32) {
    assert_eq!(mouse(user, WM_LBUTTONDOWN, x, y, MK_LBUTTON).id, expected);
    assert_eq!(mouse(user, WM_LBUTTONUP, x, y, 0).id, WM_LBUTTONUP);
}

#[test]
fn double_clicks_follow_class_style_and_wrapping_clock() {
    let (mut user, class, left, _) = setup();
    assert_eq!(user.get_double_click_time(), 500);
    user.set_double_click_time(400);
    assert_eq!(user.get_double_click_time(), 400);
    user.advance_time(0xffff_ff00).unwrap();
    click(&mut user, 20, 20, WM_LBUTTONDOWN);
    click(&mut user, 20, 20, WM_LBUTTONDOWN);

    user.set_class_double_clicks(class, true).unwrap();
    click(&mut user, 20, 20, WM_LBUTTONDOWN);
    user.advance_time(144).unwrap();
    let message = mouse(&mut user, WM_LBUTTONDOWN, 16, 18, MK_LBUTTON);
    assert_eq!(message.id, WM_LBUTTONDBLCLK);
    assert_eq!(message.window, Some(left));
    assert_eq!(message.time, 144);
    assert_eq!(message.client_point, Point::new(16, 18));
    assert_eq!(mouse(&mut user, WM_LBUTTONUP, 16, 18, 0).id, WM_LBUTTONUP);
    click(&mut user, 16, 18, WM_LBUTTONDOWN);

    user.set_double_click_time(0);
    assert_eq!(user.get_double_click_time(), 500);
    user.advance_time(545).unwrap();
    click(&mut user, 16, 18, WM_LBUTTONDOWN);
    user.advance_time(1045).unwrap();
    click(&mut user, 16, 18, WM_LBUTTONDBLCLK);
}

#[test]
fn click_pairs_require_the_same_target_button_release_and_distance() {
    let (mut user, class, _, right) = setup();
    user.set_class_double_clicks(class, true).unwrap();
    click(&mut user, 49, 40, WM_LBUTTONDOWN);
    let message = mouse(&mut user, WM_LBUTTONDOWN, 50, 40, MK_LBUTTON);
    assert_eq!((message.window, message.id), (Some(right), WM_LBUTTONDOWN));
    // A second down without releasing does not complete a double click.
    assert_eq!(
        mouse(&mut user, WM_LBUTTONDOWN, 50, 40, MK_LBUTTON).id,
        WM_LBUTTONDOWN
    );
    mouse(&mut user, WM_LBUTTONUP, 50, 40, 0);
    click(&mut user, 54, 40, WM_LBUTTONDOWN);
    click(&mut user, 54, 42, WM_LBUTTONDOWN);
    assert_eq!(
        mouse(&mut user, WM_RBUTTONDOWN, 54, 42, MK_RBUTTON).id,
        WM_RBUTTONDOWN
    );
    assert_eq!(mouse(&mut user, WM_RBUTTONUP, 54, 42, 0).id, WM_RBUTTONUP);
    assert_eq!(
        mouse(&mut user, WM_RBUTTONDOWN, 54, 42, MK_RBUTTON).id,
        WM_RBUTTONDBLCLK
    );
    mouse(&mut user, WM_RBUTTONUP, 54, 42, 0);
    assert_eq!(
        mouse(&mut user, WM_MBUTTONDOWN, 54, 42, MK_MBUTTON).id,
        WM_MBUTTONDOWN
    );
    mouse(&mut user, WM_MBUTTONUP, 54, 42, 0);
    assert_eq!(
        mouse(&mut user, WM_MBUTTONDOWN, 54, 42, MK_MBUTTON).id,
        WM_MBUTTONDBLCLK
    );
    mouse(&mut user, WM_MBUTTONUP, 54, 42, 0);
    click(&mut user, 57, 42, WM_LBUTTONDOWN);

    user.swap_mouse_button(true);
    // The first physical right click maps to logical left but starts its own pair.
    assert_eq!(
        mouse(&mut user, WM_RBUTTONDOWN, 57, 42, MK_RBUTTON).id,
        WM_LBUTTONDOWN
    );
    mouse(&mut user, WM_RBUTTONUP, 57, 42, 0);
    let swapped = mouse(&mut user, WM_RBUTTONDOWN, 57, 42, MK_RBUTTON);
    assert_eq!((swapped.id, swapped.wparam), (WM_LBUTTONDBLCLK, MK_LBUTTON));
}

#[test]
fn a_failed_enqueue_does_not_consume_the_click_pair() {
    let (mut user, class, _, _) = setup();
    user.set_class_double_clicks(class, true).unwrap();
    click(&mut user, 10, 10, WM_LBUTTONDOWN);
    for _ in 0..MAX_MESSAGE_QUEUE {
        user.post_message(Message::application(WM_USER, 0, 0))
            .unwrap();
    }
    assert_eq!(
        user.post_mouse(WM_LBUTTONDOWN, Point::new(10, 10), MK_LBUTTON),
        Err(Error::Capacity)
    );
    assert_eq!(
        user.peek_message(MessageFilter::default(), true)
            .unwrap()
            .id,
        WM_USER
    );
    click(&mut user, 10, 10, WM_LBUTTONDBLCLK);
}
