use dcpu32_win_user::{
    resources::{ModuleIdentity, ResourceId, Resources},
    Class, Error, KeyModifiers, MessageFilter, Point, Rect, User, WindowSpec, GCW_HCURSOR,
    MK_LBUTTON, MK_RBUTTON, SM_CXCURSOR, SM_CYCURSOR, WM_MOUSEMOVE, WM_RBUTTONDOWN,
};

const MODULE: &[u8; 222] = include_bytes!("fixtures/cursor-resource.ne");
const POINTER: ResourceId<'_> = ResourceId::Name(b"pointer");

#[test]
fn cursor_handles_are_shared_by_module_and_resource_entry() {
    let mut module = *MODULE;
    // Both numeric entries refer to the same cursor payload.
    module[0x66] = 0x64;
    module.copy_within(0x8a..0x96, 0x96);
    module[0x84] = 2;
    module[0x90..0x92].copy_from_slice(&0x8001u16.to_le_bytes());
    module[0x9c..0x9e].copy_from_slice(&0x8002u16.to_le_bytes());
    module[0xa2..0xa4].fill(0);

    let mut user = User::new(80, 60);
    let mut load = |bytes, device, inode, id| {
        let resources = Resources::parse(bytes)
            .unwrap()
            .with_module_identity(ModuleIdentity { device, inode });
        user.load_cursor(Some(&resources), None, ResourceId::Number(id))
            .unwrap()
            .unwrap()
    };
    let cursor = load(&module, 1, 2, 1);
    let reopened = module;
    assert_eq!(cursor, load(&reopened, 1, 2, 1));
    assert_ne!(cursor, load(&module, 1, 2, 2));
    assert_ne!(cursor, load(&module, 1, 3, 1));
    assert_ne!(cursor, load(&module, 2, 2, 1));
}

#[test]
fn posted_pointer_parameters_and_queue_position_are_independent() {
    use dcpu32_win_user::{Message, WM_NCMOUSEMOVE};

    let mut user = User::new(100, 80);
    let class = user.register_class(b"Posted pointer", Class { procedure: User::def_window_proc }).unwrap();
    let window = user.create_window(WindowSpec {
        class, parent: None, rect: Rect::new(20, 15, 70, 55), title: b"", visible: true,
    }).unwrap();
    let pack = |x: i16, y: i16| (i32::from(y) << 16) | i32::from(x as u16);
    let cursor = Point::new(40, 35);
    user.set_cursor_pos(cursor).unwrap();
    let motion = MessageFilter::from_oem_bounds(Some(window), WM_MOUSEMOVE, WM_MOUSEMOVE);
    let _ = user.peek_message_checked(motion, true).unwrap();
    user.post_message(Message::window(window, WM_MOUSEMOVE, 0x0d, pack(-3, 5))).unwrap();
    user.post_message(Message::window(window, WM_NCMOUSEMOVE, 2, pack(11, -7))).unwrap();
    user.move_window(window, Rect::new(30, 20, 80, 65)).unwrap();
    user.set_cursor_pos(Point::new(55, 55)).unwrap();

    let client = user.peek_message_checked(MessageFilter::from_oem_bounds(Some(window), WM_MOUSEMOVE, WM_MOUSEMOVE), true)
        .unwrap().unwrap();
    assert_eq!(client.lparam, pack(-3, 5));
    assert_eq!(client.client_point, Point::new(-3, 5));
    assert_eq!(Ok(client.screen_point), user.client_to_screen(window, client.client_point));
    assert!(client.modifiers.shift && client.modifiers.control);
    assert_eq!(user.get_message_pos(), cursor);

    let nonclient = user.peek_message_checked(MessageFilter::from_oem_bounds(Some(window), WM_NCMOUSEMOVE, WM_NCMOUSEMOVE), true)
        .unwrap().unwrap();
    assert_eq!(nonclient.screen_point, Point::new(11, -7));
    assert_eq!(Ok(nonclient.client_point), user.screen_to_client(window, nonclient.screen_point));
    assert_eq!(user.get_message_pos(), cursor);
    assert_eq!(user.get_cursor_pos(), Point::new(55, 55));
}

