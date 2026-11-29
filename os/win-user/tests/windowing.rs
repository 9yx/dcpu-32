use dcpu32_gdi::{ColorRef, Gdi, Rop3};
use dcpu32_win_user::*;

fn window(
    user: &mut User,
    class: ClassHandle,
    parent: Option<WindowHandle>,
    rect: Rect,
) -> WindowHandle {
    user.create_window(WindowSpec {
        class,
        parent,
        rect,
        title: b"Test",
        visible: true,
    })
    .unwrap()
}

fn class(user: &mut User) -> ClassHandle {
    user.register_class(
        b"Example",
        Class {
            procedure: |user, message| match message.id {
                WM_USER => user
                    .set_window_data(message.window.unwrap(), message.wparam)
                    .unwrap() as i32,
                _ => user.def_window_proc(message),
            },
        },
    )
    .unwrap()
}

#[test]
fn queued_and_synchronous_dispatch_keep_their_order_and_destruction_drops_old_messages() {
    let mut user = User::new(100, 100);
    let class = class(&mut user);
    assert_eq!(user.find_class(b"EXAMPLE"), Some(class));
    let parent = window(&mut user, class, None, Rect::new(0, 0, 60, 80));
    let child = window(&mut user, class, Some(parent), Rect::new(4, 5, 40, 50));
    assert_eq!(user.get_parent(child), Ok(Some(parent)));
    assert_eq!(user.get_class_name(child), Ok(&b"Example"[..]));
    user.post_message(Message::window(parent, WM_USER, 10, 0))
        .unwrap();
    user.post_message(Message::window(child, WM_USER, 20, 0))
        .unwrap();
    assert_eq!(user.send_message(child, WM_USER, 30, 0), Ok(0));

    let filter = MessageFilter {
        window: Some(parent),
        range: Some((WM_USER, WM_USER)),
    };
    let first = user.peek_message(filter, false).unwrap();
    assert_eq!(first.window, Some(parent));
    assert_eq!(user.peek_message(filter, true), Some(first));
    assert_eq!(user.dispatch_message(first), Ok(0));
    let second = user.peek_message(filter, true).unwrap();
    assert_eq!(second.window, Some(child));
    assert_eq!(user.dispatch_message(second), Ok(30));
    assert_eq!(user.window_data(child), Ok(20));

    user.post_message(Message::window(child, WM_USER, 40, 0))
        .unwrap();
    user.set_timer(child, 1, 10).unwrap();
    user.set_focus(Some(child)).unwrap();
    user.set_capture(child).unwrap();
    user.destroy_window(parent).unwrap();
    assert!(!user.is_window(child));
    assert_eq!(user.get_focus(), None);
    assert_eq!(user.get_capture(), None);
    user.advance_time(10).unwrap();
    assert_eq!(user.peek_message(filter, true), None);
    user.post_quit_message(-7);
    let quit = user.peek_message(filter, true).unwrap();
    assert_eq!((quit.id, quit.wparam as i32), (WM_QUIT, -7));
    assert_eq!(
        user.send_message(child, WM_USER, 0, 0),
        Err(Error::InvalidWindow)
    );
}

#[test]
fn input_coordinates_focus_and_timer_wraparound_remain_32_bit() {
    let mut user = User::new(160_000, 160_000);
    let class = class(&mut user);
    let window = window(
        &mut user,
        class,
        None,
        Rect::new(50_000, 60_000, 120_000, 140_000),
    );
    user.set_focus(Some(window)).unwrap();
    user.post_key(4, true).unwrap();
    let filter = MessageFilter {
        window: Some(window),
        range: Some((WM_KEYDOWN, WM_CHAR)),
    };
    let original = user.peek_message(filter, true).unwrap();
    assert!(user
        .translate_message(&original, |key, _| (key == 4).then_some('Ω'))
        .unwrap());
    assert_eq!(original.id, WM_KEYDOWN);
    let translated = user.peek_message(filter, true).unwrap();
    assert_eq!((translated.id, translated.wparam), (WM_CHAR, 'Ω' as u32));
    user.post_mouse(WM_MOUSEMOVE, Point::new(110_000, 125_000), 0)
        .unwrap();
    let mouse = user.peek_message(MessageFilter::default(), true).unwrap();
    assert_eq!(mouse.window, Some(window));
    assert_eq!(mouse.screen_point, Point::new(110_000, 125_000));
    assert_eq!(mouse.client_point, Point::new(60_000, 65_000));

    user.advance_time(0x7fff_ffff).unwrap();
    user.advance_time(0xffff_fffe).unwrap();
    user.set_timer(window, 9, 5).unwrap();
    let timer_filter = MessageFilter {
        window: Some(window),
        range: Some((WM_TIMER, WM_TIMER)),
    };
    user.advance_time(2).unwrap();
    assert_eq!(user.peek_message(timer_filter, true), None);
    user.advance_time(43).unwrap();
    assert_eq!(user.peek_message(timer_filter, true).unwrap().wparam, 9);
    assert_eq!(user.peek_message(timer_filter, true), None);
    user.advance_time(48).unwrap();
    assert_eq!(user.peek_message(timer_filter, false).unwrap().time, 48);
    assert!(user.kill_timer(window, 9).unwrap());
    assert_eq!(user.peek_message(timer_filter, true), None);
}

