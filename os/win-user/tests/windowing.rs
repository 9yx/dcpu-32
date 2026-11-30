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
fn system_and_application_timers_keep_separate_namespaces() {
    let mut user = User::new(100, 100);
    let class = class(&mut user);
    let window = window(&mut user, class, None, Rect::new(0, 0, 60, 80));
    const ID: u32 = 0x8765_4321;
    user.set_timer(window, ID, 5).unwrap();
    assert_eq!(
        user.set_system_timer(
            Some(window),
            ID,
            3,
            Some(|user, message| {
                assert_eq!(
                    (message.id, message.wparam, message.time),
                    (WM_SYSTIMER, ID, 23)
                );
                assert_eq!(
                    user.kill_system_timer(message.window, message.wparam),
                    Ok(true)
                );
                19
            }),
        ),
        Ok(ID)
    );
    assert_eq!(user.next_timer_timeout(), Some(3));
    user.advance_time(23).unwrap();
    let filter = |id| MessageFilter {
        window: Some(window),
        range: Some((id, id)),
    };
    let system = user.peek_message(filter(WM_SYSTIMER), false).unwrap();
    assert_eq!(user.peek_message(filter(WM_SYSTIMER), true), Some(system));
    assert_eq!(user.dispatch_message(system), Ok(19));
    assert_eq!(user.peek_message(filter(WM_SYSTIMER), true), None);
    let app = user.peek_message(filter(WM_TIMER), true).unwrap();
    assert_eq!((app.wparam, app.time, app.timer_proc), (ID, 23, None));
    assert_eq!(user.peek_message(filter(WM_TIMER), true), None);
    assert_eq!(user.next_timer_timeout(), Some(2));
    assert_eq!(user.dispatch_message(app), Ok(0));
    assert_eq!(user.kill_timer(window, ID), Ok(true));
    assert_eq!(user.next_timer_timeout(), None);
}

#[test]
fn windowless_timer_carries_its_procedure_after_removal() {
    let mut user = User::new(100, 100);
    let interval = 0x1_0000;
    let id = user
        .set_timer_with_proc(
            None,
            0,
            interval,
            Some(|_, message| {
                assert_eq!(
                    (message.window, message.id, message.time),
                    (None, WM_TIMER, 0x1_0000)
                );
                42
            }),
        )
        .unwrap();
    assert!(id > 0);
    assert_eq!(user.get_timer_resolution(), 1_000);
    assert_eq!(user.next_timer_timeout(), Some(interval));
    assert_eq!(
        user.wait_message(|user| user.advance_time(interval).map(|()| true)),
        Ok(true)
    );
    assert_eq!(
        user.peek_message(
            MessageFilter {
                window: Some(WindowHandle::DESKTOP),
                range: None
            },
            true
        ),
        None
    );
    let message = user.peek_message(MessageFilter::default(), true).unwrap();
    assert_eq!(message.wparam, id);
    assert_eq!(user.kill_timer_for(None, id), Ok(true));
    assert_eq!(user.dispatch_message(message), Ok(42));
}