#[test]
fn adjacent_device_motion_replaces_only_the_pending_motion_record() {
    use dcpu32_win_user::{Message, MAX_DEVICE_MESSAGE_QUEUE, WM_RBUTTONUP, WM_USER};

    let mut user = User::new(100, 60);
    let class = user.register_class(b"Motion", Class { procedure: User::def_window_proc }).unwrap();
    let create = |user: &mut User, rect| user.create_window(WindowSpec {
        class, parent: None, rect, title: b"", visible: true,
    }).unwrap();
    let left = create(&mut user, Rect::new(0, 0, 45, 50));
    let right = create(&mut user, Rect::new(50, 0, 95, 50));
    let motion = MessageFilter { window: None, range: Some((WM_MOUSEMOVE, WM_MOUSEMOVE)) };
    user.set_message_queue_capacity(1).unwrap();
    user.advance_time(10).unwrap();
    user.post_mouse(WM_MOUSEMOVE, Point::new(10, 20), 0).unwrap();
    user.advance_time(11).unwrap();
    user.post_mouse(WM_MOUSEMOVE, Point::new(60, 21), 0).unwrap();
    assert_eq!(user.available_message_slots(), 1);
    let latest = user.peek_message(motion, true).unwrap();
    assert_eq!((latest.window, latest.screen_point, latest.client_point, latest.time),
               (Some(right), Point::new(60, 21), Point::new(10, 21), 11));
    assert!(user.peek_message(motion, true).is_none());

    user.set_message_queue_capacity(4).unwrap();
    user.post_message(Message::window(left, WM_MOUSEMOVE, 0x1234, 0)).unwrap();
    user.post_mouse(WM_MOUSEMOVE, Point::new(10, 20), 0).unwrap();
    user.post_mouse(WM_RBUTTONDOWN, Point::new(10, 20), MK_RBUTTON).unwrap();
    user.post_mouse(WM_MOUSEMOVE, Point::new(14, 20), MK_RBUTTON).unwrap();
    let pointer = MessageFilter {
        window: None, range: Some((WM_MOUSEMOVE, WM_RBUTTONDOWN)),
    };
    assert_eq!(user.peek_message(pointer, true).unwrap().wparam, 0x1234);
    assert_eq!(user.peek_message(pointer, true).unwrap().screen_point, Point::new(10, 20));
    assert_eq!(user.peek_message(pointer, true).unwrap().id, WM_RBUTTONDOWN);
    assert_eq!(user.peek_message(pointer, true).unwrap().screen_point, Point::new(14, 20));
    assert!(user.peek_message(pointer, true).is_none());

    user.set_message_queue_capacity(2).unwrap();
    for marker in [1, 2] {
        user.post_message(Message::application(WM_USER, marker, 0)).unwrap();
    }
    for _ in 0..MAX_DEVICE_MESSAGE_QUEUE {
        user.post_mouse(WM_RBUTTONUP, Point::new(10, 20), 0).unwrap();
    }
    user.post_mouse(WM_MOUSEMOVE, Point::new(10, 20), 0).unwrap();
    user.advance_time(12).unwrap();
    user.post_mouse(WM_MOUSEMOVE, Point::new(61, 22), 0).unwrap();
    assert!(user.peek_message(motion, false).is_none());
    let input = MessageFilter { window: None, range: Some((WM_MOUSEMOVE, WM_USER)) };
    for marker in [1, 2] {
        let posted = user.peek_message(input, true).unwrap();
        assert_eq!((posted.id, posted.wparam), (WM_USER, marker));
    }
    assert!(user.peek_message(motion, false).is_none());
    let release = MessageFilter { window: None, range: Some((WM_RBUTTONUP, WM_RBUTTONUP)) };
    assert_eq!(user.peek_message(release, true).unwrap().id, WM_RBUTTONUP);
    let deferred = user.peek_message(motion, true).unwrap();
    assert_eq!((deferred.window, deferred.screen_point, deferred.client_point, deferred.time),
               (Some(right), Point::new(61, 22), Point::new(11, 22), 12));
    assert!(user.peek_message(motion, true).is_none());
}

