use dcpu32_gdi::{ColorRef, DcHandle, Gdi, Rop3};
use dcpu32_win_user::{
    CaretShape, Class, Error, Message, MessageFilter, Point, Rect, SessionWindow, User, WindowHandle,
    WindowSession, WindowSpec, WM_PAINT, WM_SYSTIMER, WM_TIMER, WM_USER,
};

fn windows() -> (User, WindowHandle, WindowHandle) {
    let mut user = User::new(40, 32);
    let class = user
        .register_class(
            b"Panel",
            Class {
                procedure: User::def_window_proc,
            },
        )
        .unwrap();
    let mut window = |rect| {
        user.create_window(WindowSpec {
            class,
            parent: None,
            rect,
            title: b"",
            visible: true,
        })
        .unwrap()
    };
    let owner = window(Rect::new(4, 4, 36, 28));
    let cover = window(Rect::new(9, 6, 17, 12));
    (user, owner, cover)
}

fn paint_white(user: &mut User, owner: WindowHandle, gdi: &mut Gdi<'_>, dc: DcHandle) {
    user.paint(owner, gdi, dc, |gdi, dc, paint| {
        assert!(paint.erase_background);
        gdi.pat_blt(dc, paint.rect, Rop3::WHITENESS)
    })
    .unwrap();
}

