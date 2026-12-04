use dcpu32_gdi::{ColorRef, DeviceProfile, Gdi, MapMode, Rop3};
use dcpu32_win_user::{
    Class, ClassDcStyle, ClassHandle, Error, Point, Rect, User, WindowSpec,
    COLOR_ACTIVECAPTION, COLOR_INACTIVECAPTION, COLOR_WINDOWFRAME, GWL_STYLE, WS_BORDER,
    WS_CAPTION, WS_DLGFRAME,
};

#[test]
fn resuming_the_oem_display_reuses_its_views_and_invalidates_only_after_success() {
    use dcpu32_gdi::{DeviceLifecycleError, DeviceRequest};
    use dcpu32_win_user::{resources::{ResourceId, Resources}, WindowHandle};

    let mut user = User::new(8, 8);
    let resources = Resources::parse(include_bytes!("fixtures/cursor-resource.ne")).unwrap();
    let cursor = user.load_cursor(None, Some(&resources), ResourceId::Name(b"pointer")).unwrap();
    user.set_cursor(cursor).unwrap();
    user.set_mouse_present(true);
    let cursor_bounds = user.cursor_overlay().unwrap().bounds();
    let mut pixels = [0; 8 * 8];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(8, 8, &mut pixels).unwrap();
    let request = DeviceRequest::new(DeviceProfile::MemoryRgb);
    let display = gdi.create_dc(request.profile, bitmap).unwrap();
    let view = user.get_dc(None, &mut gdi, display).unwrap();
    user.validate_rect(WindowHandle::DESKTOP, None).unwrap();

    assert_eq!(
        user.disable_oem_layer(&mut gdi, display, |_| Err(1)),
        Err(DeviceLifecycleError::Driver(1)),
    );
    assert_eq!(gdi.get_pixel(view, Point::default()), Ok(ColorRef::BLACK));
    assert_eq!(user.cursor_overlay().unwrap().bounds(), cursor_bounds);
    user.disable_oem_layer(&mut gdi, display, |_| Ok::<_, u32>(())).unwrap();
    assert_eq!(gdi.get_pixel(view, Point::default()), Err(dcpu32_gdi::Error::InvalidParameter));
    assert!(user.cursor_overlay().is_none());
    assert_eq!(
        user.enable_oem_layer(&mut gdi, display, request, |_| Err(2)),
        Err(DeviceLifecycleError::Driver(2)),
    );
    assert_eq!(user.get_update_rect(WindowHandle::DESKTOP), Ok(None));
    assert!(user.cursor_overlay().is_none());
    user.enable_oem_layer(&mut gdi, display, request, |_| Ok::<_, u32>(())).unwrap();
    assert_eq!(gdi.get_pixel(view, Point::default()), Ok(ColorRef::BLACK));
    assert_eq!(user.cursor_overlay().unwrap().bounds(), cursor_bounds);
    assert_eq!(user.get_update_rect(WindowHandle::DESKTOP), Ok(Some(Rect::new(0, 0, 8, 8))));
    assert!(user.release_dc(None, view, &mut gdi).unwrap());
}

#[test]
fn suspending_oem_timers_preserves_remaining_intervals_across_clock_wrap() {
    use dcpu32_gdi::DeviceRequest;
    use dcpu32_win_user::{CaretShape, MessageFilter, WM_SYSTIMER, WM_TIMER};

    let mut user = User::new(8, 8);
    let class = user.register_class(b"Pause", Class { procedure: User::def_window_proc }).unwrap();
    let window = user.create_window(WindowSpec {
        class, parent: None, rect: Rect::new(0, 0, 8, 8), title: b"", visible: true,
    }).unwrap();
    let mut pixels = [0; 8 * 8];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(8, 8, &mut pixels).unwrap();
    let request = DeviceRequest::new(DeviceProfile::MemoryRgb);
    let display = gdi.create_dc(request.profile, bitmap).unwrap();

    user.advance_time(u32::MAX - 30).unwrap();
    user.set_timer(window, 3, 20).unwrap();
    user.advance_time(u32::MAX - 10).unwrap();
    user.set_timer(window, 1, 25).unwrap();
    user.set_system_timer(Some(window), 2, 15, None).unwrap();
    user.set_caret_blink_time(20).unwrap();
    user.create_caret(window, CaretShape::Solid { width: 1, height: 1 }, &gdi).unwrap();
    assert!(user.show_caret(Some(window)));
    user.advance_time(u32::MAX - 5).unwrap();
    assert_eq!(user.next_timer_timeout(), Some(10));

    user.disable_oem_layer(&mut gdi, display, |_| Ok::<_, u32>(())).unwrap();
    user.advance_time(70).unwrap();
    assert_eq!(user.get_tick_count(), 70);
    assert_eq!(user.next_timer_timeout(), None);
    assert_eq!(user.caret_blink_timeout(), None);
    let timers = MessageFilter { window: Some(window), range: Some((WM_TIMER, WM_SYSTIMER)) };
    assert_eq!(user.peek_message(timers, true).unwrap().wparam, 3);
    assert!(user.kill_timer(window, 3).unwrap());
    assert!(user.peek_message(timers, true).is_none());
    user.enable_oem_layer(&mut gdi, display, request, |_| Ok::<_, u32>(())).unwrap();
    assert_eq!(user.next_timer_timeout(), Some(10));
    assert_eq!(user.caret_blink_timeout(), Some(15));
    user.advance_time(79).unwrap();
    assert!(user.peek_message(timers, true).is_none());
    user.advance_time(80).unwrap();
    assert_eq!(user.peek_message(timers, true).unwrap().id, WM_SYSTIMER);
    user.advance_time(90).unwrap();
    assert_eq!(user.peek_message(timers, true).unwrap().id, WM_TIMER);
}

