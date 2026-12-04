use dcpu32_win_user::*;

fn create_window(user: &mut User) -> WindowHandle {
    let class = user
        .register_class(
            b"Metrics",
            Class {
                procedure: User::def_window_proc,
            },
        )
        .unwrap();
    user.create_window(WindowSpec {
        class,
        parent: None,
        rect: Rect::new(0, 0, 64, 48),
        title: b"Metrics",
        visible: true,
    })
    .unwrap()
}

#[test]
fn metrics_report_native_dimensions_and_the_live_fullscreen_handle() {
    let mut user = User::new(80_000, 72_000);
    let window = create_window(&mut user);
    assert_eq!(user.get_system_metrics(SM_CXSCREEN), 80_000);
    assert_eq!(user.get_system_metrics(SM_CYSCREEN), 72_000);
    assert_eq!(user.get_system_metrics(SM_CXFULLSCREEN), 80_000);
    assert_eq!(user.get_system_metrics(SM_CYFULLSCREEN), 71_984);
    assert_eq!(user.get_system_metrics(SM_CYCAPTION), 16);
    assert_eq!(user.get_system_metrics(SM_DEBUG), 1);
    assert_eq!(user.get_system_metrics(SM_CXDLGFRAME), 5);
    assert_eq!(user.get_system_metrics(SM_CYDLGFRAME), 5);
    user.set_system_menu_enabled(window, true).unwrap();
    let menu = user.menu_bar_bounds(window).unwrap();
    assert_eq!(
        user.get_system_metrics(SM_CYMENU),
        menu.top.abs_diff(menu.bottom)
    );
    assert_eq!(
        user.get_system_metrics(SM_CYVTHUMB),
        user.get_system_metrics(SM_CXVSCROLL)
    );
    assert_eq!(
        user.get_system_metrics(SM_CXHTHUMB),
        user.get_system_metrics(SM_CYHSCROLL)
    );
    for index in [-1, SM_CURSORLEVEL, SM_CMETRICS, i32::MAX] {
        assert_eq!(user.get_system_metrics(index), 0);
    }

    assert_eq!(user.get_system_metrics(SM_FULLSCREEN), 0x21);
    assert_eq!(user.visible_fullscreen_window(), None);
    user.show_window_mode(window, ShowWindowMode::Fullscreen)
        .unwrap();
    assert_eq!(user.get_system_metrics(SM_FULLSCREEN), 0x21);
    assert_eq!(user.visible_fullscreen_window(), Some(window));
    user.show_window(window, false).unwrap();
    assert_eq!(user.visible_fullscreen_window(), None);
    user.show_window(window, true).unwrap();
    assert_eq!(user.visible_fullscreen_window(), Some(window));
    user.destroy_window(window).unwrap();
    assert_eq!(user.visible_fullscreen_window(), None);
}

#[test]
fn fullscreen_height_is_zero_when_the_caption_exceeds_the_desktop() {
    let user = User::new(32, 8);
    assert_eq!(user.get_system_metrics(SM_CYSCREEN), 8);
    assert_eq!(user.get_system_metrics(SM_CYFULLSCREEN), 0);
}

#[test]
fn adjust_window_rect_uses_oem_style_bits_and_native_metrics() {
    let user = User::new(720, 348);
    let client = Rect::new(-70_000, 90_000, -69_960, 90_030);
    let unrelated_style = 0x803c_00ff;
    for (frame, x, top, bottom) in [
        (0, 0, 0, 0),
        (WS_BORDER, 1, 1, 1),
        (WS_DLGFRAME, 5, 5, 5),
        (WS_CAPTION, 1, 16, 1),
    ] {
        for has_menu in [false, true] {
            let mut actual = client;
            user.adjust_window_rect(&mut actual, frame | unrelated_style, has_menu)
                .unwrap();
            assert_eq!(
                actual,
                Rect::new(
                    client.left - x,
                    client.top - top - if has_menu { 18 } else { 0 },
                    client.right + x,
                    client.bottom + bottom
                )
            );
        }
    }
}

#[test]
fn adjust_window_rect_preserves_input_on_overflow() {
    let user = User::new(720, 348);
    for (original, style, has_menu) in [
        (Rect::new(i32::MIN, 0, 10, 10), WS_BORDER, false),
        (Rect::new(10, 0, i32::MAX, 10), WS_DLGFRAME, false),
        (Rect::new(10, i32::MIN + 16, 20, 10), WS_CAPTION, true),
        (Rect::new(10, 0, 20, i32::MAX), WS_CAPTION, false),
    ] {
        let mut actual = original;
        assert_eq!(
            user.adjust_window_rect(&mut actual, style, has_menu),
            Err(Error::InvalidParameter)
        );
        assert_eq!(actual, original);
    }
}

#[test]
fn swapped_buttons_change_adapter_events_and_keep_other_input_flags() {
    let mut user = User::new(160, 120);
    let window = create_window(&mut user);
    assert_eq!(user.get_system_metrics(SM_MOUSEPRESENT), 0);
    user.set_mouse_present(true);
    assert_eq!(user.get_system_metrics(SM_MOUSEPRESENT), 1);
    assert!(!user.swap_mouse_button(true));
    assert_eq!(user.get_system_metrics(SM_SWAPBUTTON), 1);

    let point = Point::new(11, 15);
    let filter = MessageFilter {
        window: Some(window),
        range: Some((WM_MOUSEMOVE, WM_RBUTTONDBLCLK)),
    };
    let modifiers = KeyModifiers {
        shift: true,
        control: false,
    };
    let other_flags = 0x1_0004;
    for (posted, buttons, expected, expected_buttons) in [
        (WM_RBUTTONDOWN, MK_RBUTTON, WM_LBUTTONDOWN, MK_LBUTTON),
        (WM_LBUTTONUP, MK_RBUTTON, WM_RBUTTONUP, MK_LBUTTON),
        (WM_RBUTTONDBLCLK, MK_RBUTTON, WM_LBUTTONDBLCLK, MK_LBUTTON),
        (WM_LBUTTONDBLCLK, MK_LBUTTON, WM_RBUTTONDBLCLK, MK_RBUTTON),
        (WM_MOUSEMOVE, MK_LBUTTON, WM_MOUSEMOVE, MK_RBUTTON),
        (
            WM_MOUSEMOVE,
            MK_LBUTTON | MK_RBUTTON,
            WM_MOUSEMOVE,
            MK_LBUTTON | MK_RBUTTON,
        ),
    ] {
        user.post_mouse_with_modifiers(posted, point, buttons | other_flags, modifiers)
            .unwrap();
        let message = user.peek_message(filter, true).unwrap();
        assert_eq!(
            (message.id, message.wparam),
            (expected, expected_buttons | other_flags)
        );
        assert_eq!(
            (message.client_point, message.modifiers),
            (point, modifiers)
        );
    }
    assert!(user.swap_mouse_button(false));
    assert_eq!(user.get_system_metrics(SM_SWAPBUTTON), 0);
    user.post_mouse(WM_LBUTTONDOWN, point, MK_LBUTTON).unwrap();
    let message = user.peek_message(filter, true).unwrap();
    assert_eq!((message.id, message.wparam), (WM_LBUTTONDOWN, MK_LBUTTON));
    user.set_mouse_present(false);
    assert_eq!(user.get_system_metrics(SM_MOUSEPRESENT), 0);
}