#[test]
fn a_motion_peeked_without_removal_remains_ahead_of_new_motion() {
    let mut user = User::new(100, 60);
    let class = user.register_class(b"Motion", Class { procedure: User::def_window_proc }).unwrap();
    let window = user.create_window(WindowSpec {
        class, parent: None, rect: Rect::new(0, 0, 90, 50), title: b"", visible: true,
    }).unwrap();
    let point = |x| Point::new(x, 20);
    let motion = MessageFilter::from_oem_bounds(Some(window), WM_MOUSEMOVE, WM_MOUSEMOVE);
    let button = MessageFilter::from_oem_bounds(Some(window), WM_RBUTTONDOWN, WM_RBUTTONDOWN);
    user.post_mouse(WM_MOUSEMOVE, point(10), 0).unwrap();
    assert_eq!(user.wait_message::<Error>(|_| unreachable!()), Ok(true));
    assert!(user.peek_message_checked(button, false).unwrap().is_none());
    user.post_mouse(WM_MOUSEMOVE, point(20), 0).unwrap();
    assert_eq!(user.peek_message_checked(motion, false).unwrap().unwrap().screen_point, point(20));
    user.post_mouse(WM_MOUSEMOVE, point(30), 0).unwrap();
    for x in [20, 30] {
        assert_eq!(user.peek_message_checked(motion, true).unwrap().unwrap().screen_point, point(x));
    }
    assert!(user.peek_message_checked(motion, true).unwrap().is_none());
}

#[test]
fn untargeted_session_motion_is_hit_tested_after_the_raw_message_filter() {
    use dcpu32_win_user::{HTCLIENT, WM_NCHITTEST};
    thread_local! {
        static HITS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }

    let mut user = User::new(100, 60);
    let class = user.register_class(b"Motion", Class { procedure: |user, message| {
        if message.id == WM_NCHITTEST {
            HITS.set(HITS.get() + 1);
            return HTCLIENT;
        }
        user.def_window_proc(message)
    }}).unwrap();
    let mut create = |visible| user.create_window(WindowSpec {
        class, parent: None, rect: Rect::new(0, 0, 90, 50), title: b"", visible,
    }).unwrap();
    let back = create(true);
    let front = create(false);
    let point = Point::new(30, 20);
    user.receive_session_pointer_at(WM_MOUSEMOVE, point, 0, 19_000).unwrap();
    assert_eq!(user.get_cursor_pos(), point);
    assert_eq!(user.wait_message::<Error>(|_| unreachable!()), Ok(true));
    assert_eq!(HITS.get(), 0);
    let unmatched = MessageFilter::from_oem_bounds(None, WM_RBUTTONDOWN, WM_RBUTTONDOWN);
    assert!(user.peek_message_checked(unmatched, true).unwrap().is_none());
    assert_eq!(HITS.get(), 0);

    user.show_window(front, true).unwrap();
    user.bring_window_to_top(front).unwrap();
    let motion = MessageFilter::from_oem_bounds(None, WM_MOUSEMOVE, WM_MOUSEMOVE);
    let sample = user.peek_message_checked(motion, true).unwrap().unwrap();
    assert_eq!((sample.window, sample.screen_point, sample.time), (Some(front), point, 19));
    assert_ne!(sample.window, Some(back));
    assert_eq!(HITS.get(), 1);
}

#[test]
fn oem_motion_retry_consumes_the_flag_only_for_a_matching_range_when_full() {
    use dcpu32_win_user::{MAX_DEVICE_MESSAGE_QUEUE, WM_RBUTTONUP};

    thread_local! {
        static BEEPS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }
    let mut user = User::new(100, 60).with_message_beep(|kind| {
        assert_eq!(kind, 1);
        BEEPS.set(BEEPS.get() + 1);
    });
    let class = user.register_class(b"Motion", Class { procedure: User::def_window_proc }).unwrap();
    let window = user.create_window(WindowSpec {
        class, parent: None, rect: Rect::new(0, 0, 90, 50), title: b"", visible: true,
    }).unwrap();
    let origin = Point::new(10, 20);
    let point = Point::new(30, 20);
    let motion = MessageFilter::from_oem_bounds(Some(window), WM_MOUSEMOVE, WM_MOUSEMOVE);
    let down = MessageFilter::from_oem_bounds(Some(window), WM_RBUTTONDOWN, WM_RBUTTONDOWN);
    let up = MessageFilter::from_oem_bounds(Some(window), WM_RBUTTONUP, WM_RBUTTONUP);
    for _ in 0..MAX_DEVICE_MESSAGE_QUEUE {
        user.post_mouse(WM_RBUTTONUP, origin, 0).unwrap();
    }

    user.post_mouse(WM_MOUSEMOVE, point, 0).unwrap();
    assert!(user.peek_message_checked(down, false).unwrap().is_none());
    assert_eq!(user.peek_message_checked(up, true).unwrap().unwrap().id, WM_RBUTTONUP);
    assert_eq!(user.peek_message_checked(motion, true).unwrap().unwrap().screen_point, point);
    assert_eq!(BEEPS.get(), 0);

    user.post_mouse(WM_RBUTTONUP, origin, 0).unwrap();
    user.post_mouse(WM_MOUSEMOVE, point, 0).unwrap();
    assert!(user.peek_message_checked(motion, false).unwrap().is_none());
    assert!(user.peek_message_checked(motion, false).unwrap().is_none());
    assert_eq!(BEEPS.get(), 1);
    assert_eq!(user.peek_message_checked(up, true).unwrap().unwrap().id, WM_RBUTTONUP);
    assert!(user.peek_message_checked(motion, true).unwrap().is_none());
}

