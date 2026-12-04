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
    let message = user.get_message::<Error>(filter, |_| unreachable!()).unwrap().unwrap();
    assert_eq!(peek, message);
    assert_eq!(message.lparam, 2);
    assert_eq!(user.dispatch_message(message), Ok(-128));
    assert_eq!(user.peek_message(filter, false), None);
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
fn application_and_device_messages_have_independent_space() {
    use dcpu32_win_user::MAX_DEVICE_MESSAGE_QUEUE;

    let (mut user, window) = setup();
    user.set_focus(Some(window)).unwrap();
    for _ in 0..MAX_MESSAGE_QUEUE {
        user.post_message(Message::application(WM_USER, 0, 0)).unwrap();
    }
    for _ in 0..MAX_DEVICE_MESSAGE_QUEUE {
        user.post_character('a').unwrap();
    }
    assert_eq!(user.available_message_slots(), 0);
    assert_eq!(user.post_key(b'Q'.into(), true), Err(Error::Capacity));
    assert_eq!(user.get_key_state(b'Q'.into()), -127);
    assert_eq!(user.post_key(b'Q'.into(), false), Err(Error::Capacity));
    assert_eq!(user.get_key_state(b'Q'.into()), 1);
    let all = MessageFilter::default();
    assert_eq!(user.peek_message(all, true).unwrap().id, WM_USER);
    assert_eq!(user.post_key(b'Q'.into(), true), Err(Error::Capacity));
    assert_eq!(user.post_message(Message::application(WM_USER, 1, 0)), Ok(()));
}

#[test]
fn alt_and_control_edges_select_the_oem_message_family() {
    use dcpu32_win_user::{WM_SYSKEYDOWN, WM_SYSKEYUP};
    let (mut user, window) = setup();
    user.set_focus(Some(window)).unwrap();
    let filter = MessageFilter { window: Some(window), range: Some((WM_KEYDOWN, WM_SYSKEYUP)) };
    for (key, down, id) in [
        (0x12, true, WM_SYSKEYDOWN), (0x41, true, WM_SYSKEYDOWN), (0x41, false, WM_SYSKEYUP),
        (0x11, true, WM_KEYDOWN), (0x41, true, WM_KEYDOWN), (0x12, false, WM_KEYUP),
        (0x11, false, WM_KEYUP), (0x12, true, WM_SYSKEYDOWN), (0x12, false, WM_SYSKEYUP),
    ] {
        user.post_key(key, down).unwrap();
        let event = user.peek_message(filter, true).unwrap();
        assert_eq!((event.id, event.wparam), (id, key));
    }
}

#[test]
fn translation_recognizes_releases_and_preserves_the_system_keydown_family() {
    use dcpu32_win_user::{WM_CHAR, WM_SYSCHAR, WM_SYSKEYDOWN, WM_SYSKEYUP};
    let (mut user, window) = setup();
    let filter = MessageFilter { window: Some(window), range: Some((WM_CHAR, WM_SYSCHAR)) };
    for (input, output) in [(WM_KEYDOWN, WM_CHAR), (WM_KEYUP, WM_CHAR),
                            (WM_SYSKEYDOWN, WM_SYSCHAR), (WM_SYSKEYUP, WM_CHAR)] {
        let msg = Message::window(window, input, 65, 0x1234);
        assert!(user.translate_message(&msg, |_, _| None).unwrap());
        assert_eq!(user.peek_message(filter, true), None);
        assert!(user.translate_message(&msg, |key, param| {
            assert_eq!((key, param), (65, 0x1234));
            Some('A')
        }).unwrap());
        let translated = user.peek_message(filter, true).unwrap();
        assert_eq!((translated.id, translated.wparam, translated.lparam), (output, 65, 0x1234));
    }
    assert!(!user.translate_message(&Message::application(WM_CHAR, 0, 0), |_, _| unreachable!()).unwrap());
}