#[test]
fn application_timer_capacity_leaves_two_system_slots() {
    let mut user = User::new(100, 100);
    for id in 1..=16 {
        assert_eq!(user.set_timer_with_proc(None, 0, 10, None), Ok(id));
    }
    assert_eq!(
        user.set_timer_with_proc(None, 0, 1, None),
        Err(Error::Capacity)
    );
    assert_eq!(user.set_system_timer(None, 0, 0, None), Ok(17));
    assert_eq!(user.set_system_timer(None, 0, 2, None), Ok(18));
    assert_eq!(
        user.set_system_timer(None, 0, 1, None),
        Err(Error::Capacity)
    );
    assert_eq!(user.next_timer_timeout(), Some(1));
    user.advance_time(1).unwrap();
    assert_eq!(user.kill_system_timer(None, 17), Ok(true));
    assert_eq!(user.peek_message(MessageFilter::default(), true), None);
    assert_eq!(
        user.set_timer_with_proc(None, 0, 1, None),
        Err(Error::Capacity)
    );
    assert_eq!(user.set_system_timer(None, 0, 1, None), Ok(17));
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
fn waiting_leaves_the_message_and_previous_read_metadata_intact() {
    let mut user = User::new(100, 100);
    let filter = MessageFilter::default();
    let mut wakeups = 0;
    assert_eq!(user.get_message_time(), 0);
    assert_eq!(user.get_message_pos(), Point::default());
    assert_eq!(
        user.wait_message(|user| {
            wakeups += 1;
            user.advance_time(10 * wakeups)?;
            if wakeups == 2 {
                user.post_mouse(WM_MOUSEMOVE, Point::new(-70_000, 90_000), 0)?;
                user.post_message(Message::application(WM_USER, 1, 0))?;
            }
            Ok::<_, Error>(true)
        }),
        Ok(true)
    );
    assert_eq!(wakeups, 2);
    assert_eq!(user.get_message_time(), 0);
    assert_eq!(user.get_message_pos(), Point::default());
    assert_eq!(user.wait_message::<Error>(|_| unreachable!()), Ok(true));

    user.advance_time(25).unwrap();
    user.post_mouse(WM_MOUSEMOVE, Point::new(90_000, -80_000), 0)
        .unwrap();
    let first = user.peek_message(filter, false).unwrap();
    assert_eq!(user.get_message_time(), 20);
    assert_eq!(user.get_message_pos(), Point::new(-70_000, 90_000));
    assert_eq!(user.get_cursor_pos(), Point::new(90_000, -80_000));
    assert_eq!(user.get_tick_count(), 25);
    assert_eq!(user.wait_message::<Error>(|_| Ok(false)), Ok(false));
    assert_eq!(
        user.wait_message(|user| {
            user.post_message(Message::application(WM_USER, 2, 0))?;
            Ok::<_, Error>(true)
        }),
        Ok(true)
    );
    assert_eq!(user.get_message_pos(), first.screen_point);
    assert_eq!(user.peek_message(filter, true), Some(first));
    assert_eq!(user.peek_message(filter, true).unwrap().wparam, 2);
    assert_eq!(user.wait_message::<Error>(|_| Ok(false)), Ok(false));
    assert_eq!(
        user.wait_message(|_| Err(Error::Capacity)),
        Err(Error::Capacity)
    );
    assert!(user.peek_message(filter, false).is_none());
    assert_eq!(user.get_message_time(), 25);
    assert_eq!(user.get_message_pos(), Point::new(90_000, -80_000));
}

#[test]
fn timer_and_quit_use_the_same_wrapping_clock_as_normal_messages() {
    let mut user = User::new(100, 100);
    let class = class(&mut user);
    let window = window(&mut user, class, None, Rect::new(5, 5, 75, 85));
    for handle in [WindowHandle::DESKTOP, window] {
        user.validate_rect(handle, None).unwrap();
    }
    user.advance_time(0x7fff_ffff).unwrap();
    user.advance_time(0xffff_fffe).unwrap();
    user.set_timer(window, 9, 5).unwrap();
    assert_eq!(
        user.wait_message(|user| user.advance_time(3).map(|()| true)),
        Ok(true)
    );
    assert_eq!(user.get_message_time(), 0);
    let timer = user
        .get_message::<Error>(MessageFilter::default(), |_| unreachable!())
        .unwrap()
        .unwrap();
    assert_eq!((timer.id, timer.wparam, timer.time), (WM_TIMER, 9, 3));
    assert_eq!(user.get_message_time(), 3);

    user.post_quit_message(-7);
    user.advance_time(5).unwrap();
    let quit = user
        .get_message::<Error>(MessageFilter::default(), |_| unreachable!())
        .unwrap()
        .unwrap();
    assert_eq!((quit.id, quit.wparam as i32, quit.time), (WM_QUIT, -7, 3));
    assert_eq!(user.get_message_time(), 3);
    assert_eq!(user.get_tick_count(), 5);

    user.invalidate_rect(window, None, true).unwrap();
    assert_eq!(user.wait_message::<Error>(|_| unreachable!()), Ok(true));
    assert_eq!(
        user.peek_message(MessageFilter::default(), false)
            .unwrap()
            .id,
        WM_PAINT
    );
    assert_eq!(user.wait_message::<Error>(|_| Ok(false)), Ok(false));
    user.invalidate_rect(window, None, true).unwrap();
    assert_eq!(user.wait_message::<Error>(|_| unreachable!()), Ok(true));
}

#[test]
fn current_time_reads_the_boot_clock_on_demand_and_wraps_message_timestamps() {
    let mut user = User::new(100, 100);
    let mut samples = [0xffff_fffe_u64, 0x1_0000_0003].into_iter();
    let mut boot_clock = || samples.next().ok_or(Error::Capacity);
    let first = get_current_time(&mut boot_clock).unwrap();
    assert_eq!(first, 0xffff_fffe);
    user.advance_time(first).unwrap();
    user.post_message(Message::application(WM_USER, 42, 0))
        .unwrap();

    let current = get_current_time(&mut boot_clock).unwrap();
    assert_eq!(current, 3);
    assert_eq!(get_current_time(boot_clock), Err(Error::Capacity));
    assert_eq!(user.get_tick_count(), first);
    user.advance_time(current).unwrap();
    let posted = user.peek_message(MessageFilter::default(), true).unwrap();
    assert_eq!(current.wrapping_sub(posted.time), 5);
    assert_eq!(user.get_message_time(), first);
    assert_eq!(user.advance_time(2), Err(Error::InvalidParameter));
    assert_eq!(user.get_tick_count(), 3);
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