#[test]
fn fallback_is_retained_until_the_selected_handle_changes() {
    let resources = Resources::parse(MODULE).unwrap();
    let mut other_module = *MODULE;
    other_module[0xc2] = 5;
    let other_resources = Resources::parse(&other_module).unwrap();
    let unavailable = {
        let mut other = User::new(80, 60);
        other.load_cursor(None, Some(&resources), POINTER).unwrap();
        other.load_cursor(None, Some(&other_resources), POINTER).unwrap()
    };

    let mut user = User::new(80, 60);
    let fallback = user.load_cursor(None, Some(&resources), POINTER).unwrap();
    assert_ne!(unavailable, fallback);
    user.set_default_cursor(fallback).unwrap();
    user.set_mouse_present(true);
    assert_eq!(user.set_cursor(unavailable), Ok(None));
    let bounds = user.cursor_overlay().unwrap().bounds();
    assert_eq!(user.set_cursor_with_fallback(unavailable, None), unavailable);
    assert_eq!(user.cursor_overlay().unwrap().bounds(), bounds);
    assert_eq!(user.set_cursor(None), Ok(unavailable));
    assert!(user.cursor_overlay().is_none());
}

#[test]
fn client_selects_the_class_cursor_and_capture_preserves_the_selected_shape() {
    let mut user = User::new(120, 80);
    let driver_resources = Resources::parse(MODULE).unwrap();
    let mut modified = *MODULE;
    modified[0xc2] = 5;
    let application_resources = Resources::parse(&modified).unwrap();
    let driver = user
        .load_cursor(None, Some(&driver_resources), POINTER)
        .unwrap()
        .unwrap();
    let application = user
        .load_cursor(Some(&application_resources), None, POINTER)
        .unwrap()
        .unwrap();
    assert_ne!(driver, application);
    user.set_default_cursor(Some(driver)).unwrap();
    user.set_mouse_present(true);
    let definition = Class {
        procedure: User::def_window_proc,
    };
    let class = user.register_class_fields(
        dcpu32_win_user::ClassSelector::Name(b"Custom"),
        definition,
        dcpu32_win_user::ClassRegistration { cursor: Some(driver), ..Default::default() },
    ).unwrap();
    let other_class = user.register_class(b"Manual", definition).unwrap();
    let mut add_window = |class, rect| {
        user.create_window(WindowSpec {
            class,
            parent: None,
            rect,
            title: b"",
            visible: true,
        })
        .unwrap()
    };
    let owner = add_window(class, Rect::new(10, 10, 50, 60));
    let sibling = add_window(class, Rect::new(55, 10, 80, 60));
    let other = add_window(other_class, Rect::new(85, 10, 115, 60));
    let menu = user.create_menu().unwrap();
    user.set_menu(owner, Some(menu)).unwrap();

    assert_eq!(
        user.set_class_word(owner, GCW_HCURSOR, u32::MAX),
        Err(Error::InvalidResource)
    );
    assert_eq!(user.get_class_word(owner, GCW_HCURSOR), Ok(driver.raw()));
    let cursor_x = |user: &User| user.cursor_overlay().unwrap().bounds().left;
    let motion =
        |user: &mut User, x, y| user.post_mouse(WM_MOUSEMOVE, Point::new(x, y), 0).unwrap();
    motion(&mut user, 15, 40);
    assert_eq!(cursor_x(&user), 13);
    assert_eq!(user.set_class_cursor(class, Some(application)), Ok(Some(driver)));
    assert_eq!(
        user.get_class_word(sibling, GCW_HCURSOR),
        Ok(application.raw())
    );
    motion(&mut user, 16, 40);
    assert_eq!(cursor_x(&user), 11);
    user.set_cursor(Some(driver)).unwrap();
    assert_eq!(cursor_x(&user), 14);
    motion(&mut user, 17, 40);
    assert_eq!(cursor_x(&user), 12);

    user.set_capture(owner).unwrap();
    motion(&mut user, 150, 0);
    assert_eq!(cursor_x(&user), 145);
    user.set_cursor(Some(driver)).unwrap();
    motion(&mut user, 18, 40);
    assert_eq!(cursor_x(&user), 16);
    user.release_capture();
    motion(&mut user, 18, 40);
    assert_eq!(cursor_x(&user), 13);

    motion(&mut user, 90, 40);
    assert_eq!(user.window_from_point(Point::new(90, 40)), Some(other));
    assert_eq!(cursor_x(&user), 85);
    motion(&mut user, 15, 11);
    assert_eq!(cursor_x(&user), 13);
    motion(&mut user, 65, 30);
    assert_eq!(cursor_x(&user), 60);
    motion(&mut user, 5, 5);
    assert_eq!(cursor_x(&user), 3);

    assert_eq!(
        user.set_class_word(sibling, GCW_HCURSOR, 0),
        Ok(application.raw())
    );
    assert_eq!(user.get_class_word(owner, GCW_HCURSOR), Ok(0));
    assert_eq!(
        user.set_class_word(owner, GCW_HCURSOR, application.raw()),
        Ok(0)
    );
    user.set_cursor_pos(Point::new(65, 32)).unwrap();
    assert_eq!(cursor_x(&user), 60);
    user.enable_window(sibling, false).unwrap();
    motion(&mut user, 65, 32);
    assert_eq!(cursor_x(&user), 63);
}