#[test]
fn suspending_oem_input_drops_physical_samples_and_keeps_posted_messages() {
    use dcpu32_gdi::DeviceRequest;
    use dcpu32_win_user::{Message, MessageFilter, MAX_DEVICE_MESSAGE_QUEUE, WM_CHAR, WM_KEYDOWN, WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_USER};

    let mut user = User::new(32, 32);
    let class = user.register_class(b"Pause input", Class { procedure: User::def_window_proc }).unwrap();
    let window = user.create_window(WindowSpec {
        class, parent: None, rect: Rect::new(0, 0, 32, 32), title: b"", visible: true,
    }).unwrap();
    user.set_focus(Some(window)).unwrap();
    user.set_message_queue_capacity(2).unwrap();
    user.post_key(0x10, true).unwrap();
    for _ in 1..MAX_DEVICE_MESSAGE_QUEUE {
        user.post_character('a').unwrap();
    }
    user.post_message(Message::window(window, WM_USER, 41, 0)).unwrap();
    let position = Point::new(6, 8);
    user.post_mouse(WM_MOUSEMOVE, position, 0).unwrap();
    let mut pixels = [0; 32 * 32];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(32, 32, &mut pixels).unwrap();
    let request = DeviceRequest::new(DeviceProfile::MemoryRgb);
    let display = gdi.create_dc(request.profile, bitmap).unwrap();

    user.disable_oem_layer(&mut gdi, display, |_| Ok::<_, u32>(())).unwrap();
    user.post_key(0x10, false).unwrap();
    user.post_key(0x41, true).unwrap();
    user.post_character('z').unwrap();
    user.post_mouse(WM_LBUTTONDOWN, Point::new(10, 10), 1).unwrap();
    user.post_absolute_mouse(32000, 32000).unwrap();
    user.post_relative_mouse(Point::new(12, 12), 1, Point::new(5, 5)).unwrap();
    user.post_mouse_driver_packet(3, Point::new(12, 12), 2, 1, Point::new(5, 5)).unwrap();
    assert_eq!(user.get_cursor_pos(), position);
    assert!(user.get_key_state(0x10) < 0);
    assert_eq!(user.get_key_state(0x41), 0);
    let messages = MessageFilter { window: Some(window), range: Some((WM_KEYDOWN, WM_USER)) };
    assert_eq!(user.peek_message(messages, true).unwrap().wparam, 41);
    assert_eq!(user.peek_message(messages, true).unwrap().wparam, 0x10);
    for _ in 1..MAX_DEVICE_MESSAGE_QUEUE {
        assert_eq!(user.peek_message(messages, true).unwrap().id, WM_CHAR);
    }
    assert!(user.peek_message(messages, true).is_none());
    user.set_cursor_pos(Point::new(3, 4)).unwrap();
    assert_eq!(user.get_cursor_pos(), Point::new(3, 4));
    assert_eq!(user.peek_message(messages, true).unwrap().id, WM_MOUSEMOVE);
    user.enable_oem_layer(&mut gdi, display, request, |_| Ok::<_, u32>(())).unwrap();
    assert!(user.get_key_state(0x10) >= 0);
    user.post_key(0x41, true).unwrap();
    assert_eq!(user.peek_message(messages, true).unwrap().wparam, 0x41);
}

#[test]
fn resuming_oem_keyboard_restores_sample_without_posting_messages() {
    use dcpu32_win_user::MessageFilter;

    let mut user = User::new(8, 8);
    user.post_key(0x41, true).unwrap();
    assert!(user.get_key_state(0x41) < 0);
    user.restore_oem_keyboard_state(0x7d);
    for key in [0x10, 0x11, 0x12] {
        assert_eq!(user.get_key_state(key), -128);
    }
    for key in [0x14, 0x90, 0x91] {
        assert_eq!(user.get_key_state(key), 1);
    }
    assert_eq!(user.get_key_state(0x41), 0);
    assert_eq!((user.control_key_scan(), user.alt_key_scan()), (0, 0));
    assert!(user.peek_message(MessageFilter::default(), true).is_none());
    user.restore_oem_keyboard_state(0);
    assert_eq!((user.control_key_scan(), user.alt_key_scan()), (0x80, 0x80));
}