#[test]
fn replacement_uses_the_saved_position_and_border_dimensions() {
    let (mut user, owner, _) = windows();
    let mut pixels = [0; 40 * 32];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(40, 32, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let pos = Point::new(16, 10);
    user.create_caret(owner, CaretShape::Solid { width: 3, height: 4 }, &gdi).unwrap();
    assert_eq!(user.set_caret_pos(pos), Ok(true));
    assert!(user.destroy_caret());
    user.create_caret(owner, CaretShape::Solid { width: 0, height: 0 }, &gdi).unwrap();
    assert_eq!(user.get_caret_pos(), Some(pos));
    assert!(user.show_caret(Some(owner)));
    paint_white(&mut user, owner, &mut gdi, dc);
    let border_x = user.get_system_metrics(dcpu32_win_user::SM_CXBORDER) as i32;
    let border_y = user.get_system_metrics(dcpu32_win_user::SM_CYBORDER) as i32;
    let (x, y) = (4 + pos.x, 4 + pos.y);
    assert_eq!(gdi.get_pixel(dc, Point::new(x + border_x - 1, y + border_y - 1)), Ok(ColorRef::BLACK));
    assert_eq!(gdi.get_pixel(dc, Point::new(x + border_x, y)), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(dc, Point::new(x, y + border_y)), Ok(ColorRef::WHITE));
}

#[test]
fn oem_caret_uses_one_tick_for_zero_and_coalesces_missed_blinks() {
    let class = Class { procedure: User::def_window_proc };
    let mut user = User::new_with_oem_timing(40, 32);
    let class = user.register_class(b"Caret", class).unwrap();
    let owner = user.create_window(WindowSpec {
        class, parent: None, rect: Rect::new(0, 0, 40, 32), title: b"", visible: true,
    }).unwrap();
    let mut pixels = [0; 40 * 32];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(40, 32, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();

    user.advance_monotonic_time(1_000).unwrap();
    user.receive_session_caret_blink_time(1, 0, 1).unwrap();
    user.create_caret(owner, CaretShape::Solid { width: 1, height: 2 }, &gdi).unwrap();
    assert!(user.show_caret(Some(owner)));
    assert_eq!(user.get_caret_blink_time(), 0);
    assert_eq!(user.caret_blink_timeout(), Some(54));
    paint_white(&mut user, owner, &mut gdi, dc);
    assert_eq!(gdi.get_pixel(dc, Point::new(0, 0)), Ok(ColorRef::BLACK));

    user.set_timer(owner, 42, 0).unwrap();
    user.post_message(Message::application(WM_USER, 0, 0)).unwrap();
    user.advance_monotonic_time(109_850).unwrap();
    assert_eq!(user.caret_blink_timeout(), Some(55));
    let filter = MessageFilter::default();
    assert_eq!(user.peek_message(filter, true).unwrap().id, WM_USER);
    let paint = user.peek_message(filter, true).unwrap();
    assert_eq!((paint.id, paint.window), (WM_PAINT, Some(WindowHandle::DESKTOP)));
    user.validate_rect(WindowHandle::DESKTOP, None).unwrap();
    let timer = user.peek_message(filter, true).unwrap();
    assert_eq!((timer.id, timer.wparam), (WM_TIMER, 42));
    let blink = user.peek_message(filter, false).unwrap();
    assert_eq!((blink.id, blink.wparam, blink.window), (WM_SYSTIMER, u32::MAX, Some(owner)));
    assert_eq!(user.peek_message(filter, true), Some(blink));
    assert_eq!(user.peek_message(filter, true), None);
    assert_eq!(user.get_update_rect(owner), Ok(None));
    user.dispatch_message(blink).unwrap();
    paint_white(&mut user, owner, &mut gdi, dc);
    assert_eq!(gdi.get_pixel(dc, Point::new(0, 0)), Ok(ColorRef::WHITE));

    user.kill_timer(owner, 42).unwrap();
    user.advance_monotonic_time(164_775).unwrap();
    user.receive_session_caret_blink_time(2, 0, 164).unwrap();
    assert_eq!(user.peek_message(filter, true), None);
    user.timer_tick().unwrap();
    assert!(user.destroy_caret());
    assert_eq!(user.next_timer_timeout(), None);
    assert_eq!(user.peek_message(filter, true), None);
}

#[test]
fn session_position_at_the_coordinate_limit_can_be_moved_back_onscreen() {
    let extreme = Point::new(i32::MAX, i32::MAX);
    let (user, owner, _) = windows();
    let mut user = user.with_window_session(WindowSession {
        process: || Ok(1),
        acquire: |existing| Ok(existing.unwrap_or(SessionWindow { process: 1, id: 1 })),
        publish_popup_owner: |_, _| Ok(()),
        publish_window_relation: |_, _, _| Ok(()),
        read_parent_client: |_, _| Err(Error::Unsupported),
        notify_popup_owner_visibility: |_, _| Ok(()),
        publish_structural_parent: |_, _| Ok(()),
        raise_child: |_| Ok(()),
        publish_client_bounds: |_| Ok(()),
        publish_child_pointer_bounds: |_| Ok(()),
        update_property_atom: |_, _, _| Ok(()),
        publish_classes: |_| Ok(1),
        publish_top_level: |_| Ok(()),
        update_focus: |_, _| Ok(None),
        capture_owner: || Ok(None),
        update_capture: |_, _| Ok(None),
        update_system_modal: |_, _| Ok(None),
        caret_position: || Ok(Point::new(i32::MAX, i32::MAX)),
        update_caret: |_, _| Ok(true),
        send_size_box_command: |_, _, _, _, _| Err(Error::Unsupported),
        send_broadcast: |_, _, _, _| Ok(0),
        prepare_release: |_, _, _| Ok(()),
        release: |_, _| Ok(()),
    });
    let mut pixels = [0; 40 * 32];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(40, 32, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    user.create_caret(owner, CaretShape::Solid { width: 3, height: 4 }, &gdi).unwrap();
    assert_eq!(user.get_caret_pos(), Some(extreme));
    assert!(user.show_caret(Some(owner)));
    assert_eq!(user.set_caret_pos(Point::new(0, 0)), Ok(true));
    paint_white(&mut user, owner, &mut gdi, dc);
    assert_eq!(gdi.get_pixel(dc, Point::new(6, 7)), Ok(ColorRef::BLACK));
}

#[test]
fn session_blink_rearms_for_each_revision_and_zero_uses_one_millisecond() {
    let (mut user, owner, _) = windows();
    user.create_caret(owner, CaretShape::Solid { width: 1, height: 2 }, &Gdi::new()).unwrap();
    assert!(user.show_caret(Some(owner)));
    user.receive_session_caret_blink_time(1, 20, 5).unwrap();
    user.advance_time(5).unwrap();
    assert_eq!(user.caret_blink_timeout(), Some(20));
    user.receive_session_caret_blink_time(1, 20, 10).unwrap();
    user.advance_time(10).unwrap();
    assert_eq!(user.caret_blink_timeout(), Some(15));
    user.receive_session_caret_blink_time(2, 20, 10).unwrap();
    assert_eq!(user.caret_blink_timeout(), Some(20));
    user.receive_session_caret_blink_time(3, 0, 10).unwrap();
    assert_eq!(user.get_caret_blink_time(), 0);
    assert_eq!(user.caret_blink_timeout(), Some(1));
    user.advance_time(11).unwrap();
    assert_eq!(user.caret_blink_timeout(), Some(1));
}

#[test]
fn delayed_blink_update_preserves_phase_and_uses_publication_time_across_wrap() {
    let (mut user, owner, _) = windows();
    let mut pixels = [0; 40 * 32];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(40, 32, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();

    user.advance_time(u32::MAX - 4).unwrap();
    user.set_caret_blink_time(3).unwrap();
    user.create_caret(owner, CaretShape::Solid { width: 1, height: 2 }, &gdi).unwrap();
    assert!(user.show_caret(Some(owner)));

    // The old interval flipped once before the write at tick zero.
    user.receive_session_caret_blink_time(1, 10, 0).unwrap();
    user.advance_time(4).unwrap();
    assert_eq!(user.caret_blink_timeout(), Some(6));
    paint_white(&mut user, owner, &mut gdi, dc);
    assert_eq!(gdi.get_pixel(dc, Point::new(4, 4)), Ok(ColorRef::WHITE));
}

#[test]
fn caret_blinks_moves_and_restores_clipped_window_pixels() {
    let (mut user, owner, cover) = windows();
    let mut pixels = [ColorRef::rgb(17, 34, 51).raw(); 40 * 32];
    let mut gdi = Gdi::new();
    let surface = gdi.create_bitmap(40, 32, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, surface).unwrap();
    let first = Point::new(7, 6);
    let covered = Point::new(9, 6);
    let second = Point::new(22, 14);
    let pixel = |gdi: &Gdi<'_>, point| gdi.get_pixel(dc, point).unwrap();

    user.set_focus(Some(owner)).unwrap();
    user.set_caret_blink_time(10).unwrap();
    user.create_caret(
        owner,
        CaretShape::Solid {
            width: 6,
            height: 4,
        },
        &gdi,
    )
    .unwrap();
    assert_eq!(user.get_caret_pos(), Some(Point::new(0, 0)));
    assert_eq!(user.caret_blink_timeout(), None);
    user.set_caret_pos(Point::new(3, 2)).unwrap();
    paint_white(&mut user, owner, &mut gdi, dc);
    assert_eq!(pixel(&gdi, first), ColorRef::WHITE);
    assert!(!user.show_caret(Some(cover)));
    assert!(user.hide_caret(None).unwrap());
    assert!(user.show_caret(None));
    assert_eq!(user.get_update_rect(owner), Ok(None));
    assert!(user.show_caret(Some(owner)));
    assert_eq!(user.caret_blink_timeout(), Some(10));
    paint_white(&mut user, owner, &mut gdi, dc);
    assert_eq!(pixel(&gdi, first), ColorRef::BLACK);
    assert_eq!(pixel(&gdi, covered), ColorRef::rgb(17, 34, 51));

    user.invalidate_rect(owner, Some(Rect::new(3, 2, 4, 3)), false)
        .unwrap();
    paint_white(&mut user, owner, &mut gdi, dc);
    assert_eq!(pixel(&gdi, first), ColorRef::BLACK);
    user.advance_time(60).unwrap(); // Six changes, same phase.
    assert_eq!(user.get_update_rect(owner), Ok(None));
    user.advance_time(70).unwrap();
    paint_white(&mut user, owner, &mut gdi, dc);
    assert_eq!(pixel(&gdi, first), ColorRef::WHITE);

    assert_eq!(
        user.set_caret_pos(Point::new(i32::MAX, 0)),
        Err(Error::InvalidParameter)
    );
    user.advance_time(80).unwrap();
    paint_white(&mut user, owner, &mut gdi, dc);
    assert_eq!(pixel(&gdi, first), ColorRef::BLACK);
    user.set_caret_pos(Point::new(18, 10)).unwrap();
    paint_white(&mut user, owner, &mut gdi, dc);
    assert_eq!(pixel(&gdi, first), ColorRef::WHITE);
    assert_eq!(pixel(&gdi, second), ColorRef::BLACK);
    assert!(user.hide_caret(Some(owner)).unwrap());
    paint_white(&mut user, owner, &mut gdi, dc);
    assert_eq!(pixel(&gdi, second), ColorRef::WHITE);
    assert!(user.show_caret(None));
    paint_white(&mut user, owner, &mut gdi, dc);
    assert!(user.destroy_caret());
    paint_white(&mut user, owner, &mut gdi, dc);
    assert_eq!(pixel(&gdi, second), ColorRef::WHITE);
    assert!(!user.destroy_caret());
}

#[test]
fn gray_and_bitmap_carets_draw_patterns_and_restore_the_dc() {
    let (mut user, owner, _) = windows();
    let mut pixels = [0; 40 * 32];
    let mut mask = [0b1010_0000, 0, 0b0100_0000, 0];
    let mut gdi = Gdi::new();
    let surface = gdi.create_bitmap(40, 32, &mut pixels).unwrap();
    let mask = gdi.create_packed_bitmap(3, 2, 1, 1, &mut mask).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, surface).unwrap();
    let color = ColorRef::rgb(3, 7, 11);
    gdi.set_text_color(dc, color).unwrap();
    user.create_caret(
        owner,
        CaretShape::Gray {
            width: 3,
            height: 2,
        },
        &gdi,
    )
    .unwrap();
    user.show_caret(None);
    paint_white(&mut user, owner, &mut gdi, dc);
    let pixel = |gdi: &Gdi<'_>, x, y| gdi.get_pixel(dc, Point::new(x, y)).unwrap();
    assert_eq!(pixel(&gdi, 4, 4), ColorRef::WHITE);
    assert_eq!(pixel(&gdi, 5, 4), ColorRef::BLACK);
    assert_eq!(pixel(&gdi, 4, 5), ColorRef::BLACK);

    user.create_caret(owner, CaretShape::Bitmap(mask), &gdi)
        .unwrap();
    user.set_caret_pos(Point::new(-1, 0)).unwrap();
    user.show_caret(None);
    paint_white(&mut user, owner, &mut gdi, dc);
    assert_eq!(pixel(&gdi, 4, 4), ColorRef::WHITE);
    assert_eq!(pixel(&gdi, 5, 4), ColorRef::BLACK);
    assert_eq!(pixel(&gdi, 4, 5), ColorRef::BLACK);
    assert_eq!(pixel(&gdi, 5, 5), ColorRef::WHITE);
    assert_eq!(pixel(&gdi, 6, 4), ColorRef::WHITE);
    assert_eq!(gdi.text_color(dc), Ok(color));
    assert_eq!(gdi.dc_origin(dc), Ok(Point::new(0, 0)));
    user.destroy_window(owner).unwrap();
    assert_eq!(user.get_caret_pos(), None);
    assert_eq!(user.caret_blink_timeout(), None);
    gdi.delete_packed_bitmap(mask).unwrap();
}

#[test]
fn caret_deadline_and_damage_survive_clock_wrap() {
    let (mut user, owner, _) = windows();
    let gdi = Gdi::new();
    user.advance_time(0x7fff_ffff).unwrap();
    user.advance_time(0xffff_fffe).unwrap();
    user.set_caret_blink_time(5).unwrap();
    assert_eq!(user.get_caret_blink_time(), 5);
    user.create_caret(
        owner,
        CaretShape::Solid {
            width: 0,
            height: 0,
        },
        &gdi,
    )
    .unwrap();
    user.validate_rect(owner, None).unwrap();
    user.show_caret(None);
    assert_eq!(user.get_update_rect(owner), Ok(Some(Rect::new(0, 0, 1, 1))));
    user.validate_rect(owner, None).unwrap();
    user.advance_time(2).unwrap();
    assert_eq!(user.caret_blink_timeout(), Some(1));
    assert_eq!(user.get_update_rect(owner), Ok(None));
    user.advance_time(3).unwrap();
    assert_eq!(user.caret_blink_timeout(), Some(5));
    assert_eq!(user.get_update_rect(owner), Ok(Some(Rect::new(0, 0, 1, 1))));
}