#[test]
fn cursor_masks_follow_the_hotspot_and_reference_count() {
    let mut user = User::new(80, 60);
    let resources = Resources::parse(MODULE).unwrap();
    let pointer = user
        .load_cursor(None, Some(&resources), POINTER)
        .unwrap()
        .unwrap();
    assert_eq!(
        user.load_cursor(Some(&resources), None, POINTER),
        Ok(Some(pointer))
    );
    assert_eq!(user.set_cursor(Some(pointer)), Ok(None));
    assert_eq!(user.set_cursor(Some(pointer)), Ok(Some(pointer)));
    assert_eq!(user.get_system_metrics(SM_CXCURSOR), 32);
    assert_eq!(user.get_system_metrics(SM_CYCURSOR), 32);
    assert!(user.cursor_overlay().is_none());
    user.set_mouse_present(true);
    user.set_cursor_pos(Point::new(12, 11)).unwrap();
    let overlay = user.cursor_overlay().unwrap();
    assert_eq!(overlay.bounds(), Rect::new(10, 10, 18, 14));
    for (x, (dark, light)) in [(false, true), (true, false), (false, false), (true, true)]
        .into_iter()
        .enumerate()
    {
        let at = Point::new(10 + x as i32, 10);
        assert_eq!(overlay.composite_bit(at, false), dark);
        assert_eq!(overlay.composite_bit(at, true), light);
    }
    assert!(overlay.composite_bit(Point::new(i32::MIN, i32::MAX), true));
    assert_eq!(user.show_cursor(false), -1);
    assert_eq!(user.decrement_cursor_count(), -2);
    assert!(user.cursor_overlay().is_none());
    assert_eq!(user.increment_cursor_count(), -1);
    assert!(user.cursor_overlay().is_none());
    assert_eq!(user.show_cursor(true), 0);
    assert!(user.cursor_overlay().is_some());
    assert_eq!(user.set_cursor(None), Ok(Some(pointer)));
    assert!(user.cursor_overlay().is_none());
    user.set_cursor(Some(pointer)).unwrap();
    user.set_mouse_present(false);
    assert!(user.cursor_overlay().is_none());
}