#[test]
fn layout_posts_all_dead_characters_in_order_or_reports_capacity_before_posting() {
    use dcpu32_win_user::{KeyTranslation, WM_DEADCHAR, WM_SYSDEADCHAR, WM_SYSKEYDOWN, WM_SYSKEYUP};
    let (mut user, window) = setup();
    for (input, output) in [(WM_SYSKEYDOWN, WM_SYSDEADCHAR), (WM_SYSKEYUP, WM_DEADCHAR)] {
        let key = Message::window(window, input, 0x41, 0x20000001);
        assert!(user.translate_message_with_layout(&key, |_| KeyTranslation::DeadCharacters(&['^', 'Ω'])).unwrap());
        for ch in ['^', 'Ω'] {
            let msg = user.peek_message(MessageFilter { window: Some(window), range: Some((output, output)) }, true).unwrap();
            assert_eq!((msg.wparam, msg.lparam), (ch as u32, key.lparam));
        }
    }
    let key = Message::application(WM_KEYDOWN, 0x41, 0);
    for _ in 1..MAX_MESSAGE_QUEUE {
        user.post_message(Message::application(WM_USER, 0, 0)).unwrap();
    }
    assert_eq!(user.translate_message_with_layout(&key, |_| KeyTranslation::Characters(&['a', 'b'])), Err(Error::Capacity));
    assert!(user.can_receive_posted_message());
}

#[test]
fn raw_modifier_scans_survive_focus_changes_and_pack_the_prior_state() {
    use dcpu32_win_user::{KeyModifiers, WM_SYSKEYDOWN, WM_SYSKEYUP};
    let (mut user, window) = setup();
    assert_eq!((user.control_key_scan(), user.alt_key_scan()), (0x80, 0x80));
    user.post_key_scan(0x11, 0x1d, KeyModifiers::default()).unwrap();
    user.post_key_scan(0x11, 0x9d, KeyModifiers::default()).unwrap();
    user.set_focus(Some(window)).unwrap();
    for (scan, id, data) in [(0x38, WM_SYSKEYDOWN, 0x0038_0001u32),
                             (0xb8, WM_SYSKEYUP, 0xe038_0001)] {
        user.post_key_scan(0x12, scan, KeyModifiers::default()).unwrap();
        let event = user.peek_message(MessageFilter { window: Some(window), range: Some((id,id)) }, true).unwrap();
        assert_eq!((event.lparam as u32, user.alt_key_scan()), (data, scan));
    }
    assert_eq!(user.post_key_scan(0x11, 0x100, KeyModifiers::default()), Err(Error::InvalidParameter));
    assert_eq!(user.control_key_scan(), 0x9d);
}

#[test]
fn keyboard_repeats_keep_scan_and_source_boundaries_in_a_full_queue() {
    use dcpu32_win_user::{KeyModifiers, MAX_DEVICE_MESSAGE_QUEUE};
    let (mut user, window) = setup();
    user.set_focus(Some(window)).unwrap();
    let key = 0x41;
    let filter = MessageFilter { window: Some(window), range: Some((WM_KEYDOWN, WM_KEYDOWN)) };
    user.post_message(Message::window(window, WM_KEYDOWN, key, 0x001e_0001)).unwrap();
    for scan in [0x1e, 0x2e, 0x2e] {
        user.post_key_scan(key, scan, KeyModifiers::default()).unwrap();
    }
    for expected in [0x001e_0001, 0x001e_0001, 0x402e_0002] {
        assert_eq!(user.peek_message(filter, true).unwrap().lparam, expected);
    }
    for _ in 1..MAX_DEVICE_MESSAGE_QUEUE {
        user.post_character('a').unwrap();
    }
    user.post_key_scan(key, 0x1e, KeyModifiers::default()).unwrap();
    user.post_message(Message::application(WM_USER, 0, 0)).unwrap();
    user.post_key_scan(key, 0x1e, KeyModifiers::default()).unwrap();
    assert_eq!(user.post_key_scan(key, 0x2e, KeyModifiers::default()), Err(Error::Capacity));
    assert_eq!(user.peek_message(filter, true).unwrap().lparam, 0x401e_0002);
}

