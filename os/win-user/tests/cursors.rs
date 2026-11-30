use dcpu32_win_user::{
    resources::{ResourceId, Resources},
    Class, Error, KeyModifiers, MessageFilter, Point, Rect, User, WindowSpec, GCW_HCURSOR,
    MK_LBUTTON, MK_RBUTTON, SM_CXCURSOR, SM_CYCURSOR, WM_MOUSEMOVE, WM_RBUTTONDOWN,
};

const MODULE: &[u8; 222] = include_bytes!("fixtures/cursor-resource.ne");
const POINTER: ResourceId<'_> = ResourceId::Name(b"pointer");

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
    let class = user.register_class(b"Custom", definition).unwrap();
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
    assert_eq!(user.get_class_word(owner, GCW_HCURSOR), Ok(0));
    assert_eq!(user.set_class_cursor(class, Some(application)), Ok(None));
    assert_eq!(
        user.get_class_word(sibling, GCW_HCURSOR),
        Ok(application.raw())
    );
    let cursor_x = |user: &User| user.cursor_overlay().unwrap().bounds().left;
    let motion =
        |user: &mut User, x, y| user.post_mouse(WM_MOUSEMOVE, Point::new(x, y), 0).unwrap();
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
    assert_eq!(user.show_cursor(false), -2);
    assert!(user.cursor_overlay().is_none());
    assert_eq!(user.show_cursor(true), -1);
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
