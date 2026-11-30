use dcpu32_win_user::{
    Class, Error, Message, MessageFilter, Point, Rect, User, WindowHandle, WindowSpec,
    MAX_MESSAGE_QUEUE, MK_LBUTTON, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON, WM_KEYDOWN, WM_KEYUP,
    WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MOUSEMOVE, WM_USER,
};

fn setup() -> (User, WindowHandle) {
    let mut user = User::new(80, 50);
    let class = user
        .register_class(
            b"Key state",
            Class {
                procedure: |user, message| match message.id {
                    WM_KEYDOWN | WM_KEYUP => user.get_key_state(message.wparam),
                    _ => user.def_window_proc(message),
                },
            },
        )
        .unwrap();
    let window = user
        .create_window(WindowSpec {
            class,
            parent: None,
            rect: Rect::new(1, 1, 30, 30),
            title: b"",
            visible: true,
        })
        .unwrap();
    (user, window)
}

#[test]
fn adapter_updates_oem_key_byte_before_dispatch_and_repeats_leave_toggle_set() {
    let (mut user, window) = setup();
    let key = 0x14;
    assert_eq!(user.get_key_state(key), 0);
    user.post_key(key, true).unwrap();
    assert_eq!(user.get_key_state(key), -127);
    user.post_key(key, false).unwrap();
    assert_eq!(user.get_key_state(key), 1);
    user.set_focus(Some(window)).unwrap();
    let filter = MessageFilter {
        window: Some(window),
        range: Some((WM_KEYDOWN, WM_KEYUP)),
    };
    user.post_key(key, true).unwrap();
    user.post_key(key, true).unwrap();
    assert_eq!(user.get_key_state(0x100 + key), -128);
    let peek = user.peek_message(filter, false).unwrap();
    for _ in 0..2 {
        let message = user
            .get_message::<Error>(filter, |_| unreachable!())
            .unwrap()
            .unwrap();
        assert_eq!(peek, message);
        assert_eq!(user.dispatch_message(message), Ok(-128));
    }
    user.post_key(key, false).unwrap();
    let release = user.peek_message(filter, true).unwrap();
    assert_eq!(user.dispatch_message(release), Ok(0));
    user.post_message(Message::window(window, WM_KEYDOWN, key, 0))
        .unwrap();
    let synthetic = user.peek_message(filter, true).unwrap();
    assert_eq!(user.dispatch_message(synthetic), Ok(0));
}

#[test]
fn pointer_updates_logical_button_keys_before_target_filtering() {
    let (mut user, _) = setup();
    user.set_mouse_present(true);
    user.swap_mouse_button(true);
    user.post_mouse(WM_LBUTTONDOWN, Point::new(500, 80), MK_LBUTTON)
        .unwrap();
    assert_eq!(user.get_key_state(VK_LBUTTON), 0);
    assert_eq!(user.get_key_state(VK_RBUTTON), -127);
    user.post_mouse(WM_MOUSEMOVE, Point::new(10, 10), MK_LBUTTON)
        .unwrap();
    assert_eq!(user.get_key_state(VK_RBUTTON), -127);
    user.post_mouse(WM_LBUTTONUP, Point::new(10, 10), 0)
        .unwrap();
    assert_eq!(user.get_key_state(VK_RBUTTON), 1);
    user.post_mouse(WM_LBUTTONDBLCLK, Point::new(10, 10), MK_LBUTTON)
        .unwrap();
    assert_eq!(user.get_key_state(VK_RBUTTON), -128);
    user.post_mouse(WM_MBUTTONDOWN, Point::new(10, 10), MK_LBUTTON)
        .unwrap();
    assert_eq!(user.get_key_state(VK_MBUTTON), -127);
    user.set_mouse_present(false);
    assert_eq!(user.get_key_state(VK_RBUTTON), 0);
    assert_eq!(user.get_key_state(VK_MBUTTON), 1);
}

#[test]
fn saturated_application_queue_still_observes_input_edges() {
    let (mut user, window) = setup();
    user.set_focus(Some(window)).unwrap();
    for _ in 0..MAX_MESSAGE_QUEUE {
        user.post_message(Message::application(WM_USER, 0, 0))
            .unwrap();
    }
    assert_eq!(user.post_key(b'Q'.into(), true), Err(Error::Capacity));
    assert_eq!(user.get_key_state(b'Q'.into()), -127);
    assert_eq!(user.post_key(b'Q'.into(), false), Err(Error::Capacity));
    assert_eq!(user.get_key_state(b'Q'.into()), 1);
}