#[test]
fn system_key_normalization_uses_only_the_alt_context_bit() {
    use dcpu32_win_user::normalize_system_key_message;

    for id in 0x103..=0x108 {
        let ordinary = if (0x104..=0x107).contains(&id) { id - 4 } else { id };
        assert_eq!(normalize_system_key_message(id, !(1 << 29)), ordinary);
        assert_eq!(normalize_system_key_message(id, 1 << 29), id);
    }
    assert_eq!(normalize_system_key_message(0x1_0104, 0), 0x1_0104);
}

#[test]
fn keyboard_hook_can_consume_a_transition_before_focus_and_state_update() {
    use dcpu32_win_user::{KeyModifiers, WH_KEYBOARD};
    let (mut user, window) = setup();
    user.set_focus(None).unwrap();
    user.set_windows_hook(WH_KEYBOARD, Some(|user, sample, _| {
        assert_eq!(sample.wparam, 65);
        assert!(sample.window.is_none());
        let release = sample.lparam < 0;
        assert_eq!(user.get_key_state(65) < 0, release);
        assert_eq!((sample.lparam as u32 >> 16) & 127, 30);
        assert_eq!((sample.lparam as u32 >> 30) & 1, u32::from(release));
        sample.wparam = 66;
        !release
    })).unwrap();
    user.post_key_scan(65, 30, KeyModifiers::default()).unwrap();
    assert!(user.get_key_state(65) < 0);
    user.set_focus(Some(window)).unwrap();
    user.post_key_scan(65, 158, KeyModifiers::default()).unwrap();
    let filter = MessageFilter { window: Some(window), range: Some((WM_KEYDOWN, WM_KEYUP)) };
    let release = user.peek_message(filter, true).unwrap();
    assert_eq!((release.id, release.wparam), (WM_KEYUP, 65));
    assert!(user.get_key_state(65) >= 0);
    user.post_key_scan(65, 30, KeyModifiers::default()).unwrap();
    assert!(user.peek_message(filter, true).is_none());
}

#[test]
fn journal_receives_consumed_keys_and_mouse_samples_before_window_delivery() {
    use dcpu32_win_user::{WH_JOURNALRECORD, WH_KEYBOARD};
    let (mut user, window) = setup();
    user.set_focus(Some(window)).unwrap();
    user.advance_time(47).unwrap();
    user.set_windows_hook(WH_KEYBOARD, Some(|_, _, _| true)).unwrap();
    user.set_windows_hook(WH_JOURNALRECORD, Some(|user, sample, _| {
        assert_eq!(sample.time, 47);
        assert!(sample.window.is_none());
        if sample.id == WM_KEYDOWN {
            assert_eq!(sample.wparam, 65);
            assert!(user.get_key_state(65) >= 0);
        } else {
            assert_eq!(sample.id, WM_MOUSEMOVE);
            assert_eq!(sample.screen_point, Point::new(8, 10));
        }
        user.post_message(Message::application(WM_USER, sample.id, 0)).unwrap();
        true
    })).unwrap();
    user.post_key(65, true).unwrap();
    user.post_mouse(WM_MOUSEMOVE, Point::new(8, 10), 0).unwrap();
    let reports = MessageFilter { window: None, range: Some((WM_USER, WM_USER)) };
    for id in [WM_KEYDOWN, WM_MOUSEMOVE] {
        assert_eq!(user.peek_message(reports, true).unwrap().wparam, id);
    }
    let mouse = MessageFilter { window: Some(window), range: Some((WM_MOUSEMOVE, WM_MOUSEMOVE)) };
    assert!(user.peek_message(mouse, true).is_some());
}
