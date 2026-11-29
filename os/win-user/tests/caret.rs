use dcpu32_gdi::{ColorRef, DcHandle, Gdi, Rop3};
use dcpu32_win_user::{CaretShape, Class, Error, Point, Rect, User, WindowHandle, WindowSpec};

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
