use dcpu32_gdi::{BrushHandle, ColorRef, DeviceProfile, Gdi, Hatch, Rop3};
use dcpu32_win_user::*;

#[test]
fn end_paint_reclaims_common_and_private_contexts_after_window_destruction() {
    let mut pixels = [0; 256];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(16, 16, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    for style in [ClassDcStyle::Common, ClassDcStyle::Own] {
        let mut user = User::new(16, 16);
        let class = user
            .register_class_with_dc_style(
                b"Transient",
                Class {
                    procedure: User::def_window_proc,
                },
                style,
            )
            .unwrap();
        let window = user
            .create_window(WindowSpec {
                class,
                parent: None,
                rect: Rect::new(2, 2, 12, 12),
                title: b"",
                visible: true,
            })
            .unwrap();
        let paint = user.begin_paint_dc(window, &mut gdi, display).unwrap();
        let dc = paint.dc();
        gdi.lock_dc(dc).unwrap();
        user.destroy_window(window).unwrap();
        assert_eq!(
            user.release_dc(Some(window), dc, &mut gdi),
            Err(Error::Graphics(dcpu32_gdi::Error::InUse))
        );
        assert_eq!(
            user.end_paint(&paint, &mut gdi),
            Err(Error::Graphics(dcpu32_gdi::Error::InUse))
        );
        gdi.unlock_dc(dc).unwrap();
        user.end_paint(&paint, &mut gdi).unwrap();
        assert_eq!(
            gdi.dc_from_raw(dc.raw()),
            Err(dcpu32_gdi::Error::InvalidHandle)
        );
        assert_eq!(
            user.end_paint(&paint, &mut gdi),
            Err(Error::InvalidParameter)
        );
    }
    assert_eq!(gdi.delete_dc(display), Ok(()));
}

#[test]
fn class_paint_destruction_does_not_release_a_subsequent_session_on_the_same_context() {
    let mut user = User::new(20, 16);
    let class = user
        .register_class_with_dc_style(
            b"SharedPaint",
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
    let first = user.create_window(create(Rect::new(1, 1, 9, 9))).unwrap();
    let second = user.create_window(create(Rect::new(10, 1, 19, 9))).unwrap();
    let mut pixels = [0; 320];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(20, 16, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();

    let old = user.begin_paint_dc(first, &mut gdi, display).unwrap();
    let dc = old.dc();
    gdi.set_text_color(dc, ColorRef::WHITE).unwrap();
    user.destroy_window(first).unwrap();
    user.end_paint(&old, &mut gdi).unwrap();
    assert_eq!(gdi.clip_box(dc).unwrap().0, dcpu32_gdi::RegionKind::Empty);
    assert_eq!(gdi.text_color(dc), Ok(ColorRef::WHITE));
    let current = user.begin_paint_dc(second, &mut gdi, display).unwrap();
    assert_eq!(current.dc(), dc);
    assert_eq!(user.end_paint(&old, &mut gdi), Err(Error::InvalidParameter));
    assert_eq!(gdi.text_color(dc), Ok(ColorRef::WHITE));
    user.end_paint(&current, &mut gdi).unwrap();

    let old = user.begin_paint_dc(second, &mut gdi, display).unwrap();
    user.destroy_window(second).unwrap();
    let replacement = user.create_window(create(Rect::new(4, 4, 14, 14))).unwrap();
    let current = user.begin_paint_dc(replacement, &mut gdi, display).unwrap();
    assert_eq!(current.dc(), dc);
    assert_eq!(user.end_paint(&old, &mut gdi), Err(Error::InvalidParameter));
    user.end_paint(&current, &mut gdi).unwrap();
}

#[test]
fn destruction_from_erase_handler_releases_the_private_paint_context_before_returning() {
    let mut user = User::new(16, 16);
    let class = user
        .register_class_with_dc_style(
            b"EraseDestroys",
            Class {
                procedure: |user, message| {
                    if message.id == WM_ERASEBKGND {
                        user.destroy_window(message.window.unwrap()).unwrap();
                        return 0;
                    }
                    user.def_window_proc(message)
                },
            },
            ClassDcStyle::Own,
        )
        .unwrap();
    let window = user
        .create_window(WindowSpec {
            class,
            parent: None,
            rect: Rect::new(2, 2, 12, 12),
            title: b"",
            visible: true,
        })
        .unwrap();
    user.invalidate_rect(window, None, true).unwrap();
    let mut pixels = [0; 256];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(16, 16, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    assert!(matches!(
        user.begin_paint_dc(window, &mut gdi, display),
        Err(Error::InvalidWindow)
    ));
    assert!(!user.is_window(window));
    assert_eq!(gdi.delete_dc(display), Ok(()));
}

#[test]
fn explicit_paint_hides_the_drawn_caret_and_restores_once_after_release() {
    let mut user = User::new(20, 16);
    let class = user
        .register_class(
            b"CaretPaint",
            Class {
                procedure: User::def_window_proc,
            },
        )
        .unwrap();
    let window = user
        .create_window(WindowSpec {
            class,
            parent: None,
            rect: Rect::new(3, 2, 15, 13),
            title: b"",
            visible: true,
        })
        .unwrap();
    let mut pixels = [0; 320];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(20, 16, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    user.create_caret(
        window,
        CaretShape::Solid {
            width: 3,
            height: 1,
        },
        &gdi,
    )
    .unwrap();
    user.set_caret_pos(Point::new(2, 2)).unwrap();
    assert!(user.show_caret(Some(window)));
    user.paint(window, &mut gdi, display, |gdi, dc, paint| {
        gdi.pat_blt(dc, paint.rect, Rop3::WHITENESS)
    })
    .unwrap();
    let samples =
        |gdi: &Gdi<'_>| [5, 6, 7].map(|x| gdi.get_pixel(display, Point::new(x, 4)).unwrap());
    assert_eq!(samples(&gdi), [ColorRef::BLACK; 3]);
    for x in [0, 8] {
        user.invalidate_rect(window, Some(Rect::new(x, 1, x + 1, 3)), false)
            .unwrap();
    }
    let disjoint = user.begin_paint_dc(window, &mut gdi, display).unwrap();
    assert_eq!(samples(&gdi), [ColorRef::BLACK; 3]);
    user.end_paint(&disjoint, &mut gdi).unwrap();

    let update = Rect::new(3, 2, 4, 3);
    user.invalidate_rect(window, Some(update), false).unwrap();
    let paint = user.begin_paint_dc(window, &mut gdi, display).unwrap();
    assert_eq!(samples(&gdi), [ColorRef::WHITE; 3]);
    assert_eq!(user.caret_blink_timeout(), Some(500));
    gdi.pat_blt(paint.dc(), update, Rop3::BLACKNESS).unwrap();
    gdi.lock_dc(paint.dc()).unwrap();
    assert_eq!(
        user.end_paint(&paint, &mut gdi),
        Err(Error::Graphics(dcpu32_gdi::Error::InUse))
    );
    assert_eq!(
        samples(&gdi),
        [ColorRef::WHITE, ColorRef::BLACK, ColorRef::WHITE]
    );
    gdi.unlock_dc(paint.dc()).unwrap();
    user.end_paint(&paint, &mut gdi).unwrap();
    assert_eq!(
        samples(&gdi),
        [ColorRef::BLACK, ColorRef::WHITE, ColorRef::BLACK]
    );
    assert!(user.end_paint(&paint, &mut gdi).is_err());
    assert_eq!(
        samples(&gdi),
        [ColorRef::BLACK, ColorRef::WHITE, ColorRef::BLACK]
    );

    user.invalidate_rect(window, Some(update), false).unwrap();
    let paint = user.begin_paint_dc(window, &mut gdi, display).unwrap();
    assert!(user.hide_caret(Some(window)).unwrap());
    user.end_paint(&paint, &mut gdi).unwrap();
    assert_eq!(
        samples(&gdi),
        [ColorRef::WHITE, ColorRef::BLACK, ColorRef::WHITE]
    );
    assert!(user.get_update_rect(window).unwrap().is_some());
}

#[test]
fn begin_paint_clips_draws_and_preserves_new_damage_from_erase_message() {
    let mut user = User::new(20, 18);
    let new_damage = Rect::new(7, 1, 9, 3);
    let class = user
        .register_class(
            b"Paint",
            Class {
                procedure: |user, message| {
                    if message.id == WM_ERASEBKGND {
                        let window = message.window.unwrap();
                        user.set_window_data(window, message.wparam).unwrap();
                        user.invalidate_rect(window, Some(Rect::new(7, 1, 9, 3)), false)
                            .unwrap();
                        return 1;
                    }
                    user.def_window_proc(message)
                },
            },
        )
        .unwrap();
    let window = user
        .create_window(WindowSpec {
            class,
            parent: None,
            rect: Rect::new(3, 2, 15, 15),
            title: b"",
            visible: true,
        })
        .unwrap();
    user.validate_rect(window, None).unwrap();
    let update = Rect::new(2, 3, 5, 7);
    user.invalidate_rect(window, Some(update), true).unwrap();
    let mut pixels = [0; 20 * 18];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(20, 18, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    let invalid_display = gdi.create_compatible_dc().unwrap();
    assert!(user
        .begin_paint_dc(window, &mut gdi, invalid_display)
        .is_err());
    assert_eq!(user.get_update_rect(window), Ok(Some(update)));
    assert_eq!(user.window_data(window), Ok(0));

    let paint = user.begin_paint_dc(window, &mut gdi, display).unwrap();
    let dc = paint.dc();
    assert_eq!(paint.rect, update);
    assert!(!paint.erase_background);
    assert_eq!(gdi.dc_from_raw(user.window_data(window).unwrap()), Ok(dc));
    assert_eq!(user.get_update_rect(window), Ok(Some(new_damage)));
    assert_eq!(
        user.release_dc(Some(window), dc, &mut gdi),
        Err(Error::Graphics(dcpu32_gdi::Error::InUse)),
    );
    assert!(user.begin_paint_dc(window, &mut gdi, display).is_err());
    let paints = MessageFilter {
        window: Some(window),
        range: Some((WM_PAINT, WM_PAINT)),
    };
    assert_eq!(user.peek_message(paints, false), None);
    gdi.pat_blt(dc, Rect::new(0, 0, 20, 18), Rop3::WHITENESS)
        .unwrap();
    assert_eq!(
        gdi.get_pixel(display, Point::new(5, 5)),
        Ok(ColorRef::WHITE)
    );
    assert_eq!(
        gdi.get_pixel(display, Point::new(4, 5)),
        Ok(ColorRef::BLACK)
    );
    assert_eq!(
        gdi.get_pixel(display, Point::new(10, 3)),
        Ok(ColorRef::BLACK)
    );
    gdi.lock_dc(dc).unwrap();
    assert_eq!(
        user.end_paint(&paint, &mut gdi),
        Err(Error::Graphics(dcpu32_gdi::Error::InUse))
    );
    assert_eq!(user.peek_message(paints, false), None);
    gdi.unlock_dc(dc).unwrap();
    user.end_paint(&paint, &mut gdi).unwrap();
    assert_eq!(
        gdi.dc_from_raw(dc.raw()),
        Err(dcpu32_gdi::Error::InvalidHandle)
    );
    assert_eq!(user.get_update_rect(window), Ok(Some(new_damage)));
    assert_eq!(
        user.peek_message(paints, false).unwrap().window,
        Some(window)
    );
}

#[test]
fn end_paint_restores_persistent_view_and_rejects_a_token_from_an_earlier_paint() {
    let mut user = User::new(16, 16);
    let class = user
        .register_class_with_dc_style(
            b"PrivatePaint",
            Class {
                procedure: User::def_window_proc,
            },
            ClassDcStyle::Own,
        )
        .unwrap();
    let window = user
        .create_window(WindowSpec {
            class,
            parent: None,
            rect: Rect::new(2, 2, 12, 12),
            title: b"",
            visible: true,
        })
        .unwrap();
    let mut pixels = [0; 256];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(16, 16, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    let dc = user.get_dc(Some(window), &mut gdi, display).unwrap();
    user.release_dc(Some(window), dc, &mut gdi).unwrap();
    user.validate_rect(window, None).unwrap();
    user.invalidate_rect(window, Some(Rect::new(1, 1, 3, 3)), true)
        .unwrap();
    let first = user.begin_paint_dc(window, &mut gdi, display).unwrap();
    assert!(first.erase_background);
    assert_eq!(first.dc(), dc);
    assert_eq!(
        gdi.get_pixel(dc, Point::default()),
        Err(dcpu32_gdi::Error::InvalidParameter)
    );
    gdi.set_text_color(dc, ColorRef::WHITE).unwrap();
    user.end_paint(&first, &mut gdi).unwrap();
    assert_eq!(gdi.get_pixel(dc, Point::default()), Ok(ColorRef::BLACK));
    assert_eq!(gdi.text_color(dc), Ok(ColorRef::WHITE));

    let second = user.begin_paint_dc(window, &mut gdi, display).unwrap();
    assert_eq!(second.dc(), dc);
    assert!(second.rect.is_empty());
    assert_eq!(
        user.end_paint(&first, &mut gdi),
        Err(Error::InvalidParameter)
    );
    assert_eq!(
        gdi.get_pixel(dc, Point::default()),
        Err(dcpu32_gdi::Error::InvalidParameter)
    );
    user.end_paint(&second, &mut gdi).unwrap();
}

#[test]
fn default_erase_aligns_class_brush_and_preserves_application_mapping() {
    let mut user = User::new(20, 10);
    let class = user
        .register_class_with_dc_style(
            b"Background",
            Class {
                procedure: |user, msg| {
                    if msg.id == WM_ERASEBKGND {
                        match user.window_data(msg.window.unwrap()) {
                            Ok(1) => return 0,
                            Ok(2) => {
                                user.def_window_proc(msg);
                                return 1;
                            }
                            _ => {}
                        }
                    }
                    user.def_window_proc(msg)
                },
            },
            ClassDcStyle::Own,
        )
        .unwrap();
    let create = |rect| WindowSpec {
        class,
        parent: None,
        rect,
        title: b"",
        visible: true,
    };
    let first = user.create_window(create(Rect::new(3, 2, 9, 8))).unwrap();
    let second = user.create_window(create(Rect::new(12, 2, 19, 8))).unwrap();
    let mut pixels = [0; 200];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(20, 10, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    let brush = gdi
        .create_hatch_brush(Hatch::Vertical, ColorRef::WHITE)
        .unwrap();
    gdi.set_brush_origin(display, Point::new(2, 0)).unwrap();
    gdi.select_brush(display, brush).unwrap();
    gdi.set_background_color(display, ColorRef::BLACK).unwrap();
    user.set_class_background_brush(class, Some(brush), &gdi)
        .unwrap();

    for (window, x) in [(first, 3), (second, 12)] {
        user.validate_rect(window, None).unwrap();
        user.invalidate_rect(window, Some(Rect::new(0, 0, 3, 3)), true)
            .unwrap();
        let dc = user.get_dc(Some(window), &mut gdi, display).unwrap();
        gdi.set_window_origin(dc, Point::new(9, 4)).unwrap();
        gdi.set_brush_origin(dc, Point::new(6, 1)).unwrap();
        gdi.set_background_color(dc, ColorRef::BLACK).unwrap();
        gdi.select_brush(dc, BrushHandle::BLACK).unwrap();
        assert!(user.release_dc(Some(window), dc, &mut gdi).unwrap());
        let paint = user.begin_paint_dc(window, &mut gdi, display).unwrap();
        assert!(!paint.erase_background);
        assert_eq!(paint.dc(), dc);
        assert_eq!(gdi.window_origin(dc), Ok(Point::new(9, 4)));
        assert_eq!(gdi.brush_origin(dc), Ok(Point::new(6, 1)));
        assert_eq!(
            gdi.select_brush(dc, BrushHandle::WHITE),
            Ok(BrushHandle::BLACK)
        );
        assert_eq!(
            gdi.get_pixel(display, Point::new(x, 2)),
            Ok(ColorRef::WHITE)
        );
        assert_eq!(
            gdi.get_pixel(display, Point::new(x + 1, 2)),
            Ok(ColorRef::BLACK)
        );
        assert_eq!(
            gdi.get_pixel(display, Point::new(x, 5)),
            Ok(ColorRef::BLACK)
        );
        user.end_paint(&paint, &mut gdi).unwrap();
    }
    gdi.pat_blt(display, Rect::new(0, 0, 9, 1), Rop3::PATCOPY)
        .unwrap();
    assert_eq!(
        gdi.get_pixel(display, Point::new(2, 0)),
        Ok(ColorRef::WHITE)
    );
    assert_eq!(
        gdi.get_pixel(display, Point::new(3, 0)),
        Ok(ColorRef::BLACK)
    );

    for (handler, erase_background) in [(1, true), (2, false)] {
        user.set_window_data(second, handler).unwrap();
        user.invalidate_rect(second, Some(Rect::new(0, 3, 3, 4)), true)
            .unwrap();
        let paint = user.begin_paint_dc(second, &mut gdi, display).unwrap();
        assert_eq!(paint.erase_background, erase_background);
        assert_eq!(
            gdi.get_pixel(display, Point::new(12, 5)),
            Ok(ColorRef::BLACK)
        );
        user.end_paint(&paint, &mut gdi).unwrap();
    }
}