#[test]
fn clip_and_warp_route_the_clamped_coordinates_and_preserve_button_state() {
    let mut user = User::new(100, 100);
    let class = user
        .register_class(
            b"Pointer",
            Class {
                procedure: User::def_window_proc,
            },
        )
        .unwrap();
    let window = user
        .create_window(WindowSpec {
            class,
            parent: None,
            rect: Rect::new(5, 5, 50, 50),
            title: b"",
            visible: true,
        })
        .unwrap();
    let selection = MessageFilter {
        window: Some(window),
        range: Some((WM_MOUSEMOVE, WM_RBUTTONDOWN)),
    };
    user.clip_cursor(Some(Rect::new(12, 12, 29, 29))).unwrap();
    assert_eq!(user.get_cursor_pos(), Point::new(12, 12));
    assert_eq!(
        user.clip_cursor(Some(Rect::new(200, 10, 220, 30))),
        Err(Error::InvalidParameter)
    );
    user.swap_mouse_button(true);
    let modifiers = KeyModifiers {
        shift: true,
        control: false,
    };
    user.post_mouse_with_modifiers(
        dcpu32_win_user::WM_LBUTTONDOWN,
        Point::new(i32::MIN, i32::MAX),
        MK_LBUTTON,
        modifiers,
    )
    .unwrap();
    let down = user.peek_message(selection, true).unwrap();
    assert_eq!(
        (down.id, down.wparam, down.screen_point),
        (WM_RBUTTONDOWN, MK_RBUTTON, Point::new(12, 28))
    );
    user.set_cursor_pos(Point::new(1000, -1000)).unwrap();
    assert_eq!(user.get_cursor_pos(), Point::new(28, 12));
    assert_eq!(user.get_message_pos(), Point::new(12, 28));
    let move_message = user.peek_message(selection, true).unwrap();
    assert_eq!(
        (move_message.id, move_message.wparam, move_message.modifiers),
        (WM_MOUSEMOVE, MK_RBUTTON, modifiers)
    );
    assert_eq!(move_message.client_point, Point::new(23, 7));
    user.set_cursor_pos(Point::new(28, 12)).unwrap();
    assert!(user.peek_message(selection, true).is_none());
    user.clip_cursor(None).unwrap();
    user.set_cursor_pos(Point::new(i32::MAX, i32::MIN)).unwrap();
    assert_eq!(user.get_cursor_pos(), Point::new(99, 0));
}

#[test]
fn rejects_a_hotspot_outside_the_cursor_and_truncated_masks() {
    let mut user = User::new(80, 60);
    for (offset, value) in [(0xc2, 8), (0xc4, 4), (0x8c, 29), (0xc0, 1)] {
        let mut contents = *MODULE;
        contents[offset] = value;
        let resources = Resources::parse(&contents).unwrap();
        assert_eq!(
            user.load_cursor(Some(&resources), None, POINTER),
            Err(Error::InvalidResource)
        );
    }
}

#[test]
fn relative_motion_retains_oem_counts_and_checks_x_before_y() {
    let mut user = User::new(100, 100);
    user.set_cursor_pos(Point::new(30, 30)).unwrap();
    let thresholds = Point::new(3, 4);
    for (delta, expected) in [
        ((1, 0), (30, 30)), ((1, 0), (31, 30)),
        ((3, 5), (32, 35)), // X equals its threshold, so Y cannot accelerate it.
        ((1, 5), (33, 45)), ((-4, -1), (30, 43)),
        ((0, -1), (30, 41)), ((0, 2), (30, 42)),
    ] {
        user.post_relative_mouse(Point::new(delta.0, delta.1), 2, thresholds).unwrap();
        assert_eq!(user.get_cursor_pos(), Point::new(expected.0, expected.1));
    }
    assert_eq!(user.post_relative_mouse(Point::new(3, 1), 0, thresholds), Err(Error::InvalidParameter));
    user.clip_cursor(Some(Rect::new(29, 40, 35, 44))).unwrap();
    user.post_relative_mouse(Point::new(100, 100), 2, thresholds).unwrap();
    assert_eq!(user.get_cursor_pos(), Point::new(34, 43));
}