#[test]
fn invalidating_a_subtree_preserves_active_dcs_and_unrelated_cache_hits() {
    let mut user = User::new(32, 32);
    let class = user.register_class(b"Cache", Class { procedure: User::def_window_proc }).unwrap();
    let spec = WindowSpec {
        class, parent: None, rect: Rect::new(0, 0, 16, 16), title: b"", visible: true,
    };
    let parent = user.create_window(spec).unwrap();
    let child = user.create_window(WindowSpec { parent: Some(parent), ..spec }).unwrap();
    let other = user.create_window(spec).unwrap();
    let mut pixels = [0; 32 * 32];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(32, 32, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    let [a, b, c, active, screen] = [Some(parent), Some(child), Some(other), Some(parent), None]
        .map(|window| user.get_dc(window, &mut gdi, display).unwrap());
    for dc in [a, b, c] {
        assert!(user.release_dc_by_handle(dc, &mut gdi).unwrap());
    }
    user.invalidate_cached_dcs(Some(parent));
    assert_eq!(user.get_dc(Some(other), &mut gdi, display), Ok(c));
    // The child's old binding has gone. The oldest unbound entry belonged to its parent.
    assert_eq!(user.get_dc(Some(child), &mut gdi, display), Ok(a));
    assert_eq!(user.get_window_dc(other, &mut gdi, display), Ok(b));
    user.invalidate_cached_dcs(None);
    assert_eq!(user.get_dc(None, &mut gdi, display), Err(Error::Capacity));
    for dc in [a, b, c, active, screen] {
        assert!(user.release_dc_by_handle(dc, &mut gdi).unwrap());
    }
    user.release_display_dcs(&mut gdi, display).unwrap();
    gdi.delete_dc(display).unwrap();
}

#[test]
fn set_redraw_changes_visibility_and_dc_clips_without_discarding_damage() {
    use dcpu32_win_user::{Message, MessageFilter, WM_PAINT, WM_SETREDRAW, WM_SHOWWINDOW};

    let mut user = User::new(32, 32);
    let class = user.register_class(b"Redraw", Class { procedure: User::def_window_proc }).unwrap();
    let spec = WindowSpec {
        class, parent: None, rect: Rect::new(0, 0, 16, 16), title: b"", visible: true,
    };
    let parent = user.create_window(spec).unwrap();
    user.set_window_procedure_on_display(parent, Some(|user, message, gdi, display| {
        if message.id == WM_SHOWWINDOW {
            let window = message.window.unwrap();
            let count = user.window_data(window).unwrap();
            user.set_window_data(window, count + 1).unwrap();
        }
        user.def_window_proc_on_display(message, gdi, display)
    })).unwrap();
    let child = user.create_window(WindowSpec { parent: Some(parent), ..spec }).unwrap();
    let shown = user.window_data(parent).unwrap();
    let bounds = user.get_window_rect(parent).unwrap();
    let mut pixels = [0; 32 * 32];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(32, 32, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    let dc = user.get_dc(Some(child), &mut gdi, display).unwrap();
    let original_clip = gdi.clip_box(dc).unwrap();
    assert!(!original_clip.1.is_empty());
    let paint = MessageFilter { window: Some(child), range: Some((WM_PAINT, WM_PAINT)) };

    user.dispatch_message_on_display(Message::window(parent, WM_SETREDRAW, 0, 0), &mut gdi, display).unwrap();
    assert!(!user.is_window_visible(parent));
    assert!(!user.is_window_visible(child));
    assert!(gdi.clip_box(dc).unwrap().1.is_empty());
    let damage = Rect::new(1, 1, 3, 3);
    user.validate_rect(child, None).unwrap();
    user.invalidate_rect(child, Some(damage), false).unwrap();
    assert!(user.peek_message(paint, false).is_none());

    user.dispatch_message_on_display(Message::window(parent, WM_SETREDRAW, 2, 0), &mut gdi, display).unwrap();
    assert!(user.is_window_visible(child));
    assert_eq!(gdi.clip_box(dc).unwrap(), original_clip);
    assert_eq!(user.get_window_rect(parent), Ok(bounds));
    assert_eq!(user.window_data(parent), Ok(shown));
    assert_eq!(user.get_update_rect(child), Ok(Some(damage)));
    assert!(user.peek_message(paint, false).is_some());
}

#[test]
fn framed_window_shares_client_geometry_with_gdi_menu_and_descendants() {
    let mut user = User::new(60, 65);
    let class = user
        .register_class(
            b"Window",
            Class {
                procedure: User::def_window_proc,
            },
        )
        .unwrap();
    let mut bounds = Rect::new(6, 36, 45, 58);
    user.adjust_window_rect(&mut bounds, WS_CAPTION, true)
        .unwrap();
    let owner = user
        .create_window_with_frame(
            WindowSpec {
                class,
                parent: None,
                rect: bounds,
                title: b"Window",
                visible: true,
            },
            WS_CAPTION,
        )
        .unwrap();
    let menu = user.create_menu().unwrap();
    user.set_menu(owner, Some(menu)).unwrap();
    let child = user
        .create_window(WindowSpec {
            class,
            parent: Some(owner),
            rect: Rect::new(3, -4, 7, 3),
            title: b"",
            visible: true,
        })
        .unwrap();
    assert_eq!(user.get_window_rect(owner), Ok(Rect::new(5, 2, 46, 59)));
    assert_eq!(user.get_client_rect(owner), Ok(Rect::new(0, 0, 39, 22)));
    assert_eq!(user.menu_bar_bounds(owner), Ok(Rect::new(6, 18, 45, 36)));
    assert_eq!(user.get_window_rect(child), Ok(Rect::new(9, 32, 13, 39)));
    assert_eq!(
        user.visible_region(child).unwrap().bounds(),
        Rect::new(9, 36, 13, 39)
    );
    let border = ColorRef::rgb(255, 0, 0);
    let inactive = ColorRef::rgb(0, 0, 255);
    let active = ColorRef::rgb(0, 255, 0);
    user.set_sys_colors(&[
        (COLOR_WINDOWFRAME, border),
        (COLOR_INACTIVECAPTION, inactive),
        (COLOR_ACTIVECAPTION, active),
    ])
    .unwrap();

    let mut pixels = [0; 60 * 65];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(60, 65, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    let paint = user.begin_paint_dc(owner, &mut gdi, display).unwrap();
    assert_eq!(gdi.dc_origin(paint.dc()), Ok(Point::new(6, 36)));
    gdi.pat_blt(paint.dc(), Rect::new(-6, -36, 58, 65), Rop3::WHITENESS)
        .unwrap();
    user.end_paint(&paint, &mut gdi).unwrap();
    let pixel = |gdi: &Gdi<'_>, x, y| gdi.get_pixel(display, Point::new(x, y)).unwrap();
    assert_eq!(pixel(&gdi, 5, 2), border);
    assert_eq!(pixel(&gdi, 6, 3), inactive);
    assert_eq!(pixel(&gdi, 9, 32), ColorRef::WHITE);
    assert_eq!(pixel(&gdi, 6, 36), ColorRef::WHITE);
    assert_eq!(pixel(&gdi, 9, 36), ColorRef::BLACK);
    assert_eq!(pixel(&gdi, 45, 58), border);

    let outer = user.get_window_dc(owner, &mut gdi, display).unwrap();
    assert_eq!(gdi.dc_origin(outer), Ok(Point::new(5, 2)));
    gdi.pat_blt(outer, Rect::new(0, 0, 1, 1), Rop3::WHITENESS)
        .unwrap();
    user.release_dc(Some(owner), outer, &mut gdi).unwrap();
    assert_eq!(pixel(&gdi, 5, 2), ColorRef::WHITE);
    user.set_active_window(Some(owner)).unwrap();
    user.paint(owner, &mut gdi, display, |_, _, _| unreachable!())
        .unwrap();
    assert_eq!(pixel(&gdi, 5, 2), border);
    assert_eq!(pixel(&gdi, 6, 3), active);

    let old_style = user.get_window_long(owner, GWL_STYLE).unwrap();
    assert_eq!(old_style & WS_CAPTION, WS_CAPTION);
    let style = (old_style & !WS_CAPTION) | WS_DLGFRAME;
    assert_eq!(user.set_window_long(owner, GWL_STYLE, style), Ok(old_style));
    assert_eq!(user.get_client_rect(owner), Ok(Rect::new(0, 0, 31, 29)));
    assert_eq!(user.get_window_rect(child), Ok(Rect::new(13, 21, 17, 28)));
    user.move_window(owner, Rect::new(4, 4, 5, 5)).unwrap();
    assert_eq!(user.get_client_rect(owner), Ok(Rect::new(0, 0, 0, 0)));
    assert!(user.visible_region(child).unwrap().bounds().is_empty());
}

#[test]
fn changing_frame_rejects_overflow_of_a_descendant_atomically() {
    let mut user = User::new(60, 60);
    let class = user
        .register_class(
            b"Window",
            Class {
                procedure: User::def_window_proc,
            },
        )
        .unwrap();
    let make = |parent, rect| WindowSpec {
        class,
        parent,
        rect,
        title: b"",
        visible: true,
    };
    let owner = user
        .create_window(make(None, Rect::new(1, 1, 21, 21)))
        .unwrap();
    let child = user
        .create_window(make(
            Some(owner),
            Rect::new(i32::MAX - 10, 0, i32::MAX - 1, 10),
        ))
        .unwrap();
    let child_before = user.get_window_rect(child).unwrap();
    let style = user.get_window_long(owner, GWL_STYLE).unwrap();
    assert_eq!(
        user.set_window_long(owner, GWL_STYLE, style | WS_BORDER),
        Err(Error::InvalidParameter)
    );
    assert_eq!(user.get_window_long(owner, GWL_STYLE), Ok(style));
    assert_eq!(user.get_window_rect(child), Ok(child_before));
    let hidden_and_disabled = (style & !0x1000_0000) | WS_BORDER | dcpu32_win_user::WS_DISABLED;
    assert_eq!(user.set_window_long(owner, GWL_STYLE, hidden_and_disabled), Err(Error::InvalidParameter));
    assert_eq!(
        user.set_window_long(owner, GWL_STYLE, hidden_and_disabled | dcpu32_win_user::WS_POPUP),
        Err(Error::InvalidParameter),
    );
    assert_eq!(user.get_window_long(owner, GWL_STYLE), Ok(style));
    assert!(user.is_child(owner, child));
    assert_eq!(user.get_window_rect(child), Ok(child_before));
    assert!(user.is_window_visible(owner));
    assert!(user.is_window_enabled(owner));
    assert_eq!(user.get_window_rect(child), Ok(child_before));
    let control = user
        .create_window(WindowSpec {
            class: ClassHandle::STATIC,
            ..make(Some(owner), Rect::new(0, 0, 8, 8))
        })
        .unwrap();
    let style = user.get_window_long(control, GWL_STYLE).unwrap();
    assert_eq!(
        user.set_window_long(control, GWL_STYLE, style | WS_BORDER),
        Err(Error::Unsupported)
    );
}

#[test]
fn client_and_window_contexts_share_pixels_with_separate_origins_and_state() {
    let mut user = User::new(42, 45);
    let class = user
        .register_class(
            b"Window",
            Class {
                procedure: User::def_window_proc,
            },
        )
        .unwrap();
    let create = |parent, rect| WindowSpec {
        class,
        parent,
        rect,
        title: b"",
        visible: true,
    };
    let owner = user
        .create_window(create(None, Rect::new(3, 4, 33, 37)))
        .unwrap();
    let menu = user.create_menu().unwrap();
    user.set_menu(owner, Some(menu)).unwrap();
    user.create_window(create(Some(owner), Rect::new(5, 1, 10, 8)))
        .unwrap();
    let cover = user
        .create_window(create(None, Rect::new(21, 4, 26, 36)))
        .unwrap();

    let mut pixels = [0; 42 * 45];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(42, 45, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    let client = user.get_dc(Some(owner), &mut gdi, display).unwrap();
    let outer = user.get_window_dc(owner, &mut gdi, display).unwrap();
    assert_ne!(client, outer);
    assert_eq!(gdi.dc_origin(client), Ok(Point::new(3, 22)));
    assert_eq!(gdi.dc_origin(outer), Ok(Point::new(3, 4)));
    assert_eq!(gdi.dc_origin(display), Ok(Point::default()));

    gdi.pat_blt(client, Rect::new(-2, -18, 42, 45), Rop3::WHITENESS)
        .unwrap();
    let pixel = |gdi: &Gdi<'_>, x, y| gdi.get_pixel(display, Point::new(x, y)).unwrap();
    assert_eq!(pixel(&gdi, 3, 21), ColorRef::BLACK);
    assert_eq!(pixel(&gdi, 3, 22), ColorRef::WHITE);
    assert_eq!(pixel(&gdi, 8, 23), ColorRef::BLACK);
    assert_eq!(pixel(&gdi, 21, 22), ColorRef::BLACK);
    gdi.pat_blt(outer, Rect::new(0, 0, 30, 18), Rop3::WHITENESS)
        .unwrap();
    assert_eq!(pixel(&gdi, 3, 4), ColorRef::WHITE);
    assert_eq!(pixel(&gdi, 21, 4), ColorRef::BLACK);

    gdi.set_viewport_origin(client, Point::new(3, 4)).unwrap();
    assert_eq!(gdi.viewport_origin(outer), Ok(Point::default()));
    assert_eq!(user.release_dc_by_handle(display, &mut gdi), Ok(false));
    assert_eq!(user.release_dc(Some(cover), client, &mut gdi), Ok(true));
    assert_eq!(user.release_dc(Some(owner), client, &mut gdi), Ok(false));
    assert_eq!(
        gdi.viewport_origin(client),
        Err(dcpu32_gdi::Error::InvalidHandle)
    );
    assert_eq!(user.get_dc(Some(owner), &mut gdi, display), Ok(client));
    assert_eq!(gdi.viewport_origin(client), Ok(Point::default()));
    assert_eq!(gdi.dc_origin(client), Ok(Point::new(3, 22)));
    assert_eq!(user.release_dc_by_handle(outer, &mut gdi), Ok(true));
    assert_eq!(user.release_dc(Some(owner), client, &mut gdi), Ok(true));
}

#[test]
fn common_contexts_reclaim_destroyed_windows_and_keep_screen_leases() {
    let mut user = User::new(10, 10);
    let class = user
        .register_class(
            b"Window",
            Class {
                procedure: User::def_window_proc,
            },
        )
        .unwrap();
    let window = user
        .create_window(WindowSpec {
            class,
            parent: None,
            rect: Rect::new(1, 1, 9, 9),
            title: b"",
            visible: true,
        })
        .unwrap();
    let mut pixels = [0; 100];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(10, 10, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    let screen = user.get_dc(None, &mut gdi, display).unwrap();
    gdi.pat_blt(screen, Rect::new(2, 2, 3, 3), Rop3::WHITENESS)
        .unwrap();
    assert_eq!(
        gdi.get_pixel(display, Point::new(2, 2)),
        Ok(ColorRef::WHITE)
    );
    let window_dcs = [(); 4].map(|()| user.get_dc(Some(window), &mut gdi, display).unwrap());
    assert_eq!(user.get_dc(None, &mut gdi, display), Err(Error::Capacity));
    user.destroy_window(window).unwrap();
    let replacement = user.get_dc(None, &mut gdi, display).unwrap();
    for dc in window_dcs {
        assert_eq!(gdi.dc_origin(dc), Err(dcpu32_gdi::Error::InvalidHandle));
    }
    assert_eq!(user.release_dc(None, screen, &mut gdi), Ok(true));
    assert_eq!(user.release_dc(None, replacement, &mut gdi), Ok(true));
    let cached = [(); 5].map(|()| user.get_dc(None, &mut gdi, display).unwrap());
    for dc in cached {
        assert_eq!(user.release_dc_by_handle(dc, &mut gdi), Ok(true));
    }
    assert_eq!(user.get_dc(None, &mut gdi, display), Ok(cached[4]));
    let fresh_window = user.create_window(WindowSpec {
        class, parent: None, rect: Rect::new(1, 1, 9, 9), title: b"", visible: true,
    }).unwrap();
    assert_eq!(user.get_window_dc(fresh_window, &mut gdi, display), Ok(cached[0]));
    assert_eq!(user.release_dc_by_handle(cached[4], &mut gdi), Ok(true));
    assert_eq!(user.release_dc_by_handle(cached[0], &mut gdi), Ok(true));
    assert_eq!(gdi.delete_dc(display), Ok(()));
}

#[test]
fn own_context_retains_mapping_and_clip_until_its_window_is_destroyed() {
    let mut user = User::new(20, 12);
    use dcpu32_win_user::{CS_OWNDC, CS_CLASSDC, GCW_STYLE};
    let style = 0x8000_0010 | CS_OWNDC | CS_CLASSDC;
    let class = user
        .register_class_with_style(
            b"Own",
            Class {
                procedure: User::def_window_proc,
            },
            style,
        )
        .unwrap();
    let create = |rect| WindowSpec {
        class,
        parent: None,
        rect,
        title: b"",
        visible: true,
    };
    let first = user.create_window(create(Rect::new(1, 1, 9, 9))).unwrap();
    let second = user.create_window(create(Rect::new(10, 1, 19, 9))).unwrap();
    let mut pixels = [0; 240];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(20, 12, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    let dc = user.get_dc(Some(first), &mut gdi, display).unwrap();
    let other = user.get_dc(Some(second), &mut gdi, display).unwrap();
    assert_ne!(dc, other);
    assert_eq!(user.get_class_word(first, GCW_STYLE), Ok(style));
    assert_eq!(user.set_class_word(second, GCW_STYLE, CS_OWNDC), Ok(style));
    assert_eq!(user.get_class_word(first, GCW_STYLE), Ok(CS_OWNDC));
    assert_eq!(user.set_class_word(first, GCW_STYLE, style), Ok(CS_OWNDC));
    assert_eq!(user.release_dc_by_handle(dc, &mut gdi), Ok(false));
    gdi.set_window_origin(dc, Point::new(1, 0)).unwrap();
    gdi.intersect_clip_rect(dc, Rect::new(1, 0, 2, 1)).unwrap();
    assert!(user.release_dc(Some(first), dc, &mut gdi).unwrap());
    assert!(!user.release_dc(Some(first), dc, &mut gdi).unwrap());
    user.move_window(first, Rect::new(2, 2, 10, 10)).unwrap();
    assert_eq!(user.get_dc(Some(first), &mut gdi, display), Ok(dc));
    assert_eq!(gdi.dc_origin(dc), Ok(Point::new(2, 2)));
    assert_eq!(gdi.window_origin(dc), Ok(Point::new(1, 0)));
    gdi.pat_blt(dc, Rect::new(1, 0, 4, 4), Rop3::WHITENESS)
        .unwrap();
    assert_eq!(
        gdi.get_pixel(display, Point::new(2, 2)),
        Ok(ColorRef::WHITE)
    );
    assert_eq!(
        gdi.get_pixel(display, Point::new(3, 2)),
        Ok(ColorRef::BLACK)
    );
    assert_eq!(gdi.window_origin(other), Ok(Point::default()));
    let outer = user.get_window_dc(first, &mut gdi, display).unwrap();
    assert_ne!(outer, dc);
    assert_eq!(gdi.window_origin(outer), Ok(Point::default()));
    assert!(user.release_dc(Some(first), outer, &mut gdi).unwrap());

    user.destroy_window(first).unwrap();
    let common = user.get_dc(None, &mut gdi, display).unwrap();
    assert_eq!(gdi.dc_origin(dc), Err(dcpu32_gdi::Error::InvalidHandle));
    assert!(user.release_dc(None, common, &mut gdi).unwrap());
    user.release_display_dcs(&mut gdi, display).unwrap();
    assert_eq!(gdi.delete_dc(display), Ok(()));
}

#[test]
fn changing_class_dc_style_respects_creation_and_outstanding_leases() {
    use dcpu32_win_user::{CS_CLASSDC, CS_OWNDC, GCW_STYLE};

    let mut user = User::new(20, 12);
    let class = user.register_class(b"Mutable", Class { procedure: User::def_window_proc }).unwrap();
    let spec = WindowSpec { class, parent: None, rect: Rect::new(1, 1, 9, 9), title: b"", visible: true };
    let first = user.create_window(spec).unwrap();
    let mut pixels = [0; 240];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(20, 12, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    let missing = Err(Error::Graphics(dcpu32_gdi::Error::InvalidHandle));
    let common = user.get_dc(Some(first), &mut gdi, display).unwrap();
    assert_eq!(user.set_class_word(first, GCW_STYLE, CS_OWNDC), Ok(0));
    assert_eq!(user.get_dc(Some(first), &mut gdi, display), missing);
    assert!(user.release_dc(Some(first), common, &mut gdi).unwrap());
    let second = user.create_window(spec).unwrap();
    let own = user.get_dc(Some(second), &mut gdi, display).unwrap();
    gdi.set_window_origin(own, Point::new(2, 1)).unwrap();
    assert_eq!(user.set_class_word(first, GCW_STYLE, CS_CLASSDC), Ok(CS_OWNDC));
    assert_eq!(user.get_dc(Some(second), &mut gdi, display), missing);
    let third = user.create_window(spec).unwrap();
    let shared = user.get_dc(Some(first), &mut gdi, display).unwrap();
    assert_ne!(own, shared);
    user.destroy_window(third).unwrap();
    user.set_class_word(second, GCW_STYLE, CS_OWNDC).unwrap();
    assert!(user.release_dc(Some(first), shared, &mut gdi).unwrap());
    assert!(user.release_dc(Some(second), own, &mut gdi).unwrap());
    assert_eq!(user.get_dc(Some(second), &mut gdi, display), Ok(own));
    assert_eq!(gdi.window_origin(own), Ok(Point::new(2, 1)));
    assert!(user.release_dc(Some(second), own, &mut gdi).unwrap());
    user.set_class_word(first, GCW_STYLE, CS_CLASSDC).unwrap();
    assert_eq!(user.get_dc(Some(second), &mut gdi, display), Ok(shared));
    assert!(user.release_dc(Some(second), shared, &mut gdi).unwrap());
}

#[test]
fn class_context_handover_resets_window_mapping_and_clip_and_preserves_attributes() {
    let mut user = User::new(20, 12);
    let class = user
        .register_class_with_dc_style(
            b"Shared",
            Class {
                procedure: User::def_window_proc,
            },
            ClassDcStyle::Class,
        )
        .unwrap();
    let create = |rect| WindowSpec {
        class,
        parent: None,
        rect,
        title: b"",
        visible: true,
    };
    let first = user.create_window(create(Rect::new(1, 1, 8, 8))).unwrap();
    let second = user.create_window(create(Rect::new(10, 1, 19, 9))).unwrap();
    let mut pixels = [0; 240];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(20, 12, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    let dc = user.get_dc(Some(first), &mut gdi, display).unwrap();
    assert_eq!(user.get_dc(Some(first), &mut gdi, display), Ok(dc));
    gdi.set_map_mode(dc, MapMode::Anisotropic).unwrap();
    gdi.set_window_origin(dc, Point::new(5, 4)).unwrap();
    gdi.set_window_extent(dc, Point::new(3, 2)).unwrap();
    gdi.set_viewport_extent(dc, Point::new(2, 2)).unwrap();
    gdi.set_viewport_origin(dc, Point::new(1, 1)).unwrap();
    gdi.set_text_color(dc, ColorRef::WHITE).unwrap();
    gdi.intersect_clip_rect(dc, Rect::new(0, 0, 1, 1)).unwrap();
    assert!(user.release_dc(Some(first), dc, &mut gdi).unwrap());
    assert_eq!(
        user.get_dc(Some(second), &mut gdi, display),
        Err(Error::Graphics(dcpu32_gdi::Error::InUse))
    );
    assert!(user.release_dc(Some(first), dc, &mut gdi).unwrap());
    assert_eq!(user.get_dc(Some(first), &mut gdi, display), Ok(dc));
    assert_eq!(gdi.window_extent(dc), Ok(Point::new(3, 2)));
    assert!(user.release_dc(Some(first), dc, &mut gdi).unwrap());
    assert_eq!(user.get_dc(Some(second), &mut gdi, display), Ok(dc));
    assert_eq!(gdi.dc_origin(dc), Ok(Point::new(10, 1)));
    assert_eq!(gdi.window_origin(dc), Ok(Point::default()));
    assert_eq!(gdi.window_extent(dc), Ok(Point::new(1, 1)));
    assert_eq!(gdi.viewport_extent(dc), Ok(Point::new(2, 2)));
    assert_eq!(gdi.viewport_origin(dc), Ok(Point::new(1, 1)));
    assert_eq!(gdi.text_color(dc), Ok(ColorRef::WHITE));
    gdi.pat_blt(dc, Rect::new(1, 1, 2, 2), Rop3::WHITENESS)
        .unwrap();
    assert_eq!(
        gdi.get_pixel(display, Point::new(13, 4)),
        Ok(ColorRef::WHITE)
    );
    assert_eq!(
        gdi.get_pixel(display, Point::new(4, 4)),
        Ok(ColorRef::BLACK)
    );
    assert!(!user.release_dc(Some(first), dc, &mut gdi).unwrap());

    user.destroy_window(second).unwrap();
    assert_eq!(user.get_dc(Some(first), &mut gdi, display), Ok(dc));
    assert_eq!(gdi.dc_origin(dc), Ok(Point::new(1, 1)));
    assert_eq!(gdi.text_color(dc), Ok(ColorRef::WHITE));
    user.release_display_dcs(&mut gdi, display).unwrap();
    assert_eq!(gdi.delete_dc(display), Ok(()));
}

#[test]
fn task_termination_retires_the_class_context_before_reusing_its_slot() {
    let mut user = User::new(20, 12);
    let mut pixels = [0; 240];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(20, 12, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    let make_window = |user: &mut User| {
        let class = user.register_class_with_dc_style(
            b"Task class", Class { procedure: User::def_window_proc }, ClassDcStyle::Class,
        ).unwrap();
        let window = user.create_window(WindowSpec {
            class, parent: None, rect: Rect::new(1, 1, 8, 8), title: b"", visible: true,
        }).unwrap();
        (class, window)
    };
    let (class, first) = make_window(&mut user);
    let old = user.get_dc(Some(first), &mut gdi, display).unwrap();
    let old_default = gdi.text_color(old).unwrap();
    gdi.set_text_color(old, ColorRef::WHITE).unwrap();
    assert!(user.release_dc(Some(first), old, &mut gdi).unwrap());
    user.terminate_task_windows().unwrap();
    assert_eq!(user.find_class(b"Task class"), None);
    assert!(user.find_class(b"BUTTON").is_some());
    let (replacement, second) = make_window(&mut user);
    assert_eq!(replacement, class);
    let dc = user.get_dc(Some(second), &mut gdi, display).unwrap();
    assert_eq!(gdi.text_color(dc), Ok(old_default));
}

#[test]
fn moving_an_occluder_reclips_outstanding_drawing_and_paint_dcs() {
    let mut user = User::new(32, 32);
    let class = user.register_class(b"Move", Class { procedure: User::def_window_proc }).unwrap();
    let spec = WindowSpec {
        class, parent: None, rect: Rect::new(0, 0, 32, 32), title: b"", visible: true,
    };
    let back = user.create_window(spec).unwrap();
    let front = user.create_window(WindowSpec { rect: Rect::new(2, 2, 8, 8), ..spec }).unwrap();
    let mut pixels = [0; 32 * 32];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(32, 32, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    let drawing = user.get_dc(Some(front), &mut gdi, display).unwrap();
    gdi.intersect_clip_rect(drawing, Rect::new(0, 0, 2, 2)).unwrap();
    user.validate_rect(back, None).unwrap();
    user.invalidate_rect(back, Some(Rect::new(0, 0, 16, 5)), false).unwrap();
    let paint = user.begin_paint_dc(back, &mut gdi, display).unwrap();
    user.move_window_on_display(front, Rect::new(12, 2, 18, 8), &mut gdi, display).unwrap();
    gdi.pat_blt(paint.dc(), spec.rect, Rop3::WHITENESS).unwrap();
    for (x, y, expected) in [(3, 3, ColorRef::WHITE), (13, 3, ColorRef::BLACK), (1, 6, ColorRef::BLACK)] {
        assert_eq!(gdi.get_pixel(display, Point::new(x, y)), Ok(expected));
    }
    gdi.pat_blt(drawing, Rect::new(0, 0, 6, 6), Rop3::WHITENESS).unwrap();
    assert_eq!(gdi.get_pixel(display, Point::new(13, 3)), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(display, Point::new(15, 3)), Ok(ColorRef::BLACK));
    user.end_paint(&paint, &mut gdi).unwrap();
    assert!(user.release_dc(Some(front), drawing, &mut gdi).unwrap());
}

#[test]
fn scoped_refresh_updates_common_views_and_only_the_assigned_persistent_subtree() {
    let mut user = User::new(40, 32);
    let class = user.register_class_with_dc_style(
        b"OwnMove", Class { procedure: User::def_window_proc }, ClassDcStyle::Own,
    ).unwrap();
    let spec = WindowSpec {
        class, parent: None, rect: Rect::new(1, 1, 12, 12), title: b"", visible: true,
    };
    let parent = user.create_window(spec).unwrap();
    let child = user.create_window(WindowSpec {
        parent: Some(parent), rect: Rect::new(2, 2, 6, 6), ..spec
    }).unwrap();
    let other = user.create_window(WindowSpec { rect: Rect::new(16, 1, 24, 9), ..spec }).unwrap();
    let mut pixels = [0; 40 * 32];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(40, 32, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    let persistent = user.get_dc(Some(child), &mut gdi, display).unwrap();
    assert!(user.release_dc(Some(child), persistent, &mut gdi).unwrap());
    let sibling = user.get_dc(Some(other), &mut gdi, display).unwrap();
    let common = user.get_window_dc(other, &mut gdi, display).unwrap();
    user.move_window(parent, Rect::new(4, 4, 15, 15)).unwrap();
    user.move_window(other, Rect::new(20, 2, 28, 10)).unwrap();
    user.refresh_display_dcs(Some(parent), &mut gdi, display).unwrap();
    assert_eq!(gdi.dc_origin(persistent), Ok(Point::new(6, 6)));
    assert_eq!(gdi.dc_origin(common), Ok(Point::new(20, 2)));
    assert_eq!(gdi.dc_origin(sibling), Ok(Point::new(16, 1)));
    user.refresh_display_dcs(None, &mut gdi, display).unwrap();
    assert_eq!(gdi.dc_origin(sibling), Ok(Point::new(20, 2)));
}
