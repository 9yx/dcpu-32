use dcpu32_gdi::{ColorRef, DeviceProfile, Gdi, MapMode, Rop3};
use dcpu32_win_user::{
    Class, ClassDcStyle, ClassHandle, Error, Point, Rect, User, WindowSpec,
    COLOR_ACTIVECAPTION, COLOR_INACTIVECAPTION, COLOR_WINDOWFRAME, GWL_STYLE, WS_BORDER,
    WS_CAPTION, WS_DLGFRAME,
};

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
    assert_eq!(user.release_dc(Some(cover), client, &mut gdi), Ok(false));
    assert_eq!(user.release_dc(Some(owner), client, &mut gdi), Ok(true));
    assert_eq!(user.release_dc(Some(owner), client, &mut gdi), Ok(false));
    assert_eq!(
        gdi.viewport_origin(client),
        Err(dcpu32_gdi::Error::InvalidHandle)
    );
    let client = user.get_dc(Some(owner), &mut gdi, display).unwrap();
    assert_eq!(gdi.viewport_origin(client), Ok(Point::default()));
    assert_eq!(gdi.dc_origin(client), Ok(Point::new(3, 22)));
    assert_eq!(user.release_dc(Some(owner), outer, &mut gdi), Ok(true));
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
    assert_eq!(gdi.delete_dc(display), Ok(()));
}

#[test]
fn own_context_retains_mapping_and_clip_until_its_window_is_destroyed() {
    let mut user = User::new(20, 12);
    let class = user
        .register_class_with_dc_style(
            b"Own",
            Class {
                procedure: User::def_window_proc,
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
    let first = user.create_window(create(Rect::new(1, 1, 9, 9))).unwrap();
    let second = user.create_window(create(Rect::new(10, 1, 19, 9))).unwrap();
    let mut pixels = [0; 240];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(20, 12, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    let dc = user.get_dc(Some(first), &mut gdi, display).unwrap();
    let other = user.get_dc(Some(second), &mut gdi, display).unwrap();
    assert_ne!(dc, other);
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