#[test]
fn invalidated_region_clips_drawing_and_closing_a_window_exposes_its_sibling() {
    let mut user = User::new(12, 8);
    let class = class(&mut user);
    let back = window(&mut user, class, None, Rect::new(1, 1, 9, 7));
    let front = window(&mut user, class, None, Rect::new(5, 2, 11, 6));
    let child = window(&mut user, class, Some(back), Rect::new(1, 2, 5, 4));
    assert_eq!(user.window_from_point(Point::new(5, 3)), Some(front));
    assert_eq!(user.window_from_point(Point::new(3, 3)), Some(child));
    assert_eq!(
        user.client_to_screen(child, Point::new(2, 1)),
        Ok(Point::new(4, 4))
    );
    assert!(!user
        .visible_region(child)
        .unwrap()
        .contains(Point::new(5, 4)));

    let mut pixels = [0; 12 * 8];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(12, 8, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let first = Rect::new(0, 0, 1, 2);
    let second = Rect::new(2, 0, 3, 2);
    user.validate_rect(back, None).unwrap();
    user.invalidate_rect(back, Some(first), true).unwrap();
    user.invalidate_rect(back, Some(second), false).unwrap();
    user.validate_rect(back, Some(Rect::new(0, 0, 1, 1)))
        .unwrap();

    let filter = MessageFilter {
        window: Some(back),
        range: Some((WM_PAINT, WM_PAINT)),
    };
    assert_eq!(user.peek_message(filter, true).unwrap().window, Some(back));
    let now_dirty = user.get_update_rect(back).unwrap();
    assert!(user
        .paint(back, &mut gdi, dc, |_, _, _| Err(
            dcpu32_gdi::Error::Capacity
        ))
        .is_err());
    assert_eq!(user.get_update_rect(back).unwrap(), now_dirty);
    let bounds = user.get_client_rect(back).unwrap();
    user.paint(back, &mut gdi, dc, |gdi, dc, paint| {
        assert!(paint.erase_background);
        assert_eq!(paint.rect, Rect::new(0, 0, 3, 2));
        gdi.pat_blt(dc, bounds, Rop3::WHITENESS)
    })
    .unwrap();

    assert_eq!(user.get_update_rect(back), Ok(None));
    assert_eq!(gdi.dc_origin(dc), Ok(Point::new(0, 0)));
    assert_eq!(gdi.get_pixel(dc, Point::new(1, 1)), Ok(ColorRef::BLACK));
    assert_eq!(gdi.get_pixel(dc, Point::new(1, 2)), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(dc, Point::new(2, 1)), Ok(ColorRef::BLACK));
    assert_eq!(gdi.get_pixel(dc, Point::new(3, 1)), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(dc, Point::new(7, 3)), Ok(ColorRef::BLACK));
    user.destroy_window(front).unwrap();
    assert_eq!(user.peek_message(filter, true).unwrap().window, Some(back));
    user.paint(back, &mut gdi, dc, |gdi, dc, _| {
        gdi.pat_blt(dc, bounds, Rop3::WHITENESS)
    })
    .unwrap();
    assert_eq!(gdi.get_pixel(dc, Point::new(7, 3)), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(dc, Point::new(5, 4)), Ok(ColorRef::BLACK));
}