#[test]
fn absolute_mouse_reports_device_samples_including_repeated_positions() {
    let mut user = User::new(200_000, 180_000);
    user.post_absolute_mouse(0xffff, 0xffff).unwrap();
    assert_eq!(user.get_cursor_pos(), Point::new(199_996, 179_997));
    let class = user.register_class(b"Absolute", Class { procedure: User::def_window_proc }).unwrap();
    let window = user.create_window(WindowSpec {
        class, parent: None, rect: Rect::new(20, 20, 80, 80), title: b"", visible: true,
    }).unwrap();
    user.set_capture(window).unwrap();
    user.clip_cursor(Some(Rect::new(40, 50, 140, 130))).unwrap();
    let moves = MessageFilter { window: Some(window), range: Some((WM_MOUSEMOVE, WM_MOUSEMOVE)) };
    for (x, y, point) in [
        (0, 0, Point::new(0, 0)), (0, 0, Point::new(0, 0)),
        (0x8000, 0x4000, Point::new(50, 20)), (0xffff, 0xffff, Point::new(99, 79)),
    ] {
        user.post_absolute_mouse(x, y).unwrap();
        assert_eq!(user.get_cursor_pos(), point);
        assert_eq!(user.peek_message(moves, true).unwrap().screen_point, point);
    }
    assert_eq!(user.post_absolute_mouse(0, 0x10000), Err(Error::InvalidParameter));
    assert_eq!(user.get_cursor_pos(), Point::new(99, 79));
    assert!(user.peek_message(moves, true).is_none());
}

#[test]
fn raw_packets_route_swapped_edges_before_motion_and_consume_edges_under_pressure() {
    use dcpu32_win_user::{MAX_DEVICE_MESSAGE_QUEUE, VK_LBUTTON, VK_RBUTTON,
        WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_RBUTTONUP};
    let mut user = User::new(100, 100);
    let class = user.register_class(b"Packet", Class { procedure: User::def_window_proc }).unwrap();
    let window = user.create_window(WindowSpec {
        class, parent: None, rect: Rect::new(0, 0, 80, 80), title: b"", visible: true,
    }).unwrap();
    user.set_capture(window).unwrap();
    user.swap_mouse_button(true);
    let origin = user.get_cursor_pos();
    let moves = MessageFilter { window: Some(window), range: Some((WM_MOUSEMOVE, WM_MBUTTONUP)) };
    user.post_mouse_driver_packet(0x807f, Point::new(32768, 32768), 3, 0, origin).unwrap();
    for (id, buttons) in [(WM_RBUTTONDOWN, 2), (WM_RBUTTONUP, 0), (WM_LBUTTONDOWN, 1),
                           (WM_LBUTTONUP, 0), (WM_MBUTTONDOWN, 16), (WM_MBUTTONUP, 0), (WM_MOUSEMOVE, 0)] {
        let msg = user.peek_message(moves, true).unwrap();
        assert_eq!((msg.id, msg.wparam), (id, buttons));
        assert_eq!(msg.screen_point, if id == WM_MOUSEMOVE { Point::new(50, 50) } else { origin });
    }
    user.swap_mouse_button(false);
    let transitions = [WM_LBUTTONDOWN, WM_LBUTTONUP, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP];
    for (count, delivered) in [(1, 2), (2, 4), (0, 6)] {
        user.post_mouse_driver_packet(0x7e, origin, count, 0, origin).unwrap();
        for &id in &transitions[..delivered] {
            assert_eq!(user.peek_message(moves, true).unwrap().id, id);
        }
        assert!(user.peek_message(moves, true).is_none());
    }
    assert_eq!(user.post_mouse_driver_packet(0x8003, Point::new(-1, 0), 1, 1, origin), Err(Error::InvalidParameter));
    assert!(user.peek_message(moves, true).is_none());
    for _ in 0..MAX_DEVICE_MESSAGE_QUEUE {
        user.post_mouse(WM_LBUTTONUP, origin, 0).unwrap();
    }
    assert_eq!(user.post_mouse_driver_packet(0x1e, origin, 1, 0, origin), Err(Error::Capacity));
    assert!(user.get_key_state(VK_RBUTTON) >= 0);
    assert!(user.get_key_state(VK_LBUTTON) >= 0);
}
