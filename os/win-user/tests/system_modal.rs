use dcpu32_win_user::*;

fn create_window(user: &mut User, class: ClassHandle, left: i32) -> WindowHandle {
    user.create_window(WindowSpec {
        class,
        parent: None,
        rect: Rect::new(left, 0, left + 90, 90),
        title: b"",
        visible: true,
    })
    .unwrap()
}

fn class(user: &mut User) -> ClassHandle {
    user.register_class(
        b"Window",
        Class {
            procedure: User::def_window_proc,
        },
    )
    .unwrap()
}

#[test]
fn system_modal_limits_input_and_preserves_non_input_messages() {
    let mut user = User::new(200, 100);
    let class = class(&mut user);
    let modal = create_window(&mut user, class, 0);
    let other = create_window(&mut user, class, 100);
    let child = user
        .create_button(ButtonSpec {
            parent: modal,
            rect: Rect::new(10, 10, 70, 35),
            text: b"OK",
            visible: true,
            id: IDOK,
            kind: ButtonKind::Push,
        })
        .unwrap();
    user.set_focus(Some(other)).unwrap();
    user.set_capture(other).unwrap();
    user.post_key(0x41, true).unwrap();
    user.post_message(Message::window(other, WM_USER, 32, 0))
        .unwrap();
    assert_eq!(user.set_sys_modal_window(Some(modal)), Ok(None));
    assert_eq!(user.get_focus(), None);
    assert_eq!(user.get_capture(), None);
    assert_eq!(user.set_focus(Some(other)), Err(Error::InvalidWindow));
    assert_eq!(user.set_capture(other), Err(Error::InvalidWindow));
    user.post_mouse(WM_LBUTTONDOWN, Point::new(115, 12), MK_LBUTTON)
        .unwrap();
    user.post_message(Message::window(other, WM_CHAR, 65, 0))
        .unwrap();
    user.post_mouse(WM_LBUTTONDOWN, Point::new(11, 11), MK_LBUTTON)
        .unwrap();
    user.set_focus(Some(child)).unwrap();
    user.post_key(0x0d, true).unwrap();
    let filter = MessageFilter {
        window: None,
        range: Some((WM_KEYDOWN, WM_USER)),
    };
    let posted = user.peek_message(filter, true).unwrap();
    assert_eq!(
        (posted.window, posted.id, posted.wparam),
        (Some(other), WM_USER, 32)
    );
    let posted = user.peek_message(filter, true).unwrap();
    assert_eq!((posted.window, posted.id), (Some(child), WM_LBUTTONDOWN));
    let posted = user.peek_message(filter, true).unwrap();
    assert_eq!(
        (posted.window, posted.id, posted.wparam),
        (Some(child), WM_KEYDOWN, 0x0d)
    );
    assert!(user.peek_message(filter, true).is_none());

    assert_eq!(user.set_sys_modal_window(None), Ok(Some(modal)));
    user.post_mouse(WM_LBUTTONDOWN, Point::new(115, 12), MK_LBUTTON)
        .unwrap();
    assert_eq!(user.peek_message(filter, true).unwrap().window, Some(other));
}

#[test]
fn activation_transfers_modality_and_destruction_clears_it() {
    let mut user = User::new(200, 100);
    let class = class(&mut user);
    let first = create_window(&mut user, class, 0);
    let second = create_window(&mut user, class, 100);
    user.set_active_window(Some(first)).unwrap();
    user.set_sys_modal_window(Some(first)).unwrap();
    assert_eq!(user.set_sys_modal_window(Some(second)), Ok(Some(first)));
    assert_eq!(user.set_sys_modal_window(Some(first)), Ok(Some(second)));
    user.set_focus(Some(first)).unwrap();
    assert_eq!(user.set_active_window(Some(second)), Ok(Some(first)));
    assert_eq!(user.get_sys_modal_window(), Some(second));
    assert_eq!(user.get_focus(), None);
    assert_eq!(user.set_focus(Some(second)), Ok(None));
    assert_eq!(user.set_active_window(Some(first)), Ok(Some(second)));
    assert_eq!(user.get_sys_modal_window(), Some(first));
    user.destroy_window(first).unwrap();
    assert_eq!(user.get_sys_modal_window(), None);
    assert_eq!(
        user.set_sys_modal_window(Some(first)),
        Err(Error::InvalidWindow)
    );
    assert_eq!(
        user.set_sys_modal_window(Some(WindowHandle::DESKTOP)),
        Err(Error::InvalidWindow)
    );
    assert_eq!(user.set_focus(Some(second)), Ok(None));
}

#[test]
fn hit_testing_stops_at_the_first_window_blocked_by_local_modality() {
    let mut user = User::new(200, 100);
    let class = class(&mut user);
    let modal = create_window(&mut user, class, 0);
    let other = create_window(&mut user, class, 100);
    let child = user.create_window(WindowSpec {
        class,
        parent: Some(other),
        rect: Rect::new(5, 5, 40, 40),
        title: b"",
        visible: true,
    }).unwrap();
    let point = Point::new(110, 10);
    assert_eq!(user.query_window_from_point_in(other, point), Some(child));

    user.set_sys_modal_window(Some(modal)).unwrap();
    assert_eq!(user.query_window_from_point_in(other, point), Some(other));
    assert_eq!(user.query_window_from_point_in(WindowHandle::DESKTOP, point), Some(other));

    user.set_sys_modal_window(None).unwrap();
    assert_eq!(user.query_window_from_point_in(other, point), Some(child));
}

#[test]
fn an_owned_popup_requires_activation_to_receive_system_modal_input() {
    fn transparent_hit(user: &mut User, message: Message) -> i32 {
        if message.id == WM_NCHITTEST {
            return HTTRANSPARENT;
        }
        user.def_window_proc(message)
    }

    let mut user = User::new(200, 100);
    let owner_class = class(&mut user);
    let owner = create_window(&mut user, owner_class, 0);
    let popup_class = user.register_class(b"Transparent popup", Class {
        procedure: transparent_hit,
    }).unwrap();
    let popup = user.create_popup_window(WindowSpec {
        class: popup_class,
        parent: None,
        rect: Rect::new(15, 15, 65, 65),
        title: b"",
        visible: true,
    }, Some(owner)).unwrap();
    let point = Point::new(20, 20);

    user.set_active_window(Some(owner)).unwrap();
    assert_eq!(user.query_window_from_point_in(popup, point), None);
    user.set_sys_modal_window(Some(owner)).unwrap();
    assert_eq!(user.query_window_from_point_in(popup, point), Some(popup));
    assert_eq!(user.query_window_from_point_in(WindowHandle::DESKTOP, point), Some(popup));
    assert_eq!(user.set_focus(Some(popup)), Err(Error::InvalidWindow));
    assert_eq!(user.set_capture(popup), Err(Error::InvalidWindow));

    assert_eq!(user.set_active_window(Some(popup)), Ok(Some(owner)));
    assert_eq!(user.get_sys_modal_window(), Some(popup));
    assert_eq!(user.query_window_from_point_in(popup, point), None);
    assert_eq!(user.set_focus(Some(popup)), Ok(None));
    assert_eq!(user.set_capture(popup), Ok(None));
}
